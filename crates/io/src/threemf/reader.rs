//! 3MF package reader: zip + streaming XML, components and build transforms resolved.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek};

use c360_core_math::Point3;
use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{Namespace, ResolveResult};
use zip::ZipArchive;
use zip::result::ZipError;

use super::{
    CORE_NAMESPACE, DEFAULT_MODEL_PATH, FORMAT, MODEL_RELATIONSHIP_TYPE, PRODUCTION_NAMESPACE,
    Transform3mf, parse_number,
};
use crate::{ExchangeDocument, ImportOptions, IoError, LengthUnit, Mesh, Source};

/// Components nested deeper than this are rejected (also catches reference cycles).
const MAX_COMPONENT_DEPTH: usize = 64;
/// At most this many model parts are loaded through `p:path` references.
const MAX_PARTS: usize = 10_000;
/// Most vertices a document may expand to once components and build items are
/// instantiated (2.4 GB of positions); larger fan-outs are rejected before allocating.
pub const MAX_VERTICES: u64 = 100_000_000;
/// Most triangles a document may expand to (2.4 GB of index triples).
pub const MAX_TRIANGLES: u64 = 200_000_000;

/// Extensions whose content this reader can safely ignore: the geometry it reads is still
/// complete without them.
const IGNORABLE_EXTENSIONS: [&str; 2] = [
    "http://schemas.microsoft.com/3dmanufacturing/material/2015/02",
    PRODUCTION_NAMESPACE,
];

/// Read a 3MF package: one [`Mesh`] per build item, with components and transforms
/// resolved, converted to millimetres.
pub fn read_3mf(
    source: &mut dyn Source,
    options: &ImportOptions,
) -> Result<ExchangeDocument, IoError> {
    let mut archive = ZipArchive::new(source).map_err(zip_error)?;
    let names: Vec<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .map(|n| n.into_owned())
        .collect();
    let mut warnings = Vec::new();
    let root = root_model_path(&mut archive, &names, &mut warnings)?;

    let mut package = Package::default();
    package.load(&mut archive, &names, &root)?;
    // Load parts referenced by `p:path` (Production extension), breadth first.
    let mut next = 0;
    while next < package.parts.len() {
        let pending: Vec<String> = package.parts[next].referenced_paths().cloned().collect();
        for path in pending {
            if package.part_index(&path).is_none() {
                if package.parts.len() >= MAX_PARTS {
                    return Err(IoError::malformed(FORMAT, "too many model parts"));
                }
                package.load(&mut archive, &names, &path)?;
            }
        }
        next += 1;
    }

    let root_part = &package.parts[0];
    let unit = match &root_part.unit {
        None => LengthUnit::Millimeter,
        Some(u) => LengthUnit::parse(u).unwrap_or_else(|| {
            warnings.push(format!("unknown unit \"{u}\", assuming millimetres"));
            LengthUnit::Millimeter
        }),
    };
    warnings.extend(root_part.extension_warnings.iter().cloned());

    let items = if root_part.build.is_empty() {
        warnings.push(
            "the model has no build items; importing every top-level object untransformed".into(),
        );
        package.top_level_objects()
    } else {
        root_part.build.clone()
    };

    // Size every build item first (memoised per object, so cheap however the components
    // fan out) and refuse documents that would expand beyond the limits, before
    // allocating anything for them.
    let mut memo = HashMap::new();
    let mut sized = Vec::with_capacity(items.len());
    let (mut total_vertices, mut total_triangles) = (0u64, 0u64);
    let mut skipped_other = 0usize;
    for item in &items {
        let key = package.resolve(0, item)?;
        if package.object(key)?.other {
            skipped_other += 1;
            continue;
        }
        let (vertices, triangles) = package.count(key, &mut memo, 0)?;
        total_vertices = total_vertices.saturating_add(vertices);
        total_triangles = total_triangles.saturating_add(triangles);
        if total_vertices > MAX_VERTICES || total_triangles > MAX_TRIANGLES {
            return Err(IoError::Unsupported(format!(
                "3MF model expands to more than {MAX_VERTICES} vertices or \
                 {MAX_TRIANGLES} triangles once components are instantiated"
            )));
        }
        sized.push((item, key, vertices, triangles));
    }

    let scale = unit.to_mm();
    let mut meshes = Vec::with_capacity(sized.len());
    for (item, key, vertices, triangles) in sized {
        let object = package.object(key)?;
        let mut mesh = Mesh::named(if object.name.is_empty() {
            item.partnumber.clone()
        } else {
            object.name.clone()
        });
        // Both counts are within the limits checked above; only the triangles' subtrees
        // are instantiated, so this is an upper bound for the vertices too.
        let out_of_memory = |_| IoError::Unsupported("not enough memory for the 3MF mesh".into());
        mesh.positions
            .try_reserve_exact(vertices as usize)
            .map_err(out_of_memory)?;
        mesh.triangles
            .try_reserve_exact(triangles as usize)
            .map_err(out_of_memory)?;
        package.instantiate(key, &item.transform, &mut mesh, &memo, 0)?;
        mesh.scale(scale);
        if options.cleanup_meshes {
            let r = mesh.cleanup(options.weld_tolerance);
            if r.removed_degenerate > 0 {
                warnings.push(format!(
                    "removed {} degenerate triangles from \"{}\"",
                    r.removed_degenerate, mesh.name
                ));
            }
        }
        meshes.push(mesh);
    }
    if skipped_other > 0 {
        warnings.push(format!(
            "skipped {skipped_other} build items of object type \"other\" (not printed)"
        ));
    }

    Ok(ExchangeDocument {
        meshes,
        source_unit: Some(unit),
        warnings,
        ..ExchangeDocument::default()
    })
}

