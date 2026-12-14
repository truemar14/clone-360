//! Export (File › Export, 3D Print), mesh import (Insert Mesh) and STEP import.
//!
//! Export tessellates the chosen bodies at the chosen refinement and hands the triangles
//! to `c360_io`'s STL, OBJ or 3MF writer, or hands the exact bodies to its STEP writer.
//! Insert Mesh reads a mesh file, lets the user say what unit and up axis it was made
//! in, and adds an `Import` timeline feature that carries the triangles inside the
//! design, so the design does not depend on the file. Import STEP does the same with
//! exact bodies, which the feature keeps as STEP text.
//!
//! The file dialogs need the window, so the shell posts a [`MeshFileRequest`] and the app
//! answers it with [`pick_file`].

use std::path::{Path, PathBuf};

use c360_core_math::nalgebra::UnitQuaternion;
use c360_core_math::{Similarity3, Vector3};
use c360_io::{ExchangeDocument, ExportOptions, Format, ImportOptions, LengthUnit as IoUnit};
use c360_kernel::Solid;
use c360_kernel::{ModelingKernel, TessellationParams};
use c360_model::{BodyId, MeshData, Regeneration, StepData};

use crate::units::LengthUnit;

/// A file format the Export dialog offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormat {
    /// 3D Manufacturing Format (one object per body, units recorded).
    #[default]
    ThreeMf,
    /// Binary STL.
    StlBinary,
    /// ASCII STL.
    StlAscii,
    /// Wavefront OBJ.
    Obj,
    /// STEP AP242: exact bodies, the current standard (Fusion, Onshape, FreeCAD read it).
    StepAp242,
    /// STEP AP214: exact bodies, for older programs.
    StepAp214,
}

impl ExportFormat {
    /// Every format, in menu order.
    pub const ALL: [Self; 6] = [
        Self::ThreeMf,
        Self::StlBinary,
        Self::StlAscii,
        Self::Obj,
        Self::StepAp242,
        Self::StepAp214,
    ];

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            Self::ThreeMf => "3MF",
            Self::StlBinary => "STL (Binary)",
            Self::StlAscii => "STL (ASCII)",
            Self::Obj => "OBJ",
            Self::StepAp242 => "STEP (AP242)",
            Self::StepAp214 => "STEP (AP214)",
        }
    }

    /// The `c360_io` format that writes it.
    pub fn io_format(self) -> Format {
        match self {
            Self::ThreeMf => Format::ThreeMf,
            Self::StlBinary | Self::StlAscii => Format::Stl,
            Self::Obj => Format::Obj,
            Self::StepAp242 | Self::StepAp214 => Format::Step,
        }
    }

    /// True for STEP, which writes exact bodies (no tessellation, so no refinement).
    pub fn is_step(self) -> bool {
        matches!(self, Self::StepAp242 | Self::StepAp214)
    }

    /// File extension, without the dot.
    pub fn extension(self) -> &'static str {
        self.io_format().info().extensions[0]
    }
}

/// How finely curved faces are tessellated for export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Refinement {
    /// Coarse: small files, visible facets.
    Low,
    /// The viewport's own quality.
    Medium,
    /// Fine: for printing.
    #[default]
    High,
}

impl Refinement {
    /// Every level, in menu order.
    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }

    /// Tessellation tolerances for a body whose bounding box has diagonal `diagonal` mm:
    /// chordal deviation relative to the body's size, with a floor, and a maximum angle.
    pub fn params(self, diagonal: f64) -> TessellationParams {
        let (relative, floor, degrees) = match self {
            Self::Low => (0.005, 0.05, 30.0_f64),
            Self::Medium => (0.001, 0.01, 15.0),
            Self::High => (0.0002, 0.002, 7.5),
        };
        TessellationParams {
            chord_tolerance: (relative * diagonal).max(floor),
            angle_tolerance: degrees.to_radians(),
        }
    }
}

/// What the Export dialog collected.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportSettings {
    /// File format.
    pub format: ExportFormat,
    /// Tessellation quality.
    pub refinement: Refinement,
    /// Unit the file's coordinates are written in.
    pub unit: LengthUnit,
    /// Which axis is up in the file. Z (the default) is what slicers and most other
    /// tools expect; the model's own up axis is Y.
    pub up: UpAxis,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            format: ExportFormat::default(),
            refinement: Refinement::default(),
            unit: LengthUnit::Mm,
            up: UpAxis::Z,
        }
    }
}

