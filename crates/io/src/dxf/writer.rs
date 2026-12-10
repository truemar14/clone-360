//! AutoCAD 2000 (`AC1015`) DXF writer.
//!
//! The fixed scaffolding (tables, blocks, objects) follows the structure AutoCAD and
//! ezdxf write for a new R2000 drawing, trimmed to what a valid file needs: the nine
//! symbol tables with their standard entries, the model and paper space block records,
//! blocks and layouts, and the root dictionary with the group, layout, multiline style and
//! plot style dictionaries.

use std::collections::HashMap;
use std::f64::consts::TAU;
use std::io::{BufWriter, Write};

use c360_core_math::Point2;

use super::{FORMAT, insunits_code};
use crate::drawing::{Curve2d, Entity2d, Spline2d};
use crate::{Drawing2d, IoError, LengthUnit};

// Handles of the fixed objects. Entities and user layers get handles from `FIRST_FREE`.
const H_BLOCK_RECORD_TABLE: u64 = 0x1;
const H_LAYER_TABLE: u64 = 0x2;
const H_STYLE_TABLE: u64 = 0x3;
const H_LTYPE_TABLE: u64 = 0x5;
const H_VIEW_TABLE: u64 = 0x6;
const H_UCS_TABLE: u64 = 0x7;
const H_VPORT_TABLE: u64 = 0x8;
const H_APPID_TABLE: u64 = 0x9;
const H_DIMSTYLE_TABLE: u64 = 0xA;
const H_ROOT_DICT: u64 = 0xC;
const H_GROUP_DICT: u64 = 0xD;
const H_PLOTSTYLE_DICT: u64 = 0xE;
const H_PLOTSTYLE_NORMAL: u64 = 0xF;
const H_LAYER_0: u64 = 0x10;
const H_STYLE_STANDARD: u64 = 0x11;
const H_APPID_ACAD: u64 = 0x12;
const H_LTYPE_BYBLOCK: u64 = 0x14;
const H_LTYPE_BYLAYER: u64 = 0x15;
const H_LTYPE_CONTINUOUS: u64 = 0x16;
const H_MLINESTYLE_DICT: u64 = 0x17;
const H_MLINESTYLE_STANDARD: u64 = 0x18;
const H_LAYOUT_DICT: u64 = 0x1A;
const H_PAPER_RECORD: u64 = 0x1B;
const H_PAPER_BLOCK: u64 = 0x1C;
const H_PAPER_ENDBLK: u64 = 0x1D;
const H_PAPER_LAYOUT: u64 = 0x1E;
const H_MODEL_RECORD: u64 = 0x1F;
const H_MODEL_BLOCK: u64 = 0x20;
const H_MODEL_ENDBLK: u64 = 0x21;
const H_MODEL_LAYOUT: u64 = 0x22;
const H_DIMSTYLE_STANDARD: u64 = 0x27;
const H_VPORT_ACTIVE: u64 = 0x29;
const FIRST_FREE: u64 = 0x100;

/// Write `drawings` (all into model space) as an AutoCAD 2000 DXF, coordinates converted
/// from millimetres to `unit`.
pub fn write_dxf(
    drawings: &[Drawing2d],
    sink: &mut dyn Write,
    unit: LengthUnit,
) -> Result<(), IoError> {
    let entities: Vec<&Entity2d> = drawings.iter().flat_map(|d| &d.entities).collect();
    let scale = 1.0 / unit.to_mm();
    for e in &entities {
        validate(&e.curve)?;
    }
    // Layer names as written (cleaned and escaped), "0" first. DXF symbol names are
    // case-insensitive: "Cut" and "CUT" are one layer, spelled as first seen.
    let mut layers: Vec<String> = vec!["0".into()];
    let mut by_key: HashMap<String, usize> = HashMap::from([("0".into(), 0)]);
    let entity_layers: Vec<usize> = entities
        .iter()
        .map(|e| {
            let name = layer_name(&e.layer);
            *by_key.entry(name.to_lowercase()).or_insert_with(|| {
                layers.push(text(&name));
                layers.len() - 1
            })
        })
        .collect();
    let (lo, hi) = extents(&entities, scale);
    // Handles: layers other than "0" from FIRST_FREE, then the entities.
    let first_entity = FIRST_FREE + layers.len() as u64 - 1;
    let handseed = first_entity + entities.len() as u64;

    let mut w = DxfWriter {
        out: BufWriter::with_capacity(1 << 16, sink),
    };
    w.header(unit, lo, hi, handseed)?;
    w.classes()?;
    w.tables(&layers, lo, hi)?;
    w.blocks()?;
    w.section("ENTITIES")?;
    for ((handle, e), layer) in (first_entity..).zip(&entities).zip(entity_layers) {
        w.entity(e, &layers[layer], handle, scale)?;
    }
    w.str(0, "ENDSEC")?;
    w.objects()?;
    w.str(0, "EOF")?;
    w.out.flush()?;
    Ok(())
}

