//! Inspect commands: Measure, and Properties (also on Center of Mass).
//!
//! Neither changes the design. Measure takes one or two picks: one shows what the entity
//! measures on its own (area, length, position, volume), two add the minimum distance,
//! its components and the angle between them. Properties shows mass properties of the
//! selected bodies (all visible bodies when none is selected) for a chosen material.
//! Both draw their result into the viewport through [`Command::overlay`]. Section
//! Analysis cuts the view with a plane through [`Command::section`].

use c360_core_math::{Point3, Vector3};
use c360_kernel::RustKernel;
use egui::RichText;

use super::{
    Command, CommandContext, CommandError, CommandSpec, DialogCommand, Overlay, SectionDef,
};
use crate::design::{self, DesignView};
use crate::inspect::{self, MassSummary, Measured, MeshCache, Quantity, Relation};
use crate::selection::{EntityKind as K, EntityRef, SelectionFilter};
use crate::theme::Palette;
use crate::units::LengthUnit;

/// What Measure's selection filter lets the user pick.
const FILTERS: [(&str, &[K]); 2] = [
    (
        "Select Face/Edge/Vertex",
        &[K::Face, K::Edge, K::Vertex, K::Construction],
    ),
    ("Select Body", &[K::Body, K::Construction]),
];

/// Decimal places offered by the Precision drop-down.
const PRECISIONS: [usize; 5] = [0, 1, 2, 3, 4];

use c360_model::material::LIBRARY as MATERIALS;

/// The browser name of a body or construction entity.
fn entity_name(design: &DesignView, e: EntityRef) -> String {
    design
        .root
        .find(e.id)
        .map_or_else(|| e.kind.names().0.to_owned(), |n| n.name.clone())
}

/// Number formatting in the design's length unit.
#[derive(Debug, Clone, Copy)]
pub struct Format {
    /// The design's length unit.
    pub unit: LengthUnit,
    /// Decimal places.
    pub decimals: usize,
}

impl Format {
    fn number(&self, v: f64) -> String {
        format!("{v:.*}", self.decimals)
    }

    /// A length, e.g. "12.50 mm".
    pub fn length(&self, mm: f64) -> String {
        format!(
            "{} {}",
            self.number(mm / self.unit.mm_per_unit()),
            self.unit.symbol()
        )
    }

    /// An area, e.g. "800.00 mm²".
    pub fn area(&self, mm2: f64) -> String {
        format!(
            "{} {}²",
            self.number(mm2 / self.unit.mm_per_unit().powi(2)),
            self.unit.symbol()
        )
    }

    /// A volume, e.g. "8000.00 mm³".
    pub fn volume(&self, mm3: f64) -> String {
        format!(
            "{} {}³",
            self.number(mm3 / self.unit.mm_per_unit().powi(3)),
            self.unit.symbol()
        )
    }

    /// A point, e.g. "(1.00, 2.00, 3.00) mm".
    pub fn point(&self, p: Point3) -> String {
        let s = self.unit.mm_per_unit();
        format!(
            "({}, {}, {}) {}",
            self.number(p.x / s),
            self.number(p.y / s),
            self.number(p.z / s),
            self.unit.symbol()
        )
    }

    /// A unit direction, e.g. "(0.000, 1.000, 0.000)".
    pub fn direction(&self, v: Vector3) -> String {
        let d = self.decimals.max(3);
        format!("({:.*}, {:.*}, {:.*})", d, v.x, d, v.y, d, v.z)
    }

    /// An angle in degrees.
    pub fn angle(&self, radians: f64) -> String {
        format!("{:.*}°", self.decimals.max(1), radians.to_degrees())
    }

    fn quantity(&self, q: Quantity) -> String {
        match q {
            Quantity::Length(v) => self.length(v),
            Quantity::Area(v) => self.area(v),
            Quantity::Volume(v) => self.volume(v),
            Quantity::Point(p) => self.point(p),
            Quantity::Direction(v) => self.direction(v),
        }
    }
}

fn grid(ui: &mut egui::Ui, id: &str, rows: &[(String, String)]) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([12.0, 4.0])
        .min_col_width(90.0)
        .show(ui, |ui| {
            for (label, value) in rows {
                ui.label(RichText::new(label).weak());
                ui.label(RichText::new(value).monospace());
                ui.end_row();
            }
        });
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong());
}