impl ExportSettings {
    /// The settings 3D Print starts from: 3MF, high refinement, Z up.
    pub fn print() -> Self {
        Self {
            format: ExportFormat::ThreeMf,
            refinement: Refinement::High,
            ..Self::default()
        }
    }
}

/// A file the shell needs picked; the app shows the dialog because it needs the window.
#[derive(Debug, Clone, PartialEq)]
pub enum MeshFileRequest {
    /// Insert Mesh: ask for a mesh file to read.
    Import,
    /// Import STEP: ask for a STEP file to read.
    ImportStep,
    /// Export: ask where to write `bodies`, suggesting `file_name`.
    Export {
        /// The bodies to write.
        bodies: Vec<BodyId>,
        /// Format, quality and unit.
        settings: ExportSettings,
        /// Suggested file name, with extension.
        file_name: String,
    },
    /// Insert into Current Design: ask for a design file.
    InsertDesign,
    /// Bill of Materials › Export CSV: ask where to write it.
    BomCsv {
        /// Suggested file name.
        file_name: String,
    },
}

/// Ask for a mesh file with the platform's dialog.
pub fn pick_file(frame: &eframe::Frame, request: &MeshFileRequest) -> Option<PathBuf> {
    let dialog = rfd::FileDialog::new().set_parent(frame);
    match request {
        MeshFileRequest::Import => dialog
            .set_title("Insert Mesh")
            .add_filter(
                "Mesh (STL, OBJ, 3MF)",
                &["stl", "STL", "obj", "OBJ", "3mf", "3MF"],
            )
            .pick_file(),
        MeshFileRequest::ImportStep => dialog
            .set_title("Import STEP")
            .add_filter("STEP (STP, STEP)", &["step", "stp", "STEP", "STP"])
            .pick_file(),
        MeshFileRequest::Export {
            settings,
            file_name,
            ..
        } => {
            let ext = settings.format.extension();
            dialog
                .set_title("Export")
                .add_filter(settings.format.label(), &[ext, &ext.to_ascii_uppercase()])
                .set_file_name(file_name)
                .save_file()
        }
        MeshFileRequest::InsertDesign => dialog
            .set_title("Insert into Current Design")
            .add_filter("Clone 360 design", &["c360"])
            .pick_file(),
        MeshFileRequest::BomCsv { file_name } => dialog
            .set_title("Export Bill of Materials")
            .add_filter("CSV", &["csv", "CSV"])
            .set_file_name(file_name)
            .save_file(),
    }
}

/// Make `path` end in `format`'s extension (dialogs on some desktops drop it).
pub fn with_extension(path: &Path, format: ExportFormat) -> PathBuf {
    let ext = format.extension();
    match path.extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case(ext) => path.to_owned(),
        Some(e) if format.is_step() && e.eq_ignore_ascii_case("stp") => path.to_owned(),
        _ => {
            let mut s = path.as_os_str().to_owned();
            s.push(".");
            s.push(ext);
            PathBuf::from(s)
        }
    }
}

/// The io unit of a UI length unit.
pub fn io_unit(unit: LengthUnit) -> IoUnit {
    match unit {
        LengthUnit::Mm => IoUnit::Millimeter,
        LengthUnit::Cm => IoUnit::Centimeter,
        LengthUnit::M => IoUnit::Meter,
        LengthUnit::In => IoUnit::Inch,
        LengthUnit::Ft => IoUnit::Foot,
    }
}