/// The root model part named by the package relationships, or the conventional path.
fn root_model_path<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    names: &[String],
    warnings: &mut Vec<String>,
) -> Result<String, IoError> {
    if let Some(rels) = find_entry(names, "_rels/.rels") {
        let file = archive.by_name(rels).map_err(zip_error)?;
        match model_relationship_target(BufReader::new(file)) {
            Ok(Some(target)) => {
                if let Some(found) = find_entry(names, &target) {
                    return Ok(found.to_string());
                }
                warnings.push(format!(
                    "the root relationship points at missing part \"{target}\""
                ));
            }
            Ok(None) => warnings.push("_rels/.rels has no 3D model relationship".into()),
            Err(e) => warnings.push(format!("ignoring unreadable _rels/.rels: {e}")),
        }
    } else {
        warnings.push("the package has no _rels/.rels".into());
    }
    find_entry(names, DEFAULT_MODEL_PATH)
        .map(str::to_string)
        .ok_or_else(|| IoError::malformed(FORMAT, "the package has no 3D model part"))
}

/// The `Target` of the first relationship of the 3D model type in a `.rels` part.
fn model_relationship_target<R: BufRead>(input: R) -> Result<Option<String>, IoError> {
    let mut reader = NsReader::from_reader(input);
    let mut buf = Vec::new();
    loop {
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|e| xml_error("_rels/.rels", e))?;
        match event {
            Event::Start(e) | Event::Empty(e)
                if utf8(e.local_name().as_ref()) == "Relationship" =>
            {
                let mut target = None;
                let mut is_model = false;
                for a in e.attributes() {
                    let a =
                        a.map_err(|e| IoError::malformed(FORMAT, format!("_rels/.rels: {e}")))?;
                    match utf8(a.key.as_ref()) {
                        "Target" => target = Some(attribute_text(&a)?),
                        "Type" => is_model = utf8(&a.value).trim() == MODEL_RELATIONSHIP_TYPE,
                        _ => {}
                    }
                }
                if is_model && target.is_some() {
                    return Ok(target);
                }
            }
            Event::Eof => return Ok(None),
            _ => {}
        }
        buf.clear();
    }
}

