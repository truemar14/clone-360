//! ASCII DXF reader: group-code pairs → records → [`Drawing2d`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::io::{BufRead, Read};

use c360_core_math::{Point2, Vector2};

use super::geom::{Affine2, normalize_range, scale_curve, transform_curve};
use super::{FORMAT, insunits_mm, insunits_unit};
use crate::drawing::{Curve2d, Entity2d, PolyVertex, Spline2d};
use crate::{Drawing2d, ExchangeDocument, ImportOptions, IoError};

/// Longest line accepted; the DXF reference allows 2049 characters, real files a bit more.
const MAX_LINE: usize = 1 << 20;
/// Nesting limit for block references (also stops self-referencing blocks).
const MAX_INSERT_DEPTH: usize = 32;
/// Expansion of block references stops once the drawing has this many entities.
const MAX_ENTITIES: usize = 10_000_000;
/// Largest `MINSERT` array expanded.
const MAX_ARRAY_CELLS: i64 = 100_000;
/// Most block instances (each `MINSERT` cell counts) expanded in one drawing, whether or
/// not they produce entities: bounds the work for empty, recursive or nested-array blocks.
const MAX_INSERT_INSTANCES: usize = 1_000_000;
/// Highest spline degree accepted.
const MAX_DEGREE: i64 = 32;
/// An extrusion direction within this of ±Z counts as ±Z.
const EXTRUSION_TOL: f64 = 1e-6;

/// Read an ASCII DXF stream into a document with one [`Drawing2d`], in millimetres.
pub fn read_dxf<R: BufRead>(
    mut input: R,
    options: &ImportOptions,
) -> Result<ExchangeDocument, IoError> {
    if input.fill_buf()?.starts_with(b"AutoCAD Binary DXF") {
        return Err(IoError::Unsupported(
            "binary DXF (save as ASCII DXF)".into(),
        ));
    }
    let mut parser = Parser {
        tokens: Tokens::new(input),
        insunits: None,
        blocks: HashMap::new(),
        entities: ItemList::default(),
    };
    parser.read()?;
    parser.finish(options)
}

/// One group-code/value pair.
#[derive(Debug, Clone)]
struct Pair {
    code: i32,
    /// The value line without its line ending.
    value: String,
    /// Line number of the value.
    line: u64,
}

impl Pair {
    fn real(&self) -> Result<f64, IoError> {
        self.value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| self.error("a number"))
    }

    fn int(&self) -> Result<i64, IoError> {
        let text = self.value.trim();
        text.parse::<i64>()
            .ok()
            .or_else(|| {
                // Some writers put "1.0" in integer groups.
                text.parse::<f64>()
                    .ok()
                    .filter(|v| v.fract() == 0.0 && v.abs() < 9e15)
                    .map(|v| v as i64)
            })
            .ok_or_else(|| self.error("an integer"))
    }

    fn error(&self, expected: &str) -> IoError {
        IoError::malformed(
            FORMAT,
            format!(
                "line {}: expected {expected} for group code {}, found \"{}\"",
                self.line,
                self.code,
                self.value.trim()
            ),
        )
    }

    fn is(&self, code: i32, value: &str) -> bool {
        self.code == code && self.value.trim() == value
    }
}

/// Splits the stream into pairs, skipping `999` comments.
struct Tokens<R> {
    input: R,
    line: u64,
    buf: Vec<u8>,
    peeked: Option<Pair>,
}

impl<R: BufRead> Tokens<R> {
    fn new(input: R) -> Self {
        Self {
            input,
            line: 0,
            buf: Vec::new(),
            peeked: None,
        }
    }

    fn error(&self, message: impl std::fmt::Display) -> IoError {
        IoError::malformed(FORMAT, format!("line {}: {message}", self.line))
    }

    fn read_line(&mut self) -> Result<Option<String>, IoError> {
        self.buf.clear();
        let n = Read::by_ref(&mut self.input)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut self.buf)?;
        if n == 0 {
            return Ok(None);
        }
        self.line += 1;
        if self.buf.len() > MAX_LINE {
            return Err(self.error("line too long; not a DXF file"));
        }
        while matches!(self.buf.last(), Some(b'\n' | b'\r')) {
            self.buf.pop();
        }
        let mut bytes = self.buf.as_slice();
        if self.line == 1 {
            bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        }
        Ok(Some(match std::str::from_utf8(bytes) {
            Ok(s) => s.to_string(),
            // Pre-2007 files use the drawing's code page; Latin-1 is the usual one.
            Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
        }))
    }

    fn next(&mut self) -> Result<Option<Pair>, IoError> {
        if let Some(p) = self.peeked.take() {
            return Ok(Some(p));
        }
        loop {
            let Some(code_line) = self.read_line()? else {
                return Ok(None);
            };
            let code_text = code_line.trim();
            let code: i32 = code_text.parse().map_err(|_| {
                let shown: String = code_text.chars().take(40).collect();
                self.error(format!("expected a group code, found \"{shown}\""))
            })?;
            let Some(value) = self.read_line()? else {
                return Err(
                    self.error(format!("the file ends after group code {code} (truncated)"))
                );
            };
            if code == 999 {
                continue;
            }
            return Ok(Some(Pair {
                code,
                value,
                line: self.line,
            }));
        }
    }

    /// The next pair, which must exist.
    fn expect(&mut self, what: &str) -> Result<Pair, IoError> {
        self.next()?
            .ok_or_else(|| self.error(format!("unexpected end of file in {what} (truncated)")))
    }

    /// The next record: a `0` pair and every pair up to the next `0`.
    fn record(&mut self, section: &str) -> Result<Record, IoError> {
        let first = self.expect(section)?;
        if first.code != 0 {
            return Err(IoError::malformed(
                FORMAT,
                format!(
                    "line {}: expected group code 0 in {section}, found {}",
                    first.line, first.code
                ),
            ));
        }
        let mut pairs = Vec::new();
        while let Some(p) = self.next()? {
            if p.code == 0 {
                self.peeked = Some(p);
                break;
            }
            pairs.push(p);
        }
        Ok(Record {
            kind: first.value.trim().to_ascii_uppercase(),
            pairs,
        })
    }
}

/// An entity or table entry: its type and its pairs.
#[derive(Debug)]
struct Record {
    kind: String,
    pairs: Vec<Pair>,
}