/// Reject curves a DXF cannot carry (non-finite numbers, inconsistent splines).
fn validate(curve: &Curve2d) -> Result<(), IoError> {
    let bad = |what: &str| Err(IoError::malformed(FORMAT, format!("cannot write {what}")));
    let finite = |p: &Point2| p.x.is_finite() && p.y.is_finite();
    match curve {
        Curve2d::Line { start, end } if !(finite(start) && finite(end)) => {
            bad("a line with non-finite coordinates")
        }
        Curve2d::Circle { center, radius } | Curve2d::Arc { center, radius, .. }
            if !(finite(center) && radius.is_finite() && *radius > 0.0) =>
        {
            bad("a circle or arc without a finite positive radius")
        }
        Curve2d::Arc {
            start_angle,
            end_angle,
            ..
        } if !(start_angle.is_finite() && end_angle.is_finite()) => bad("an arc without angles"),
        Curve2d::Ellipse {
            center,
            major_axis,
            ratio,
            start_param,
            end_param,
        } if !(finite(center)
            && finite(major_axis)
            && *major_axis != Point2::origin()
            && *ratio > 0.0
            && *ratio <= 1.0
            && start_param.is_finite()
            && end_param.is_finite()) =>
        {
            bad("an ellipse with a zero axis or a ratio outside (0, 1]")
        }
        Curve2d::Polyline { vertices, .. }
            if vertices.len() < 2
                || !vertices
                    .iter()
                    .all(|v| finite(&v.point) && v.bulge.is_finite()) =>
        {
            bad("a polyline with fewer than two finite vertices")
        }
        Curve2d::Spline(s) => validate_spline(s)
            .map_err(|m| IoError::malformed(FORMAT, format!("cannot write a spline: {m}"))),
        _ => Ok(()),
    }
}

fn validate_spline(s: &Spline2d) -> Result<(), String> {
    let n = s.control_points.len();
    let p = s.degree as usize;
    if s.degree == 0 {
        return Err("degree 0".into());
    }
    if n == 0 {
        if s.fit_points.len() < 2 {
            return Err("no control points and fewer than two fit points".into());
        }
    } else if n <= p {
        return Err(format!("{n} control points for degree {p}"));
    }
    if !s.knots.is_empty() && s.knots.len() != n + p + 1 {
        return Err(format!(
            "{} knots for {n} control points of degree {p}",
            s.knots.len()
        ));
    }
    if !s.knots.windows(2).all(|w| w[0] <= w[1]) || !s.knots.iter().all(|k| k.is_finite()) {
        return Err("knots are not a non-decreasing sequence".into());
    }
    if !s.weights.is_empty() && (s.weights.len() != n || !s.weights.iter().all(|w| *w > 0.0)) {
        return Err("weights do not match the control points".into());
    }
    let finite = |q: &Point2| q.x.is_finite() && q.y.is_finite();
    if !s.control_points.iter().chain(&s.fit_points).all(finite) {
        return Err("non-finite points".into());
    }
    Ok(())
}

/// A clamped uniform knot vector for `n` control points of degree `p`.
fn clamped_uniform_knots(n: usize, p: usize) -> Vec<f64> {
    let spans = n - p;
    (0..n + p + 1)
        .map(|i| (i.saturating_sub(p).min(spans)) as f64 / spans as f64)
        .collect()
}

/// Most fit points [`interpolate`] solves for.
const MAX_INTERPOLATED: usize = 1_000_000;

/// The B-spline of degree `degree` (lowered if there are too few points) through `fit`:
/// chord-length parameters and averaged knots (Piegl & Tiller, algorithm A9.1). Returns
/// the degree, control points and knots, or `None` if the system is degenerate.
///
/// The collocation matrix is banded (each row has its `p + 1` non-zeros within `p` of the
/// diagonal) and totally positive, so it is solved by banded Gaussian elimination without
/// pivoting in O(n·p²).
fn interpolate(fit: &[Point2], degree: usize) -> Option<(usize, Vec<Point2>, Vec<f64>)> {
    let n = fit.len();
    if n < 2 || degree == 0 || n > MAX_INTERPOLATED {
        return None;
    }
    let p = degree.min(n - 1);
    let chords: Vec<f64> = fit.windows(2).map(|w| (w[1] - w[0]).norm()).collect();
    let total: f64 = chords.iter().sum();
    if !(total > 0.0 && total.is_finite()) || chords.contains(&0.0) {
        return None;
    }
    let mut u = vec![0.0; n];
    for k in 1..n {
        u[k] = u[k - 1] + chords[k - 1] / total;
    }
    u[n - 1] = 1.0;
    let mut knots = vec![0.0; p + 1];
    for j in 1..n - p {
        knots.push(u[j..j + p].iter().sum::<f64>() / p as f64);
    }
    knots.extend(std::iter::repeat_n(1.0, p + 1));

    // Band storage: row `k`, column `j` lives at `band[k][j + p - k]` for |j - k| <= p.
    let width = 2 * p + 1;
    let mut band = vec![vec![0.0; width]; n];
    for (k, &uk) in u.iter().enumerate() {
        let span = find_span(n, p, uk, &knots);
        for (i, v) in basis_functions(span, uk, p, &knots).into_iter().enumerate() {
            let j = span - p + i;
            if v != 0.0 {
                if j.abs_diff(k) > p {
                    return None;
                }
                band[k][j + p - k] = v;
            }
        }
    }
    let mut rhs: Vec<Point2> = fit.to_vec();
    for k in 0..n {
        let pivot = band[k][p];
        if pivot.abs() < 1e-14 {
            return None;
        }
        for i in k + 1..n.min(k + p + 1) {
            let factor = band[i][k + p - i] / pivot;
            if factor == 0.0 {
                continue;
            }
            for j in k..n.min(k + p + 1) {
                band[i][j + p - i] -= factor * band[k][j + p - k];
            }
            let r = rhs[k].coords * factor;
            rhs[i] -= r;
        }
    }
    let mut points = vec![Point2::origin(); n];
    for k in (0..n).rev() {
        let mut v = rhs[k].coords;
        for j in k + 1..n.min(k + p + 1) {
            v -= points[j].coords * band[k][j + p - k];
        }
        points[k] = Point2::from(v / band[k][p]);
    }
    points
        .iter()
        .all(|q| q.x.is_finite() && q.y.is_finite())
        .then_some((p, points, knots))
}