/// Tessellate `bodies` (solid or mesh bodies) into an exchange document with `up` as the
/// file's up axis. `name` gives each body's display name.
pub fn exchange_document(
    regen: &Regeneration,
    kernel: &dyn ModelingKernel,
    bodies: &[BodyId],
    refinement: Refinement,
    up: UpAxis,
    name: impl Fn(BodyId) -> String,
) -> Result<ExchangeDocument, String> {
    let mut doc = ExchangeDocument::default();
    for &id in bodies {
        let mut mesh = c360_io::Mesh::named(name(id));
        if let Some(body) = regen.body(id) {
            let b = body.solid.bounding_box();
            let diagonal = if b.is_empty() { 0.0 } else { b.diagonal() };
            let tess = kernel
                .tessellate(&body.solid, &refinement.params(diagonal))
                .map_err(|e| format!("could not tessellate {}: {e}", name(id)))?;
            let (positions, triangles) = tess.welded();
            mesh.positions = positions;
            mesh.triangles = triangles;
        } else if let Some(body) = regen.mesh(id) {
            mesh.positions = body
                .mesh
                .positions
                .iter()
                .map(|p| c360_core_math::Point3::new(p[0], p[1], p[2]))
                .collect();
            mesh.triangles = body.mesh.triangles.to_vec();
        } else {
            return Err(format!("{} no longer exists", name(id)));
        }
        // Every other shown copy of the body's component goes out as a mesh of its own.
        let component = regen
            .body(id)
            .map(|b| b.component)
            .or_else(|| regen.mesh(id).map(|m| m.component));
        let mut copies = vec![mesh];
        if let Some(c) = component
            && let Some(primary) = regen.primary_instance(c)
        {
            for (index, instance) in regen.instances_of(c) {
                if index == primary || !instance.visible {
                    continue;
                }
                let offset = regen.instance_offset(c, index);
                let mut copy = copies[0].clone();
                copy.name = format!("{} ({})", copies[0].name, copies.len() + 1);
                for p in &mut copy.positions {
                    *p = offset * *p;
                }
                for n in &mut copy.normals {
                    *n = offset * *n;
                }
                copies.push(copy);
            }
        }
        for mut mesh in copies {
            if up == UpAxis::Z {
                // Model Y up becomes file Z up: (x, y, z) -> (x, -z, y), the inverse of
                // the rotation Insert Mesh applies, and a proper rotation (winding is kept).
                for p in &mut mesh.positions {
                    *p = c360_core_math::Point3::new(p.x, -p.z, p.y);
                }
            }
            doc.meshes.push(mesh);
        }
    }
    if doc.meshes.is_empty() {
        return Err("there are no bodies to export".into());
    }
    Ok(doc)
}

/// The rotation between the model (Y up) and a Z-up file: file Z becomes model Y, i.e.
/// (x, y, z) -> (x, z, -y), a quarter turn about X. Its inverse goes back.
fn z_up_to_model() -> Similarity3 {
    Similarity3::from_parts(
        Default::default(),
        UnitQuaternion::from_axis_angle(&Vector3::x_axis(), -std::f64::consts::FRAC_PI_2),
        1.0,
    )
}

/// The exact solid bodies among `bodies`, as a STEP-ready exchange document named
/// `document_name`, with `up` as the file's up axis. Mesh bodies cannot be written to
/// STEP; their names come back as the second value so the caller can say so.
pub fn step_document(
    regen: &Regeneration,
    bodies: &[BodyId],
    up: UpAxis,
    document_name: &str,
    name: impl Fn(BodyId) -> String,
) -> Result<(ExchangeDocument, Vec<String>), String> {
    let mut solids: Vec<(String, Solid)> = Vec::new();
    let mut skipped = Vec::new();
    for &id in bodies {
        if let Some(body) = regen.body(id) {
            let mut solid = body.solid.clone();
            if up == UpAxis::Z {
                solid
                    .transform(&z_up_to_model().inverse())
                    .map_err(|e| format!("could not place {}: {e}", name(id)))?;
            }
            solids.push((name(id), solid));
        } else if regen.mesh(id).is_some() {
            skipped.push(name(id));
        } else {
            return Err(format!("{} no longer exists", name(id)));
        }
    }
    if solids.is_empty() {
        return Err("STEP holds exact bodies only, and mesh bodies cannot be written to it".into());
    }
    let refs: Vec<(&str, &Solid)> = solids.iter().map(|(n, s)| (n.as_str(), s)).collect();
    let doc =
        c360_io::step::document_from_bodies(document_name, &refs).map_err(|e| e.to_string())?;
    Ok((doc, skipped))
}

