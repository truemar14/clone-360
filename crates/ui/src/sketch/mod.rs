//! Sketch mode: drawing, constraining and dimensioning the active sketch in the viewport.
//!
//! A [`SketchSession`] lives in the shell while a sketch is being edited. Each frame the
//! app hands it the viewport's input ([`SketchSession::frame`]); the active [`Tool`] turns
//! clicks into undoable edits of the sketch feature's stored definition through
//! [`edit_sketch`], and the overlay ([`draw`]) paints the solved sketch from the last
//! regeneration: curves coloured by how constrained they are (blue: can still move,
//! dark: fully constrained), construction geometry dashed, closed profiles shaded,
//! constraint glyphs and editable dimensions.
//!
//! Tools are one module of this file each in spirit: a tool collects clicks in `placed`
//! or `picks` and commits once it has enough. New tools plug in the same way: add a
//! [`Tool`] variant, map its command id in [`Tool::for_command`], and commit through
//! [`edit_sketch`]. The Modify and copy tools (Trim, Extend, Break, Fillet, Chamfer,
//! Offset, Mirror, Rectangular and Circular Pattern) live in `modify.rs` as
//! [`Tool::Modify`]; they run `c360-sketch`'s editing tools through
//! [`c360_model::sketch_tools::apply_tool`], and also handle Insert DXF and Save As DXF.

mod draw;
mod edit;
mod modify;
pub mod plane;
mod project;

use std::collections::BTreeSet;

use c360_core_math::{Frame3, Point2, Point3, Vector2};
use c360_model::regen::SketchGeometry;
use c360_model::sketch::{
    DimensionKind, SketchConstraint, SketchCurve, SketchData, SketchDimension, SketchEntity,
};
use c360_model::{Document, FeatureId, FeatureKind, Regeneration, SketchEntityId};
use c360_render::Camera;
use c360_render::glam::{DVec2, DVec3};
use c360_sketch::ConstraintSolver as _;
use c360_sketch::{EntityId, EntityKind, Sketch, SolveRequest, SolveStatus, Solver};

pub use edit::{angle_expression, edit_sketch, length_expression};
pub use modify::{ModifyTool, ToolInput};

/// How close, in points, the cursor must be to pick or snap to sketch geometry.
pub const PICK_RADIUS: f32 = 7.0;

/// Something in the sketch the cursor can pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Pick {
    /// A point or curve.
    Entity(SketchEntityId),
    /// A constraint glyph, by index into the sketch's constraints.
    Constraint(usize),
    /// A dimension label, by index into the sketch's dimensions.
    Dimension(usize),
}

/// Geometric constraints the Constraints group applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConstraintTool {
    /// Point on point, or point on curve.
    Coincident,
    /// Two lines on one infinite line.
    Collinear,
    /// Two arcs or circles share a centre.
    Concentric,
    /// A point at the middle of a line.
    Midpoint,
    /// Toggle an entity fixed.
    Fix,
    /// Two lines parallel.
    Parallel,
    /// Two lines perpendicular.
    Perpendicular,
    /// A line (or two points) horizontal or vertical, whichever is nearer.
    HorizontalVertical,
    /// Two curves tangent.
    Tangent,
    /// Two curves of the same length or radius.
    Equal,
    /// Two entities mirror each other about a line.
    Symmetric,
}

impl ConstraintTool {
    /// Picks needed.
    fn picks(self) -> usize {
        match self {
            Self::Fix => 1,
            Self::Symmetric => 3,
            _ => 2,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Coincident => "Coincident",
            Self::Collinear => "Collinear",
            Self::Concentric => "Concentric",
            Self::Midpoint => "Midpoint",
            Self::Fix => "Fix/Unfix",
            Self::Parallel => "Parallel",
            Self::Perpendicular => "Perpendicular",
            Self::HorizontalVertical => "Horizontal/Vertical",
            Self::Tangent => "Tangent",
            Self::Equal => "Equal",
            Self::Symmetric => "Symmetry",
        }
    }
}

/// The active sketch tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Pick, drag and delete geometry; double-click a dimension to edit it.
    #[default]
    Select,
    /// Chained lines.
    Line,
    /// Two-point rectangle.
    Rectangle,
    /// Centre and radius circle.
    Circle,
    /// Three-point arc: start, end, then a point on the arc.
    Arc,
    /// Control-point spline; Enter or double-click ends it.
    Spline,
    /// A lone point.
    Point,
    /// A geometric constraint.
    Constrain(ConstraintTool),
    /// A driving dimension.
    Dimension,
    /// A Modify tool (trim, fillet, offset, …) or a copy tool (mirror, patterns).
    Modify(ModifyTool),
    /// Project body edges or faces into the sketch.
    Project,
}

impl Tool {
    /// The tool a toolbar command starts, if it is a sketch tool that works.
    pub fn for_command(id: &str) -> Option<Self> {
        Some(match id {
            "line" => Self::Line,
            "rectangle" => Self::Rectangle,
            "circle" => Self::Circle,
            "arc" => Self::Arc,
            "spline" => Self::Spline,
            "sketch_point" => Self::Point,
            "sketch_dimension" => Self::Dimension,
            "sketch_project" => Self::Project,
            "constraint_coincident" => Self::Constrain(ConstraintTool::Coincident),
            "constraint_collinear" => Self::Constrain(ConstraintTool::Collinear),
            "constraint_concentric" => Self::Constrain(ConstraintTool::Concentric),
            "constraint_midpoint" => Self::Constrain(ConstraintTool::Midpoint),
            "constraint_fix" => Self::Constrain(ConstraintTool::Fix),
            "constraint_parallel" => Self::Constrain(ConstraintTool::Parallel),
            "constraint_perpendicular" => Self::Constrain(ConstraintTool::Perpendicular),
            "constraint_horizontal_vertical" => Self::Constrain(ConstraintTool::HorizontalVertical),
            "constraint_tangent" => Self::Constrain(ConstraintTool::Tangent),
            "constraint_equal" => Self::Constrain(ConstraintTool::Equal),
            "constraint_symmetric" => Self::Constrain(ConstraintTool::Symmetric),
            _ => {
                return ModifyTool::ALL
                    .into_iter()
                    .find(|t| t.command_id() == id)
                    .map(Self::Modify);
            }
        })
    }

    /// The command id that starts this tool (for highlighting its toolbar button).
    pub fn command_id(self) -> Option<&'static str> {
        Some(match self {
            Self::Select => return None,
            Self::Line => "line",
            Self::Rectangle => "rectangle",
            Self::Circle => "circle",
            Self::Arc => "arc",
            Self::Spline => "spline",
            Self::Point => "sketch_point",
            Self::Dimension => "sketch_dimension",
            Self::Project => "sketch_project",
            Self::Constrain(c) => match c {
                ConstraintTool::Coincident => "constraint_coincident",
                ConstraintTool::Collinear => "constraint_collinear",
                ConstraintTool::Concentric => "constraint_concentric",
                ConstraintTool::Midpoint => "constraint_midpoint",
                ConstraintTool::Fix => "constraint_fix",
                ConstraintTool::Parallel => "constraint_parallel",
                ConstraintTool::Perpendicular => "constraint_perpendicular",
                ConstraintTool::HorizontalVertical => "constraint_horizontal_vertical",
                ConstraintTool::Tangent => "constraint_tangent",
                ConstraintTool::Equal => "constraint_equal",
                ConstraintTool::Symmetric => "constraint_symmetric",
            },
            Self::Modify(m) => m.command_id(),
        })
    }
}

/// Where the timeline marker goes when an edited sketch is finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerRestore {
    /// Just after this feature (the last active one when editing started).
    After(FeatureId),
    /// Before every feature.
    Start,
}

/// Where a placed point landed.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Snap {
    /// Free space.
    None,
    /// On an existing point, which is reused.
    Point(SketchEntityId),
    /// On a curve; the new point gets a coincident constraint.
    Curve(SketchEntityId),
}

/// A point a drawing tool placed.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placed {
    at: Point2,
    snap: Snap,
}

/// A drag of sketch geometry with the select tool.
#[derive(Debug, Clone)]
struct Drag {
    /// The solver sketch being dragged, updated every frame the solver keeps up.
    sketch: Sketch,
    /// Grabbed points and where they started.
    grabbed: Vec<(EntityId, Point2)>,
    /// Where the cursor started, in sketch coordinates.
    start: Point2,
    /// Whether anything moved yet.
    moved: bool,
}

/// A dimension whose value is being typed.
#[derive(Debug, Clone)]
struct DimEdit {
    index: usize,
    text: String,
    focus: bool,
}

/// What a [`SketchSession`] needs from the shell for one step.
#[derive(Debug)]
pub struct SketchContext<'a> {
    /// The document; edits are undoable.
    pub document: &'a mut Document,
    /// The last regeneration (solved sketch geometry).
    pub regen: &'a Regeneration,
    /// Status bar message to show.
    pub message: &'a mut Option<String>,
}