/// The Measure command.
#[derive(Debug)]
pub struct MeasureCommand {
    spec: &'static CommandSpec,
    filter: usize,
    precision: usize,
    /// The one or two picks being measured, oldest first.
    picks: Vec<EntityRef>,
    cache: MeshCache,
    /// What `results` were computed from.
    key: Option<(u64, Vec<EntityRef>)>,
    /// One entry per pick; `None` where the pick cannot be measured.
    results: Vec<Option<Measured>>,
    relation: Option<Relation>,
}

impl MeasureCommand {
    /// A Measure command for `spec`.
    pub fn new(spec: &'static CommandSpec) -> Self {
        Self {
            spec,
            filter: 0,
            precision: 2,
            picks: Vec::new(),
            cache: MeshCache::default(),
            key: None,
            results: Vec::new(),
            relation: None,
        }
    }

    fn filter(&self) -> SelectionFilter {
        SelectionFilter::of(FILTERS[self.filter].1)
    }

    /// The picks being measured.
    pub fn picks(&self) -> &[EntityRef] {
        &self.picks
    }

    /// Each pick, measured (`None` where it cannot be).
    pub fn results(&self) -> &[Option<Measured>] {
        &self.results
    }

    /// Distance and angle between two picks.
    pub fn relation(&self) -> Option<Relation> {
        self.relation
    }

    /// Follow the shared selection: a click replaces the selection, so a single new pick
    /// after one becomes the second pick, and a pick after two starts over.
    fn sync(&mut self, cx: &mut CommandContext<'_>) {
        let filter = self.filter();
        cx.selection.set_command_filter(Some(filter));
        let selected = cx.selection.selected().to_vec();
        if selected != self.picks {
            match (self.picks.as_slice(), selected.as_slice()) {
                ([first], [new]) if new != first => {
                    let first = *first;
                    self.picks.push(*new);
                    cx.selection.clear();
                    cx.selection.pick(first, crate::selection::PickMode::Add);
                    cx.selection.pick(*new, crate::selection::PickMode::Add);
                }
                _ => {
                    let skip = selected.len().saturating_sub(2);
                    self.picks = selected[skip..].to_vec();
                    if skip > 0 {
                        cx.selection.clear();
                        for e in &self.picks {
                            cx.selection.pick(*e, crate::selection::PickMode::Add);
                        }
                    }
                }
            }
        }
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &CommandContext<'_>) {
        let key = (cx.regen.revision, self.picks.clone());
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        let design = cx.design;
        self.results = self
            .picks
            .iter()
            .map(|e| {
                inspect::measure(*e, cx.regen, &RustKernel, &mut self.cache, |e| {
                    entity_name(design, e)
                })
            })
            .collect();
        self.relation = match self.results.as_slice() {
            [Some(a), Some(b)] => Some(inspect::relate(a, b)),
            _ => None,
        };
    }

    fn format(&self, design: &DesignView) -> Format {
        Format {
            unit: design.units,
            decimals: PRECISIONS[self.precision],
        }
    }
}