/// Like [`step_document`], but keeping the component structure: one product per
/// component holding its own picked bodies in its own coordinates, placed by its
/// occurrences where the design shows them (joint positions included). Components with
/// no picked bodies anywhere below them are left out.
pub fn step_assembly_document(
    doc: &c360_model::Document,
    regen: &Regeneration,
    bodies: &[BodyId],
    up: UpAxis,
    document_name: &str,
    name: impl Fn(BodyId) -> String,
) -> Result<(ExchangeDocument, Vec<String>), String> {
    use c360_model::ComponentId;
    use std::collections::BTreeMap;
    let to_file = if up == UpAxis::Z {
        z_up_to_model().inverse()
    } else {
        Similarity3::identity()
    };
    let root = doc.root_component();
    let mut own: BTreeMap<ComponentId, Vec<(String, Solid)>> = BTreeMap::new();
    let mut skipped = Vec::new();
    for &id in bodies {
        if let Some(body) = regen.body(id) {
            // Bodies are stored where the component's first copy is; take them back to
            // the component's own space (the root's in file axes).
            let mut back = Similarity3::from_isometry(body.placement.inverse(), 1.0);
            if body.component == root {
                back = to_file * back;
            }
            let mut solid = body.solid.clone();
            solid
                .transform(&back)
                .map_err(|e| format!("could not place {}: {e}", name(id)))?;
            own.entry(body.component)
                .or_default()
                .push((name(id), solid));
        } else if regen.mesh(id).is_some() {
            skipped.push(name(id));
        } else {
            return Err(format!("{} no longer exists", name(id)));
        }
    }
    if own.is_empty() {
        return Err("STEP holds exact bodies only, and mesh bodies cannot be written to it".into());
    }
    let tree = doc.components();
    // Which components hold picked bodies themselves or below them.
    fn keep(
        tree: &c360_model::ComponentTree,
        c: ComponentId,
        own: &BTreeMap<ComponentId, Vec<(String, Solid)>>,
        memo: &mut BTreeMap<ComponentId, bool>,
    ) -> bool {
        if let Some(&k) = memo.get(&c) {
            return k;
        }
        memo.insert(c, false);
        // Visit every child (no short-circuit) so each gets its own answer.
        let mut k = own.contains_key(&c);
        if let Some(d) = tree.get(c) {
            for o in &d.occurrences {
                k |= keep(tree, o.component, own, memo);
            }
        }
        memo.insert(c, k);
        k
    }
    let mut memo = BTreeMap::new();
    keep(tree, root, &own, &mut memo);
    let placements = regen.assembly(doc).placements;
    // Products in depth-first order from the root, each component once.
    let mut order: Vec<ComponentId> = Vec::new();
    let mut stack = vec![root];
    while let Some(c) = stack.pop() {
        if order.contains(&c) || !memo.get(&c).copied().unwrap_or(false) {
            continue;
        }
        order.push(c);
        if let Some(d) = tree.get(c) {
            stack.extend(d.occurrences.iter().rev().map(|o| o.component));
        }
    }
    let index: BTreeMap<ComponentId, usize> =
        order.iter().enumerate().map(|(i, c)| (*c, i)).collect();
    let mut occurrences = Vec::new();
    let mut counts: BTreeMap<ComponentId, usize> = BTreeMap::new();
    for &c in &order {
        for o in &tree.get(c).expect("listed").occurrences {
            let Some(&child) = index.get(&o.component) else {
                continue;
            };
            let mut placement = placements
                .get(&o.id)
                .copied()
                .unwrap_or_else(|| o.placement.to_isometry());
            if c == root {
                placement = to_file.isometry * placement;
            }
            let n = counts.entry(o.component).or_insert(0);
            *n += 1;
            let child_name = tree.get(o.component).map_or("", |d| d.name.as_str());
            occurrences.push(c360_io::step::OccurrenceRef {
                parent: index[&c],
                child,
                placement,
                name: format!("{child_name}:{n}"),
            });
        }
    }
    let empty = Vec::new();
    let products: Vec<c360_io::step::AssemblyProduct<'_>> = order
        .iter()
        .map(|c| {
            let d = tree.get(*c).expect("listed");
            let product_name = if *c == root {
                document_name
            } else {
                d.name.as_str()
            };
            let bodies = own
                .get(c)
                .unwrap_or(&empty)
                .iter()
                .map(|(n, s)| (n.as_str(), s))
                .collect();
            (d.part_number.as_str(), product_name, bodies)
        })
        .collect();
    let doc = c360_io::step::document_from_assembly(document_name, &products, &occurrences)
        .map_err(|e| e.to_string())?;
    Ok((doc, skipped))
}