impl Record {
    fn get(&self, code: i32) -> Option<&Pair> {
        self.pairs.iter().find(|p| p.code == code)
    }

    fn text(&self, code: i32) -> Option<&str> {
        self.get(code).map(|p| p.value.as_str())
    }

    fn real(&self, code: i32) -> Result<Option<f64>, IoError> {
        self.get(code).map(Pair::real).transpose()
    }

    fn real_or(&self, code: i32, default: f64) -> Result<f64, IoError> {
        Ok(self.real(code)?.unwrap_or(default))
    }

    fn int_or(&self, code: i32, default: i64) -> Result<i64, IoError> {
        Ok(self
            .get(code)
            .map(Pair::int)
            .transpose()?
            .unwrap_or(default))
    }

    /// The point in groups `x`, `x + 10` (missing coordinates are 0).
    fn point(&self, x: i32) -> Result<Point2, IoError> {
        Ok(Point2::new(
            self.real_or(x, 0.0)?,
            self.real_or(x + 10, 0.0)?,
        ))
    }

    /// The Z coordinate of the point starting at group `x`.
    fn z(&self, x: i32) -> Result<f64, IoError> {
        self.real_or(x + 20, 0.0)
    }

    fn layer(&self) -> String {
        match self.text(8).map(str::trim) {
            Some(l) if !l.is_empty() => decode_unicode_escapes(l),
            _ => "0".to_string(),
        }
    }

    /// The object coordinate system from the extrusion direction (210/220/230).
    fn ocs(&self) -> Result<Ocs, IoError> {
        let (x, y, z) = (
            self.real_or(210, 0.0)?,
            self.real_or(220, 0.0)?,
            self.real_or(230, 1.0)?,
        );
        let len = (x * x + y * y + z * z).sqrt();
        if len == 0.0 {
            return Ok(Ocs::World);
        }
        let (x, y, z) = (x / len, y / len, z / len);
        Ok(if x.hypot(y) > EXTRUSION_TOL {
            Ocs::Tilted
        } else if z > 0.0 {
            Ocs::World
        } else {
            Ocs::Mirrored
        })
    }
}

/// The plane of an entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ocs {
    /// Extrusion +Z: OCS is WCS.
    World,
    /// Extrusion -Z: OCS x is WCS -x.
    Mirrored,
    /// Not parallel to the XY plane.
    Tilted,
}

impl Ocs {
    fn to_world(self) -> Option<Affine2> {
        match self {
            Self::World => Some(Affine2::IDENTITY),
            Self::Mirrored => Some(Affine2::mirror_x()),
            Self::Tilted => None,
        }
    }
}

/// A block reference.
#[derive(Debug, Clone)]
struct InsertRef {
    /// Upper-case block name.
    block: String,
    layer: String,
    point: Point2,
    scale: (f64, f64),
    rotation: f64,
    columns: i64,
    rows: i64,
    spacing: (f64, f64),
    ocs: Affine2,
}

#[derive(Debug, Clone)]
enum Item {
    Entity(Entity2d),
    Insert(InsertRef),
}

/// Entities of a section or block, with counts of what was skipped.
#[derive(Debug, Default)]
struct ItemList {
    items: Vec<Item>,
    stats: Stats,
}

/// Counts for the warnings.
#[derive(Debug, Default, Clone)]
struct Stats {
    /// Entities without a 2D equivalent, by type.
    skipped: BTreeMap<String, usize>,
    paper_space: usize,
    tilted: usize,
    projected: usize,
    degenerate: usize,
    bad_splines: usize,
}

impl Stats {
    fn add(&mut self, other: &Stats) {
        for (k, v) in &other.skipped {
            *self.skipped.entry(k.clone()).or_default() += v;
        }
        self.paper_space += other.paper_space;
        self.tilted += other.tilted;
        self.projected += other.projected;
        self.degenerate += other.degenerate;
        self.bad_splines += other.bad_splines;
    }

    fn skip(&mut self, kind: &str) {
        *self.skipped.entry(kind.to_string()).or_default() += 1;
    }

    fn warnings(&self, warnings: &mut Vec<String>) {
        if !self.skipped.is_empty() {
            let total: usize = self.skipped.values().sum();
            let kinds: Vec<String> = self
                .skipped
                .iter()
                .map(|(k, n)| format!("{n} {k}"))
                .collect();
            warnings.push(format!(
                "skipped {total} entities a 2D drawing cannot hold: {}",
                kinds.join(", ")
            ));
        }
        let mut push = |n: usize, what: &str| {
            if n > 0 {
                warnings.push(format!("{n} {what}"));
            }
        };
        push(self.paper_space, "paper-space entities skipped");
        push(
            self.tilted,
            "entities skipped because they are not parallel to the XY plane",
        );
        push(
            self.projected,
            "entities had Z coordinates and were projected onto the XY plane",
        );
        push(
            self.degenerate,
            "degenerate entities (zero length or radius) skipped",
        );
        push(
            self.bad_splines,
            "SPLINE entities with inconsistent knots or weights skipped",
        );
    }
}

/// A block definition.
#[derive(Debug, Default)]
struct Block {
    base: Point2,
    list: ItemList,
    /// External reference: the geometry lives in another file.
    xref: bool,
}

/// A 2D `POLYLINE` being collected from its `VERTEX` records.
#[derive(Debug)]
struct PendingPolyline {
    layer: String,
    closed: bool,
    ocs: Ocs,
    vertices: Vec<PolyVertex>,
    /// Why the polyline will be skipped (3D, mesh, paper space), if it will.
    skip: Option<&'static str>,
}

struct Parser<R> {
    tokens: Tokens<R>,
    insunits: Option<i64>,
    /// By upper-case name.
    blocks: HashMap<String, Block>,
    entities: ItemList,
}