impl Command for MeasureCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.spec
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        // A pre-selected body switches the filter to bodies, as Fusion does.
        let selected = cx.selection.selected();
        if !selected.is_empty() && selected.iter().all(|e| e.kind == K::Body) {
            self.filter = 1;
        }
        self.sync(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        let palette = Palette::current(ui.ctx());
        let before = self.filter;
        egui::Grid::new("measure-options")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .min_col_width(90.0)
            .show(ui, |ui| {
                ui.label("Selection Filter");
                egui::ComboBox::from_id_salt("measure-filter")
                    .width(170.0)
                    .selected_text(FILTERS[self.filter].0)
                    .show_ui(ui, |ui| {
                        for (i, (label, _)) in FILTERS.iter().enumerate() {
                            ui.selectable_value(&mut self.filter, i, *label);
                        }
                    });
                ui.end_row();
                ui.label("Precision");
                egui::ComboBox::from_id_salt("measure-precision")
                    .width(170.0)
                    .selected_text(format!("{:.*}", PRECISIONS[self.precision], 0.0))
                    .show_ui(ui, |ui| {
                        for (i, d) in PRECISIONS.iter().enumerate() {
                            ui.selectable_value(&mut self.precision, i, format!("{:.*}", d, 0.0));
                        }
                    });
                ui.end_row();
            });
        if self.filter != before {
            cx.selection.clear();
        }
        self.sync(cx);
        let f = self.format(cx.design);
        if self.picks.is_empty() {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Select a face, edge, vertex, body or plane. A second pick measures the distance and angle between them.")
                    .small()
                    .color(palette.text_weak),
            );
        }
        for (i, m) in self.results.iter().enumerate() {
            let Some(m) = m else {
                let name = self
                    .picks
                    .get(i)
                    .map(|e| entity_name(cx.design, *e))
                    .unwrap_or_default();
                heading(ui, &format!("Selection {}: {name}", i + 1));
                ui.label(
                    RichText::new("This can't be measured yet.")
                        .small()
                        .color(palette.warning),
                );
                continue;
            };
            heading(ui, &format!("Selection {}: {}", i + 1, m.title));
            let rows: Vec<_> = m
                .facts
                .iter()
                .map(|(label, q)| ((*label).to_owned(), f.quantity(*q)))
                .collect();
            grid(ui, &format!("measure-sel-{i}"), &rows);
        }
        if let Some(r) = &self.relation {
            heading(ui, "Results");
            let d = r.to - r.from;
            let mut rows = vec![
                ("Distance".to_owned(), f.length(r.distance)),
                ("Δx".to_owned(), f.length(d.x.abs())),
                ("Δy".to_owned(), f.length(d.y.abs())),
                ("Δz".to_owned(), f.length(d.z.abs())),
            ];
            if let Some(a) = r.angle {
                rows.push(("Angle".to_owned(), f.angle(a)));
            }
            grid(ui, "measure-results", &rows);
        }
        if !self.picks.is_empty() {
            ui.add_space(4.0);
            if ui.button("Clear selection").clicked() {
                cx.selection.clear();
                self.sync(cx);
            }
        }
    }

    fn hint(&self) -> String {
        match self.picks.len() {
            0 => "Measure: select a face, edge, vertex, body or plane".into(),
            1 => "Measure: select a second entity to measure between them".into(),
            _ => "Measure: select again to start over (Esc closes)".into(),
        }
    }

    fn validate(&self, _design: &DesignView) -> Result<(), CommandError> {
        Ok(())
    }

    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError> {
        self.cancel(cx);
        Ok(())
    }

    fn cancel(&mut self, cx: &mut CommandContext<'_>) {
        cx.selection.set_command_filter(None);
        cx.selection.clear();
    }

    fn window_selection(&self) -> bool {
        false
    }

    fn overlay(&self) -> Vec<Overlay> {
        match self.relation {
            Some(r) if r.distance > 0.0 => vec![
                Overlay::Line(r.from, r.to),
                Overlay::Point(r.from),
                Overlay::Point(r.to),
            ],
            Some(r) => vec![Overlay::Point(r.from)],
            None => Vec::new(),
        }
    }
}

/// Properties of bodies: volume, area, mass, centre of mass and inertia.
#[derive(Debug)]
pub struct PropertiesCommand {
    spec: &'static CommandSpec,
    material: usize,
    key: Option<(u64, Vec<c360_model::BodyId>)>,
    bodies: Vec<c360_model::BodyId>,
    summary: Option<MassSummary>,
    /// Bodies the kernel could not compute properties for.
    failed: Vec<c360_model::BodyId>,
}

impl PropertiesCommand {
    /// A Properties command for `spec`.
    pub fn new(spec: &'static CommandSpec) -> Self {
        Self {
            spec,
            material: 0,
            key: None,
            bodies: Vec::new(),
            summary: None,
            failed: Vec::new(),
        }
    }

    /// The bodies measured: the selected ones, or every visible body. (A selected
    /// component is the root component, the only one there is so far, so it
    /// means every visible body too.)
    fn targets(cx: &CommandContext<'_>) -> Vec<c360_model::BodyId> {
        let exists =
            |b: &c360_model::BodyId| cx.regen.body(*b).is_some() || cx.regen.mesh(*b).is_some();
        let picked: Vec<_> = cx
            .selection
            .selected()
            .iter()
            .filter(|e| e.kind == K::Body)
            .filter_map(|e| design::node_body(e.id))
            .filter(exists)
            .collect();
        if !picked.is_empty() {
            return picked;
        }
        cx.regen
            .bodies
            .iter()
            .map(|b| b.id)
            .chain(cx.regen.meshes.iter().map(|m| m.id))
            .filter(|b| cx.design.is_visible(design::body_node(*b)))
            .collect()
    }