/// The knot span `i` with `knots[i] <= u < knots[i + 1]` for `n` control points of degree
/// `p` (the last span for `u` at the end).
fn find_span(n: usize, p: usize, u: f64, knots: &[f64]) -> usize {
    if u >= knots[n] {
        return n - 1;
    }
    if u <= knots[p] {
        return p;
    }
    let (mut low, mut high) = (p, n);
    let mut mid = (low + high) / 2;
    while u < knots[mid] || u >= knots[mid + 1] {
        if u < knots[mid] {
            high = mid;
        } else {
            low = mid;
        }
        mid = (low + high) / 2;
    }
    mid
}

/// The `p + 1` non-zero B-spline basis functions at `u` in knot span `span`.
fn basis_functions(span: usize, u: f64, p: usize, knots: &[f64]) -> Vec<f64> {
    let mut values = vec![0.0; p + 1];
    let mut left = vec![0.0; p + 1];
    let mut right = vec![0.0; p + 1];
    values[0] = 1.0;
    for j in 1..=p {
        left[j] = u - knots[span + 1 - j];
        right[j] = knots[span + j] - u;
        let mut saved = 0.0;
        for r in 0..j {
            let denominator = right[r + 1] + left[j - r];
            let temp = if denominator == 0.0 {
                0.0
            } else {
                values[r] / denominator
            };
            values[r] = saved + right[r + 1] * temp;
            saved = left[j - r] * temp;
        }
        values[j] = saved;
    }
    values
}

/// A layer name AutoCAD accepts: no `<>/\":;?*|=` or control characters, not empty.
fn layer_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| {
            if "<>/\\\":;?*|=`".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .take(255)
        .collect();
    if cleaned.is_empty() {
        "0".into()
    } else {
        cleaned
    }
}

/// Bounding box of the drawing in output units (`(0,0)`-`(0,0)` when empty).
fn extents(entities: &[&Entity2d], scale: f64) -> (Point2, Point2) {
    let mut lo = Point2::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut add = |p: Point2, r: f64| {
        lo = Point2::new(lo.x.min(p.x - r), lo.y.min(p.y - r));
        hi = Point2::new(hi.x.max(p.x + r), hi.y.max(p.y + r));
    };
    for e in entities {
        match &e.curve {
            Curve2d::Line { start, end } => {
                add(*start, 0.0);
                add(*end, 0.0);
            }
            Curve2d::Circle { center, radius } | Curve2d::Arc { center, radius, .. } => {
                add(*center, *radius);
            }
            Curve2d::Ellipse {
                center, major_axis, ..
            } => add(*center, major_axis.coords.norm()),
            Curve2d::Polyline { vertices, .. } => {
                for pair in vertices.windows(2) {
                    // An arc segment bulges at most half its chord times |bulge| out.
                    let r = (pair[1].point - pair[0].point).norm() * pair[0].bulge.abs();
                    add(pair[0].point, r);
                    add(pair[1].point, r);
                }
            }
            Curve2d::Spline(s) => {
                for p in s.control_points.iter().chain(&s.fit_points) {
                    add(*p, 0.0);
                }
            }
        }
    }
    if lo.x > hi.x {
        return (Point2::origin(), Point2::origin());
    }
    (lo * scale, hi * scale)
}

/// Text for a real group value: shortest round-trip form, always with a decimal point.
fn real(v: f64) -> String {
    let s = format!("{v}");
    if s.contains('.') { s } else { s + ".0" }
}

/// Text for a string value: non-ASCII as `\U+XXXX` (R2000 files are code-page text).
fn text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            ' '..='~' => out.push(c),
            c if c.is_control() => out.push('_'),
            c if (c as u32) <= 0xFFFF => out.push_str(&format!("\\U+{:04X}", c as u32)),
            _ => out.push('_'),
        }
    }
    out
}

struct DxfWriter<'a> {
    out: BufWriter<&'a mut dyn Write>,
}

