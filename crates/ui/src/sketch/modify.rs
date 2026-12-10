//! The sketch Modify tools (Trim, Extend, Break, Fillet, Chamfer, Offset) and the copy
//! tools (Mirror, Rectangular and Circular Pattern).
//!
//! Each tool collects picks in the session and commits through
//! [`apply_tool`](c360_model::sketch_tools::apply_tool), which runs the `c360-sketch`
//! tool on a solver copy of the stored sketch and writes the result back inside one
//! undoable [`edit_sketch`](super::edit_sketch) step. Tools that need numbers (a fillet
//! radius, an offset distance, pattern counts) show a small input panel in the viewport;
//! its fields take expressions like any dimension (`5 mm`, `d1 / 2`).

use std::collections::BTreeSet;

use c360_core_math::{Point2, Vector2};
use c360_geometry::Curve2;
use c360_io::sketch::{
    DrawingOptions, InsertOptions, InsertReport, insert_drawing, write_sketch_dxf,
};
use c360_io::{ExchangeDocument, LengthUnit};
use c360_model::sketch::{SketchCurve, SketchData};
use c360_model::sketch_tools::{ToolOutcome, ToolSketch, apply_tool};
use c360_model::units::Unit;
use c360_model::{Document, Regeneration, SketchEntityId};
use c360_sketch::{CircularPattern, EditError, EditResult, EntityKind, RectangularPattern};

use super::{Pick, SketchContext, SketchSession, Tool, View};

/// A sketch Modify or copy tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifyTool {
    /// Delete the piece of a curve between the curves crossing it.
    Trim,
    /// Lengthen a line or arc to the next curve.
    Extend,
    /// Split a curve where other curves cross it.
    Break,
    /// Round a corner between two curves.
    Fillet,
    /// Cut a corner between two lines.
    Chamfer,
    /// Copy a chain of curves at a distance.
    Offset,
    /// Copy geometry reflected in a line.
    Mirror,
    /// Copies on a grid.
    RectangularPattern,
    /// Copies around a centre.
    CircularPattern,
}

/// A number the tool needs, typed as an expression.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolInput {
    /// Field label.
    pub label: &'static str,
    /// What the value measures.
    pub unit: Unit,
    /// The expression as typed.
    pub text: String,
}

impl ModifyTool {
    /// All of them, for command lookup.
    pub const ALL: [ModifyTool; 9] = [
        Self::Trim,
        Self::Extend,
        Self::Break,
        Self::Fillet,
        Self::Chamfer,
        Self::Offset,
        Self::Mirror,
        Self::RectangularPattern,
        Self::CircularPattern,
    ];

    /// The toolbar command that starts the tool.
    pub fn command_id(self) -> &'static str {
        match self {
            Self::Trim => "sketch_trim",
            Self::Extend => "sketch_extend",
            Self::Break => "sketch_break",
            Self::Fillet => "sketch_fillet",
            Self::Chamfer => "sketch_chamfer",
            Self::Offset => "sketch_offset",
            Self::Mirror => "sketch_mirror",
            Self::RectangularPattern => "sketch_rectangular_pattern",
            Self::CircularPattern => "sketch_circular_pattern",
        }
    }

    /// Name for undo and messages.
    pub fn name(self) -> &'static str {
        match self {
            Self::Trim => "Trim",
            Self::Extend => "Extend",
            Self::Break => "Break",
            Self::Fillet => "Fillet",
            Self::Chamfer => "Chamfer",
            Self::Offset => "Offset",
            Self::Mirror => "Mirror",
            Self::RectangularPattern => "Rectangular Pattern",
            Self::CircularPattern => "Circular Pattern",
        }
    }

    /// The tool's number inputs and their starting values.
    pub fn inputs(self) -> Vec<ToolInput> {
        let len = |label, text: &str| ToolInput {
            label,
            unit: Unit::Millimeter,
            text: text.into(),
        };
        let count = |label, text: &str| ToolInput {
            label,
            unit: Unit::Unitless,
            text: text.into(),
        };
        match self {
            Self::Fillet => vec![len("Radius", "2 mm")],
            Self::Chamfer => vec![len("Distance", "2 mm")],
            Self::Offset => vec![len("Distance", "2 mm")],
            Self::RectangularPattern => vec![
                count("Count X", "3"),
                len("Spacing X", "10 mm"),
                count("Count Y", "1"),
                len("Spacing Y", "10 mm"),
            ],
            Self::CircularPattern => vec![
                count("Count", "6"),
                ToolInput {
                    label: "Angle",
                    unit: Unit::Degree,
                    text: "360 deg".into(),
                },
            ],
            _ => Vec::new(),
        }
    }

    /// Whether the tool works on a set of objects picked first (Enter ends the set).
    fn takes_objects(self) -> bool {
        matches!(
            self,
            Self::Mirror | Self::RectangularPattern | Self::CircularPattern
        )
    }
}