/// The viewport's camera and where the viewport is on screen, for mapping between the
/// sketch plane and screen points.
#[derive(Debug, Clone, Copy)]
pub struct View<'a> {
    /// The viewport camera.
    pub camera: &'a Camera,
    /// The viewport rectangle in egui points.
    pub rect: egui::Rect,
    /// Physical pixels per point.
    pub pixels_per_point: f32,
    /// A left drag navigates the camera (the navigation bar's pan, orbit or zoom mode),
    /// so it must not also drag sketch geometry.
    pub primary_navigates: bool,
}

impl View<'_> {
    fn size_px(&self) -> DVec2 {
        DVec2::new(
            f64::from(self.rect.width() * self.pixels_per_point).max(1.0),
            f64::from(self.rect.height() * self.pixels_per_point).max(1.0),
        )
    }

    /// A model-space point on screen, in egui points.
    pub fn screen(&self, p: Point3) -> Option<egui::Pos2> {
        let s = self
            .camera
            .world_to_screen(DVec3::new(p.x, p.y, p.z), self.size_px())?;
        Some(egui::pos2(
            self.rect.min.x + s.x as f32 / self.pixels_per_point,
            self.rect.min.y + s.y as f32 / self.pixels_per_point,
        ))
    }

    /// Where the ray under a screen point meets the plane of `frame`, in that frame's
    /// coordinates.
    pub fn on_plane(&self, frame: &Frame3, pos: egui::Pos2) -> Option<Point2> {
        self.hit_plane(frame, pos).map(|(p, _)| p)
    }

    /// Like [`View::on_plane`], also returning the distance along the ray (nearer hits
    /// have smaller values).
    pub fn hit_plane(&self, frame: &Frame3, pos: egui::Pos2) -> Option<(Point2, f64)> {
        let px = DVec2::new(
            f64::from((pos.x - self.rect.min.x) * self.pixels_per_point),
            f64::from((pos.y - self.rect.min.y) * self.pixels_per_point),
        );
        let (o, d) = self.camera.ray(px, self.size_px());
        let n = frame.z.into_inner();
        let (o, d) = (
            Point3::new(o.x, o.y, o.z),
            c360_core_math::Vector3::new(d.x, d.y, d.z),
        );
        let denom = d.dot(&n);
        if denom.abs() < 1e-9 {
            return None;
        }
        let t = (frame.origin - o).dot(&n) / denom;
        let local = frame.to_local(&(o + d * t));
        Some((Point2::new(local.x, local.y), t))
    }
}

/// The geometry the overlay and picking work from: the last regeneration's solved
/// sketch, or the one being dragged.
struct Shown<'a> {
    frame: Frame3,
    sketch: &'a Sketch,
    geometry: &'a SketchGeometry,
}

impl Shown<'_> {
    fn solver_id(&self, id: SketchEntityId) -> Option<EntityId> {
        self.geometry.entities.get(&id).copied()
    }

    fn point(&self, id: SketchEntityId) -> Option<Point2> {
        self.sketch.point(self.solver_id(id)?)
    }

    fn polyline(&self, id: SketchEntityId) -> Vec<Point2> {
        self.solver_id(id)
            .map(|e| c360_model::regen::curve_polyline(self.sketch, e))
            .unwrap_or_default()
    }

    fn kind(&self, id: SketchEntityId) -> Option<&EntityKind> {
        Some(&self.sketch.entity(self.solver_id(id)?)?.kind)
    }

    fn world(&self, p: Point2) -> Point3 {
        self.frame.to_world(&Point3::new(p.x, p.y, 0.0))
    }

    fn screen(&self, view: &View<'_>, p: Point2) -> Option<egui::Pos2> {
        view.screen(self.world(p))
    }
}

/// An open sketch. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct SketchSession {
    /// The sketch feature being edited.
    pub feature: FeatureId,
    /// The active tool.
    pub tool: Tool,
    /// Where to put the timeline marker when the sketch is finished, if it was moved to
    /// just after the sketch for editing.
    pub restore_marker: Option<MarkerRestore>,
    /// The document revision this session last saw; a change from elsewhere (undo,
    /// redo, another panel) drops selections that are list positions.
    seen_revision: u64,
    /// Picked items, for delete and construction toggling.
    pub selected: BTreeSet<Pick>,
    placed: Vec<Placed>,
    picks: Vec<SketchEntityId>,
    hover: Option<Pick>,
    cursor: Option<Point2>,
    drag: Option<Drag>,
    editing: Option<DimEdit>,
    /// Glyph and label rectangles from the last overlay, for picking.
    layout: Vec<(Pick, egui::Rect)>,
    /// Number inputs of the active Modify tool.
    inputs: Vec<ToolInput>,
    /// Whether a copy tool's object set is complete.
    objects_done: bool,
    /// Whether one of the tool's number fields has keyboard focus.
    inputs_focused: bool,
}

impl SketchSession {
    /// Start editing sketch `feature` with the select tool.
    pub fn new(feature: FeatureId) -> Self {
        Self {
            feature,
            tool: Tool::Select,
            restore_marker: None,
            seen_revision: 0,
            selected: BTreeSet::new(),
            placed: Vec::new(),
            picks: Vec::new(),
            hover: None,
            cursor: None,
            drag: None,
            editing: None,
            layout: Vec::new(),
            inputs: Vec::new(),
            objects_done: false,
            inputs_focused: false,
        }
    }

    /// Note the document's revision after a change. A change this session did not make
    /// may have renumbered the sketch's constraints and dimensions, so selections and the
    /// value box that refer to them by position are dropped.
    pub fn document_changed(&mut self, revision: u64) {
        if revision == self.seen_revision {
            return;
        }
        self.seen_revision = revision;
        self.selected.retain(|p| matches!(p, Pick::Entity(_)));
        self.editing = None;
        self.drag = None;
    }