impl DxfWriter<'_> {
    fn str(&mut self, code: i32, value: &str) -> Result<(), IoError> {
        write!(self.out, "{code:>3}\n{value}\n")?;
        Ok(())
    }

    fn int(&mut self, code: i32, value: i64) -> Result<(), IoError> {
        write!(self.out, "{code:>3}\n{value}\n")?;
        Ok(())
    }

    fn real(&mut self, code: i32, value: f64) -> Result<(), IoError> {
        write!(self.out, "{code:>3}\n{}\n", real(value))?;
        Ok(())
    }

    fn handle(&mut self, code: i32, handle: u64) -> Result<(), IoError> {
        write!(self.out, "{code:>3}\n{handle:X}\n")?;
        Ok(())
    }

    /// A point: groups `x`, `x + 10`, `x + 20` with z = 0.
    fn point(&mut self, x: i32, p: Point2) -> Result<(), IoError> {
        self.real(x, p.x)?;
        self.real(x + 10, p.y)?;
        self.real(x + 20, 0.0)
    }

    /// Fixed `(code, value)` pairs.
    fn pairs(&mut self, pairs: &[(i32, &str)]) -> Result<(), IoError> {
        for (code, value) in pairs {
            self.str(*code, value)?;
        }
        Ok(())
    }

    fn section(&mut self, name: &str) -> Result<(), IoError> {
        self.str(0, "SECTION")?;
        self.str(2, name)
    }

    fn header(
        &mut self,
        unit: LengthUnit,
        lo: Point2,
        hi: Point2,
        handseed: u64,
    ) -> Result<(), IoError> {
        self.section("HEADER")?;
        self.pairs(&[
            (9, "$ACADVER"),
            (1, "AC1015"),
            (9, "$DWGCODEPAGE"),
            (3, "ANSI_1252"),
            (9, "$INSBASE"),
            (10, "0.0"),
            (20, "0.0"),
            (30, "0.0"),
        ])?;
        self.str(9, "$EXTMIN")?;
        self.point(10, lo)?;
        self.str(9, "$EXTMAX")?;
        self.point(10, hi)?;
        self.str(9, "$LIMMIN")?;
        self.real(10, lo.x)?;
        self.real(20, lo.y)?;
        self.str(9, "$LIMMAX")?;
        self.real(10, hi.x)?;
        self.real(20, hi.y)?;
        self.pairs(&[
            (9, "$LUNITS"),
            (70, "2"),
            (9, "$LUPREC"),
            (70, "4"),
            (9, "$CLAYER"),
            (8, "0"),
        ])?;
        self.str(9, "$INSUNITS")?;
        self.int(70, insunits_code(unit))?;
        self.str(9, "$MEASUREMENT")?;
        let imperial = matches!(unit, LengthUnit::Inch | LengthUnit::Foot);
        self.int(70, if imperial { 0 } else { 1 })?;
        self.str(9, "$HANDSEED")?;
        self.handle(5, handseed)?;
        self.str(0, "ENDSEC")
    }

    fn classes(&mut self) -> Result<(), IoError> {
        self.section("CLASSES")?;
        for (name, cpp) in [
            ("ACDBDICTIONARYWDFLT", "AcDbDictionaryWithDefault"),
            ("ACDBPLACEHOLDER", "AcDbPlaceHolder"),
            ("LAYOUT", "AcDbLayout"),
        ] {
            self.pairs(&[
                (0, "CLASS"),
                (1, name),
                (2, cpp),
                (3, "ObjectDBX Classes"),
                (90, "0"),
                (280, "0"),
                (281, "0"),
            ])?;
        }
        self.str(0, "ENDSEC")
    }

    fn table(&mut self, name: &str, handle: u64, count: usize) -> Result<(), IoError> {
        self.str(0, "TABLE")?;
        self.str(2, name)?;
        self.handle(5, handle)?;
        self.handle(330, 0)?;
        self.str(100, "AcDbSymbolTable")?;
        self.int(70, count as i64)
    }

    /// Start a table record: type, handle, owner and subclass markers.
    fn record(
        &mut self,
        kind: &str,
        handle: u64,
        owner: u64,
        subclass: &str,
    ) -> Result<(), IoError> {
        self.str(0, kind)?;
        self.handle(if kind == "DIMSTYLE" { 105 } else { 5 }, handle)?;
        self.handle(330, owner)?;
        self.str(100, "AcDbSymbolTableRecord")?;
        self.str(100, subclass)
    }

    fn tables(&mut self, layers: &[String], lo: Point2, hi: Point2) -> Result<(), IoError> {
        self.section("TABLES")?;

        self.table("VPORT", H_VPORT_TABLE, 1)?;
        self.record(
            "VPORT",
            H_VPORT_ACTIVE,
            H_VPORT_TABLE,
            "AcDbViewportTableRecord",
        )?;
        self.pairs(&[
            (2, "*Active"),
            (70, "0"),
            (10, "0.0"),
            (20, "0.0"),
            (11, "1.0"),
            (21, "1.0"),
        ])?;
        let center = Point2::from((lo.coords + hi.coords) / 2.0);
        self.real(12, center.x)?;
        self.real(22, center.y)?;
        self.pairs(&[
            (13, "0.0"),
            (23, "0.0"),
            (14, "0.5"),
            (24, "0.5"),
            (15, "0.5"),
            (25, "0.5"),
            (16, "0.0"),
            (26, "0.0"),
            (36, "1.0"),
            (17, "0.0"),
            (27, "0.0"),
            (37, "0.0"),
        ])?;
        let size = (hi - lo).abs();
        let height = (size.y.max(size.x / 1.5) * 1.1).max(1.0);
        self.real(40, height)?;
        self.pairs(&[
            (41, "1.5"),
            (42, "50.0"),
            (43, "0.0"),
            (44, "0.0"),
            (50, "0.0"),
            (51, "0.0"),
            (71, "0"),
            (72, "1000"),
            (73, "1"),
            (74, "3"),
            (75, "0"),
            (76, "0"),
            (77, "0"),
            (78, "0"),
            (0, "ENDTAB"),
        ])?;

        self.table("LTYPE", H_LTYPE_TABLE, 3)?;
        for (handle, name, description) in [
            (H_LTYPE_BYBLOCK, "ByBlock", ""),
            (H_LTYPE_BYLAYER, "ByLayer", ""),
            (H_LTYPE_CONTINUOUS, "Continuous", "Solid line"),
        ] {
            self.record("LTYPE", handle, H_LTYPE_TABLE, "AcDbLinetypeTableRecord")?;
            self.pairs(&[
                (2, name),
                (70, "0"),
                (3, description),
                (72, "65"),
                (73, "0"),
                (40, "0.0"),
            ])?;
        }
        self.str(0, "ENDTAB")?;

        self.table("LAYER", H_LAYER_TABLE, layers.len())?;
        for (i, name) in layers.iter().enumerate() {
            let handle = if i == 0 {
                H_LAYER_0
            } else {
                FIRST_FREE + i as u64 - 1
            };
            self.record("LAYER", handle, H_LAYER_TABLE, "AcDbLayerTableRecord")?;
            self.str(2, name)?;
            self.pairs(&[(70, "0"), (62, "7"), (6, "Continuous"), (370, "-3")])?;
            self.handle(390, H_PLOTSTYLE_NORMAL)?;
        }
        self.str(0, "ENDTAB")?;

        self.table("STYLE", H_STYLE_TABLE, 1)?;
        self.record(
            "STYLE",
            H_STYLE_STANDARD,
            H_STYLE_TABLE,
            "AcDbTextStyleTableRecord",
        )?;
        self.pairs(&[
            (2, "Standard"),
            (70, "0"),
            (40, "0.0"),
            (41, "1.0"),
            (50, "0.0"),
            (71, "0"),
            (42, "2.5"),
            (3, "txt"),
            (4, ""),
            (0, "ENDTAB"),
        ])?;

        self.table("VIEW", H_VIEW_TABLE, 0)?;
        self.str(0, "ENDTAB")?;
        self.table("UCS", H_UCS_TABLE, 0)?;
        self.str(0, "ENDTAB")?;

        self.table("APPID", H_APPID_TABLE, 1)?;
        self.record(
            "APPID",
            H_APPID_ACAD,
            H_APPID_TABLE,
            "AcDbRegAppTableRecord",
        )?;
        self.pairs(&[(2, "ACAD"), (70, "0"), (0, "ENDTAB")])?;

        self.table("DIMSTYLE", H_DIMSTYLE_TABLE, 1)?;
        self.str(100, "AcDbDimStyleTable")?;
        self.record(
            "DIMSTYLE",
            H_DIMSTYLE_STANDARD,
            H_DIMSTYLE_TABLE,
            "AcDbDimStyleTableRecord",
        )?;
        self.pairs(DIMSTYLE_STANDARD)?;
        self.str(0, "ENDTAB")?;

        self.table("BLOCK_RECORD", H_BLOCK_RECORD_TABLE, 2)?;
        for (handle, name, layout) in [
            (H_MODEL_RECORD, "*Model_Space", H_MODEL_LAYOUT),
            (H_PAPER_RECORD, "*Paper_Space", H_PAPER_LAYOUT),
        ] {
            self.record(
                "BLOCK_RECORD",
                handle,
                H_BLOCK_RECORD_TABLE,
                "AcDbBlockTableRecord",
            )?;
            self.str(2, name)?;
            self.handle(340, layout)?;
        }
        self.str(0, "ENDTAB")?;
        self.str(0, "ENDSEC")
    }

    fn blocks(&mut self) -> Result<(), IoError> {
        self.section("BLOCKS")?;
        for (record, block, endblk, name, paper) in [
            (
                H_MODEL_RECORD,
                H_MODEL_BLOCK,
                H_MODEL_ENDBLK,
                "*Model_Space",
                false,
            ),
            (
                H_PAPER_RECORD,
                H_PAPER_BLOCK,
                H_PAPER_ENDBLK,
                "*Paper_Space",
                true,
            ),
        ] {
            self.str(0, "BLOCK")?;
            self.handle(5, block)?;
            self.handle(330, record)?;
            self.str(100, "AcDbEntity")?;
            if paper {
                self.int(67, 1)?;
            }
            self.pairs(&[
                (8, "0"),
                (100, "AcDbBlockBegin"),
                (2, name),
                (70, "0"),
                (10, "0.0"),
                (20, "0.0"),
                (30, "0.0"),
                (3, name),
                (1, ""),
                (0, "ENDBLK"),
            ])?;
            self.handle(5, endblk)?;
            self.handle(330, record)?;
            self.str(100, "AcDbEntity")?;
            if paper {
                self.int(67, 1)?;
            }
            self.pairs(&[(8, "0"), (100, "AcDbBlockEnd")])?;
        }
        self.str(0, "ENDSEC")
    }

    /// Write an entity; `layer` is its layer name as written in the LAYER table.
    fn entity(
        &mut self,
        e: &Entity2d,
        layer: &str,
        handle: u64,
        scale: f64,
    ) -> Result<(), IoError> {
        // A full-turn arc would be written with equal start and end angles, which readers
        // disagree about; it is a circle.
        if let Curve2d::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } = &e.curve
            && end_angle - start_angle >= TAU - 1e-12
        {
            let circle = Entity2d {
                layer: e.layer.clone(),
                curve: Curve2d::Circle {
                    center: *center,
                    radius: *radius,
                },
            };
            return self.entity(&circle, layer, handle, scale);
        }
        let kind = match &e.curve {
            Curve2d::Line { .. } => "LINE",
            Curve2d::Circle { .. } => "CIRCLE",
            Curve2d::Arc { .. } => "ARC",
            Curve2d::Ellipse { .. } => "ELLIPSE",
            Curve2d::Polyline { .. } => "LWPOLYLINE",
            Curve2d::Spline(_) => "SPLINE",
        };
        self.str(0, kind)?;
        self.handle(5, handle)?;
        self.handle(330, H_MODEL_RECORD)?;
        self.str(100, "AcDbEntity")?;
        self.str(8, layer)?;
        let p = |q: &Point2| q * scale;
        match &e.curve {
            Curve2d::Line { start, end } => {
                self.str(100, "AcDbLine")?;
                self.point(10, p(start))?;
                self.point(11, p(end))?;
            }
            Curve2d::Circle { center, radius } => {
                self.str(100, "AcDbCircle")?;
                self.point(10, p(center))?;
                self.real(40, radius * scale)?;
            }
            Curve2d::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                self.str(100, "AcDbCircle")?;
                self.point(10, p(center))?;
                self.real(40, radius * scale)?;
                self.str(100, "AcDbArc")?;
                self.real(50, start_angle.to_degrees().rem_euclid(360.0))?;
                self.real(51, end_angle.to_degrees().rem_euclid(360.0))?;
            }
            Curve2d::Ellipse {
                center,
                major_axis,
                ratio,
                start_param,
                end_param,
            } => {
                self.str(100, "AcDbEllipse")?;
                self.point(10, p(center))?;
                self.point(11, p(major_axis))?;
                self.pairs(&[(210, "0.0"), (220, "0.0"), (230, "1.0")])?;
                self.real(40, *ratio)?;
                let full = (end_param - start_param).abs() >= TAU - 1e-12;
                let (start, end) = if full {
                    (0.0, TAU)
                } else {
                    (start_param.rem_euclid(TAU), end_param.rem_euclid(TAU))
                };
                self.real(41, start)?;
                self.real(42, end)?;
            }
            Curve2d::Polyline { vertices, closed } => {
                self.str(100, "AcDbPolyline")?;
                self.int(90, vertices.len() as i64)?;
                self.int(70, i64::from(*closed))?;
                self.real(43, 0.0)?;
                for v in vertices {
                    self.real(10, v.point.x * scale)?;
                    self.real(20, v.point.y * scale)?;
                    if v.bulge != 0.0 {
                        self.real(42, v.bulge)?;
                    }
                }
            }
            Curve2d::Spline(s) => self.spline(s, scale)?,
        }
        Ok(())
    }

    fn spline(&mut self, s: &Spline2d, scale: f64) -> Result<(), IoError> {
        // A spline given only by fit points also gets the control points of the
        // interpolating B-spline: not every reader can build the curve from fit points.
        //
        // The interpolant is a clamped (open) curve. For a closed spline the fit points
        // are closed by repeating the first one at the end, so the control points describe
        // a closed curve too and the closed flag stays true to them.
        let mut fit_points = s.fit_points.clone();
        if s.closed
            && s.control_points.is_empty()
            && fit_points.len() >= 2
            && fit_points.first() != fit_points.last()
        {
            fit_points.push(fit_points[0]);
        }
        let interpolated;
        let (degree, control_points, knots) = if s.control_points.is_empty() {
            match interpolate(&fit_points, s.degree as usize) {
                Some((p, points, knots)) => {
                    interpolated = points;
                    (p, interpolated.as_slice(), knots)
                }
                None => (s.degree as usize, &[][..], Vec::new()),
            }
        } else if s.knots.is_empty() {
            let (n, p) = (s.control_points.len(), s.degree as usize);
            (p, s.control_points.as_slice(), clamped_uniform_knots(n, p))
        } else {
            (
                s.degree as usize,
                s.control_points.as_slice(),
                s.knots.clone(),
            )
        };
        let rational = !s.weights.is_empty();
        let flags = 8 | i64::from(s.closed) | if rational { 4 } else { 0 };
        self.str(100, "AcDbSpline")?;
        self.pairs(&[(210, "0.0"), (220, "0.0"), (230, "1.0")])?;
        self.int(70, flags)?;
        self.int(71, degree as i64)?;
        self.int(72, knots.len() as i64)?;
        self.int(73, control_points.len() as i64)?;
        self.int(74, fit_points.len() as i64)?;
        self.pairs(&[(42, "0.0000001"), (43, "0.0000001")])?;
        if !fit_points.is_empty() {
            self.real(44, 1e-10)?;
        }
        for k in &knots {
            self.real(40, *k)?;
        }
        for (i, c) in control_points.iter().enumerate() {
            self.point(10, c * scale)?;
            if let Some(w) = s.weights.get(i) {
                self.real(41, *w)?;
            }
        }
        for f in &fit_points {
            self.point(11, f * scale)?;
        }
        Ok(())
    }

    fn objects(&mut self) -> Result<(), IoError> {
        self.section("OBJECTS")?;
        self.dictionary(
            H_ROOT_DICT,
            0,
            &[
                ("ACAD_GROUP", H_GROUP_DICT),
                ("ACAD_LAYOUT", H_LAYOUT_DICT),
                ("ACAD_MLINESTYLE", H_MLINESTYLE_DICT),
                ("ACAD_PLOTSTYLENAME", H_PLOTSTYLE_DICT),
            ],
        )?;
        self.dictionary(H_GROUP_DICT, H_ROOT_DICT, &[])?;
        self.dictionary(
            H_LAYOUT_DICT,
            H_ROOT_DICT,
            &[("Layout1", H_PAPER_LAYOUT), ("Model", H_MODEL_LAYOUT)],
        )?;
        self.dictionary(
            H_MLINESTYLE_DICT,
            H_ROOT_DICT,
            &[("Standard", H_MLINESTYLE_STANDARD)],
        )?;

        self.str(0, "ACDBDICTIONARYWDFLT")?;
        self.handle(5, H_PLOTSTYLE_DICT)?;
        self.handle(330, H_ROOT_DICT)?;
        self.pairs(&[(100, "AcDbDictionary"), (281, "1"), (3, "Normal")])?;
        self.handle(350, H_PLOTSTYLE_NORMAL)?;
        self.str(100, "AcDbDictionaryWithDefault")?;
        self.handle(340, H_PLOTSTYLE_NORMAL)?;

        self.str(0, "ACDBPLACEHOLDER")?;
        self.handle(5, H_PLOTSTYLE_NORMAL)?;
        self.handle(330, H_PLOTSTYLE_DICT)?;

        self.str(0, "MLINESTYLE")?;
        self.handle(5, H_MLINESTYLE_STANDARD)?;
        self.str(102, "{ACAD_REACTORS")?;
        self.handle(330, H_MLINESTYLE_DICT)?;
        self.str(102, "}")?;
        self.handle(330, H_MLINESTYLE_DICT)?;
        self.pairs(&[
            (100, "AcDbMlineStyle"),
            (2, "Standard"),
            (70, "0"),
            (3, ""),
            (62, "256"),
            (51, "90.0"),
            (52, "90.0"),
            (71, "2"),
            (49, "0.5"),
            (62, "256"),
            (6, "BYLAYER"),
            (49, "-0.5"),
            (62, "256"),
            (6, "BYLAYER"),
        ])?;

        for (handle, name, tab, record, model) in [
            (H_MODEL_LAYOUT, "Model", "0", H_MODEL_RECORD, true),
            (H_PAPER_LAYOUT, "Layout1", "1", H_PAPER_RECORD, false),
        ] {
            self.str(0, "LAYOUT")?;
            self.handle(5, handle)?;
            self.str(102, "{ACAD_REACTORS")?;
            self.handle(330, H_LAYOUT_DICT)?;
            self.str(102, "}")?;
            self.handle(330, H_LAYOUT_DICT)?;
            self.pairs(PLOT_SETTINGS)?;
            self.int(70, if model { 1024 } else { 0 })?;
            self.pairs(PLOT_SETTINGS_TAIL)?;
            self.str(100, "AcDbLayout")?;
            self.str(1, name)?;
            self.int(70, 1)?;
            self.str(71, tab)?;
            self.pairs(LAYOUT_TAIL)?;
            self.handle(330, record)?;
        }
        self.str(0, "ENDSEC")
    }

    fn dictionary(
        &mut self,
        handle: u64,
        owner: u64,
        entries: &[(&str, u64)],
    ) -> Result<(), IoError> {
        self.str(0, "DICTIONARY")?;
        self.handle(5, handle)?;
        if owner != 0 {
            self.str(102, "{ACAD_REACTORS")?;
            self.handle(330, owner)?;
            self.str(102, "}")?;
        }
        self.handle(330, owner)?;
        self.str(100, "AcDbDictionary")?;
        self.int(281, 1)?;
        for (name, target) in entries {
            self.str(3, name)?;
            self.handle(350, *target)?;
        }
        Ok(())
    }
}