impl<R: BufRead> Parser<R> {
    fn read(&mut self) -> Result<(), IoError> {
        let mut sections = 0usize;
        while let Some(pair) = self.tokens.next()? {
            if pair.is(0, "EOF") {
                break;
            }
            if !pair.is(0, "SECTION") {
                let shown: String = pair.value.trim().chars().take(40).collect();
                return Err(IoError::malformed(
                    FORMAT,
                    format!(
                        "line {}: expected \"0 SECTION\", found \"{} {shown}\"",
                        pair.line, pair.code
                    ),
                ));
            }
            sections += 1;
            let name = self.tokens.expect("SECTION")?;
            if name.code != 2 {
                return Err(name.error("a section name (group 2)"));
            }
            match name.value.trim() {
                "HEADER" => self.header()?,
                "BLOCKS" => self.blocks()?,
                "ENTITIES" => {
                    let mut list = ItemList::default();
                    self.entity_section(&mut list)?;
                    self.entities.items.append(&mut list.items);
                    self.entities.stats.add(&list.stats);
                }
                other => {
                    let other = other.to_string();
                    self.skip_section(&other)?;
                }
            }
        }
        if sections == 0 {
            return Err(IoError::malformed(
                FORMAT,
                "no SECTION found; not a DXF file",
            ));
        }
        Ok(())
    }

    fn skip_section(&mut self, name: &str) -> Result<(), IoError> {
        loop {
            if self.tokens.expect(name)?.is(0, "ENDSEC") {
                return Ok(());
            }
        }
    }

    fn header(&mut self) -> Result<(), IoError> {
        let mut variable = String::new();
        loop {
            let p = self.tokens.expect("HEADER")?;
            match p.code {
                0 if p.value.trim() == "ENDSEC" => return Ok(()),
                9 => variable = p.value.trim().to_ascii_uppercase(),
                70 if variable == "$INSUNITS" => self.insunits = Some(p.int()?),
                _ => {}
            }
        }
    }

    fn blocks(&mut self) -> Result<(), IoError> {
        let mut current: Option<(String, Block)> = None;
        let mut pending: Option<PendingPolyline> = None;
        loop {
            let record = self.tokens.record("BLOCKS")?;
            match record.kind.as_str() {
                "ENDSEC" => {
                    if let Some((name, mut block)) = current.take() {
                        finish_polyline(&mut pending, &mut block.list);
                        self.blocks.insert(name, block);
                    }
                    return Ok(());
                }
                "BLOCK" => {
                    if let Some((name, mut block)) = current.take() {
                        finish_polyline(&mut pending, &mut block.list);
                        self.blocks.insert(name, block);
                    }
                    let name = record.text(2).or_else(|| record.text(3)).unwrap_or("");
                    let name = decode_unicode_escapes(name.trim()).to_uppercase();
                    let block = Block {
                        base: record.point(10)?,
                        list: ItemList::default(),
                        xref: record.int_or(70, 0)? & 4 != 0,
                    };
                    current = Some((name, block));
                }
                "ENDBLK" => {
                    if let Some((name, mut block)) = current.take() {
                        finish_polyline(&mut pending, &mut block.list);
                        self.blocks.insert(name, block);
                    }
                }
                _ => {
                    if let Some((_, block)) = &mut current {
                        entity(record, &mut block.list, &mut pending)?;
                    }
                }
            }
        }
    }

    fn entity_section(&mut self, list: &mut ItemList) -> Result<(), IoError> {
        let mut pending: Option<PendingPolyline> = None;
        loop {
            let record = self.tokens.record("ENTITIES")?;
            if record.kind == "ENDSEC" {
                finish_polyline(&mut pending, list);
                return Ok(());
            }
            entity(record, list, &mut pending)?;
        }
    }

    fn finish(self, options: &ImportOptions) -> Result<ExchangeDocument, IoError> {
        let mut warnings = Vec::new();
        let (unit_mm, source_unit) = match self.insunits {
            None | Some(0) => (options.unit.to_mm(), None),
            Some(code) => match (insunits_unit(code), insunits_mm(code)) {
                (Some(unit), _) => (unit.to_mm(), Some(unit)),
                (None, Some((name, mm))) => {
                    warnings.push(format!(
                        "the drawing is in {name} ($INSUNITS {code}); converted to millimetres"
                    ));
                    (mm, None)
                }
                (None, None) => {
                    warnings.push(format!(
                        "unknown $INSUNITS {code}; assuming {}",
                        options.unit
                    ));
                    (options.unit.to_mm(), None)
                }
            },
        };

        let mut expander = Expander {
            blocks: &self.blocks,
            out: Vec::new(),
            stats: self.entities.stats.clone(),
            unrepresentable: 0,
            missing: BTreeSet::new(),
            too_deep: 0,
            xrefs: BTreeSet::new(),
            instances: 0,
            truncated: false,
            over_budget: false,
        };
        expander.expand_top(self.entities.items);
        let mut entities = expander.out;
        expander.stats.warnings(&mut warnings);
        if expander.unrepresentable > 0 {
            warnings.push(format!(
                "{} block entities skipped: polyline arcs under a non-uniform INSERT scale \
                 have no exact 2D form",
                expander.unrepresentable
            ));
        }
        if !expander.missing.is_empty() {
            let names: Vec<_> = expander.missing.into_iter().collect();
            warnings.push(format!(
                "INSERT of undefined blocks skipped: {}",
                names.join(", ")
            ));
        }
        if !expander.xrefs.is_empty() {
            let names: Vec<_> = expander.xrefs.into_iter().collect();
            warnings.push(format!(
                "external references not loaded: {}",
                names.join(", ")
            ));
        }
        if expander.too_deep > 0 {
            warnings.push(format!(
                "{} block references nested deeper than {MAX_INSERT_DEPTH} levels (or \
                 recursive) skipped",
                expander.too_deep
            ));
        }
        if expander.truncated {
            warnings.push(format!(
                "block expansion stopped at {MAX_ENTITIES} entities"
            ));
        }
        if expander.over_budget {
            warnings.push(format!(
                "block expansion stopped after {MAX_INSERT_INSTANCES} block instances"
            ));
        }

        if unit_mm != 1.0 {
            for e in &mut entities {
                scale_curve(&mut e.curve, unit_mm);
            }
        }
        Ok(ExchangeDocument {
            drawings: vec![Drawing2d {
                name: String::new(),
                entities,
            }],
            source_unit,
            warnings,
            ..ExchangeDocument::default()
        })
    }
}

/// Close a pending `POLYLINE` (at `SEQEND`, or leniently at any other record).
fn finish_polyline(pending: &mut Option<PendingPolyline>, list: &mut ItemList) {
    let Some(pl) = pending.take() else {
        return;
    };
    if let Some(reason) = pl.skip {
        if reason == "paper space" {
            list.stats.paper_space += 1;
        } else {
            list.stats.skip(reason);
        }
        return;
    }
    if pl.vertices.len() < 2 {
        list.stats.degenerate += 1;
        return;
    }
    let curve = Curve2d::Polyline {
        vertices: pl.vertices,
        closed: pl.closed,
    };
    push_curve(list, pl.layer, curve, pl.ocs);
}