    /// Switch tools, dropping any half-finished input.
    pub fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.reset_input();
        self.inputs.clear();
        let preselected = if tool == Tool::Select {
            BTreeSet::new()
        } else {
            std::mem::take(&mut self.selected)
        };
        if let Tool::Modify(m) = tool {
            self.start_modify(m, &preselected);
        }
    }

    fn reset_input(&mut self) {
        self.placed.clear();
        self.picks.clear();
        self.drag = None;
        self.objects_done = false;
    }

    /// Whether a dimension value is being typed (keys belong to the text box).
    pub fn is_typing(&self) -> bool {
        self.editing.is_some() || self.inputs_focused
    }

    /// Esc: drop the tool's input, then the tool, then the selection. Returns false when
    /// there was nothing left to drop.
    pub fn escape(&mut self) -> bool {
        if self.editing.take().is_some() {
            return true;
        }
        if !self.placed.is_empty() || !self.picks.is_empty() || self.drag.is_some() {
            self.reset_input();
            return true;
        }
        if self.tool != Tool::Select {
            self.set_tool(Tool::Select);
            return true;
        }
        if !self.selected.is_empty() {
            self.selected.clear();
            return true;
        }
        false
    }

    /// Enter: finish a spline or end a line chain.
    pub fn enter(&mut self, cx: &mut SketchContext<'_>) {
        match self.tool {
            Tool::Spline => self.finish_spline(cx),
            Tool::Modify(m) => self.modify_enter(m, cx),
            _ => self.reset_input(),
        }
    }

    /// Status bar prompt for the current step.
    pub fn hint(&self) -> String {
        let n = self.placed.len();
        match self.tool {
            Tool::Select => {
                "Drag geometry to move it; double-click a dimension to edit it; Delete removes the selection".into()
            }
            Tool::Line if n == 0 => "Line: click the start point".into(),
            Tool::Line => "Line: click the next point (Esc or Enter ends the chain)".into(),
            Tool::Rectangle if n == 0 => "Rectangle: click the first corner".into(),
            Tool::Rectangle => "Rectangle: click the opposite corner".into(),
            Tool::Circle if n == 0 => "Circle: click the centre".into(),
            Tool::Circle => "Circle: click to set the diameter".into(),
            Tool::Arc if n == 0 => "Arc: click the start point".into(),
            Tool::Arc if n == 1 => "Arc: click the end point".into(),
            Tool::Arc => "Arc: click a point on the arc".into(),
            Tool::Spline if n < 2 => "Spline: click control points".into(),
            Tool::Spline => "Spline: click more points; Enter or double-click finishes".into(),
            Tool::Point => "Point: click to place a point".into(),
            Tool::Constrain(c) => format!(
                "{}: select {} of {}",
                c.name(),
                match self.picks.len() {
                    0 => "the first",
                    1 => "the second",
                    _ => "the last",
                },
                c.picks()
            ),
            Tool::Dimension if self.picks.is_empty() => {
                "Sketch Dimension: select a line, arc, circle or point".into()
            }
            Tool::Dimension => {
                "Sketch Dimension: select a second entity, or click empty space".into()
            }
            Tool::Modify(m) => self.modify_hint(m),
            Tool::Project => "Project: click a body edge or face".into(),
        }
    }

    fn data<'d>(&self, doc: &'d Document) -> Option<&'d SketchData> {
        match &doc.feature(self.feature)?.feature.kind {
            FeatureKind::Sketch(d) => Some(d),
            _ => None,
        }
    }

    fn shown<'r>(&'r self, regen: &'r Regeneration) -> Option<Shown<'r>> {
        let geometry = regen.sketches.get(&self.feature)?;
        let sketch = self.drag.as_ref().map_or(&geometry.sketch, |d| &d.sketch);
        Some(Shown {
            frame: geometry.frame,
            sketch,
            geometry,
        })
    }

    /// Handle one frame of viewport input and draw the sketch over the viewport.
    pub fn frame(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        clicked: bool,
        view: &View<'_>,
        cx: &mut SketchContext<'_>,
    ) {
        if self.data(cx.document).is_none() || !cx.regen.sketches.contains_key(&self.feature) {
            return;
        }
        let pos = response.hover_pos().or(response.interact_pointer_pos());
        self.cursor = pos.and_then(|p| {
            let frame = cx.regen.sketches.get(&self.feature)?.frame;
            view.on_plane(&frame, p)
        });
        self.hover = pos.and_then(|p| self.pick_at(cx, view, p));

        if self.tool == Tool::Select && !view.primary_navigates {
            self.drag_step(response, cx);
        }
        if clicked && let Some(p) = pos {
            self.click(ui, view, p, response.double_clicked(), cx);
        } else if response.double_clicked() && self.tool == Tool::Spline {
            self.finish_spline(cx);
        }
        draw::overlay(self, ui, view, cx);
        self.inputs_panel(ui, view, cx.document);
        if self.tool != Tool::Select || self.drag.is_some() {
            ui.ctx().request_repaint();
        }
    }

    /// What is under screen point `p`: a glyph or label, then a point, then a curve.
    fn pick_at(&self, cx: &SketchContext<'_>, view: &View<'_>, p: egui::Pos2) -> Option<Pick> {
        if let Some((pick, _)) = self.layout.iter().find(|(_, r)| r.contains(p)) {
            return Some(*pick);
        }
        let shown = self.shown(cx.regen)?;
        self.entity_at(&shown, view, p, &[]).map(Pick::Entity)
    }

    /// The point or curve under `p`, skipping `skip`.
    fn entity_at(
        &self,
        shown: &Shown<'_>,
        view: &View<'_>,
        p: egui::Pos2,
        skip: &[SketchEntityId],
    ) -> Option<SketchEntityId> {
        let mut best_point: Option<(f32, SketchEntityId)> = None;
        let mut best_curve: Option<(f32, SketchEntityId)> = None;
        for &id in shown.geometry.entities.keys() {
            if skip.contains(&id) {
                continue;
            }
            match shown.kind(id) {
                Some(EntityKind::Point { .. }) => {
                    let Some(s) = shown.point(id).and_then(|q| shown.screen(view, q)) else {
                        continue;
                    };
                    let d = s.distance(p);
                    if d <= PICK_RADIUS && best_point.is_none_or(|(b, _)| d < b) {
                        best_point = Some((d, id));
                    }
                }
                Some(_) => {
                    let pts: Vec<egui::Pos2> = shown
                        .polyline(id)
                        .into_iter()
                        .filter_map(|q| shown.screen(view, q))
                        .collect();
                    let d = polyline_distance(&pts, p);
                    if d <= PICK_RADIUS && best_curve.is_none_or(|(b, _)| d < b) {
                        best_curve = Some((d, id));
                    }
                }
                None => {}
            }
        }
        best_point.or(best_curve).map(|(_, id)| id)
    }

    /// Where a drawing click lands: on a point, on a curve, or free.
    fn snap(&self, cx: &SketchContext<'_>, view: &View<'_>, p: egui::Pos2) -> Option<Placed> {
        let shown = self.shown(cx.regen)?;
        let at = view.on_plane(&shown.frame, p)?;
        Some(match self.entity_at(&shown, view, p, &[]) {
            Some(id) if matches!(shown.kind(id), Some(EntityKind::Point { .. })) => Placed {
                at: shown.point(id).unwrap_or(at),
                snap: Snap::Point(id),
            },
            Some(id) => Placed {
                at: closest_on_polyline(&shown.polyline(id), at).unwrap_or(at),
                snap: Snap::Curve(id),
            },
            None => Placed {
                at,
                snap: Snap::None,
            },
        })
    }

    fn click(
        &mut self,
        ui: &egui::Ui,
        view: &View<'_>,
        p: egui::Pos2,
        double: bool,
        cx: &mut SketchContext<'_>,
    ) {
        match self.tool {
            Tool::Select => {
                let toggle = ui.input(|i| i.modifiers.shift || i.modifiers.command);
                let hit = self.pick_at(cx, view, p);
                if double && let Some(Pick::Dimension(index)) = hit {
                    self.start_dimension_edit(cx, index);
                    return;
                }
                match hit {
                    Some(h) if toggle => {
                        if !self.selected.remove(&h) {
                            self.selected.insert(h);
                        }
                    }
                    Some(h) => {
                        self.selected.clear();
                        self.selected.insert(h);
                    }
                    None if !toggle => self.selected.clear(),
                    None => {}
                }
            }
            Tool::Constrain(kind) => {
                let Some(shown) = self.shown(cx.regen) else {
                    return;
                };
                let Some(id) = self.entity_at(&shown, view, p, &self.picks) else {
                    return;
                };
                let is_line = matches!(shown.kind(id), Some(EntityKind::Line { .. }));
                self.picks.push(id);
                // A single line is enough for horizontal/vertical.
                let line_only =
                    kind == ConstraintTool::HorizontalVertical && self.picks.len() == 1 && is_line;
                if line_only || self.picks.len() >= kind.picks() {
                    let picks = std::mem::take(&mut self.picks);
                    self.apply_constraint(kind, &picks, cx);
                }
            }
            Tool::Dimension => {
                let Some(shown) = self.shown(cx.regen) else {
                    return;
                };
                let hit = self.entity_at(&shown, view, p, &self.picks);
                match (hit, self.picks.as_slice()) {
                    (Some(id), []) => match shown.kind(id) {
                        Some(EntityKind::Circle { .. } | EntityKind::Arc { .. }) => {
                            self.add_dimension(cx, &[id]);
                        }
                        _ => self.picks.push(id),
                    },
                    (Some(id), [first]) => {
                        let first = *first;
                        self.picks.clear();
                        self.add_dimension(cx, &[first, id]);
                    }
                    (None, [first]) => {
                        let first = *first;
                        self.picks.clear();
                        self.add_dimension(cx, &[first]);
                    }
                    _ => {}
                }
            }
            Tool::Modify(m) => self.modify_click(m, view, p, cx),
            // Body edges and faces come from the viewport's pick, through `project`.
            Tool::Project => {}
            _ => {
                let Some(placed) = self.snap(cx, view, p) else {
                    return;
                };
                self.place(placed, double, cx);
            }
        }
    }

    /// Add a point to a drawing tool, committing when the shape is complete.
    fn place(&mut self, mut placed: Placed, double: bool, cx: &mut SketchContext<'_>) {
        // A double-click arrives after its own click; ignore the repeated point.
        if double
            && self
                .placed
                .last()
                .is_some_and(|last| (last.at - placed.at).norm() < 1e-9)
        {
            if self.tool == Tool::Spline {
                self.finish_spline(cx);
            } else {
                self.reset_input();
            }
            return;
        }
        match self.tool {
            // Clicking an existing point adds nothing.
            Tool::Point if matches!(placed.snap, Snap::Point(_)) => {}
            Tool::Point => {
                self.commit(cx, "Point", |_, data| {
                    point_for(data, &placed);
                    Ok(())
                });
            }
            Tool::Line => {
                let Some(start) = self.placed.first().copied() else {
                    self.placed.push(placed);
                    return;
                };
                if (placed.at - start.at).norm() < 1e-6 {
                    return;
                }
                let axis = if placed.snap == Snap::None {
                    axis_snap(start.at, &mut placed.at)
                } else {
                    None
                };
                let closes = matches!(placed.snap, Snap::Point(_));
                let end = self.commit(cx, "Line", |_, data| {
                    let a = point_for(data, &start);
                    let b = point_for(data, &placed);
                    let line = data.add_curve(SketchCurve::Line { start: a, end: b });
                    match axis {
                        Some(Axis::Horizontal) => {
                            data.constraints.push(SketchConstraint::Horizontal(line));
                        }
                        Some(Axis::Vertical) => {
                            data.constraints.push(SketchConstraint::Vertical(line));
                        }
                        None => {}
                    }
                    Ok(b)
                });
                self.placed.clear();
                // Chain from the new end unless the line closed onto existing geometry.
                if let Some(end) = end
                    && !closes
                {
                    self.placed.push(Placed {
                        at: placed.at,
                        snap: Snap::Point(end),
                    });
                }
            }
            Tool::Rectangle => {
                let Some(a) = self.placed.first().copied() else {
                    self.placed.push(placed);
                    return;
                };
                let b = placed;
                let d = b.at - a.at;
                if d.x.abs() < 1e-6 || d.y.abs() < 1e-6 {
                    return;
                }
                self.placed.clear();
                self.commit(cx, "Rectangle", |_, data| {
                    let p0 = point_for(data, &a);
                    let p1 = data.add_point(b.at.x, a.at.y);
                    let p2 = point_for(data, &b);
                    let p3 = data.add_point(a.at.x, b.at.y);
                    let mut line = |s, e| data.add_curve(SketchCurve::Line { start: s, end: e });
                    let l = [line(p0, p1), line(p1, p2), line(p2, p3), line(p3, p0)];
                    data.constraints.extend([
                        SketchConstraint::Horizontal(l[0]),
                        SketchConstraint::Vertical(l[1]),
                        SketchConstraint::Horizontal(l[2]),
                        SketchConstraint::Vertical(l[3]),
                    ]);
                    Ok(())
                });
            }
            Tool::Circle => {
                let Some(c) = self.placed.first().copied() else {
                    self.placed.push(placed);
                    return;
                };
                let radius = (placed.at - c.at).norm();
                if radius < 1e-6 {
                    return;
                }
                self.placed.clear();
                self.commit(cx, "Circle", |_, data| {
                    let center = point_for(data, &c);
                    data.add_curve(SketchCurve::Circle { center, radius });
                    Ok(())
                });
            }
            Tool::Arc => {
                if self.placed.len() < 2 {
                    if self
                        .placed
                        .last()
                        .is_none_or(|last| (last.at - placed.at).norm() > 1e-6)
                    {
                        self.placed.push(placed);
                    }
                    return;
                }
                let (a, b) = (self.placed[0], self.placed[1]);
                let Some((center, ccw)) = arc_through(a.at, b.at, placed.at) else {
                    return;
                };
                self.placed.clear();
                let (start, end) = if ccw { (a, b) } else { (b, a) };
                self.commit(cx, "Arc", |_, data| {
                    let c = data.add_point(center.x, center.y);
                    let s = point_for(data, &start);
                    let e = point_for(data, &end);
                    data.add_curve(SketchCurve::Arc {
                        center: c,
                        start: s,
                        end: e,
                    });
                    Ok(())
                });
            }
            Tool::Spline => {
                if self
                    .placed
                    .last()
                    .is_none_or(|last| (last.at - placed.at).norm() > 1e-6)
                {
                    self.placed.push(placed);
                }
            }
            Tool::Select
            | Tool::Constrain(_)
            | Tool::Dimension
            | Tool::Modify(_)
            | Tool::Project => {}
        }
    }

    fn finish_spline(&mut self, cx: &mut SketchContext<'_>) {
        let placed = std::mem::take(&mut self.placed);
        if placed.len() < 2 {
            return;
        }
        let degree = (placed.len() as u32 - 1).min(3);
        self.commit(cx, "Spline", |_, data| {
            let control_points = placed.iter().map(|p| point_for(data, p)).collect();
            data.add_curve(SketchCurve::Spline {
                control_points,
                degree,
            });
            Ok(())
        });
    }

    /// Run an edit, reporting a refusal in the status bar.
    fn commit<T>(
        &mut self,
        cx: &mut SketchContext<'_>,
        label: &str,
        f: impl FnOnce(&mut Document, &mut SketchData) -> Result<T, String>,
    ) -> Option<T> {
        match edit_sketch(cx.document, cx.regen, self.feature, label, f) {
            Ok(v) => {
                self.seen_revision = cx.document.revision();
                Some(v)
            }
            Err(e) => {
                *cx.message = Some(e);
                None
            }
        }
    }

    fn apply_constraint(
        &mut self,
        kind: ConstraintTool,
        picks: &[SketchEntityId],
        cx: &mut SketchContext<'_>,
    ) {
        let Some(shown) = self.shown(cx.regen) else {
            return;
        };
        let is_point = |id| matches!(shown.kind(id), Some(EntityKind::Point { .. }));
        let is_line = |id| matches!(shown.kind(id), Some(EntityKind::Line { .. }));
        let is_round = |id| {
            matches!(
                shown.kind(id),
                Some(EntityKind::Circle { .. } | EntityKind::Arc { .. })
            )
        };
        use SketchConstraint as C;
        let constraint = match (kind, picks) {
            (ConstraintTool::Fix, &[a]) => {
                let data = self.data(cx.document);
                let fixed = data.is_some_and(|d| d.constraints.contains(&C::Fix(a)));
                let label = if fixed { "Unfix" } else { "Fix" };
                self.commit(cx, label, |_, d| {
                    if fixed {
                        d.constraints.retain(|c| *c != C::Fix(a));
                    } else {
                        d.constraints.push(C::Fix(a));
                    }
                    Ok(())
                });
                return;
            }
            (ConstraintTool::HorizontalVertical, &[l]) if is_line(l) => {
                let (Some(EntityKind::Line { start, end }), true) = (shown.kind(l), true) else {
                    return;
                };
                let (Some(a), Some(b)) = (shown.sketch.point(*start), shown.sketch.point(*end))
                else {
                    return;
                };
                let d = b - a;
                if d.x.abs() >= d.y.abs() {
                    C::Horizontal(l)
                } else {
                    C::Vertical(l)
                }
            }
            (ConstraintTool::HorizontalVertical, &[a, b]) if is_point(a) && is_point(b) => {
                let (Some(pa), Some(pb)) = (shown.point(a), shown.point(b)) else {
                    return;
                };
                let d = pb - pa;
                if d.x.abs() >= d.y.abs() {
                    C::HorizontalPoints(a, b)
                } else {
                    C::VerticalPoints(a, b)
                }
            }
            (ConstraintTool::Coincident, &[a, b]) if is_point(a) => C::Coincident(a, b),
            (ConstraintTool::Coincident, &[a, b]) if is_point(b) => C::Coincident(b, a),
            (ConstraintTool::Collinear, &[a, b]) if is_line(a) && is_line(b) => C::Collinear(a, b),
            (ConstraintTool::Parallel, &[a, b]) if is_line(a) && is_line(b) => C::Parallel(a, b),
            (ConstraintTool::Perpendicular, &[a, b]) if is_line(a) && is_line(b) => {
                C::Perpendicular(a, b)
            }
            (ConstraintTool::Concentric, &[a, b]) if is_round(a) && is_round(b) => {
                C::Concentric(a, b)
            }
            (ConstraintTool::Tangent, &[a, b]) if !is_point(a) && !is_point(b) => C::Tangent(a, b),
            (ConstraintTool::Equal, &[a, b])
                if (is_line(a) && is_line(b)) || (is_round(a) && is_round(b)) =>
            {
                C::Equal(a, b)
            }
            (ConstraintTool::Midpoint, &[p, l]) if is_point(p) && is_line(l) => {
                C::Midpoint { point: p, line: l }
            }
            (ConstraintTool::Midpoint, &[l, p]) if is_point(p) && is_line(l) => {
                C::Midpoint { point: p, line: l }
            }
            (ConstraintTool::Symmetric, &[a, b, l]) if is_line(l) => C::Symmetric { a, b, line: l },
            _ => {
                *cx.message = Some(format!("{} does not apply to that selection", kind.name()));
                return;
            }
        };
        self.commit(cx, kind.name(), |_, d| {
            d.constraints.push(constraint);
            Ok(())
        });
    }

    /// Add a driving dimension at the geometry's current size and open its value box.
    fn add_dimension(&mut self, cx: &mut SketchContext<'_>, picks: &[SketchEntityId]) {
        let Some(shown) = self.shown(cx.regen) else {
            return;
        };
        let Some((kind, value)) = measure(&shown, picks) else {
            *cx.message = Some("Sketch Dimension does not apply to that selection".into());
            return;
        };
        let expression = if kind.is_angle() {
            angle_expression(value)
        } else {
            length_expression(value)
        };
        let index = self.commit(cx, "Sketch Dimension", |doc, d| {
            let param = if kind.is_angle() {
                doc.angle(&expression)
            } else {
                doc.length(&expression)
            }
            .map_err(|e| e.to_string())?;
            d.dimensions.push(SketchDimension { kind, param });
            Ok(d.dimensions.len() - 1)
        });
        if let Some(index) = index {
            self.start_dimension_edit_with(cx.document, index, None);
        }
    }

    fn start_dimension_edit(&mut self, cx: &SketchContext<'_>, index: usize) {
        self.start_dimension_edit_with(cx.document, index, None);
    }

    fn start_dimension_edit_with(&mut self, doc: &Document, index: usize, text: Option<String>) {
        let Some(dim) = self.data(doc).and_then(|d| d.dimensions.get(index)) else {
            return;
        };
        let text = text.unwrap_or_else(|| {
            doc.parameters()
                .get(dim.param)
                .map(|p| p.expression.clone())
                .unwrap_or_default()
        });
        self.editing = Some(DimEdit {
            index,
            text,
            focus: true,
        });
    }

    /// Apply a typed dimension value.
    fn set_dimension(&mut self, cx: &mut SketchContext<'_>, index: usize, text: &str) -> bool {
        let Some(param) = self
            .data(cx.document)
            .and_then(|d| d.dimensions.get(index))
            .map(|d| d.param)
        else {
            return true;
        };
        let unchanged = cx
            .document
            .parameters()
            .get(param)
            .is_some_and(|p| p.expression == text.trim());
        if unchanged {
            return true;
        }
        self.commit(cx, "Edit dimension", |doc, _| {
            doc.set_parameter_expression(param, text.trim())
                .map_err(|e| e.to_string())
        })
        .is_some()
    }

    /// Delete the selected entities, constraints and dimensions.
    pub fn delete_selected(&mut self, cx: &mut SketchContext<'_>) -> bool {
        if self.selected.is_empty() {
            return false;
        }
        let picks = std::mem::take(&mut self.selected);
        let kept = picks.clone();
        let done = self.commit(cx, "Delete", |_, d| {
            let mut constraints: Vec<usize> = Vec::new();
            let mut dimensions: Vec<usize> = Vec::new();
            let mut entities = Vec::new();
            for p in &picks {
                match *p {
                    Pick::Entity(e) if e != SketchData::ORIGIN => entities.push(e),
                    Pick::Constraint(i) => constraints.push(i),
                    Pick::Dimension(i) => dimensions.push(i),
                    Pick::Entity(_) => {}
                }
            }
            // Indices first, highest first, then entities (which renumber the lists).
            for i in constraints.into_iter().rev() {
                if i < d.constraints.len() {
                    d.constraints.remove(i);
                }
            }
            for i in dimensions.into_iter().rev() {
                if i < d.dimensions.len() {
                    d.dimensions.remove(i);
                }
            }
            d.remove(&entities);
            Ok(())
        });
        // Refused: keep the selection so the user can adjust it.
        if done.is_none() {
            self.selected = kept;
        }
        true
    }

    /// Toggle the selected curves between normal and construction geometry.
    pub fn toggle_construction(&mut self, cx: &mut SketchContext<'_>) -> bool {
        let curves: Vec<SketchEntityId> = self
            .selected
            .iter()
            .filter_map(|p| match p {
                Pick::Entity(e) => Some(*e),
                _ => None,
            })
            .filter(|e| {
                self.data(cx.document)
                    .is_some_and(|d| d.curve(*e).is_some())
            })
            .collect();
        if curves.is_empty() {
            return false;
        }
        self.commit(cx, "Normal/Construction", |_, d| {
            let make = !curves.iter().all(|c| d.is_construction(*c));
            for c in &curves {
                d.set_construction(*c, make);
            }
            Ok(())
        });
        true
    }

    /// Start, continue and finish a drag of the hovered geometry.
    fn drag_step(&mut self, response: &egui::Response, cx: &mut SketchContext<'_>) {
        if response.drag_started_by(egui::PointerButton::Primary)
            && let (Some(Pick::Entity(id)), Some(start)) = (self.hover, self.cursor)
            && let Some(geometry) = cx.regen.sketches.get(&self.feature)
            && geometry.report.status == SolveStatus::Solved
        {
            let points = self
                .data(cx.document)
                .map(|d| defining_points(d, id))
                .unwrap_or_default();
            let grabbed: Vec<(EntityId, Point2)> = points
                .into_iter()
                .filter(|p| *p != SketchData::ORIGIN)
                .filter_map(|p| {
                    let e = *geometry.entities.get(&p)?;
                    Some((e, geometry.sketch.point(e)?))
                })
                .collect();
            if !grabbed.is_empty() {
                self.drag = Some(Drag {
                    sketch: geometry.sketch.clone(),
                    grabbed,
                    start,
                    moved: false,
                });
            }
        }
        let Some(drag) = &mut self.drag else {
            return;
        };
        if response.dragged_by(egui::PointerButton::Primary) {
            if let Some(at) = self.cursor {
                let delta = at - drag.start;
                let targets: Vec<(EntityId, Point2)> =
                    drag.grabbed.iter().map(|(e, p)| (*e, p + delta)).collect();
                let mut next = drag.sketch.clone();
                let report = Solver::default().solve(&mut next, &SolveRequest::drag(&targets));
                if report.status == SolveStatus::Solved {
                    drag.sketch = next;
                    drag.moved |= delta.norm() > 0.0;
                }
            }
            return;
        }
        // Released.
        let drag = self.drag.take().expect("checked above");
        if !drag.moved {
            return;
        }
        let Some(geometry) = cx.regen.sketches.get(&self.feature) else {
            return;
        };
        let moved: Vec<(SketchEntityId, Point2, Option<f64>)> = geometry
            .entities
            .iter()
            .filter_map(|(&id, &e)| {
                let entity = drag.sketch.entity(e)?;
                match &entity.kind {
                    EntityKind::Point { .. } => Some((id, drag.sketch.point(e)?, None)),
                    EntityKind::Circle { radius, .. } => {
                        Some((id, Point2::origin(), Some(*radius)))
                    }
                    _ => None,
                }
            })
            .collect();
        self.commit(cx, "Drag", |_, d| {
            for (id, p, radius) in &moved {
                match radius {
                    None => {
                        d.set_point(*id, [p.x, p.y]);
                    }
                    Some(r) => {
                        if let Some(SketchEntity::Curve {
                            curve: SketchCurve::Circle { radius, .. },
                            ..
                        }) = d.entities.get_mut(id)
                        {
                            *radius = *r;
                        }
                    }
                }
            }
            Ok(())
        });
    }
}