/// What a Modify tool click landed on.
#[derive(Debug, Clone, Copy)]
pub(super) struct Hit {
    /// The cursor on the sketch plane.
    at: Point2,
    /// The cursor snapped to a point or curve under it.
    snapped: Point2,
    /// The point or curve under the cursor.
    entity: Option<SketchEntityId>,
    /// `entity` if it is a curve.
    curve: Option<SketchEntityId>,
    /// `entity` if it is a line.
    line: Option<SketchEntityId>,
}

fn missing() -> EditError {
    EditError::InvalidInput("the picked geometry is no longer in the sketch")
}

impl SketchSession {
    /// Start a Modify tool: reset its inputs, and keep a selection made beforehand as the
    /// objects of a copy tool.
    pub(super) fn start_modify(&mut self, tool: ModifyTool, preselected: &BTreeSet<Pick>) {
        self.inputs = tool.inputs();
        if tool.takes_objects() {
            self.picks = preselected
                .iter()
                .filter_map(|p| match p {
                    Pick::Entity(e) if *e != SketchData::ORIGIN => Some(*e),
                    _ => None,
                })
                .collect();
            self.objects_done = !self.picks.is_empty() && tool != ModifyTool::RectangularPattern;
        }
    }

    pub(super) fn modify_hint(&self, tool: ModifyTool) -> String {
        let n = self.picks.len();
        match tool {
            ModifyTool::Trim => "Trim: click the piece of a curve to remove".into(),
            ModifyTool::Extend => "Extend: click near the end of a line or arc".into(),
            ModifyTool::Break => "Break: click a curve where it should split".into(),
            ModifyTool::Fillet | ModifyTool::Chamfer if n == 0 => format!(
                "{}: click the first curve, or the corner point",
                tool.name()
            ),
            ModifyTool::Fillet | ModifyTool::Chamfer => {
                format!("{}: click the second curve", tool.name())
            }
            ModifyTool::Offset if n == 0 => "Offset: click a curve of the chain to offset".into(),
            ModifyTool::Offset => "Offset: click the side to offset to".into(),
            _ if !self.objects_done => format!(
                "{}: click the objects to copy ({n} picked); Enter when done",
                tool.name()
            ),
            ModifyTool::Mirror => "Mirror: click the mirror line".into(),
            ModifyTool::RectangularPattern => "Rectangular Pattern: Enter to create".into(),
            ModifyTool::CircularPattern => "Circular Pattern: click the centre point".into(),
        }
    }

    /// Evaluate input `i` (in internal units), reporting a bad expression.
    fn input_value(&self, doc: &Document, i: usize) -> Result<f64, String> {
        let input = &self.inputs[i];
        doc.evaluate(&input.text, input.unit)
            .map_err(|e| format!("{}: {e}", input.label))
    }

    /// Run a `c360-sketch` tool as one undoable edit.
    fn run_tool(
        &mut self,
        cx: &mut SketchContext<'_>,
        label: &str,
        f: impl FnOnce(&mut ToolSketch) -> Result<EditResult, EditError>,
    ) -> Option<ToolOutcome> {
        let frame = cx.regen.sketches.get(&self.feature)?.frame;
        self.commit(cx, label, |doc, data| apply_tool(doc, data, &frame, f))
    }

    pub(super) fn modify_click(
        &mut self,
        tool: ModifyTool,
        view: &View<'_>,
        p: egui::Pos2,
        cx: &mut SketchContext<'_>,
    ) {
        let (at, entity) = {
            let Some(shown) = self.shown(cx.regen) else {
                return;
            };
            let Some(at) = view.on_plane(&shown.frame, p) else {
                return;
            };
            (at, self.entity_at(&shown, view, p, &[]))
        };
        let snapped = self.snap(cx, view, p).map_or(at, |s| s.at);
        let hit = self.hit(cx.regen, entity, at, snapped);
        self.modify_at(tool, hit, cx);
    }