/// Add a curve given in its OCS.
fn push_curve(list: &mut ItemList, layer: String, curve: Curve2d, ocs: Ocs) {
    let curve = match ocs {
        Ocs::World => Some(curve),
        Ocs::Mirrored => transform_curve(&curve, &Affine2::mirror_x()),
        Ocs::Tilted => {
            list.stats.tilted += 1;
            return;
        }
    };
    match curve {
        Some(curve) => list.items.push(Item::Entity(Entity2d { layer, curve })),
        None => list.stats.degenerate += 1,
    }
}

/// Handle one entity record.
fn entity(
    record: Record,
    list: &mut ItemList,
    pending: &mut Option<PendingPolyline>,
) -> Result<(), IoError> {
    match record.kind.as_str() {
        "VERTEX" => {
            if let Some(pl) = pending {
                vertex(&record, pl)?;
            }
            return Ok(());
        }
        "SEQEND" => {
            finish_polyline(pending, list);
            return Ok(());
        }
        _ => finish_polyline(pending, list),
    }
    let kind = record.kind.as_str();
    // Attributes of an INSERT: text, and owned by the insert.
    if kind == "ATTRIB" {
        return Ok(());
    }
    let paper = record.int_or(67, 0)? == 1;
    if paper && kind != "POLYLINE" {
        list.stats.paper_space += 1;
        return Ok(());
    }
    let layer = record.layer();
    match kind {
        "LINE" => {
            let (start, end) = (record.point(10)?, record.point(11)?);
            if record.z(10)? != 0.0 || record.z(11)? != 0.0 {
                list.stats.projected += 1;
            }
            if start == end {
                list.stats.degenerate += 1;
            } else {
                push_curve(list, layer, Curve2d::Line { start, end }, Ocs::World);
            }
        }
        "CIRCLE" | "ARC" => {
            let center = record.point(10)?;
            let radius = record.real_or(40, 0.0)?;
            if radius <= 0.0 {
                list.stats.degenerate += 1;
                return Ok(());
            }
            let curve = if kind == "CIRCLE" {
                Curve2d::Circle { center, radius }
            } else {
                let (start_angle, end_angle) = normalize_range(
                    record.real_or(50, 0.0)?.to_radians(),
                    record.real_or(51, 360.0)?.to_radians(),
                );
                Curve2d::Arc {
                    center,
                    radius,
                    start_angle,
                    end_angle,
                }
            };
            push_curve(list, layer, curve, record.ocs()?);
        }
        "ELLIPSE" => ellipse(&record, list, layer)?,
        "LWPOLYLINE" => {
            let mut vertices: Vec<PolyVertex> = Vec::new();
            for p in &record.pairs {
                match p.code {
                    10 => vertices.push(PolyVertex {
                        point: Point2::new(p.real()?, 0.0),
                        bulge: 0.0,
                    }),
                    20 => {
                        if let Some(v) = vertices.last_mut() {
                            v.point.y = p.real()?;
                        }
                    }
                    42 => {
                        if let Some(v) = vertices.last_mut() {
                            v.bulge = p.real()?;
                        }
                    }
                    _ => {}
                }
            }
            if vertices.len() < 2 {
                list.stats.degenerate += 1;
                return Ok(());
            }
            let closed = record.int_or(70, 0)? & 1 != 0;
            push_curve(
                list,
                layer,
                Curve2d::Polyline { vertices, closed },
                record.ocs()?,
            );
        }
        "POLYLINE" => {
            let flags = record.int_or(70, 0)?;
            let skip = if paper {
                Some("paper space")
            } else if flags & 64 != 0 {
                Some("POLYLINE (polyface mesh)")
            } else if flags & 16 != 0 {
                Some("POLYLINE (polygon mesh)")
            } else if flags & 8 != 0 {
                Some("POLYLINE (3D)")
            } else {
                None
            };
            *pending = Some(PendingPolyline {
                layer,
                closed: flags & 1 != 0,
                ocs: record.ocs()?,
                vertices: Vec::new(),
                skip,
            });
        }
        "SPLINE" => spline(&record, list, layer)?,
        "INSERT" => {
            let ocs = record.ocs()?;
            let Some(ocs) = ocs.to_world() else {
                list.stats.tilted += 1;
                return Ok(());
            };
            let name = record.text(2).unwrap_or("").trim();
            list.items.push(Item::Insert(InsertRef {
                block: decode_unicode_escapes(name).to_uppercase(),
                layer,
                point: record.point(10)?,
                scale: (record.real_or(41, 1.0)?, record.real_or(42, 1.0)?),
                rotation: record.real_or(50, 0.0)?.to_radians(),
                columns: record.int_or(70, 1)?,
                rows: record.int_or(71, 1)?,
                spacing: (record.real_or(44, 0.0)?, record.real_or(45, 0.0)?),
                ocs,
            }));
        }
        other => list.stats.skip(other),
    }
    Ok(())
}

fn vertex(record: &Record, pl: &mut PendingPolyline) -> Result<(), IoError> {
    let flags = record.int_or(70, 0)?;
    // Spline frame control points are not on the curve; polyface face records have no
    // position.
    if flags & 16 != 0 || (flags & 128 != 0 && flags & 64 == 0) {
        return Ok(());
    }
    pl.vertices.push(PolyVertex {
        point: record.point(10)?,
        bulge: record.real_or(42, 0.0)?,
    });
    Ok(())
}