/// The point entity for a placed point: the snapped point itself, or a new point (on
/// the snapped curve, if any).
fn point_for(data: &mut SketchData, placed: &Placed) -> SketchEntityId {
    match placed.snap {
        Snap::Point(id) => id,
        Snap::Curve(curve) => {
            let p = data.add_point(placed.at.x, placed.at.y);
            data.constraints
                .push(SketchConstraint::Coincident(p, curve));
            p
        }
        Snap::None => data.add_point(placed.at.x, placed.at.y),
    }
}

/// The points a drag of `id` moves.
fn defining_points(data: &SketchData, id: SketchEntityId) -> Vec<SketchEntityId> {
    match data.curve(id) {
        Some(curve) => curve.points(),
        None => vec![id],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    Horizontal,
    Vertical,
}

/// Snap a line end to horizontal or vertical when it is within a few degrees.
fn axis_snap(start: Point2, end: &mut Point2) -> Option<Axis> {
    const TOLERANCE: f64 = 0.06; // ~3.5°
    let d = *end - start;
    let len = d.norm();
    if len < 1e-9 {
        return None;
    }
    if (d.y / len).abs() < TOLERANCE {
        end.y = start.y;
        Some(Axis::Horizontal)
    } else if (d.x / len).abs() < TOLERANCE {
        end.x = start.x;
        Some(Axis::Vertical)
    } else {
        None
    }
}

/// The circle through `a`, `b` and `through`: its centre, and whether the
/// counter-clockwise arc from `a` to `b` passes `through`.
fn arc_through(a: Point2, b: Point2, through: Point2) -> Option<(Point2, bool)> {
    let (ax, ay, bx, by, cx, cy) = (a.x, a.y, b.x, b.y, through.x, through.y);
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    let scale = (b - a).norm().max((through - a).norm()).max(1e-9);
    if d.abs() < 1e-9 * scale * scale {
        return None;
    }
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    let center = Point2::new(
        (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d,
        (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d,
    );
    let angle = |p: Point2| (p.y - center.y).atan2(p.x - center.x);
    let ccw_from_a = |p: Point2| (angle(p) - angle(a)).rem_euclid(std::f64::consts::TAU);
    Some((center, ccw_from_a(through) < ccw_from_a(b)))
}

/// What a dimension on `picks` measures, and its current value (mm or radians).
fn measure(shown: &Shown<'_>, picks: &[SketchEntityId]) -> Option<(DimensionKind, f64)> {
    let line = |id: SketchEntityId| match shown.kind(id) {
        Some(EntityKind::Line { start, end }) => {
            Some((shown.sketch.point(*start)?, shown.sketch.point(*end)?))
        }
        _ => None,
    };
    let point = |id: SketchEntityId| match shown.kind(id) {
        Some(EntityKind::Point { .. }) => shown.point(id),
        _ => None,
    };
    match *picks {
        [id] => match shown.kind(id)? {
            EntityKind::Line { .. } => {
                let (a, b) = line(id)?;
                Some((DimensionKind::Length(id), (b - a).norm()))
            }
            EntityKind::Circle { radius, .. } => Some((DimensionKind::Diameter(id), 2.0 * radius)),
            EntityKind::Arc { center, start, .. } => {
                let r = (shown.sketch.point(*start)? - shown.sketch.point(*center)?).norm();
                Some((DimensionKind::Radius(id), r))
            }
            _ => None,
        },
        [a, b] => {
            if let (Some(pa), Some(pb)) = (point(a), point(b)) {
                return Some((DimensionKind::Distance(a, b), (pb - pa).norm()));
            }
            if let (Some((a0, a1)), Some((b0, b1))) = (line(a), line(b)) {
                let (u, v) = (a1 - a0, b1 - b0);
                let angle = u.angle(&v);
                if angle < 1e-6 || (std::f64::consts::PI - angle) < 1e-6 {
                    // Parallel lines: their distance.
                    let n = Vector2::new(-u.y, u.x).normalize();
                    return Some((
                        DimensionKind::Distance(b0_point(shown, b)?, a),
                        (b0 - a0).dot(&n).abs(),
                    ));
                }
                return Some((DimensionKind::Angle(a, b), angle));
            }
            let (p, l) = match (point(a), point(b)) {
                (Some(_), None) => (a, b),
                (None, Some(_)) => (b, a),
                _ => return None,
            };
            let q = point(p)?;
            let (l0, l1) = line(l)?;
            let u = (l1 - l0).normalize();
            let n = Vector2::new(-u.y, u.x);
            Some((DimensionKind::Distance(p, l), (q - l0).dot(&n).abs()))
        }
        _ => None,
    }
}

/// The document id of the start point of line `id`.
fn b0_point(shown: &Shown<'_>, id: SketchEntityId) -> Option<SketchEntityId> {
    let Some(EntityKind::Line { start, .. }) = shown.kind(id) else {
        return None;
    };
    shown.geometry.document_id(*start)
}

/// Triangulate a region given as closed polylines (outer loop and holes, even-odd).
pub fn triangulate(loops: &[Vec<Point2>]) -> Vec<[Point2; 3]> {
    use spade::{ConstrainedDelaunayTriangulation, Point2 as SP, Triangulation};
    let mut cdt: ConstrainedDelaunayTriangulation<SP<f64>> =
        ConstrainedDelaunayTriangulation::new();
    for l in loops {
        let handles: Vec<_> = l
            .iter()
            .filter_map(|p| cdt.insert(SP::new(p.x, p.y)).ok())
            .collect();
        for w in 0..handles.len() {
            let (a, b) = (handles[w], handles[(w + 1) % handles.len()]);
            if a != b && cdt.can_add_constraint(a, b) {
                cdt.add_constraint(a, b);
            }
        }
    }
    let inside = |p: Point2| loops.iter().filter(|l| crossing(l, p)).count() % 2 == 1;
    cdt.inner_faces()
        .map(|face| {
            face.vertices().map(|v| {
                let p = v.position();
                Point2::new(p.x, p.y)
            })
        })
        .filter(|v| {
            inside(Point2::new(
                (v[0].x + v[1].x + v[2].x) / 3.0,
                (v[0].y + v[1].y + v[2].y) / 3.0,
            ))
        })
        .collect()
}

/// Whether a ray from `p` towards +x crosses the closed polyline an odd number of times.
fn crossing(poly: &[Point2], p: Point2) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
            if x > p.x {
                inside = !inside;
            }
        }
    }
    inside
}