    fn refresh(&mut self, cx: &CommandContext<'_>) {
        let bodies = Self::targets(cx);
        let key = (cx.regen.revision, bodies.clone());
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        (self.summary, self.failed) = inspect::mass_summary(cx.regen, &RustKernel, &bodies);
        // Start from the bodies' assigned material (the first one's when they differ).
        let assigned = bodies.first().and_then(|&b| {
            let component = cx
                .regen
                .body(b)
                .map(|x| x.component)
                .or_else(|| cx.regen.mesh(b).map(|m| m.component))?;
            Some(c360_model::material::of_body(&*cx.document, b, component).name)
        });
        if let Some(i) = assigned.and_then(|n| MATERIALS.iter().position(|m| m.name == n)) {
            self.material = i;
        }
        self.bodies = bodies;
    }

    /// The mass properties shown, if there is a body.
    pub fn summary(&self) -> Option<MassSummary> {
        self.summary
    }

    /// The chosen material's density in g/cm³.
    pub fn density(&self) -> f64 {
        MATERIALS[self.material].density
    }
}

impl Command for PropertiesCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.spec
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        cx.selection
            .set_command_filter(Some(SelectionFilter::of(&[K::Body])));
        self.refresh(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        let palette = Palette::current(ui.ctx());
        cx.selection
            .set_command_filter(Some(SelectionFilter::of(&[K::Body])));
        self.refresh(cx);
        egui::Grid::new("properties-options")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .min_col_width(90.0)
            .show(ui, |ui| {
                ui.label("Material");
                egui::ComboBox::from_id_salt("properties-material")
                    .width(170.0)
                    .selected_text(MATERIALS[self.material].name)
                    .show_ui(ui, |ui| {
                        for (i, m) in MATERIALS.iter().enumerate() {
                            ui.selectable_value(
                                &mut self.material,
                                i,
                                format!("{} ({} g/cm³)", m.name, m.density),
                            );
                        }
                    });
                ui.end_row();
            });
        let selected = cx.selection.selected().iter().any(|e| e.kind == K::Body);
        let what = match (self.bodies.len(), selected) {
            (0, _) => "No bodies".to_owned(),
            (1, _) => entity_name(
                cx.design,
                EntityRef::new(K::Body, design::body_node(self.bodies[0])),
            ),
            (n, true) => format!("{n} selected bodies"),
            (n, false) => format!("All {n} visible bodies"),
        };
        heading(ui, &what);
        if !self.failed.is_empty() {
            let names: Vec<_> = self
                .failed
                .iter()
                .map(|b| entity_name(cx.design, EntityRef::new(K::Body, design::body_node(*b))))
                .collect();
            ui.label(
                RichText::new(format!(
                    "Could not compute the properties of {}; they are left out.",
                    names.join(", ")
                ))
                .small()
                .color(palette.warning),
            );
        }
        let Some(m) = self.summary else {
            if self.failed.is_empty() {
                ui.label(
                    RichText::new("Select bodies in the canvas or browser.")
                        .small()
                        .color(palette.text_weak),
                );
            }
            return;
        };
        let f = Format {
            unit: cx.design.units,
            decimals: 3,
        };
        let density = self.density();
        // mm³ × g/cm³ ÷ 1000 = g.
        let mass_g = m.volume * density / 1000.0;
        let moments = {
            let mut e: Vec<f64> = m.inertia.symmetric_eigenvalues().iter().copied().collect();
            e.sort_by(f64::total_cmp);
            e
        };
        // Inertia per unit density (mm⁵) × g/mm³ = g·mm².
        let to_mass = density / 1000.0;
        let s = cx.design.units.mm_per_unit().powi(2);
        let unit = cx.design.units.symbol();
        let moment = |v: f64| format!("{:.3} g·{unit}²", v * to_mass / s);
        let rows = vec![
            (
                "Mass".to_owned(),
                if mass_g >= 1000.0 {
                    format!("{:.4} kg", mass_g / 1000.0)
                } else {
                    format!("{mass_g:.3} g")
                },
            ),
            ("Volume".to_owned(), f.volume(m.volume)),
            ("Area".to_owned(), f.area(m.area)),
            ("Density".to_owned(), format!("{density} g/cm³")),
            ("Center of Mass".to_owned(), f.point(m.centroid)),
            ("Ixx".to_owned(), moment(m.inertia[(0, 0)])),
            ("Iyy".to_owned(), moment(m.inertia[(1, 1)])),
            ("Izz".to_owned(), moment(m.inertia[(2, 2)])),
            ("Principal I1".to_owned(), moment(moments[0])),
            ("Principal I2".to_owned(), moment(moments[1])),
            ("Principal I3".to_owned(), moment(moments[2])),
        ];
        grid(ui, "properties-results", &rows);
        ui.label(
            RichText::new("Moments of inertia are about the center of mass, in world axes.")
                .small()
                .color(palette.text_weak),
        );
    }

    fn hint(&self) -> String {
        "Properties: select bodies, or leave the selection empty for all visible bodies".into()
    }

    fn validate(&self, _design: &DesignView) -> Result<(), CommandError> {
        Ok(())
    }

    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError> {
        self.cancel(cx);
        Ok(())
    }

    fn cancel(&mut self, cx: &mut CommandContext<'_>) {
        cx.selection.set_command_filter(None);
    }

    fn overlay(&self) -> Vec<Overlay> {
        self.summary
            .map(|m| vec![Overlay::Point(m.centroid)])
            .unwrap_or_default()
    }
}