fn ellipse(record: &Record, list: &mut ItemList, layer: String) -> Result<(), IoError> {
    let center = record.point(10)?;
    let mut axis = record.point(11)?.coords;
    let mut ratio = record.real_or(40, 1.0)?;
    let mut start = record.real_or(41, 0.0)?;
    let mut end = record.real_or(42, TAU)?;
    if record.z(10)? != 0.0 {
        list.stats.projected += 1;
    }
    match record.ocs()? {
        Ocs::World => {}
        Ocs::Tilted => {
            list.stats.tilted += 1;
            return Ok(());
        }
        // Center and axis are in WCS; the parameter runs clockwise seen from +Z.
        Ocs::Mirrored => (start, end) = (-end, -start),
    }
    if axis.norm() == 0.0 || ratio <= 0.0 {
        list.stats.degenerate += 1;
        return Ok(());
    }
    if ratio > 1.0 {
        // The "minor" axis is the longer one: swap the axes.
        axis = Vector2::new(-axis.y, axis.x) * ratio;
        ratio = 1.0 / ratio;
        start -= FRAC_PI_2;
        end -= FRAC_PI_2;
    }
    let (start_param, end_param) = if (end - start).abs() >= TAU - 1e-9 {
        (0.0, TAU)
    } else {
        normalize_range(start, end)
    };
    let curve = Curve2d::Ellipse {
        center,
        major_axis: Point2::from(axis),
        ratio,
        start_param,
        end_param,
    };
    push_curve(list, layer, curve, Ocs::World);
    Ok(())
}

fn spline(record: &Record, list: &mut ItemList, layer: String) -> Result<(), IoError> {
    let flags = record.int_or(70, 0)?;
    let degree = record.int_or(71, 3)?;
    let mut knots = Vec::new();
    let mut weights = Vec::new();
    let mut control_points: Vec<Point2> = Vec::new();
    let mut fit_points: Vec<Point2> = Vec::new();
    let mut has_z = false;
    for p in &record.pairs {
        match p.code {
            40 => knots.push(p.real()?),
            41 => weights.push(p.real()?),
            10 => control_points.push(Point2::new(p.real()?, 0.0)),
            20 => {
                if let Some(c) = control_points.last_mut() {
                    c.y = p.real()?;
                }
            }
            11 => fit_points.push(Point2::new(p.real()?, 0.0)),
            21 => {
                if let Some(c) = fit_points.last_mut() {
                    c.y = p.real()?;
                }
            }
            30 | 31 => has_z |= p.real()? != 0.0,
            _ => {}
        }
    }
    if has_z {
        list.stats.projected += 1;
    }
    if !(1..=MAX_DEGREE).contains(&degree) {
        list.stats.bad_splines += 1;
        return Ok(());
    }
    let degree = degree as u32;
    let n = control_points.len();
    let knots_ok = knots.len() == n + degree as usize + 1
        && knots.windows(2).all(|w| w[0] <= w[1])
        && knots.first() != knots.last();
    let weights_ok = weights.is_empty() || (weights.len() == n && weights.iter().all(|w| *w > 0.0));
    let spline = if n > degree as usize && knots_ok && weights_ok {
        if weights.iter().all(|w| *w == 1.0) {
            weights.clear();
        }
        Spline2d {
            degree,
            control_points,
            weights,
            knots,
            fit_points,
            closed: flags & 3 != 0,
        }
    } else if fit_points.len() >= 2 {
        // The control polygon is unusable, but the fit points define the curve.
        Spline2d {
            degree,
            fit_points,
            closed: flags & 3 != 0,
            ..Spline2d::default()
        }
    } else {
        list.stats.bad_splines += 1;
        return Ok(());
    };
    push_curve(list, layer, Curve2d::Spline(spline), Ocs::World);
    Ok(())
}

/// Expands block references into a flat entity list.
struct Expander<'a> {
    blocks: &'a HashMap<String, Block>,
    out: Vec<Entity2d>,
    stats: Stats,
    unrepresentable: usize,
    missing: BTreeSet<String>,
    too_deep: usize,
    xrefs: BTreeSet<String>,
    /// Block instances expanded so far (every `MINSERT` cell counts).
    instances: usize,
    /// Expansion stopped at [`MAX_ENTITIES`] entities.
    truncated: bool,
    /// Expansion stopped at [`MAX_INSERT_INSTANCES`] block instances.
    over_budget: bool,
}

impl Expander<'_> {
    fn stopped(&self) -> bool {
        self.truncated || self.over_budget
    }

    /// Move the model-space `items` into the output, expanding block references.
    fn expand_top(&mut self, items: Vec<Item>) {
        for item in items {
            if self.out.len() >= MAX_ENTITIES {
                self.truncated = true;
            }
            match item {
                Item::Entity(e) if !self.truncated => self.out.push(e),
                Item::Insert(insert) if !self.stopped() => self.insert(&insert, None, None, 0),
                _ => {}
            }
        }
    }

    /// Append a block's `items`, transformed by `transform`, with entities on layer `0`
    /// moved to `layer0` (the inserting entity's layer).
    fn expand(&mut self, items: &[Item], transform: &Affine2, layer0: &str, depth: usize) {
        for item in items {
            if self.out.len() >= MAX_ENTITIES {
                self.truncated = true;
            }
            if self.stopped() {
                return;
            }
            match item {
                Item::Entity(e) => {
                    let layer = if e.layer == "0" {
                        layer0.to_string()
                    } else {
                        e.layer.clone()
                    };
                    match transform_curve(&e.curve, transform) {
                        Some(curve) => self.out.push(Entity2d { layer, curve }),
                        None => self.unrepresentable += 1,
                    }
                }
                Item::Insert(insert) => {
                    self.insert(insert, Some(transform), Some(layer0), depth);
                }
            }
        }
    }

    fn insert(
        &mut self,
        insert: &InsertRef,
        transform: Option<&Affine2>,
        layer0: Option<&str>,
        depth: usize,
    ) {
        let blocks = self.blocks;
        let Some(block) = blocks.get(&insert.block) else {
            self.missing.insert(insert.block.clone());
            return;
        };
        if block.xref {
            self.xrefs.insert(insert.block.clone());
            return;
        }
        if depth >= MAX_INSERT_DEPTH {
            self.too_deep += 1;
            return;
        }
        let layer = match layer0 {
            Some(l) if insert.layer == "0" => l.to_string(),
            _ => insert.layer.clone(),
        };
        let (sx, sy) = insert.scale;
        let local = Affine2::translation(-block.base.coords)
            .then(&Affine2::scale_xy(sx, sy))
            .then(&Affine2::rotation(insert.rotation));
        let rotation = Affine2::rotation(insert.rotation);
        let columns = insert.columns.clamp(1, MAX_ARRAY_CELLS);
        let rows = insert.rows.clamp(1, MAX_ARRAY_CELLS / columns);
        for row in 0..rows {
            for column in 0..columns {
                if self.instances >= MAX_INSERT_INSTANCES {
                    self.over_budget = true;
                }
                if self.stopped() {
                    return;
                }
                self.instances += 1;
                let offset = rotation.apply_vector(&Vector2::new(
                    column as f64 * insert.spacing.0,
                    row as f64 * insert.spacing.1,
                ));
                let mut t = local
                    .then(&Affine2::translation(insert.point.coords + offset))
                    .then(&insert.ocs);
                if let Some(outer) = transform {
                    t = t.then(outer);
                }
                if !t.is_regular() {
                    self.stats.degenerate += 1;
                    continue;
                }
                self.stats.add(&block.list.stats);
                self.expand(&block.list.items, &t, &layer, depth + 1);
            }
        }
    }
}