/// Distance from `p` to a screen polyline.
fn polyline_distance(pts: &[egui::Pos2], p: egui::Pos2) -> f32 {
    pts.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let ab = b - a;
            let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
            (a + ab * t).distance(p)
        })
        .fold(f32::INFINITY, f32::min)
}

/// The point of a sketch polyline closest to `p`.
fn closest_on_polyline(pts: &[Point2], p: Point2) -> Option<Point2> {
    pts.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let ab = b - a;
            let t = ((p - a).dot(&ab) / ab.norm_squared().max(1e-18)).clamp(0.0, 1.0);
            a + ab * t
        })
        .min_by(|x, y| (x - p).norm().total_cmp(&(y - p).norm()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use c360_kernel::RustKernel;
    use c360_model::naming::OriginPlane;
    use c360_model::{Feature, PlaneRef, regenerate};

    /// An empty sketch on XY with a session open on it.
    struct Fixture {
        doc: Document,
        regen: Regeneration,
        session: SketchSession,
        message: Option<String>,
    }

    impl Fixture {
        fn new() -> Self {
            let mut doc = Document::new();
            let plane = PlaneRef::Origin {
                component: doc.root_component(),
                plane: OriginPlane::XY,
            };
            let id = doc
                .add_feature(Feature {
                    name: String::new(),
                    component: doc.root_component(),
                    kind: FeatureKind::Sketch(SketchData::new(plane)),
                })
                .unwrap();
            let regen = regenerate(&doc, &RustKernel);
            Self {
                doc,
                regen,
                session: SketchSession::new(id),
                message: None,
            }
        }

        fn step<T>(
            &mut self,
            f: impl FnOnce(&mut SketchSession, &mut SketchContext<'_>) -> T,
        ) -> T {
            let out = f(
                &mut self.session,
                &mut SketchContext {
                    document: &mut self.doc,
                    regen: &self.regen,
                    message: &mut self.message,
                },
            );
            self.regen = regenerate(&self.doc, &RustKernel);
            out
        }

        fn click(&mut self, tool: Tool, placed: Placed) {
            if self.session.tool != tool {
                self.session.set_tool(tool);
            }
            self.step(|s, cx| s.place(placed, false, cx));
        }

        fn data(&self) -> &SketchData {
            self.session.data(&self.doc).unwrap()
        }

        fn geometry(&self) -> &SketchGeometry {
            &self.regen.sketches[&self.session.feature]
        }

        fn curves(&self) -> usize {
            self.data()
                .entities
                .values()
                .filter(|e| matches!(e, SketchEntity::Curve { .. }))
                .count()
        }
    }

    fn free(x: f64, y: f64) -> Placed {
        Placed {
            at: Point2::new(x, y),
            snap: Snap::None,
        }
    }

    fn on(id: SketchEntityId, x: f64, y: f64) -> Placed {
        Placed {
            at: Point2::new(x, y),
            snap: Snap::Point(id),
        }
    }

    #[test]
    fn a_rectangle_is_four_lines_with_horizontal_and_vertical_constraints() {
        let mut f = Fixture::new();
        f.click(Tool::Rectangle, free(0.0, 0.0));
        f.click(Tool::Rectangle, free(40.0, 20.0));
        assert_eq!(f.curves(), 4);
        assert_eq!(f.data().constraints.len(), 4);
        assert_eq!(f.geometry().regions.len(), 1);
        assert_eq!(
            f.geometry().report.dof,
            Some(4),
            "position and size are free"
        );
        assert_eq!(f.doc.history().undo_label(), Some("Rectangle"));
    }

    #[test]
    fn line_chains_share_points_and_close_onto_their_start() {
        let mut f = Fixture::new();
        f.click(Tool::Line, free(0.0, 0.0));
        f.click(Tool::Line, free(30.0, 0.5)); // snaps horizontal
        f.click(Tool::Line, free(30.0, 20.0)); // vertical
        let start = f
            .data()
            .entities
            .iter()
            .find_map(|(id, e)| match e {
                SketchEntity::Point { position } if *position == [0.0, 0.0] => Some(*id),
                _ => None,
            })
            .unwrap();
        f.click(Tool::Line, on(start, 0.0, 0.0));
        assert_eq!(f.curves(), 3);
        let points = f.data().entities.len() - f.curves();
        assert_eq!(points, 3, "corners are shared");
        assert!(f.session.placed.is_empty(), "closing ends the chain");
        assert_eq!(f.geometry().regions.len(), 1);
        let horizontal = f
            .data()
            .constraints
            .iter()
            .filter(|c| matches!(c, SketchConstraint::Horizontal(_)))
            .count();
        assert_eq!(horizontal, 1);
    }

    #[test]
    fn dimensions_drive_geometry_and_undo_restores_it() {
        let mut f = Fixture::new();
        f.click(Tool::Line, free(0.0, 0.0));
        f.click(Tool::Line, free(30.0, 10.0));
        let line = *f
            .data()
            .entities
            .iter()
            .find(|(_, e)| matches!(e, SketchEntity::Curve { .. }))
            .unwrap()
            .0;
        f.step(|s, cx| s.add_dimension(cx, &[line]));
        assert!(f.session.is_typing(), "the value box opens");
        assert_eq!(f.data().dimensions.len(), 1);
        let length = |f: &Fixture| {
            let poly = f.geometry().curve_polyline(line);
            (poly[poly.len() - 1] - poly[0]).norm()
        };
        assert!(
            (length(&f) - 10f64.hypot(30.0)).abs() < 1e-3,
            "measured as drawn"
        );
        assert!(f.step(|s, cx| s.set_dimension(cx, 0, "50 mm")));
        assert!((length(&f) - 50.0).abs() < 1e-6);
        f.doc.undo().unwrap();
        f.regen = regenerate(&f.doc, &RustKernel);
        assert!((length(&f) - 10f64.hypot(30.0)).abs() < 1e-3);
    }

    #[test]
    fn over_constraining_is_refused_and_named() {
        let mut f = Fixture::new();
        f.click(Tool::Rectangle, free(0.0, 0.0));
        f.click(Tool::Rectangle, free(40.0, 20.0));
        let lines: Vec<SketchEntityId> = f
            .data()
            .entities
            .iter()
            .filter(|(_, e)| matches!(e, SketchEntity::Curve { .. }))
            .map(|(id, _)| *id)
            .collect();
        let revision = f.doc.revision();
        // The top and bottom are already parallel (both horizontal).
        f.step(|s, cx| s.apply_constraint(ConstraintTool::Parallel, &[lines[0], lines[2]], cx));
        assert_eq!(f.doc.revision(), revision + 1, "rolled back");
        let message = f.message.take().unwrap();
        assert!(message.contains("over-constrain"), "{message}");
        assert_eq!(f.data().constraints.len(), 4);
    }

    #[test]
    fn deleting_a_line_takes_its_constraints_and_unshared_points() {
        let mut f = Fixture::new();
        f.click(Tool::Rectangle, free(0.0, 0.0));
        f.click(Tool::Rectangle, free(40.0, 20.0));
        let first = *f
            .data()
            .entities
            .iter()
            .find(|(_, e)| matches!(e, SketchEntity::Curve { .. }))
            .unwrap()
            .0;
        f.session.selected.insert(Pick::Entity(first));
        assert!(f.step(|s, cx| s.delete_selected(cx)));
        assert_eq!(f.curves(), 3);
        assert_eq!(f.data().constraints.len(), 3);
        assert_eq!(
            f.data().entities.len() - f.curves(),
            4,
            "corners stay: other lines use them"
        );
        assert!(f.geometry().regions.is_empty(), "no longer closed");
    }

    #[test]
    fn coincident_to_the_origin_and_fix_toggle() {
        let mut f = Fixture::new();
        f.click(Tool::Point, free(5.0, 5.0));
        f.click(Tool::Point, free(-5.0, 8.0));
        let ids: Vec<SketchEntityId> = f.data().entities.keys().copied().collect();
        f.step(|s, cx| {
            s.apply_constraint(
                ConstraintTool::Coincident,
                &[ids[0], SketchData::ORIGIN],
                cx,
            );
        });
        assert!(f.geometry().point(ids[0]).unwrap().coords.norm() < 1e-9);
        assert_eq!(
            f.geometry().report.dof,
            Some(2),
            "only the second point moves"
        );
        f.step(|s, cx| s.apply_constraint(ConstraintTool::Fix, &[ids[1]], cx));
        assert!(
            f.data()
                .constraints
                .contains(&SketchConstraint::Fix(ids[1]))
        );
        assert_eq!(f.geometry().report.dof, Some(0));
        f.step(|s, cx| s.apply_constraint(ConstraintTool::Fix, &[ids[1]], cx));
        assert!(
            !f.data()
                .constraints
                .contains(&SketchConstraint::Fix(ids[1]))
        );
        assert_eq!(f.geometry().report.dof, Some(2));
    }

    #[test]
    fn splines_and_three_point_arcs() {
        let mut f = Fixture::new();
        f.session.set_tool(Tool::Spline);
        for (x, y) in [(0.0, 0.0), (10.0, 10.0), (20.0, 0.0), (30.0, 10.0)] {
            f.step(|s, cx| s.place(free(x, y), false, cx));
        }
        f.step(|s, cx| s.enter(cx));
        assert!(matches!(
            f.data()
                .entities
                .values()
                .find(|e| matches!(e, SketchEntity::Curve { .. })),
            Some(SketchEntity::Curve {
                curve: SketchCurve::Spline { degree: 3, .. },
                ..
            })
        ));
        f.click(Tool::Arc, free(10.0, -20.0));
        f.click(Tool::Arc, free(-10.0, -20.0));
        f.click(Tool::Arc, free(0.0, -30.0)); // below: clockwise from the first click
        let arc = f
            .data()
            .entities
            .values()
            .find_map(|e| match e {
                SketchEntity::Curve {
                    curve: SketchCurve::Arc { center, start, .. },
                    ..
                } => Some((*center, *start)),
                _ => None,
            })
            .unwrap();
        let c = f.data().point(arc.0).unwrap();
        let s = f.data().point(arc.1).unwrap();
        assert!((c - Point2::new(0.0, -20.0)).norm() < 1e-9);
        assert!(
            (s - Point2::new(-10.0, -20.0)).norm() < 1e-9,
            "starts at the second click"
        );
    }

    #[test]
    fn arcs_run_counter_clockwise_through_the_third_point() {
        let a = Point2::new(10.0, 0.0);
        let b = Point2::new(-10.0, 0.0);
        let (c, ccw) = arc_through(a, b, Point2::new(0.0, 10.0)).unwrap();
        assert!((c - Point2::origin()).norm() < 1e-9);
        assert!(ccw, "the upper half runs a→b counter-clockwise");
        let (_, ccw) = arc_through(a, b, Point2::new(0.0, -10.0)).unwrap();
        assert!(!ccw);
        assert!(arc_through(a, b, Point2::origin()).is_none(), "collinear");
    }

    #[test]
    fn near_axis_lines_snap() {
        let mut end = Point2::new(30.0, 1.0);
        assert_eq!(
            axis_snap(Point2::origin(), &mut end),
            Some(Axis::Horizontal)
        );
        assert_eq!(end.y, 0.0);
        let mut end = Point2::new(30.0, 10.0);
        assert_eq!(axis_snap(Point2::origin(), &mut end), None);
    }

    #[test]
    fn every_tool_command_round_trips() {
        for id in [
            "line",
            "rectangle",
            "circle",
            "arc",
            "spline",
            "sketch_point",
            "sketch_dimension",
            "sketch_project",
            "constraint_coincident",
            "constraint_horizontal_vertical",
            "constraint_symmetric",
            "constraint_fix",
            "sketch_trim",
            "sketch_extend",
            "sketch_break",
            "sketch_fillet",
            "sketch_chamfer",
            "sketch_offset",
            "sketch_mirror",
            "sketch_rectangular_pattern",
            "sketch_circular_pattern",
        ] {
            let tool = Tool::for_command(id).unwrap();
            assert_eq!(tool.command_id(), Some(id));
            assert!(
                crate::command::registry::find(id).is_some(),
                "{id} is registered"
            );
        }
    }

    // ------------------------------------------------------------ Modify tools

    impl Fixture {
        /// Add geometry to the stored sketch directly.
        fn setup(&mut self, f: impl FnOnce(&mut SketchData)) {
            self.step(|s, cx| {
                s.commit(cx, "Setup", |_, d| {
                    f(d);
                    Ok(())
                })
            })
            .expect("setup solves");
        }

        /// The point at, or else the curve through, `(x, y)`.
        fn near(&self, x: f64, y: f64) -> SketchEntityId {
            use c360_geometry::Curve2 as _;
            let g = self.geometry();
            let p = Point2::new(x, y);
            let point = g
                .entities
                .iter()
                .find(|(_, e)| g.sketch.point(**e).is_some_and(|q| (q - p).norm() < 1e-6));
            let curve = || {
                g.entities.iter().find(|(_, e)| {
                    g.sketch
                        .curve(**e)
                        .is_some_and(|c| c.project(&p).distance < 1e-6)
                })
            };
            *point.or_else(curve).expect("something at that point").0
        }

        /// A Modify tool click at `(x, y)` on `entity`.
        fn modify(&mut self, tool: ModifyTool, entity: Option<SketchEntityId>, x: f64, y: f64) {
            if self.session.tool != Tool::Modify(tool) {
                self.session.set_tool(Tool::Modify(tool));
            }
            self.step(|s, cx| {
                let at = Point2::new(x, y);
                let hit = s.hit(cx.regen, entity, at, at);
                s.modify_at(tool, hit, cx);
            });
        }

        /// The solved position of the point at document id `id`.
        fn at(&self, id: SketchEntityId) -> Point2 {
            let g = self.geometry();
            g.sketch.point(g.entities[&id]).unwrap()
        }

        fn has_point(&self, x: f64, y: f64) -> bool {
            let g = self.geometry();
            g.entities.values().any(|e| {
                g.sketch
                    .point(*e)
                    .is_some_and(|q| (q - Point2::new(x, y)).norm() < 1e-6)
            })
        }
    }

    #[test]
    fn trim_removes_the_piece_up_to_the_crossing() {
        let mut f = Fixture::new();
        f.setup(|d| {
            d.add_line([-10.0, 0.0], [10.0, 0.0]);
            d.add_line([0.0, -10.0], [0.0, 10.0]);
        });
        let horizontal = f.near(5.0, 0.0);
        f.modify(ModifyTool::Trim, Some(horizontal), 5.0, 0.0);
        assert_eq!(f.message, None);
        assert_eq!(f.curves(), 2);
        assert!(f.has_point(0.0, 0.0), "the line now ends at the crossing");
        assert!(!f.has_point(10.0, 0.0));
        f.doc.undo().unwrap();
        f.regen = regenerate(&f.doc, &RustKernel);
        assert!(f.has_point(10.0, 0.0), "undo brings the piece back");
    }

    #[test]
    fn break_and_extend() {
        let mut f = Fixture::new();
        f.setup(|d| {
            d.add_line([-10.0, 0.0], [10.0, 0.0]);
            d.add_line([0.0, -10.0], [0.0, 10.0]);
            d.add_line([20.0, -5.0], [20.0, 5.0]);
        });
        let horizontal = f.near(5.0, 0.0);
        f.modify(ModifyTool::Break, Some(horizontal), 5.0, 0.0);
        assert_eq!(f.curves(), 4, "the line is two lines now");
        let right = f.near(5.0, 0.0);
        f.modify(ModifyTool::Extend, Some(right), 9.0, 0.0);
        assert_eq!(f.message, None);
        assert!(f.has_point(20.0, 0.0), "extended to the line at x = 20");
    }

    #[test]
    fn fillet_a_corner_point_adds_an_arc_and_a_radius_dimension() {
        let mut f = Fixture::new();
        f.setup(|d| {
            d.add_rectangle([0.0, 0.0], [20.0, 10.0]);
        });
        let dims = f.data().dimensions.len();
        f.session.set_tool(Tool::Modify(ModifyTool::Fillet));
        f.session.inputs[0].text = "3 mm".into();
        let corner = f.near(20.0, 10.0);
        f.modify(ModifyTool::Fillet, Some(corner), 20.0, 10.0);
        assert_eq!(f.message, None);
        assert_eq!(f.curves(), 5);
        assert_eq!(f.data().dimensions.len(), dims + 1);
        let d = f.data().dimensions.last().unwrap();
        assert!((f.doc.parameter_value(d.param).unwrap() - 3.0).abs() < 1e-9);
        assert!(f.has_point(17.0, 10.0) && f.has_point(20.0, 7.0));
    }

    #[test]
    fn chamfer_two_picked_lines() {
        let mut f = Fixture::new();
        f.setup(|d| {
            d.add_rectangle([0.0, 0.0], [20.0, 10.0]);
        });
        let (top, right) = (f.near(10.0, 10.0), f.near(20.0, 5.0));
        f.modify(ModifyTool::Chamfer, Some(top), 10.0, 10.0);
        assert_eq!(f.curves(), 4, "waits for the second line");
        f.modify(ModifyTool::Chamfer, Some(right), 20.0, 5.0);
        assert_eq!(f.message, None);
        assert_eq!(f.curves(), 5);
        assert!(f.has_point(18.0, 10.0) && f.has_point(20.0, 8.0));
    }

    #[test]
    fn offset_picks_the_chain_and_goes_to_the_clicked_side() {
        let mut f = Fixture::new();
        f.setup(|d| {
            d.add_rectangle([0.0, 0.0], [20.0, 10.0]);
        });
        let side = f.near(20.0, 5.0);
        f.modify(ModifyTool::Offset, Some(side), 20.0, 5.0);
        assert_eq!(f.session.picks.len(), 4, "the whole loop is picked");
        f.modify(ModifyTool::Offset, None, 25.0, 5.0);
        assert_eq!(f.message, None);
        assert_eq!(f.curves(), 8);
        assert!(f.has_point(22.0, 12.0), "outside, 2 mm away");

        let inner = f.near(10.0, 0.0);
        f.modify(ModifyTool::Offset, Some(inner), 10.0, 0.0);
        f.modify(ModifyTool::Offset, None, 10.0, 5.0);
        assert!(f.has_point(2.0, 2.0), "a click inside offsets inward");
    }

    #[test]
    fn mirror_patterns_use_picked_objects() {
        let mut f = Fixture::new();
        f.setup(|d| {
            d.add_line([1.0, 1.0], [5.0, 3.0]);
            d.add_line([0.0, -10.0], [0.0, 10.0]);
            d.add_circle([10.0, 0.0], 1.0);
        });
        let (slanted, axis) = (f.near(3.0, 2.0), f.near(0.0, 5.0));
        f.modify(ModifyTool::Mirror, Some(slanted), 3.0, 2.0);
        f.step(|s, cx| s.enter(cx));
        f.modify(ModifyTool::Mirror, Some(axis), 0.0, 5.0);
        assert_eq!(f.message, None);
        assert_eq!(f.curves(), 4);
        assert!(f.has_point(-5.0, 3.0));

        let circle = f.near(11.0, 0.0);
        f.modify(ModifyTool::RectangularPattern, Some(circle), 11.0, 0.0);
        f.step(|s, cx| s.enter(cx));
        assert_eq!(f.message, None);
        assert_eq!(f.curves(), 6, "three circles along X");
        assert!(f.has_point(30.0, 0.0));

        f.modify(ModifyTool::CircularPattern, Some(circle), 11.0, 0.0);
        f.step(|s, cx| s.enter(cx));
        f.modify(
            ModifyTool::CircularPattern,
            Some(SketchData::ORIGIN),
            0.0,
            0.0,
        );
        assert_eq!(f.message, None);
        assert_eq!(f.curves(), 11, "five more around the origin");
        assert!(f.has_point(-10.0, 0.0));
    }

    #[test]
    fn a_selection_made_first_is_what_mirror_copies() {
        let mut f = Fixture::new();
        f.setup(|d| {
            d.add_line([1.0, 1.0], [5.0, 3.0]);
            d.add_line([0.0, -10.0], [0.0, 10.0]);
        });
        let (slanted, axis) = (f.near(3.0, 2.0), f.near(0.0, 5.0));
        f.session.selected.insert(Pick::Entity(slanted));
        f.session.set_tool(Tool::Modify(ModifyTool::Mirror));
        assert!(f.session.objects_done, "goes straight to the mirror line");
        f.modify(ModifyTool::Mirror, Some(axis), 0.0, 5.0);
        assert_eq!(f.curves(), 3);
    }

    #[test]
    fn bad_inputs_are_reported_and_change_nothing() {
        let mut f = Fixture::new();
        f.setup(|d| {
            d.add_rectangle([0.0, 0.0], [20.0, 10.0]);
        });
        f.session.set_tool(Tool::Modify(ModifyTool::Fillet));
        f.session.inputs[0].text = "nonsense +".into();
        let corner = f.near(20.0, 10.0);
        f.modify(ModifyTool::Fillet, Some(corner), 20.0, 10.0);
        assert!(f.message.take().is_some_and(|m| m.starts_with("Radius")));
        f.session.inputs[0].text = "50 mm".into();
        f.modify(ModifyTool::Fillet, Some(corner), 20.0, 10.0);
        assert!(f.message.is_some(), "too large a fillet is refused");
        assert_eq!(f.curves(), 4);
    }

    #[test]
    fn dxf_round_trip_through_a_sketch() {
        let mut f = Fixture::new();
        f.setup(|d| {
            d.add_rectangle([0.0, 0.0], [20.0, 10.0]);
            d.add_circle([10.0, 5.0], 2.0);
        });
        let mut bytes = Vec::new();
        f.session
            .write_dxf(&f.regen, &mut bytes, c360_io::LengthUnit::Millimeter)
            .unwrap();
        let file = c360_io::dxf::read_dxf(&bytes[..], &c360_io::ImportOptions::default()).unwrap();
        let text = f.step(|s, cx| s.insert_drawings(cx, &file));
        assert_eq!(text.as_deref(), Some("Inserted 5 curves"));
        assert_eq!(f.curves(), 10);
        assert_eq!(f.at(f.near(20.0, 10.0)), Point2::new(20.0, 10.0));
    }

    #[test]
    fn insert_dxf_leaves_out_ellipses() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/models/plate.dxf");
        let reader = std::io::BufReader::new(std::fs::File::open(path).unwrap());
        let file = c360_io::dxf::read_dxf(reader, &c360_io::ImportOptions::default()).unwrap();
        let mut f = Fixture::new();
        let text = f.step(|s, cx| s.insert_drawings(cx, &file)).unwrap();
        assert_eq!(f.message, None);
        assert!(text.contains("skipped 1"), "{text}");
        // The plate has 6 lines, 6 arcs, 4 circles, 1 ellipse and 1 spline.
        assert_eq!(f.curves(), 17, "{text}");
    }
}