/// Section Analysis: cut the view with a plane (origin, construction or planar face),
/// offset along its normal, to see inside the bodies. Nothing changes in the design; the
/// cut stays after OK until removed from the canvas.
#[derive(Debug)]
pub struct SectionCommand {
    form: DialogCommand,
    /// The pick the plane and error below were worked out from.
    pick: Option<EntityRef>,
    /// The plane reference of that pick, if it is a plane.
    plane: Option<c360_model::PlaneRef>,
    /// The Distance field in mm, as last evaluated.
    offset: f64,
    error: Option<String>,
}

mod section_field {
    pub const PLANE: usize = 0;
    pub const DISTANCE: usize = 1;
    pub const FLIP: usize = 2;
}

impl SectionCommand {
    /// A Section Analysis command for `spec`.
    pub fn new(spec: &'static CommandSpec) -> Self {
        Self {
            form: DialogCommand::new(spec),
            pick: None,
            plane: None,
            offset: 0.0,
            error: None,
        }
    }

    /// The dialog's fields.
    pub fn form_mut(&mut self) -> &mut DialogCommand {
        &mut self.form
    }

    fn refresh(&mut self, cx: &CommandContext<'_>) {
        if let Some(v) = self.form.value(section_field::DISTANCE, cx.design) {
            self.offset = v;
        }
        let pick = self.form.picked(section_field::PLANE).first().copied();
        if self.pick == pick {
            return;
        }
        self.pick = pick;
        self.error = None;
        self.plane = pick.and_then(
            |e| match super::feature::plane_ref(e, cx.document, cx.regen) {
                Ok(r) if inspect::plane_frame(&r, cx.regen).is_some() => Some(r),
                Ok(_) => {
                    self.error = Some("The face is not planar".into());
                    None
                }
                Err(m) => {
                    self.error = Some(m);
                    None
                }
            },
        );
    }
}