/// The archive entry for an OPC part name: exact match first, then ASCII
/// case-insensitive (part names are case-insensitive), ignoring a leading `/`.
fn find_entry<'a>(names: &'a [String], part: &str) -> Option<&'a str> {
    let part = part.trim().trim_start_matches('/');
    names
        .iter()
        .find(|n| n.as_str() == part)
        .or_else(|| names.iter().find(|n| n.eq_ignore_ascii_case(part)))
        .map(String::as_str)
}

/// Reference to an object: a component or a build item.
#[derive(Debug, Clone)]
struct Reference {
    object: u32,
    /// Production extension `p:path`: the model part holding the object.
    path: Option<String>,
    transform: Transform3mf,
    /// Build items only.
    partnumber: String,
}

#[derive(Debug, Default)]
enum Content {
    #[default]
    Empty,
    Mesh {
        positions: Vec<Point3>,
        triangles: Vec<[u32; 3]>,
    },
    Components(Vec<Reference>),
}

#[derive(Debug, Default)]
struct Object {
    name: String,
    /// `type="other"`: not part of the print.
    other: bool,
    content: Content,
}

#[derive(Debug, Default)]
struct ModelPart {
    /// Archive entry name.
    path: String,
    unit: Option<String>,
    objects: HashMap<u32, Object>,
    build: Vec<Reference>,
    extension_warnings: Vec<String>,
}

impl ModelPart {
    fn referenced_paths(&self) -> impl Iterator<Item = &String> {
        let components = self.objects.values().flat_map(|o| match &o.content {
            Content::Components(refs) => refs.as_slice(),
            _ => &[],
        });
        components
            .chain(&self.build)
            .filter_map(|r| r.path.as_ref())
    }
}

type ObjectKey = (usize, u32);

#[derive(Debug, Default)]
struct Package {
    parts: Vec<ModelPart>,
}

impl Package {
    fn load<R: Read + Seek>(
        &mut self,
        archive: &mut ZipArchive<R>,
        names: &[String],
        path: &str,
    ) -> Result<(), IoError> {
        let entry = find_entry(names, path).ok_or_else(|| {
            IoError::malformed(
                FORMAT,
                format!("referenced model part \"{path}\" is missing"),
            )
        })?;
        let file = archive.by_name(entry).map_err(zip_error)?;
        let mut part = parse_model(BufReader::with_capacity(1 << 16, file), entry)?;
        part.path = entry.to_string();
        self.parts.push(part);
        Ok(())
    }

    fn part_index(&self, path: &str) -> Option<usize> {
        let path = path.trim().trim_start_matches('/');
        self.parts
            .iter()
            .position(|p| p.path.eq_ignore_ascii_case(path))
    }

    /// The object a reference in part `from` points at.
    fn resolve(&self, from: usize, r: &Reference) -> Result<ObjectKey, IoError> {
        let part = match &r.path {
            Some(path) => self.part_index(path).ok_or_else(|| {
                IoError::malformed(FORMAT, format!("model part \"{path}\" is missing"))
            })?,
            None => from,
        };
        if self.parts[part].objects.contains_key(&r.object) {
            Ok((part, r.object))
        } else {
            Err(IoError::malformed(
                FORMAT,
                format!(
                    "{}: reference to object {} which does not exist",
                    self.parts[from].path, r.object
                ),
            ))
        }
    }

    fn object(&self, (part, id): ObjectKey) -> Result<&Object, IoError> {
        self.parts
            .get(part)
            .and_then(|p| p.objects.get(&id))
            .ok_or_else(|| IoError::malformed(FORMAT, format!("object {id} does not exist")))
    }