    /// Describe a click at `at` (snapped to `snapped`) on `entity`.
    pub(super) fn hit(
        &self,
        regen: &Regeneration,
        entity: Option<SketchEntityId>,
        at: Point2,
        snapped: Point2,
    ) -> Hit {
        let kind = self
            .shown(regen)
            .and_then(|s| entity.and_then(|h| s.kind(h).cloned()));
        let curve = !matches!(kind, Some(EntityKind::Point { .. }) | None);
        let line = matches!(kind, Some(EntityKind::Line { .. }));
        Hit {
            at,
            snapped,
            entity,
            curve: entity.filter(|_| curve),
            line: entity.filter(|_| line),
        }
    }

    /// A click of a Modify tool.
    pub(super) fn modify_at(&mut self, tool: ModifyTool, hit: Hit, cx: &mut SketchContext<'_>) {
        let Hit {
            at,
            snapped,
            entity: hit,
            curve: hit_curve,
            line: hit_line,
        } = hit;
        match tool {
            ModifyTool::Trim | ModifyTool::Extend | ModifyTool::Break => {
                let Some(id) = hit_curve else {
                    *cx.message = Some(format!("{}: click a curve", tool.name()));
                    return;
                };
                self.run_tool(cx, tool.name(), |ts| {
                    let e = ts.solver_id(id).ok_or_else(missing)?;
                    match tool {
                        ModifyTool::Trim => ts.sketch.trim(e, at),
                        ModifyTool::Extend => ts.sketch.extend(e, at),
                        _ => ts.sketch.break_curve(e, at),
                    }
                });
            }
            ModifyTool::Fillet | ModifyTool::Chamfer => {
                let Some(id) = hit else {
                    return;
                };
                // A corner point stands for the two curves meeting there.
                if hit_curve.is_none() && self.picks.is_empty() {
                    let curves = self
                        .data(cx.document)
                        .map(|d| d.curves_using(id))
                        .unwrap_or_default();
                    if let [a, b] = curves[..] {
                        self.corner(tool, a, b, cx);
                    } else {
                        *cx.message = Some(format!(
                            "{}: that point is not a corner of exactly two curves",
                            tool.name()
                        ));
                    }
                    return;
                }
                if hit_curve.is_none() || self.picks.contains(&id) {
                    return;
                }
                self.picks.push(id);
                if let [a, b] = self.picks[..] {
                    self.picks.clear();
                    self.corner(tool, a, b, cx);
                }
            }
            ModifyTool::Offset => {
                if self.picks.is_empty() {
                    if let Some(id) = hit_curve {
                        self.picks = self
                            .data(cx.document)
                            .map(|d| chain(d, id))
                            .unwrap_or_default();
                    }
                    return;
                }
                let chain = std::mem::take(&mut self.picks);
                let distance = match self.input_value(cx.document, 0) {
                    Ok(d) if d > 0.0 => d,
                    Ok(_) => {
                        *cx.message = Some("Offset: the distance must be positive".into());
                        return;
                    }
                    Err(e) => {
                        *cx.message = Some(e);
                        return;
                    }
                };
                self.run_tool(cx, "Offset", |ts| {
                    let ids = ts.solver_ids(&chain);
                    // Offset towards the clicked side: try both and keep the nearer.
                    let side = |d: f64| -> Option<f64> {
                        let mut trial = ts.sketch.clone();
                        let r = trial.offset(&ids, d).ok()?;
                        r.created_curves(&trial)
                            .filter_map(|c| trial.curve(c))
                            .map(|c| c.project(&at).distance)
                            .min_by(f64::total_cmp)
                    };
                    let d = match (side(distance), side(-distance)) {
                        (Some(a), Some(b)) if b < a => -distance,
                        (None, Some(_)) => -distance,
                        _ => distance,
                    };
                    ts.sketch.offset(&ids, d)
                });
            }
            ModifyTool::Mirror | ModifyTool::RectangularPattern | ModifyTool::CircularPattern => {
                if !self.objects_done {
                    if let Some(id) = hit.filter(|h| *h != SketchData::ORIGIN) {
                        if let Some(i) = self.picks.iter().position(|p| *p == id) {
                            self.picks.remove(i);
                        } else {
                            self.picks.push(id);
                        }
                    }
                    return;
                }
                match tool {
                    ModifyTool::Mirror => {
                        let Some(line) = hit_line else {
                            *cx.message = Some("Mirror: click a line to mirror about".into());
                            return;
                        };
                        let objects = self.take_objects();
                        self.run_tool(cx, "Mirror", |ts| {
                            let axis = ts.solver_id(line).ok_or_else(missing)?;
                            let ids = ts.solver_ids(&objects);
                            ts.sketch.mirror(&ids, axis)
                        });
                    }
                    ModifyTool::CircularPattern => self.circular(snapped, cx),
                    _ => {}
                }
            }
        }
    }