/// Write `doc` to `path` in `settings`' format and unit.
pub fn write(path: &Path, doc: &ExchangeDocument, settings: &ExportSettings) -> Result<(), String> {
    let options = ExportOptions {
        unit: io_unit(settings.unit),
        ascii: settings.format == ExportFormat::StlAscii,
        step_schema: match settings.format {
            ExportFormat::StepAp214 => c360_io::StepSchema::Ap214,
            _ => c360_io::StepSchema::Ap242,
        },
        ..ExportOptions::default()
    };
    c360_io::export_with(with_extension(path, settings.format), doc, &options)
        .map_err(|e| e.to_string())
}

/// Which model axis the mesh file's "up" axis becomes. The app is Y-up; most STL files
/// from printers and scanners are Z-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpAxis {
    /// The file's Y axis points up (no change).
    Y,
    /// The file's Z axis points up: rotate so it becomes Y.
    #[default]
    Z,
}

/// How to place a mesh being inserted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshPlacement {
    /// The unit the file's numbers are in.
    pub unit: LengthUnit,
    /// The file's up axis.
    pub up: UpAxis,
    /// Move the mesh so it sits on the ground plane, centred on the origin.
    pub center_on_ground: bool,
}

impl Default for MeshPlacement {
    fn default() -> Self {
        Self {
            unit: LengthUnit::Mm,
            up: UpAxis::Z,
            center_on_ground: false,
        }
    }
}

/// A mesh file read for Insert Mesh, before it is placed.
#[derive(Debug, Clone)]
pub struct LoadedMesh {
    /// File name, for the feature's `source`.
    pub source: String,
    /// Every object of the file in one mesh, in the file's own numbers.
    pub positions: Vec<[f64; 3]>,
    /// Index triples.
    pub triangles: Vec<[u32; 3]>,
    /// Notes from the reader (repaired or skipped data).
    pub warnings: Vec<String>,
    /// The unit the file declared (3MF does); its numbers are then already millimetres
    /// and the Unit Type choice does not apply.
    pub declared_unit: Option<IoUnit>,
}

impl LoadedMesh {
    /// Read a mesh file. Every object in it is merged into one mesh body.
    pub fn read(path: &Path) -> Result<Self, String> {
        let options = ImportOptions {
            unit: IoUnit::Millimeter,
            ..ImportOptions::default()
        };
        let doc = c360_io::import_with(path, &options).map_err(|e| e.to_string())?;
        let mut positions = Vec::new();
        let mut triangles = Vec::new();
        for m in &doc.meshes {
            let base = positions.len() as u32;
            positions.extend(m.positions.iter().map(|p| [p.x, p.y, p.z]));
            triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
        }
        if triangles.is_empty() {
            return Err("the file has no triangles".into());
        }
        let source = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        Ok(Self {
            source,
            positions,
            triangles,
            warnings: doc.warnings,
            declared_unit: doc.source_unit,
        })
    }

    /// The file's bounding-box size, in its own numbers.
    pub fn size(&self) -> [f64; 3] {
        let (min, max) = bounds(&self.positions);
        [max[0] - min[0], max[1] - min[1], max[2] - min[2]]
    }

    /// The mesh in model space (mm, Y-up) placed as `placement` says.
    pub fn placed(&self, placement: &MeshPlacement) -> MeshData {
        let scale = match self.declared_unit {
            Some(_) => 1.0,
            None => placement.unit.mm_per_unit(),
        };
        let mut positions: Vec<[f64; 3]> = self
            .positions
            .iter()
            .map(|p| {
                let p = p.map(|v| v * scale);
                match placement.up {
                    UpAxis::Y => p,
                    // Z up becomes Y up: (x, y, z) -> (x, z, -y), a proper rotation, so
                    // triangle winding (and the outside) is kept.
                    UpAxis::Z => [p[0], p[2], -p[1]],
                }
            })
            .collect();
        if placement.center_on_ground {
            let (min, max) = bounds(&positions);
            let shift = [-(min[0] + max[0]) / 2.0, -min[1], -(min[2] + max[2]) / 2.0];
            for p in &mut positions {
                for k in 0..3 {
                    p[k] += shift[k];
                }
            }
        }
        MeshData::new(positions, self.triangles.clone())
    }
}

/// A STEP file read for Import STEP, before it is placed.
#[derive(Debug, Clone)]
pub struct LoadedStep {
    /// File name, for the feature's `source`.
    pub source: String,
    /// Product or solid name and the solid, in the file's own axes, in millimetres.
    pub bodies: Vec<(String, Solid)>,
    /// What the translator could not bring across.
    pub warnings: Vec<String>,
    /// The unit the file declared (bodies are already converted to millimetres).
    pub declared_unit: Option<IoUnit>,
    /// The product structure, when the file is an assembly: imported as components.
    pub assembly: Option<c360_io::step::AssemblyImport>,
}