/// The `Standard` dimension style, with the values ezdxf (and AutoCAD, for a metric
/// drawing) writes.
const DIMSTYLE_STANDARD: &[(i32, &str)] = &[
    (2, "Standard"),
    (70, "0"),
    (3, ""),
    (4, ""),
    (40, "1.0"),
    (41, "2.5"),
    (42, "0.625"),
    (43, "3.75"),
    (44, "1.25"),
    (45, "0.0"),
    (46, "0.0"),
    (47, "0.0"),
    (48, "0.0"),
    (140, "2.5"),
    (141, "2.5"),
    (142, "0.0"),
    (143, "0.03937007874"),
    (144, "1.0"),
    (145, "0.0"),
    (146, "1.0"),
    (147, "0.625"),
    (148, "0.0"),
    (71, "0"),
    (72, "0"),
    (73, "0"),
    (74, "0"),
    (75, "0"),
    (76, "0"),
    (77, "1"),
    (78, "8"),
    (79, "3"),
    (170, "0"),
    (171, "3"),
    (172, "1"),
    (173, "0"),
    (174, "0"),
    (175, "0"),
    (176, "0"),
    (177, "0"),
    (178, "0"),
    (179, "2"),
    (271, "2"),
    (272, "2"),
    (273, "2"),
    (274, "3"),
    (275, "0"),
    (276, "0"),
    (277, "2"),
    (278, "44"),
    (279, "0"),
    (280, "0"),
    (281, "0"),
    (282, "0"),
    (283, "0"),
    (284, "8"),
    (285, "0"),
    (286, "0"),
    (288, "0"),
    (289, "3"),
    (371, "-2"),
    (372, "-2"),
];