    /// Objects of the root part that no component references, in id order.
    fn top_level_objects(&self) -> Vec<Reference> {
        let used: HashSet<u32> = self.parts[0]
            .objects
            .values()
            .flat_map(|o| match &o.content {
                Content::Components(refs) => refs.as_slice(),
                _ => &[],
            })
            .filter(|r| r.path.is_none())
            .map(|r| r.object)
            .collect();
        let mut ids: Vec<u32> = self.parts[0]
            .objects
            .keys()
            .copied()
            .filter(|id| !used.contains(id))
            .collect();
        ids.sort_unstable();
        ids.into_iter()
            .map(|object| Reference {
                object,
                path: None,
                transform: Transform3mf::IDENTITY,
                partnumber: String::new(),
            })
            .collect()
    }

    /// Vertex and triangle counts of an instantiated object (saturating), checking for
    /// missing objects, cycles and excessive nesting.
    fn count(
        &self,
        key: ObjectKey,
        memo: &mut HashMap<ObjectKey, (u64, u64)>,
        depth: usize,
    ) -> Result<(u64, u64), IoError> {
        if depth > MAX_COMPONENT_DEPTH {
            return Err(IoError::malformed(
                FORMAT,
                format!("components nested deeper than {MAX_COMPONENT_DEPTH} levels (or cyclic)"),
            ));
        }
        if let Some(&c) = memo.get(&key) {
            return Ok(c);
        }
        let counts = match &self.object(key)?.content {
            Content::Empty => (0, 0),
            Content::Mesh {
                positions,
                triangles,
            } if !triangles.is_empty() => (positions.len() as u64, triangles.len() as u64),
            // A mesh without triangles contributes nothing; `instantiate` skips it.
            Content::Mesh { .. } => (0, 0),
            Content::Components(refs) => {
                let mut total = (0u64, 0u64);
                for r in refs {
                    let child = self.resolve(key.0, r)?;
                    let (v, t) = self.count(child, memo, depth + 1)?;
                    total = (total.0.saturating_add(v), total.1.saturating_add(t));
                }
                total
            }
        };
        memo.insert(key, counts);
        Ok(counts)
    }

    /// Append the object, transformed, to `out`. Call [`Self::count`] first with the same
    /// `memo`: it validates references and depth and bounds the output size. Subtrees
    /// without triangles are not visited, so the work is bounded by the output size times
    /// the nesting depth however wide the component tree is.
    fn instantiate(
        &self,
        key: ObjectKey,
        transform: &Transform3mf,
        out: &mut Mesh,
        memo: &HashMap<ObjectKey, (u64, u64)>,
        depth: usize,
    ) -> Result<(), IoError> {
        if depth > MAX_COMPONENT_DEPTH {
            return Err(IoError::malformed(FORMAT, "components nested too deeply"));
        }
        if memo.get(&key).is_none_or(|&(_, triangles)| triangles == 0) {
            return Ok(());
        }
        match &self.object(key)?.content {
            Content::Empty => {}
            Content::Mesh {
                positions,
                triangles,
            } => {
                let base = u32::try_from(out.positions.len()).map_err(|_| {
                    IoError::Unsupported("3MF mesh larger than 2^32 vertices".into())
                })?;
                out.positions
                    .extend(positions.iter().map(|p| transform.apply(p)));
                let flip = transform.determinant() < 0.0;
                out.triangles.extend(triangles.iter().map(|t| {
                    let [a, b, c] = t.map(|v| v + base);
                    if flip { [a, c, b] } else { [a, b, c] }
                }));
            }
            Content::Components(refs) => {
                for r in refs {
                    let child = self.resolve(key.0, r)?;
                    let t = r.transform.then(transform);
                    self.instantiate(child, &t, out, memo, depth + 1)?;
                }
            }
        }
        Ok(())
    }
}

/// Namespace of an element, reduced to what the reader cares about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ns {
    Core,
    Other,
}

/// Core elements the reader tracks; everything else is `Ignored`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Element {
    Model,
    Resources,
    Object,
    Mesh,
    Vertices,
    Vertex,
    Triangles,
    Triangle,
    Components,
    Component,
    Build,
    Item,
    Ignored,
}