    fn take_objects(&mut self) -> Vec<SketchEntityId> {
        self.objects_done = false;
        std::mem::take(&mut self.picks)
    }

    /// Enter: end the object set of a copy tool, or create a rectangular pattern.
    pub(super) fn modify_enter(&mut self, tool: ModifyTool, cx: &mut SketchContext<'_>) {
        if !tool.takes_objects() {
            self.reset_input();
            return;
        }
        if self.picks.is_empty() {
            *cx.message = Some(format!("{}: pick the objects to copy first", tool.name()));
            return;
        }
        if tool == ModifyTool::RectangularPattern {
            self.rectangular(cx);
        } else {
            self.objects_done = true;
        }
    }

    fn corner(
        &mut self,
        tool: ModifyTool,
        a: SketchEntityId,
        b: SketchEntityId,
        cx: &mut SketchContext<'_>,
    ) {
        let value = match self.input_value(cx.document, 0) {
            Ok(v) => v,
            Err(e) => {
                *cx.message = Some(e);
                return;
            }
        };
        self.run_tool(cx, tool.name(), |ts| {
            let (a, b) = (
                ts.solver_id(a).ok_or_else(missing)?,
                ts.solver_id(b).ok_or_else(missing)?,
            );
            if tool == ModifyTool::Fillet {
                ts.sketch.fillet(a, b, value)
            } else {
                ts.sketch.chamfer(a, b, value, value)
            }
        });
    }

    fn rectangular(&mut self, cx: &mut SketchContext<'_>) {
        let values: Result<Vec<f64>, String> =
            (0..4).map(|i| self.input_value(cx.document, i)).collect();
        let v = match values {
            Ok(v) => v,
            Err(e) => {
                *cx.message = Some(e);
                return;
            }
        };
        let count = |x: f64| (x.round() >= 1.0).then_some(x.round() as usize);
        let (Some(nx), Some(ny)) = (count(v[0]), count(v[2])) else {
            *cx.message = Some("Rectangular Pattern: counts must be at least 1".into());
            return;
        };
        let objects = self.take_objects();
        self.run_tool(cx, "Rectangular Pattern", |ts| {
            let ids = ts.solver_ids(&objects);
            ts.sketch.rectangular_pattern(
                &ids,
                &RectangularPattern {
                    direction: Vector2::x(),
                    count: nx,
                    spacing: v[1],
                    direction_2: (ny > 1).then(Vector2::y),
                    count_2: ny,
                    spacing_2: v[3],
                },
            )
        });
    }

    fn circular(&mut self, center: Point2, cx: &mut SketchContext<'_>) {
        let (count, angle) = match (
            self.input_value(cx.document, 0),
            self.input_value(cx.document, 1),
        ) {
            (Ok(c), Ok(a)) => (c, a),
            (Err(e), _) | (_, Err(e)) => {
                *cx.message = Some(e);
                return;
            }
        };
        if count.round() < 1.0 {
            *cx.message = Some("Circular Pattern: the count must be at least 1".into());
            return;
        }
        let objects = self.take_objects();
        self.run_tool(cx, "Circular Pattern", |ts| {
            let ids = ts.solver_ids(&objects);
            ts.sketch.circular_pattern(
                &ids,
                &CircularPattern {
                    center,
                    count: count.round() as usize,
                    total_angle: angle,
                },
            )
        });
    }

    /// The number inputs of the active tool, in a panel at the viewport's top left.
    pub(super) fn inputs_panel(&mut self, ui: &egui::Ui, view: &View<'_>, doc: &Document) {
        self.inputs_focused = false;
        if self.inputs.is_empty() {
            return;
        }
        let Tool::Modify(tool) = self.tool else {
            return;
        };
        let errors: Vec<bool> = (0..self.inputs.len())
            .map(|i| self.input_value(doc, i).is_err())
            .collect();
        let mut focused = false;
        egui::Area::new(egui::Id::unique("sketch_tool_inputs"))
            .fixed_pos(view.rect.left_top() + egui::vec2(12.0, 12.0))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.strong(tool.name());
                    egui::Grid::new("sketch_tool_inputs_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            for (input, bad) in self.inputs.iter_mut().zip(&errors) {
                                ui.label(input.label);
                                let mut field =
                                    egui::TextEdit::singleline(&mut input.text).desired_width(90.0);
                                if *bad {
                                    field = field.text_color(ui.visuals().error_fg_color);
                                }
                                focused |= ui.add(field).has_focus();
                                ui.end_row();
                            }
                        });
                });
            });
        self.inputs_focused = focused;
    }
}