impl Command for SectionCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.form.spec()
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        self.form.begin(cx);
        self.refresh(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        self.form.update(ui, cx);
        self.refresh(cx);
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    }

    fn hint(&self) -> String {
        self.form.hint()
    }

    fn validate(&self, design: &DesignView) -> Result<(), CommandError> {
        self.form.validate_inputs(design)?;
        match (&self.plane, &self.error) {
            (_, Some(e)) => Err(CommandError::Unavailable(e.clone())),
            (None, _) => Err(CommandError::Unavailable("Select a plane".into())),
            _ => Ok(()),
        }
    }

    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError> {
        self.form.sync_selection(cx);
        self.refresh(cx);
        self.validate(cx.design)?;
        DialogCommand::release_selection(cx);
        *cx.message = Some("Section Analysis is on; remove it from the canvas corner".into());
        Ok(())
    }

    fn cancel(&mut self, cx: &mut CommandContext<'_>) {
        DialogCommand::release_selection(cx);
    }

    fn section(&self, _regen: &c360_model::Regeneration) -> Option<SectionDef> {
        let plane = self.plane.as_ref()?;
        Some(SectionDef {
            plane: plane.clone(),
            offset: self.offset,
            flip: self.form.toggle(section_field::FLIP),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::registry;
    use crate::design::{OriginItem, origin_node};
    use crate::selection::PickMode;
    use crate::shell::Shell;
    use crate::shell::tests::box_document;
    use c360_model::naming::OriginPlane;
    use c360_render::glam::DVec3;

    fn with_cx<T>(shell: &mut Shell, f: impl FnOnce(&mut CommandContext<'_>) -> T) -> T {
        let mut message = None;
        f(&mut CommandContext {
            regen: &shell.regen,
            design: &shell.design,
            document: &mut shell.document,
            selection: &mut shell.selection,
            message: &mut message,
        })
    }

    #[test]
    fn measure_a_face_then_the_distance_to_a_plane() {
        let mut shell = Shell::new(box_document(), "Box");
        let mut cmd = MeasureCommand::new(registry::find("measure").unwrap());
        with_cx(&mut shell, |cx| cmd.begin(cx));
        // The box is 40 (x) × 10 (y, up) × 20 (z); its top face is at y = 10.
        let body = shell.regen.bodies[0].id;
        let top = {
            let mut cache = MeshCache::default();
            let mesh = shell.regen.body(body).unwrap();
            let tess = c360_kernel::ModelingKernel::tessellate(
                &RustKernel,
                &mesh.solid,
                &c360_kernel::TessellationParams::default(),
            )
            .unwrap();
            let _ = &mut cache;
            tess.faces
                .iter()
                .find(|f| f.positions.iter().all(|p| (p.y - 10.0).abs() < 1e-9))
                .unwrap()
                .face
                .index()
        };
        let face = design::topo_ref(K::Face, body, top);
        shell.selection.pick(face, PickMode::Replace);
        with_cx(&mut shell, |cx| cmd.sync(cx));
        assert_eq!(cmd.results().len(), 1);
        assert_eq!(cmd.results()[0].as_ref().unwrap().title, "Planar face");
        let Quantity::Area(area) = cmd.results()[0].as_ref().unwrap().facts[0].1 else {
            panic!("a face measures its area first");
        };
        assert!((area - 800.0).abs() < 1e-9, "{area}");

        // A plain click on the ground plane in the browser replaces the selection; Measure
        // keeps the face as the first pick.
        let ground = EntityRef::new(
            K::Construction,
            origin_node(OriginItem::Plane(OriginPlane::XZ)),
        );
        shell.selection.pick(ground, PickMode::Replace);
        with_cx(&mut shell, |cx| cmd.sync(cx));
        assert_eq!(cmd.picks(), [face, ground]);
        let r = cmd.relation().unwrap();
        assert!((r.distance - 10.0).abs() < 1e-12, "{}", r.distance);
        assert!(r.angle.unwrap().abs() < 1e-12, "parallel");
        assert_eq!(cmd.overlay().len(), 3);

        // A third pick starts over.
        let body_ref = EntityRef::new(K::Body, design::body_node(body));
        cmd.filter = 1;
        shell.selection.clear();
        with_cx(&mut shell, |cx| cmd.sync(cx));
        shell.selection.pick(body_ref, PickMode::Replace);
        with_cx(&mut shell, |cx| cmd.sync(cx));
        assert_eq!(cmd.picks(), [body_ref]);
        let Quantity::Volume(v) = cmd.results()[0].as_ref().unwrap().facts[0].1 else {
            panic!("a body measures its volume first");
        };
        assert!((v - 8000.0).abs() < 1e-9, "{v}");
        with_cx(&mut shell, |cx| cmd.cancel(cx));
        assert_eq!(shell.selection.filter(), SelectionFilter::ALL);
    }

    #[test]
    fn properties_of_all_visible_bodies() {
        let mut shell = Shell::new(box_document(), "Box");
        let mut cmd = PropertiesCommand::new(registry::find("properties").unwrap());
        with_cx(&mut shell, |cx| cmd.begin(cx));
        let m = cmd.summary().expect("the box");
        assert!((m.volume - 8000.0).abs() < 1e-9);
        assert!((m.area - 2800.0).abs() < 1e-9);
        let b = shell.regen.bodies[0].solid.bounding_box();
        assert!((m.centroid - Point3::from((b.min.coords + b.max.coords) / 2.0)).norm() < 1e-9);
        assert_eq!(cmd.density(), 7.85);
        assert_eq!(cmd.overlay().len(), 1);
    }

    #[test]
    fn the_dialogs_draw() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(box_document(), "Box");
        for id in ["measure", "properties", "center_of_mass"] {
            shell.run_id(&ctx, id);
            assert!(shell.active_command().is_some(), "{id}");
            crate::shell::tests::render_headless(&mut shell, &ctx, 2);
            shell.cancel_active();
        }
    }

    #[test]
    fn section_analysis_cuts_at_the_picked_plane() {
        let mut shell = Shell::new(box_document(), "Box");
        let ground = EntityRef::new(
            K::Construction,
            origin_node(OriginItem::Plane(OriginPlane::XZ)),
        );
        let mut cmd = SectionCommand::new(registry::find("section_analysis").unwrap());
        with_cx(&mut shell, |cx| cmd.begin(cx));
        assert!(cmd.section(&shell.regen).is_none(), "nothing picked yet");
        assert!(cmd.validate(&shell.design).is_err());

        cmd.form_mut()
            .set_picked(section_field::PLANE, vec![ground], None);
        cmd.form_mut().set_text(section_field::DISTANCE, "5 mm");
        cmd.form_mut().set_toggle(section_field::FLIP, true);
        with_cx(&mut shell, |cx| cmd.refresh(cx));
        cmd.validate(&shell.design).unwrap();
        let frame = inspect::plane_frame(
            &c360_model::PlaneRef::Origin {
                component: shell.document.root_component(),
                plane: OriginPlane::XZ,
            },
            &shell.regen,
        )
        .unwrap();
        let plane = cmd
            .section(&shell.regen)
            .unwrap()
            .resolve(&shell.regen)
            .unwrap();
        let z = frame.z.into_inner();
        let expect = frame.origin + z * 5.0;
        assert!((plane.point - DVec3::new(expect.x, expect.y, expect.z)).length() < 1e-12);
        assert!(
            (plane.normal + DVec3::new(z.x, z.y, z.z)).length() < 1e-12,
            "flipped"
        );
    }

    #[test]
    fn a_committed_section_stays_until_removed() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(box_document(), "Box");
        let ground = EntityRef::new(
            K::Construction,
            origin_node(OriginItem::Plane(OriginPlane::XZ)),
        );
        shell.run_id(&ctx, "section_analysis");
        assert!(shell.section_plane().is_none());
        shell.selection.pick(ground, PickMode::Replace);
        crate::shell::tests::render_headless(&mut shell, &ctx, 2);
        assert!(
            shell.section_plane().is_some(),
            "the running command previews its cut"
        );
        shell.commit_active(&ctx);
        assert!(shell.active_command().is_none());
        assert!(shell.has_section());
        assert!(shell.section_plane().is_some());
        shell.clear_section();
        assert!(shell.section_plane().is_none());

        // Cancelling leaves no cut behind.
        shell.run_id(&ctx, "section_analysis");
        shell.selection.pick(ground, PickMode::Replace);
        crate::shell::tests::render_headless(&mut shell, &ctx, 2);
        shell.cancel_active();
        assert!(!shell.has_section());
        assert!(shell.section_plane().is_none());
    }

    #[test]
    fn formats_use_the_design_unit() {
        let f = Format {
            unit: LengthUnit::Cm,
            decimals: 2,
        };
        assert_eq!(f.length(25.0), "2.50 cm");
        assert_eq!(f.area(800.0), "8.00 cm²");
        assert_eq!(f.volume(8000.0), "8.00 cm³");
        assert_eq!(f.angle(std::f64::consts::FRAC_PI_2), "90.00°");
    }
}