/// `AcDbPlotSettings` of a layout up to its flags (A3 landscape, as ezdxf writes it).
const PLOT_SETTINGS: &[(i32, &str)] = &[
    (100, "AcDbPlotSettings"),
    (1, ""),
    (4, "A3"),
    (6, ""),
    (40, "7.5"),
    (41, "20.0"),
    (42, "7.5"),
    (43, "20.0"),
    (44, "420.0"),
    (45, "297.0"),
    (46, "0.0"),
    (47, "0.0"),
    (48, "0.0"),
    (49, "0.0"),
    (140, "0.0"),
    (141, "0.0"),
    (142, "1.0"),
    (143, "1.0"),
];

/// `AcDbPlotSettings` after the flags.
const PLOT_SETTINGS_TAIL: &[(i32, &str)] = &[
    (72, "1"),
    (73, "0"),
    (74, "5"),
    (7, ""),
    (75, "16"),
    (76, "0"),
    (77, "2"),
    (78, "300"),
    (147, "1.0"),
    (148, "0.0"),
    (149, "0.0"),
];

/// `AcDbLayout` after the tab order: limits, extents, UCS.
const LAYOUT_TAIL: &[(i32, &str)] = &[
    (10, "0.0"),
    (20, "0.0"),
    (11, "420.0"),
    (21, "297.0"),
    (12, "0.0"),
    (22, "0.0"),
    (32, "0.0"),
    (14, "1e+20"),
    (24, "1e+20"),
    (34, "1e+20"),
    (15, "-1e+20"),
    (25, "-1e+20"),
    (35, "-1e+20"),
    (146, "0.0"),
    (13, "0.0"),
    (23, "0.0"),
    (33, "0.0"),
    (16, "1.0"),
    (26, "0.0"),
    (36, "0.0"),
    (17, "0.0"),
    (27, "1.0"),
    (37, "0.0"),
    (76, "1"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_and_text_formatting() {
        assert_eq!(real(1.0), "1.0");
        assert_eq!(real(-0.5), "-0.5");
        assert_eq!(real(0.1 + 0.2), "0.30000000000000004");
        assert_eq!(text("Wände/1"), "W\\U+00E4nde/1");
        assert_eq!(layer_name(" a/b:c "), "a_b_c");
        assert_eq!(layer_name(""), "0");
    }

    #[test]
    fn knot_vectors() {
        assert_eq!(
            clamped_uniform_knots(4, 2),
            vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0]
        );
        assert_eq!(clamped_uniform_knots(2, 1), vec![0.0, 0.0, 1.0, 1.0]);
    }

    /// Evaluate a non-rational B-spline.
    fn evaluate(points: &[Point2], knots: &[f64], p: usize, u: f64) -> Point2 {
        let span = find_span(points.len(), p, u, knots);
        let mut out = Point2::origin();
        for (i, b) in basis_functions(span, u, p, knots).into_iter().enumerate() {
            out += points[span - p + i].coords * b;
        }
        out
    }

    #[test]
    fn interpolation_passes_through_fit_points() {
        let fit = [
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 2.0),
            Point2::new(3.0, 2.5),
            Point2::new(4.0, 0.0),
            Point2::new(6.0, -1.0),
        ];
        for degree in [1, 2, 3, 7] {
            let (p, points, knots) = interpolate(&fit, degree).unwrap();
            assert_eq!(p, degree.min(4));
            assert_eq!(knots.len(), points.len() + p + 1);
            // The curve hits every fit point at its chord-length parameter.
            let total: f64 = fit.windows(2).map(|w| (w[1] - w[0]).norm()).sum();
            let mut u = 0.0;
            for k in 0..fit.len() {
                if k > 0 {
                    u += (fit[k] - fit[k - 1]).norm() / total;
                }
                let q = evaluate(&points, &knots, p, u.min(1.0));
                assert!(
                    (q - fit[k]).norm() < 1e-9,
                    "degree {degree}, point {k}: {q}"
                );
            }
        }
        assert!(interpolate(&fit[..1], 3).is_none());

        // The banded solve is O(n·p²) rather than a dense LU's O(n³), so tens of thousands
        // of fit points are cheap, and it stays accurate.
        let many: Vec<Point2> = (0..20_000)
            .map(|i| {
                let t = i as f64 * 0.01;
                Point2::new(t, (3.0 * t).sin())
            })
            .collect();
        let started = std::time::Instant::now();
        let (p, points, knots) = interpolate(&many, 3).unwrap();
        assert!(started.elapsed().as_secs() < 10);
        let total: f64 = many.windows(2).map(|w| (w[1] - w[0]).norm()).sum();
        let mut u = 0.0;
        for k in 0..many.len() {
            if k > 0 {
                u += (many[k] - many[k - 1]).norm() / total;
            }
            if k % 997 == 0 {
                let q = evaluate(&points, &knots, p, u.min(1.0));
                assert!((q - many[k]).norm() < 1e-7, "point {k}: {q}");
            }
        }
        assert!(interpolate(&[fit[0], fit[0], fit[1]], 2).is_none());
    }
}