/// The curves connected to `id` through shared end points, with the same construction
/// status: what Fusion selects when you click one curve of a chain for Offset.
fn chain(data: &SketchData, id: SketchEntityId) -> Vec<SketchEntityId> {
    let construction = data.is_construction(id);
    let mut out = vec![id];
    let mut todo = vec![id];
    while let Some(c) = todo.pop() {
        let Some(curve) = data.curve(c) else {
            continue;
        };
        let ends = match curve {
            SketchCurve::Line { start, end } | SketchCurve::Arc { start, end, .. } => {
                vec![*start, *end]
            }
            _ => continue,
        };
        for p in ends {
            for n in data.curves_using(p) {
                let open = matches!(
                    data.curve(n),
                    Some(SketchCurve::Line { .. } | SketchCurve::Arc { .. })
                );
                // Only follow an arc's ends, not its centre.
                let at_end = match data.curve(n) {
                    Some(
                        SketchCurve::Line { start, end } | SketchCurve::Arc { start, end, .. },
                    ) => *start == p || *end == p,
                    _ => false,
                };
                if open && at_end && !out.contains(&n) && data.is_construction(n) == construction {
                    out.push(n);
                    todo.push(n);
                }
            }
        }
    }
    out
}

impl SketchSession {
    /// Insert DXF: add the curves of imported 2D drawings to this sketch as one undoable
    /// step. Returns a status message.
    pub fn insert_drawings(
        &mut self,
        cx: &mut SketchContext<'_>,
        file: &ExchangeDocument,
    ) -> Option<String> {
        self.reset_input();
        let mut report = InsertReport::default();
        report.skipped.extend(file.warnings.iter().cloned());
        let outcome = self.run_tool(cx, "Insert DXF", |ts| {
            for d in &file.drawings {
                let r = insert_drawing(&mut ts.sketch, d, &InsertOptions::default());
                report.created.extend(r.created);
                report.approximated += r.approximated;
                report.skipped.extend(r.skipped);
            }
            // Document sketches cannot store ellipses yet: leave them out.
            let ellipses: Vec<_> = report
                .created
                .iter()
                .copied()
                .filter(|e| {
                    matches!(
                        ts.sketch.entity(*e).map(|e| &e.kind),
                        Some(EntityKind::Ellipse { .. })
                    )
                })
                .collect();
            for e in ellipses {
                let points = ts
                    .sketch
                    .entity(e)
                    .map(|e| e.kind.defining_points())
                    .unwrap_or_default();
                ts.sketch.remove_entity(e).ok();
                for p in points {
                    let used = ts
                        .sketch
                        .entities()
                        .any(|(_, other)| other.kind.defining_points().contains(&p));
                    if !used && report.created.contains(&p) {
                        ts.sketch.remove_entity(p).ok();
                    }
                }
                report
                    .skipped
                    .push("an ellipse: sketches cannot store ellipses yet".into());
            }
            report.created.retain(|e| ts.sketch.entity(*e).is_some());
            if report.created.is_empty() {
                return Err(EditError::InvalidInput(
                    "the file has no lines, arcs, circles or splines to insert",
                ));
            }
            Ok(EditResult {
                created: report.created.clone(),
                ..EditResult::default()
            })
        })?;
        for skipped in &report.skipped {
            log::info!("Insert DXF: {skipped}");
        }
        let mut text = format!("Inserted {} curves", outcome.created_curves.len());
        if report.approximated > 0 {
            text += &format!(", {} approximated by splines", report.approximated);
        }
        if !report.skipped.is_empty() {
            text += &format!("; skipped {} (see the log)", report.skipped.len());
        }
        Some(text)
    }

    /// Save As DXF: the solved sketch as an AutoCAD 2000 DXF in `unit`. Construction
    /// geometry is left out, as Fusion does.
    pub fn write_dxf(
        &self,
        regen: &Regeneration,
        sink: &mut dyn std::io::Write,
        unit: LengthUnit,
    ) -> Result<(), String> {
        let geometry = regen
            .sketches
            .get(&self.feature)
            .ok_or("the sketch has not been computed")?;
        write_sketch_dxf(&geometry.sketch, sink, unit, &DrawingOptions::default())
            .map_err(|e| e.to_string())
    }
}