/// Decode AutoCAD's `\U+XXXX` escapes (used for non-ASCII text in pre-2007 files).
fn decode_unicode_escapes(text: &str) -> String {
    if !text.contains("\\U+") && !text.contains("\\u+") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(['\\']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let decoded = tail
            .get(3..7)
            .filter(|_| tail[1..].starts_with("U+") || tail[1..].starts_with("u+"))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .and_then(char::from_u32);
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &tail[7..];
            }
            None => {
                out.push('\\');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;
    use std::io::Cursor;

    use super::*;
    use crate::LengthUnit;

    /// Build a DXF from `code, value` pairs given as one string per line.
    fn dxf(lines: &[&str]) -> String {
        let mut s = lines.join("\n");
        s.push('\n');
        s
    }

    fn entities_dxf(body: &str) -> String {
        format!("0\nSECTION\n2\nENTITIES\n{body}0\nENDSEC\n0\nEOF\n")
    }

    fn read(text: &str) -> Result<ExchangeDocument, IoError> {
        read_dxf(Cursor::new(text.as_bytes()), &ImportOptions::default())
    }

    fn curves(text: &str) -> Vec<Curve2d> {
        let doc = read(text).unwrap();
        doc.drawings[0]
            .entities
            .iter()
            .map(|e| e.curve.clone())
            .collect()
    }

    fn pt(x: f64, y: f64) -> Point2 {
        Point2::new(x, y)
    }

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn line_with_layer_crlf_and_padded_codes() {
        let text = "  0\r\nSECTION\r\n  2\r\nENTITIES\r\n999\r\na comment\r\n  0\r\nLINE\r\n  8\r\nCut\r\n 10\r\n1.5\r\n 20\r\n2\r\n 30\r\n0\r\n 11\r\n4\r\n 21\r\n6\r\n 31\r\n0\r\n  0\r\nENDSEC\r\n  0\r\nEOF\r\n";
        let doc = read(text).unwrap();
        assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
        assert_eq!(doc.source_unit, None);
        let e = &doc.drawings[0].entities[0];
        assert_eq!(e.layer, "Cut");
        assert_eq!(
            e.curve,
            Curve2d::Line {
                start: pt(1.5, 2.0),
                end: pt(4.0, 6.0)
            }
        );
    }

    #[test]
    fn circle_arc_and_mirrored_arc() {
        let text = entities_dxf(&dxf(&[
            "0", "CIRCLE", "10", "1", "20", "2", "40", "3", //
            "0", "ARC", "10", "0", "20", "0", "40", "1", "50", "350", "51", "10", //
            "0", "ARC", "10", "5", "20", "0", "40", "1", "50", "0", "51", "90", "230", "-1",
        ]));
        let c = curves(&text);
        assert_eq!(
            c[0],
            Curve2d::Circle {
                center: pt(1.0, 2.0),
                radius: 3.0
            }
        );
        let Curve2d::Arc {
            start_angle,
            end_angle,
            ..
        } = c[1]
        else {
            panic!()
        };
        assert!(approx(start_angle, 350f64.to_radians()));
        assert!(approx(end_angle - start_angle, 20f64.to_radians()));
        // OCS (0,0,-1): centre x mirrored, the quarter arc from +x to +y in OCS runs from
        // +y to -x in WCS.
        let Curve2d::Arc {
            center,
            start_angle,
            end_angle,
            ..
        } = c[2]
        else {
            panic!()
        };
        assert_eq!(center, pt(-5.0, 0.0));
        assert!(
            approx(start_angle, PI / 2.0) && approx(end_angle, PI),
            "{c:?}"
        );
    }

    #[test]
    fn lwpolyline_with_bulges() {
        let text = entities_dxf(&dxf(&[
            "0",
            "LWPOLYLINE",
            "8",
            "L1",
            "90",
            "3",
            "70",
            "1",
            "10",
            "0",
            "20",
            "0",
            "42",
            "1",
            "10",
            "2",
            "20",
            "0",
            "10",
            "2",
            "20",
            "2",
        ]));
        let c = curves(&text);
        let Curve2d::Polyline { vertices, closed } = &c[0] else {
            panic!()
        };
        assert!(*closed);
        assert_eq!(vertices.len(), 3);
        assert_eq!(vertices[0].bulge, 1.0);
        assert_eq!(vertices[2].point, pt(2.0, 2.0));
    }

    #[test]
    fn old_style_polyline() {
        let text = entities_dxf(&dxf(&[
            "0", "POLYLINE", "8", "P", "66", "1", "70", "1", "10", "0", "20", "0", "30",
            "0", //
            "0", "VERTEX", "8", "P", "10", "1", "20", "1", "42", "0.5", //
            "0", "VERTEX", "8", "P", "10", "3", "20", "1", //
            "0", "VERTEX", "8", "P", "70", "16", "10", "9", "20", "9", //
            "0", "SEQEND", //
            "0", "POLYLINE", "70", "8", "0", "VERTEX", "10", "1", "20", "1", "0", "SEQEND",
        ]));
        let doc = read(&text).unwrap();
        let e = &doc.drawings[0].entities;
        assert_eq!(e.len(), 1);
        assert_eq!(
            e[0].curve,
            Curve2d::Polyline {
                vertices: vec![
                    PolyVertex {
                        point: pt(1.0, 1.0),
                        bulge: 0.5
                    },
                    PolyVertex {
                        point: pt(3.0, 1.0),
                        bulge: 0.0
                    },
                ],
                closed: true
            }
        );
        assert!(
            doc.warnings[0].contains("1 POLYLINE (3D)"),
            "{:?}",
            doc.warnings
        );
    }

    #[test]
    fn spline_with_knots_weights_and_fit_points() {
        let text = entities_dxf(&dxf(&[
            "0", "SPLINE", "70", "12", "71", "2", "72", "6", "73", "3", "74", "2", //
            "40", "0", "40", "0", "40", "0", "40", "1", "40", "1", "40", "1", //
            "10", "0", "20", "0", "30", "0", "41", "1", //
            "10", "1", "20", "1", "30", "0", "41", "0.5", //
            "10", "2", "20", "0", "30", "0", "41", "1", //
            "11", "0", "21", "0", "31", "0", "11", "2", "21", "0", "31", "0",
        ]));
        let c = curves(&text);
        let Curve2d::Spline(s) = &c[0] else { panic!() };
        assert_eq!(s.degree, 2);
        assert_eq!(s.knots, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        assert_eq!(s.weights, vec![1.0, 0.5, 1.0]);
        assert_eq!(s.control_points[1], pt(1.0, 1.0));
        assert_eq!(s.fit_points, vec![pt(0.0, 0.0), pt(2.0, 0.0)]);
        assert!(!s.closed);

        // Wrong knot count: skipped with a warning (no fit points to fall back to).
        let bad = entities_dxf(&dxf(&[
            "0", "SPLINE", "71", "3", "40", "0", "40", "1", "10", "0", "20", "0", "10", "1", "20",
            "1",
        ]));
        let doc = read(&bad).unwrap();
        assert!(doc.drawings[0].entities.is_empty());
        assert_eq!(doc.warnings.len(), 1);

        // Degrees outside 1..=32 are skipped and counted; the rest of the file is read.
        let bad = entities_dxf(&dxf(&[
            "0", "SPLINE", "71", "99", "11", "0", "21", "0", "11", "1", "21", "1", //
            "0", "SPLINE", "71", "0", "11", "0", "21", "0", "11", "1", "21", "1", //
            "0", "SPLINE", "71", "-4", //
            "0", "LINE", "10", "0", "20", "0", "11", "1", "21", "0",
        ]));
        let doc = read(&bad).unwrap();
        assert_eq!(doc.drawings[0].entities.len(), 1);
        assert_eq!(
            doc.warnings,
            vec!["3 SPLINE entities with inconsistent knots or weights skipped"]
        );
    }

    #[test]
    fn insert_expansion_work_is_bounded() {
        // Empty and self-inserting blocks and nested 1000 × 100 MINSERT arrays produce no
        // entities; the instance budget stops the 10^10 expansions.
        let text = dxf(&[
            "0", "SECTION", "2", "BLOCKS", //
            "0", "BLOCK", "2", "Empty", "0", "ENDBLK", //
            "0", "BLOCK", "2", "Grid", //
            "0", "INSERT", "2", "Empty", "70", "1000", "71", "100", "0", "ENDBLK", //
            "0", "BLOCK", "2", "Self", "0", "INSERT", "2", "Self", "0", "INSERT", "2", "Self", "0",
            "ENDBLK", //
            "0", "ENDSEC", //
            "0", "SECTION", "2", "ENTITIES", //
            "0", "INSERT", "2", "Grid", "70", "1000", "71", "100", //
            "0", "INSERT", "2", "Self", //
            "0", "LINE", "10", "0", "20", "0", "11", "1", "21", "0", //
            "0", "ENDSEC", "0", "EOF",
        ]);
        let started = std::time::Instant::now();
        let doc = read(&text).unwrap();
        assert!(started.elapsed().as_secs() < 30);
        assert_eq!(doc.drawings[0].entities.len(), 1);
        let w = doc.warnings.join("\n");
        assert!(w.contains("block instances"), "{w}");
    }

    #[test]
    fn ellipse_variants() {
        let text = entities_dxf(&dxf(&[
            "0",
            "ELLIPSE",
            "10",
            "1",
            "20",
            "1",
            "11",
            "2",
            "21",
            "0",
            "40",
            "0.5",
            "41",
            "0",
            "42",
            "6.283185307179586", //
            "0",
            "ELLIPSE",
            "10",
            "0",
            "20",
            "0",
            "11",
            "1",
            "21",
            "0",
            "40",
            "2",
            "41",
            "0",
            "42",
            "1.5707963267948966", //
            "0",
            "ELLIPSE",
            "10",
            "0",
            "20",
            "0",
            "11",
            "2",
            "21",
            "0",
            "40",
            "0.5",
            "41",
            "0",
            "42",
            "1",
            "230",
            "-1",
        ]));
        let c = curves(&text);
        assert_eq!(
            c[0],
            Curve2d::Ellipse {
                center: pt(1.0, 1.0),
                major_axis: pt(2.0, 0.0),
                ratio: 0.5,
                start_param: 0.0,
                end_param: TAU
            }
        );
        // Ratio 2: axes swapped; the arc from (1,0) to (0,2) is unchanged.
        let Curve2d::Ellipse {
            major_axis,
            ratio,
            start_param,
            end_param,
            ..
        } = c[1]
        else {
            panic!()
        };
        assert!(approx(major_axis.x, 0.0) && approx(major_axis.y, 2.0));
        assert_eq!(ratio, 0.5);
        assert!(approx(start_param, 1.5 * PI) && approx(end_param, 2.0 * PI));
        // Mirrored extrusion: the parameter range is negated.
        let Curve2d::Ellipse {
            start_param,
            end_param,
            ..
        } = c[2]
        else {
            panic!()
        };
        assert!(approx(start_param, TAU - 1.0) && approx(end_param, TAU));
    }

    #[test]
    fn units_from_header() {
        let header = |code: &str| {
            format!(
                "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$INSUNITS\n70\n{code}\n0\nENDSEC\n{}",
                entities_dxf("0\nCIRCLE\n10\n1\n20\n0\n40\n1\n")
            )
        };
        let radius = |doc: &ExchangeDocument| match doc.drawings[0].entities[0].curve {
            Curve2d::Circle { radius, .. } => radius,
            _ => panic!(),
        };
        let doc = read(&header("1")).unwrap();
        assert_eq!(doc.source_unit, Some(LengthUnit::Inch));
        assert_eq!(radius(&doc), 25.4);
        let doc = read(&header("6")).unwrap();
        assert_eq!(radius(&doc), 1000.0);
        let doc = read(&header("14")).unwrap();
        assert_eq!((doc.source_unit, radius(&doc)), (None, 100.0));
        assert_eq!(doc.warnings.len(), 1);
        // Unitless: the caller's unit.
        let doc = read_dxf(
            Cursor::new(header("0")),
            &ImportOptions {
                unit: LengthUnit::Centimeter,
                ..ImportOptions::default()
            },
        )
        .unwrap();
        assert_eq!((doc.source_unit, radius(&doc)), (None, 10.0));
    }

    #[test]
    fn inserts_are_expanded() {
        let text = dxf(&[
            "0", "SECTION", "2", "BLOCKS", //
            "0", "BLOCK", "2", "Bolt", "70", "0", "10", "1", "20", "0", //
            "0", "CIRCLE", "8", "0", "10", "1", "20", "0", "40", "1", //
            "0", "LINE", "8", "Fixed", "10", "1", "20", "0", "11", "2", "21", "0", //
            "0", "TEXT", "1", "M3", //
            "0", "ENDBLK", //
            "0", "BLOCK", "2", "Pair", "10", "0", "20", "0", //
            "0", "INSERT", "2", "BOLT", "10", "0", "20", "0", //
            "0", "INSERT", "2", "Bolt", "10", "0", "20", "10", //
            "0", "ENDBLK", //
            "0", "BLOCK", "2", "Loop", "0", "INSERT", "2", "Loop", "0", "ENDBLK", //
            "0", "ENDSEC", //
            "0", "SECTION", "2", "ENTITIES", //
            "0", "INSERT", "8", "Holes", "2", "Bolt", "10", "10", "20", "0", "41", "2", "42", "2",
            "50", "90", //
            "0", "INSERT", "8", "Holes", "2", "Bolt", "10", "0", "20", "0", "41", "1", "42", "3",
            "0", "INSERT", "2", "Pair", "10", "100", "20", "0", "70", "2", "44", "5", //
            "0", "INSERT", "2", "Missing", //
            "0", "INSERT", "2", "Loop", //
            "0", "ENDSEC", "0", "EOF",
        ]);
        let doc = read(&text).unwrap();
        let e = &doc.drawings[0].entities;
        // Scaled ×2 and rotated 90° about the insertion point (10,0), base point (1,0).
        assert_eq!(e[0].layer, "Holes");
        assert_eq!(
            e[0].curve,
            Curve2d::Circle {
                center: pt(10.0, 0.0),
                radius: 2.0
            }
        );
        assert_eq!(e[1].layer, "Fixed");
        let Curve2d::Line { start, end } = e[1].curve else {
            panic!()
        };
        assert!((start - pt(10.0, 0.0)).norm() < 1e-12 && (end - pt(10.0, 2.0)).norm() < 1e-12);
        // Non-uniform scale turns the circle into an ellipse.
        assert!(matches!(e[2].curve, Curve2d::Ellipse { ratio, .. } if approx(ratio, 1.0 / 3.0)));
        // Nested block, arrayed twice along X: 2 cells × 2 bolts × 2 entities.
        assert_eq!(e.len(), 4 + 8);
        assert_eq!(e[4].layer, "0");
        assert!(matches!(e[4].curve, Curve2d::Circle { center, .. } if center == pt(100.0, 0.0)));
        assert!(matches!(e[8].curve, Curve2d::Circle { center, .. } if center == pt(105.0, 0.0)));
        let w = doc.warnings.join("\n");
        assert!(w.contains("6 TEXT"), "{w}");
        assert!(w.contains("MISSING"), "{w}");
        assert!(w.contains("nested deeper"), "{w}");
    }

    #[test]
    fn skipped_entities_are_counted() {
        let text = entities_dxf(&dxf(&[
            "0",
            "3DFACE",
            "0",
            "TEXT",
            "0",
            "MTEXT",
            "0",
            "HATCH",
            "0",
            "DIMENSION",
            "0",
            "LINE",
            "67",
            "1",
            "10",
            "0",
            "20",
            "0",
            "11",
            "1",
            "21",
            "1", //
            "0",
            "CIRCLE",
            "10",
            "0",
            "20",
            "0",
            "40",
            "1",
            "210",
            "1",
            "230",
            "0", //
            "0",
            "CIRCLE",
            "10",
            "0",
            "20",
            "0",
            "40",
            "0",
        ]));
        let doc = read(&text).unwrap();
        assert!(doc.drawings[0].entities.is_empty());
        let w = doc.warnings.join("\n");
        assert!(w.contains("skipped 5 entities"), "{w}");
        assert!(w.contains("1 paper-space"), "{w}");
        assert!(w.contains("not parallel"), "{w}");
        assert!(w.contains("degenerate"), "{w}");
    }

    #[test]
    fn malformed_input_is_an_error() {
        let cases = [
            "",
            "hello\nworld\n",
            "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n",
            "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\nabc\n0\nENDSEC\n",
            "0\nSECTION\n2\nENTITIES\n0\nLINE\nten\n1\n0\nENDSEC\n",
            "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n1\n",
            "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\nmm\n0\nENDSEC\n",
            "0\nLINE\n",
            "0\nSECTION\n5\nENTITIES\n",
        ];
        for text in cases {
            match read(text) {
                Err(IoError::Malformed { .. }) => {}
                other => panic!("{text:?}: {other:?}"),
            }
        }
        let binary = b"AutoCAD Binary DXF\r\n\x1a\x00rest";
        assert!(matches!(
            read_dxf(Cursor::new(&binary[..]), &ImportOptions::default()),
            Err(IoError::Unsupported(_))
        ));
    }

    #[test]
    fn non_utf8_and_escaped_names() {
        let mut bytes =
            b"0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nL\xe4nge\n10\n0\n20\n0\n11\n1\n21\n0\n".to_vec();
        bytes.extend_from_slice(
            b"0\nLINE\n8\nW\\U+00E4nde\n10\n0\n20\n0\n11\n1\n21\n0\n0\nENDSEC\n0\nEOF\n",
        );
        let doc = read_dxf(Cursor::new(bytes), &ImportOptions::default()).unwrap();
        assert_eq!(doc.drawings[0].layers(), vec!["Länge", "Wände"]);
        assert_eq!(decode_unicode_escapes("a\\U+zz\\"), "a\\U+zz\\");
    }
}