impl Element {
    fn classify(ns: Ns, local: &str, parent: Option<Element>) -> Self {
        if ns != Ns::Core {
            return Self::Ignored;
        }
        use Element as E;
        match (parent, local) {
            (None, "model") => E::Model,
            (Some(E::Model), "resources") => E::Resources,
            (Some(E::Model), "build") => E::Build,
            (Some(E::Resources), "object") => E::Object,
            (Some(E::Object), "mesh") => E::Mesh,
            (Some(E::Object), "components") => E::Components,
            (Some(E::Mesh), "vertices") => E::Vertices,
            (Some(E::Mesh), "triangles") => E::Triangles,
            (Some(E::Vertices), "vertex") => E::Vertex,
            (Some(E::Triangles), "triangle") => E::Triangle,
            (Some(E::Components), "component") => E::Component,
            (Some(E::Build), "item") => E::Item,
            _ => E::Ignored,
        }
    }
}

/// Streaming parser state for one model part.
struct ModelParser<'p> {
    part: &'p str,
    model: ModelPart,
    current: Option<(u32, Object)>,
    seen_model: bool,
}

/// Parse one model part.
fn parse_model<R: BufRead>(input: R, part: &str) -> Result<ModelPart, IoError> {
    let mut reader = NsReader::from_reader(input);
    let mut buf = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    let mut parser = ModelParser {
        part,
        model: ModelPart::default(),
        current: None,
        seen_model: false,
    };
    loop {
        let (ns, event) = match reader.read_resolved_event_into(&mut buf) {
            Ok((ns, event)) => (namespace_kind(&ns), event),
            Err(e) => return Err(xml_error(part, e)),
        };
        match event {
            Event::Start(e) => {
                let element = parser.open(&reader, ns, &e, stack.last().copied())?;
                stack.push(element);
            }
            Event::Empty(e) => {
                let element = parser.open(&reader, ns, &e, stack.last().copied())?;
                parser.close(element)?;
            }
            Event::End(_) => {
                if let Some(element) = stack.pop() {
                    parser.close(element)?;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if !parser.seen_model {
        return Err(parser.error("no <model> element"));
    }
    if !stack.is_empty() {
        return Err(parser.error("unexpected end of file (truncated model)"));
    }
    Ok(parser.model)
}

fn namespace_kind(ns: &ResolveResult<'_>) -> Ns {
    match ns {
        // Lenient: unqualified elements are treated as core.
        ResolveResult::Unbound => Ns::Core,
        ResolveResult::Bound(Namespace(n)) if *n == CORE_NAMESPACE.as_bytes() => Ns::Core,
        _ => Ns::Other,
    }
}

impl ModelParser<'_> {
    fn error(&self, message: impl std::fmt::Display) -> IoError {
        IoError::malformed(FORMAT, format!("{}: {message}", self.part))
    }

    fn open<R>(
        &mut self,
        reader: &NsReader<R>,
        ns: Ns,
        e: &BytesStart<'_>,
        parent: Option<Element>,
    ) -> Result<Element, IoError> {
        if parent.is_none() && (ns != Ns::Core || utf8(e.local_name().as_ref()) != "model") {
            return Err(self.error(format!(
                "root element is <{}>, not a 3MF <model>",
                utf8(e.name().as_ref())
            )));
        }
        if parent == Some(Element::Ignored) {
            return Ok(Element::Ignored);
        }
        let element = Element::classify(ns, utf8(e.local_name().as_ref()), parent);
        match element {
            Element::Model => self.open_model(e)?,
            Element::Object => self.open_object(e)?,
            Element::Mesh => self.set_content(Content::Mesh {
                positions: Vec::new(),
                triangles: Vec::new(),
            })?,
            Element::Components => self.set_content(Content::Components(Vec::new()))?,
            Element::Vertex => self.vertex(e)?,
            Element::Triangle => self.triangle(e)?,
            Element::Component => {
                let r = self.reference(reader, e)?;
                if let Some((
                    _,
                    Object {
                        content: Content::Components(refs),
                        ..
                    },
                )) = &mut self.current
                {
                    refs.push(r);
                }
            }
            Element::Item => {
                let r = self.reference(reader, e)?;
                self.model.build.push(r);
            }
            _ => {}
        }
        Ok(element)
    }

    fn close(&mut self, element: Element) -> Result<(), IoError> {
        if element != Element::Object {
            return Ok(());
        }
        let Some((id, object)) = self.current.take() else {
            return Ok(());
        };
        if let Content::Mesh {
            positions,
            triangles,
        } = &object.content
        {
            let n = positions.len();
            if let Some((i, t)) = triangles
                .iter()
                .enumerate()
                .find(|(_, t)| t.iter().any(|&v| v as usize >= n))
            {
                return Err(self.error(format!(
                    "object {id}: triangle {i} {t:?} references a vertex out of range ({n} vertices)"
                )));
            }
        }
        if self.model.objects.insert(id, object).is_some() {
            return Err(self.error(format!("duplicate object id {id}")));
        }
        Ok(())
    }

    fn open_model(&mut self, e: &BytesStart<'_>) -> Result<(), IoError> {
        self.seen_model = true;
        let mut prefixes: HashMap<String, String> = HashMap::new();
        let mut required = String::new();
        for a in e.attributes() {
            let a = a.map_err(|err| self.error(err))?;
            let key = utf8(a.key.as_ref());
            if key == "unit" {
                self.model.unit = Some(attribute_text(&a)?);
            } else if key == "requiredextensions" {
                required = attribute_text(&a)?;
            } else if let Some(prefix) = key.strip_prefix("xmlns:") {
                prefixes.insert(prefix.to_string(), attribute_text(&a)?);
            }
        }
        for prefix in required.split_ascii_whitespace() {
            let uri = prefixes.get(prefix).map(String::as_str).unwrap_or(prefix);
            if !IGNORABLE_EXTENSIONS.contains(&uri) {
                self.model.extension_warnings.push(format!(
                    "the model requires extension {uri}, which is not supported; \
                     geometry may be incomplete"
                ));
            }
        }
        Ok(())
    }

    fn open_object(&mut self, e: &BytesStart<'_>) -> Result<(), IoError> {
        let mut id = None;
        let mut object = Object::default();
        for a in e.attributes() {
            let a = a.map_err(|err| self.error(err))?;
            match utf8(a.key.as_ref()) {
                "id" => id = Some(self.parse_id(utf8(&a.value))?),
                "name" => object.name = attribute_text(&a)?,
                "type" => object.other = utf8(&a.value).trim() == "other",
                _ => {}
            }
        }
        let id = id.ok_or_else(|| self.error("<object> without an id"))?;
        self.current = Some((id, object));
        Ok(())
    }

    fn set_content(&mut self, content: Content) -> Result<(), IoError> {
        let part = self.part;
        match &mut self.current {
            Some((id, object)) => {
                if !matches!(object.content, Content::Empty) {
                    return Err(IoError::malformed(
                        FORMAT,
                        format!("{part}: object {id} has more than one <mesh>/<components>"),
                    ));
                }
                object.content = content;
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn vertex(&mut self, e: &BytesStart<'_>) -> Result<(), IoError> {
        let mut xyz = [None; 3];
        for a in e.attributes().with_checks(false) {
            let a = a.map_err(|err| self.error(err))?;
            let slot = match utf8(a.key.as_ref()) {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                _ => continue,
            };
            xyz[slot] = Some(parse_number(utf8(&a.value)).ok_or_else(|| {
                self.error(format!("bad vertex coordinate \"{}\"", utf8(&a.value)))
            })?);
        }
        let [Some(x), Some(y), Some(z)] = xyz else {
            return Err(self.error("<vertex> needs x, y and z"));
        };
        if let Some((
            _,
            Object {
                content: Content::Mesh { positions, .. },
                ..
            },
        )) = &mut self.current
        {
            positions.push(Point3::new(x, y, z));
        }
        Ok(())
    }

    fn triangle(&mut self, e: &BytesStart<'_>) -> Result<(), IoError> {
        let mut v = [None; 3];
        for a in e.attributes().with_checks(false) {
            let a = a.map_err(|err| self.error(err))?;
            let slot = match utf8(a.key.as_ref()) {
                "v1" => 0,
                "v2" => 1,
                "v3" => 2,
                _ => continue,
            };
            v[slot] = Some(
                utf8(&a.value)
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| self.error(format!("bad vertex index \"{}\"", utf8(&a.value))))?,
            );
        }
        let [Some(a), Some(b), Some(c)] = v else {
            return Err(self.error("<triangle> needs v1, v2 and v3"));
        };
        if let Some((
            _,
            Object {
                content: Content::Mesh { triangles, .. },
                ..
            },
        )) = &mut self.current
        {
            triangles.push([a, b, c]);
        }
        Ok(())
    }

    /// A `<component>` or `<item>`.
    fn reference<R>(&self, reader: &NsReader<R>, e: &BytesStart<'_>) -> Result<Reference, IoError> {
        let mut object = None;
        let mut path = None;
        let mut transform = Transform3mf::IDENTITY;
        let mut partnumber = String::new();
        for a in e.attributes() {
            let a = a.map_err(|err| self.error(err))?;
            if a.key.prefix().is_some() {
                let (ns, local) = reader.resolver().resolve_attribute(a.key);
                if matches!(ns, ResolveResult::Bound(Namespace(n)) if n == PRODUCTION_NAMESPACE.as_bytes())
                    && local.as_ref() == b"path"
                {
                    path = Some(attribute_text(&a)?);
                }
                continue;
            }
            match utf8(a.key.as_ref()) {
                "objectid" => object = Some(self.parse_id(utf8(&a.value))?),
                "transform" => {
                    transform = Transform3mf::parse(utf8(&a.value)).map_err(|m| self.error(m))?;
                }
                "partnumber" => partnumber = attribute_text(&a)?,
                _ => {}
            }
        }
        let object = object.ok_or_else(|| {
            self.error(format!("<{}> without an objectid", utf8(e.name().as_ref())))
        })?;
        Ok(Reference {
            object,
            path,
            transform,
            partnumber,
        })
    }

    fn parse_id(&self, text: &str) -> Result<u32, IoError> {
        text.trim()
            .parse()
            .map_err(|_| self.error(format!("bad object id \"{text}\"")))
    }
}

/// Bytes as text; invalid UTF-8 becomes a replacement character, which no number or
/// keyword parses as.
fn utf8(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap_or("\u{FFFD}")
}

/// An attribute value with entities and character references resolved.
fn attribute_text(a: &quick_xml::events::attributes::Attribute<'_>) -> Result<String, IoError> {
    a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
        .map(|v| v.into_owned())
        .map_err(|e| IoError::malformed(FORMAT, format!("bad attribute value: {e}")))
}

fn xml_error(part: &str, e: quick_xml::Error) -> IoError {
    if let quick_xml::Error::Io(io) = &e
        && !matches!(
            io.kind(),
            std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof
        )
    {
        return IoError::Io(std::io::Error::new(io.kind(), io.to_string()));
    }
    IoError::malformed(FORMAT, format!("{part}: {e}"))
}

fn zip_error(e: ZipError) -> IoError {
    match e {
        ZipError::Io(io)
            if !matches!(
                io.kind(),
                std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof
            ) =>
        {
            IoError::Io(io)
        }
        ZipError::UnsupportedArchive(m) => IoError::Unsupported(format!("3MF package: {m}")),
        ZipError::CompressionMethodNotSupported(m) => {
            IoError::Unsupported(format!("3MF package compression method {m}"))
        }
        other => IoError::malformed(FORMAT, format!("not a valid zip package: {other}")),
    }
}