impl LoadedStep {
    /// Read a STEP file: every solid of every part, assemblies flattened.
    pub fn read(path: &Path) -> Result<Self, String> {
        let doc =
            c360_io::import_with(path, &ImportOptions::default()).map_err(|e| e.to_string())?;
        let result = c360_io::step::bodies_from_document(&doc);
        let assembly =
            Some(c360_io::step::assembly_from_document(&doc)).filter(|a| a.is_assembly());
        let mut warnings = doc.warnings;
        warnings.extend(result.warnings);
        if result.bodies.is_empty() {
            let why = warnings
                .first()
                .cloned()
                .unwrap_or_else(|| "the file holds no solid bodies".into());
            return Err(why);
        }
        let source = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let bodies = result
            .bodies
            .into_iter()
            .map(|b| (b.name, b.solid))
            .collect();
        Ok(Self {
            source,
            bodies,
            warnings,
            declared_unit: doc.source_unit,
            assembly,
        })
    }

    /// The file's name without its extension.
    pub fn stem(&self) -> String {
        Path::new(&self.source)
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
    }

    /// Add the file to `doc` as components inside `parent`: one component per product
    /// (holding an Import feature with that product's bodies, in its own coordinates)
    /// and one occurrence per placement, under a top component named after the file.
    /// Returns the number of components made.
    pub fn import_as_components(
        &self,
        doc: &mut c360_model::Document,
        parent: c360_model::ComponentId,
        up: UpAxis,
    ) -> Result<usize, String> {
        use std::collections::HashMap;
        let assembly = self
            .assembly
            .as_ref()
            .ok_or("the file is not an assembly")?;
        let top_placement = if up == UpAxis::Z {
            let s = z_up_to_model();
            c360_model::Placement::from_isometry(&s.isometry)
        } else {
            c360_model::Placement::IDENTITY
        };
        let source = self.source.clone();
        let add_bodies = |doc: &mut c360_model::Document,
                          component: c360_model::ComponentId,
                          part: usize|
         -> Result<(), String> {
            let part = &assembly.parts[part];
            if part.bodies.is_empty() {
                return Ok(());
            }
            let refs: Vec<(&str, &Solid)> = part
                .bodies
                .iter()
                .map(|b| (b.name.as_str(), &b.solid))
                .collect();
            let data = StepData::from_bodies(&part.name, &refs)?;
            doc.add_feature(c360_model::Feature {
                name: String::new(),
                component,
                kind: c360_model::FeatureKind::Import(c360_model::ImportFeature {
                    source: source.clone(),
                    payload: c360_model::ImportPayload::Step(data),
                }),
            })
            .map_err(|e| e.to_string())?;
            Ok(())
        };
        let name_of = |part: usize| {
            let n = assembly.parts[part].name.trim();
            if n.is_empty() {
                format!("Part{}", part + 1)
            } else {
                n.to_owned()
            }
        };
        doc.transaction("Import STEP", |doc| {
            let fail = |e: String| c360_model::ModelError::Invalid(e);
            let top_name = match assembly.roots.as_slice() {
                [only] => name_of(*only),
                _ => self.stem(),
            };
            let (top, top_occ) = doc.add_component(parent, &top_name)?;
            doc.set_occurrence_placement(top_occ, top_placement)?;
            let mut components: HashMap<usize, c360_model::ComponentId> = HashMap::new();
            let mut made = 1;
            // (product, its component, depth)
            let mut stack: Vec<(usize, c360_model::ComponentId, usize)> = Vec::new();
            match assembly.roots.as_slice() {
                [only] => {
                    components.insert(*only, top);
                    stack.push((*only, top, 0));
                }
                roots => {
                    for &r in roots.iter().rev() {
                        let (c, _) = doc.add_component(top, &name_of(r))?;
                        made += 1;
                        components.insert(r, c);
                        stack.push((r, c, 0));
                    }
                }
            }
            while let Some((part, component, depth)) = stack.pop() {
                add_bodies(doc, component, part).map_err(fail)?;
                if depth > 64 {
                    continue;
                }
                for o in assembly.occurrences.iter().filter(|o| o.parent == part) {
                    let placement = c360_model::Placement::from_isometry(&o.placement);
                    match components.get(&o.child) {
                        Some(&c) => {
                            doc.add_occurrence(component, c, placement)?;
                        }
                        None => {
                            let (c, occ) = doc.add_component(component, &name_of(o.child))?;
                            made += 1;
                            doc.set_occurrence_placement(occ, placement)?;
                            components.insert(o.child, c);
                            stack.push((o.child, c, depth + 1));
                        }
                    }
                }
            }
            Ok(made)
        })
        .map_err(|e| e.to_string())
    }

    /// Size of the bounding box of every body, in mm, in the file's axes.
    pub fn size(&self) -> [f64; 3] {
        let mut b = c360_core_math::Aabb3::EMPTY;
        for (_, s) in &self.bodies {
            b = b.union(&s.bounding_box());
        }
        if b.is_empty() {
            return [0.0; 3];
        }
        let d = b.max - b.min;
        [d.x, d.y, d.z]
    }

    /// The bodies in model space (Y up), stored as STEP text for the `Import` feature.
    pub fn placed(&self, up: UpAxis) -> Result<StepData, String> {
        let mut solids = Vec::with_capacity(self.bodies.len());
        for (name, solid) in &self.bodies {
            let mut solid = solid.clone();
            if up == UpAxis::Z {
                solid
                    .transform(&z_up_to_model())
                    .map_err(|e| format!("could not place {name}: {e}"))?;
            }
            solids.push((name.as_str(), solid));
        }
        let refs: Vec<(&str, &Solid)> = solids.iter().map(|(n, s)| (*n, s)).collect();
        let stem = Path::new(&self.source)
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        StepData::from_bodies(&stem, &refs)
    }
}

fn bounds(points: &[[f64; 3]]) -> ([f64; 3], [f64; 3]) {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for p in points {
        for k in 0..3 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    (min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_is_added_once() {
        let p = with_extension(Path::new("/tmp/part"), ExportFormat::StlBinary);
        assert_eq!(p, Path::new("/tmp/part.stl"));
        let p = with_extension(Path::new("/tmp/part.STL"), ExportFormat::StlAscii);
        assert_eq!(p, Path::new("/tmp/part.STL"));
        let p = with_extension(Path::new("/tmp/part.v2"), ExportFormat::ThreeMf);
        assert_eq!(p, Path::new("/tmp/part.v2.3mf"));
    }

    #[test]
    fn finer_refinement_has_tighter_tolerances() {
        let [low, mid, high] = Refinement::ALL.map(|r| r.params(100.0));
        assert!(low.chord_tolerance > mid.chord_tolerance);
        assert!(mid.chord_tolerance > high.chord_tolerance);
        assert!(low.angle_tolerance > high.angle_tolerance);
    }

    #[test]
    fn placement_scales_rotates_and_grounds() {
        let mesh = LoadedMesh {
            source: "t.stl".into(),
            positions: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 2.0],
            ],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
            warnings: Vec::new(),
            declared_unit: None,
        };
        assert_eq!(mesh.size(), [1.0, 1.0, 2.0]);
        let placed = mesh.placed(&MeshPlacement {
            unit: LengthUnit::Cm,
            up: UpAxis::Z,
            center_on_ground: false,
        });
        // The file's +Z (2 cm) is the model's +Y (20 mm).
        assert_eq!(placed.positions[3], [0.0, 20.0, -0.0]);
        assert_eq!(placed.positions[2], [0.0, 0.0, -10.0]);
        let grounded = mesh.placed(&MeshPlacement {
            center_on_ground: true,
            ..MeshPlacement::default()
        });
        let (min, max) = bounds(&grounded.positions);
        assert_eq!(min[1], 0.0);
        assert!((min[0] + max[0]).abs() < 1e-12 && (min[2] + max[2]).abs() < 1e-12);
        // A file that declares its unit is already in millimetres.
        let declared = LoadedMesh {
            declared_unit: Some(IoUnit::Inch),
            ..mesh
        };
        let placed = declared.placed(&MeshPlacement {
            unit: LengthUnit::In,
            up: UpAxis::Y,
            center_on_ground: false,
        });
        assert_eq!(placed.positions[3], [0.0, 0.0, 2.0]);
    }
}
