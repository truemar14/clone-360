//! Painting the active sketch over the viewport.

use std::collections::BTreeMap;

use c360_core_math::{Point2, Vector2};
use c360_model::SketchEntityId;
use c360_model::sketch::{DimensionKind, SketchConstraint, SketchData};
use c360_sketch::EntityKind;
use egui::{Color32, FontId, Pos2, Rect, Shape, Stroke, Vec2};

use super::{
    ConstraintTool, DimEdit, Pick, Placed, Shown, SketchContext, SketchSession, Tool, View,
    arc_through, axis_snap,
};
use crate::icons;

/// Geometry that can still move (Fusion's blue).
pub const FREE: Color32 = Color32::from_rgb(38, 104, 218);
/// Fixed geometry.
pub const FIXED: Color32 = Color32::from_rgb(40, 150, 70);
/// Construction geometry.
pub const CONSTRUCTION: Color32 = Color32::from_rgb(226, 124, 36);
/// Selected geometry.
pub const SELECTED: Color32 = Color32::from_rgb(64, 172, 255);
/// Shading of closed profiles.
pub const PROFILE: Color32 = Color32::from_rgba_unmultiplied_const(255, 170, 80, 56);
/// Dimension text and lines.
pub const DIMENSION: Color32 = Color32::from_rgb(60, 60, 66);

pub(super) fn overlay(
    s: &mut SketchSession,
    ui: &mut egui::Ui,
    view: &View<'_>,
    cx: &mut SketchContext<'_>,
) {
    let Some(data) = s.data(cx.document).cloned() else {
        return;
    };
    let painter = ui.painter_at(view.rect);
    let dark = ui.visuals().dark_mode;
    let solid = if dark {
        Color32::from_gray(225)
    } else {
        Color32::from_gray(20)
    };
    let dim_color = if dark {
        Color32::from_gray(210)
    } else {
        DIMENSION
    };
    let mut layout = Vec::new();
    let mut edit_box: Option<(usize, Pos2)> = None;
    {
        let Some(shown) = s.shown(cx.regen) else {
            return;
        };
        let report = &shown.geometry.report;
        let analysed = report.dof.is_some() && s.drag.is_none();
        let fixed: Vec<SketchEntityId> = data
            .constraints
            .iter()
            .filter_map(|c| match c {
                SketchConstraint::Fix(e) => Some(*e),
                _ => None,
            })
            .collect();
        let highlighted = |id: SketchEntityId| {
            s.selected.contains(&Pick::Entity(id))
                || s.hover == Some(Pick::Entity(id))
                || s.picks.contains(&id)
        };
        let color = |id: SketchEntityId| {
            if highlighted(id) {
                SELECTED
            } else if data.is_construction(id) {
                CONSTRUCTION
            } else if fixed.contains(&id) {
                FIXED
            } else if analysed && shown.geometry.is_fully_constrained(id) {
                solid
            } else {
                FREE
            }
        };

        // Closed profiles, shaded (not while dragging: regions are from the last solve).
        if s.drag.is_none() {
            for region in &shown.geometry.regions {
                let loops: Vec<Vec<Point2>> = std::iter::once(&region.profile.outer)
                    .chain(&region.profile.holes)
                    .map(|l| l.polyline.clone())
                    .collect();
                if let Some(mesh) = fill(&loops, |p| shown.screen(view, p), PROFILE) {
                    painter.add(Shape::mesh(mesh));
                }
            }
        }

        // Curves, then points on top.
        for &id in shown.geometry.entities.keys() {
            let Some(kind) = shown.kind(id) else { continue };
            if matches!(kind, EntityKind::Point { .. }) {
                continue;
            }
            let pts: Vec<Pos2> = shown
                .polyline(id)
                .into_iter()
                .filter_map(|p| shown.screen(view, p))
                .collect();
            let width = if highlighted(id) { 3.0 } else { 1.6 };
            let stroke = Stroke::new(width, color(id));
            if data.is_construction(id) && !highlighted(id) {
                painter.extend(Shape::dashed_line(&pts, stroke, 6.0, 4.0));
            } else {
                painter.add(Shape::line(pts, stroke));
            }
        }
        for &id in shown.geometry.entities.keys() {
            if !matches!(shown.kind(id), Some(EntityKind::Point { .. })) {
                continue;
            }
            let Some(p) = shown.point(id).and_then(|p| shown.screen(view, p)) else {
                continue;
            };
            if id == SketchData::ORIGIN {
                let c = if highlighted(id) {
                    SELECTED
                } else {
                    Color32::from_rgb(214, 160, 20)
                };
                painter.circle_filled(p, 3.5, c);
                continue;
            }
            let r = if highlighted(id) { 3.5 } else { 2.5 };
            painter.rect_filled(
                Rect::from_center_size(p, Vec2::splat(2.0 * r)),
                0.0,
                color(id),
            );
        }

        // Constraint glyphs, stacked along each entity.
        let mut stack: BTreeMap<SketchEntityId, usize> = BTreeMap::new();
        for (i, c) in data.constraints.iter().enumerate() {
            let Some(glyph) = glyph(c) else { continue };
            for e in glyph_entities(&shown, c) {
                let Some(anchor) = anchor(&shown, view, e) else {
                    continue;
                };
                let n = stack.entry(e).or_default();
                let at = anchor.0 + anchor.1 * 14.0 + anchor.2 * (16.0 * *n as f32);
                *n += 1;
                let rect = Rect::from_center_size(at, Vec2::splat(14.0));
                let pick = Pick::Constraint(i);
                let on = s.selected.contains(&pick) || s.hover == Some(pick);
                painter.rect_filled(
                    rect,
                    2.0,
                    if on {
                        SELECTED
                    } else {
                        Color32::from_rgba_unmultiplied(245, 245, 245, 230)
                    },
                );
                painter.rect_stroke(
                    rect,
                    2.0,
                    Stroke::new(1.0, Color32::from_gray(150)),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    glyph.0,
                    glyph.1.clone(),
                    Color32::from_gray(30),
                );
                layout.push((pick, rect));
            }
        }

        // Dimensions.
        let unit = crate::design::length_unit(cx.document.data().settings.length_unit);
        for (i, d) in data.dimensions.iter().enumerate() {
            let Some(geo) = dimension_geometry(&shown, view, &d.kind) else {
                continue;
            };
            let value = cx.document.parameter_value(d.param).ok();
            let text = match (value, d.kind.is_angle()) {
                (Some(v), true) => format!("{:.1}°", v.to_degrees()),
                (Some(v), false) => {
                    let v = v / unit.mm_per_unit();
                    match d.kind {
                        DimensionKind::Diameter(_) => format!("Ø{v:.2}"),
                        DimensionKind::Radius(_) => format!("R{v:.2}"),
                        _ => format!("{v:.2}"),
                    }
                }
                (None, _) => "?".to_owned(),
            };
            let expression = cx
                .document
                .parameters()
                .get(d.param)
                .map(|p| p.expression.clone())
                .unwrap_or_default();
            let is_expression = !is_literal(&expression);
            let text = if is_expression {
                format!("fx: {text}")
            } else {
                text
            };
            for line in &geo.lines {
                painter.line_segment(*line, Stroke::new(1.0, dim_color));
            }
            for (tip, dir) in &geo.arrows {
                arrow(&painter, *tip, *dir, dim_color);
            }
            let pick = Pick::Dimension(i);
            if s.editing.as_ref().is_some_and(|e| e.index == i) {
                edit_box = Some((i, geo.label));
                continue;
            }
            let font = FontId::proportional(12.0);
            let galley = painter.layout_no_wrap(text, font, dim_color);
            let rect = Rect::from_center_size(geo.label, galley.size() + Vec2::new(6.0, 2.0));
            let on = s.selected.contains(&pick) || s.hover == Some(pick);
            painter.rect_filled(
                rect,
                2.0,
                if on {
                    SELECTED.gamma_multiply(0.35)
                } else if dark {
                    Color32::from_rgba_unmultiplied(40, 40, 44, 200)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 200)
                },
            );
            painter.galley(rect.center() - galley.size() / 2.0, galley, dim_color);
            layout.push((pick, rect));
        }

        // The tool's preview.
        if let Some(cursor) = s.cursor {
            preview(s, &shown, view, &painter, cursor);
        }
    }
    s.layout = layout;

    if let Some((index, at)) = edit_box {
        dimension_box(s, ui, cx, index, at);
    }
}

/// Whether an expression is a plain number with an optional unit (Fusion marks other
/// dimension expressions with `fx:`).
fn is_literal(expression: &str) -> bool {
    let e = expression.trim();
    let number_end = e
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
        .unwrap_or(e.len());
    let (number, unit) = e.split_at(number_end);
    number.parse::<f64>().is_ok()
        && matches!(
            unit.trim(),
            "" | "mm" | "cm" | "m" | "in" | "ft" | "deg" | "rad" | "°"
        )
}

/// The glyph drawn for a constraint, if any (point-on-point coincidence is visible as
/// shared points and has none).
fn glyph(c: &SketchConstraint) -> Option<(&'static str, FontId)> {
    let icon = |s| {
        Some((
            s,
            FontId::new(11.0, egui::FontFamily::Name(icons::FONT_FAMILY.into())),
        ))
    };
    let text = |s| Some((s, FontId::proportional(10.0)));
    use SketchConstraint as C;
    match c {
        C::Horizontal(_) | C::HorizontalPoints(..) => text("H"),
        C::Vertical(_) | C::VerticalPoints(..) => text("V"),
        C::Parallel(..) => text("//"),
        C::Perpendicular(..) => icon(icons::ANGLE),
        C::Equal(..) => icon(icons::EQUALS),
        C::Tangent(..) => icon(icons::CIRCLE_HALF),
        C::Curvature(..) => icon(icons::WAVE_SINE),
        C::Concentric(..) => icon(icons::TARGET),
        C::Collinear(..) => icon(icons::LINE_SEGMENTS),
        C::Midpoint { .. } => icon(icons::TRIANGLE),
        C::Symmetric { .. } => icon(icons::FLIP_HORIZONTAL),
        C::Fix(_) => icon(icons::LOCK),
        C::Coincident(..) => icon(icons::DOT),
    }
}

/// The entities a constraint's glyph is drawn beside.
fn glyph_entities(shown: &Shown<'_>, c: &SketchConstraint) -> Vec<SketchEntityId> {
    let is_point = |e| matches!(shown.kind(e), Some(EntityKind::Point { .. }));
    match c {
        // A point on a curve: one glyph at the point. Two coincident points: none.
        SketchConstraint::Coincident(a, b) => match (is_point(*a), is_point(*b)) {
            (true, true) => Vec::new(),
            (true, false) => vec![*a],
            (false, _) => vec![*b],
        },
        SketchConstraint::HorizontalPoints(a, _) | SketchConstraint::VerticalPoints(a, _) => {
            vec![*a]
        }
        SketchConstraint::Midpoint { point, .. } => vec![*point],
        SketchConstraint::Symmetric { line, .. } => vec![*line],
        other => other.entities(),
    }
}

/// Where glyphs for an entity go: a base point, the offset direction away from the
/// curve, and the direction to stack further glyphs in.
fn anchor(shown: &Shown<'_>, view: &View<'_>, e: SketchEntityId) -> Option<(Pos2, Vec2, Vec2)> {
    if let Some(p) = shown
        .point(e)
        .filter(|_| matches!(shown.kind(e), Some(EntityKind::Point { .. })))
    {
        let s = shown.screen(view, p)?;
        return Some((s, Vec2::new(0.7, -0.7), Vec2::new(1.0, 0.0)));
    }
    let pts: Vec<Pos2> = shown
        .polyline(e)
        .into_iter()
        .filter_map(|p| shown.screen(view, p))
        .collect();
    if pts.len() < 2 {
        return None;
    }
    let mid = pts.len() / 2;
    let (a, b) = if pts.len() == 2 {
        (pts[0], pts[1])
    } else {
        (pts[mid - 1], pts[mid])
    };
    let at = if pts.len() == 2 {
        a + (b - a) * 0.5
    } else {
        pts[mid]
    };
    let along = (b - a).normalized();
    if !along.x.is_finite() {
        return None;
    }
    // Glyphs sit on the side away from dimensions (which go up, or right).
    let normal = -dimension_side(along);
    Some((at, normal, along))
}

/// The side of a screen direction that dimensions are drawn on: up, or right when the
/// line is vertical.
fn dimension_side(along: Vec2) -> Vec2 {
    let n = Vec2::new(along.y, -along.x);
    if n.y > 1e-3 || (n.y.abs() <= 1e-3 && n.x < 0.0) {
        -n
    } else {
        n
    }
}

struct DimGeometry {
    lines: Vec<[Pos2; 2]>,
    arrows: Vec<(Pos2, Vec2)>,
    label: Pos2,
}

/// Screen layout of a dimension: extension and dimension lines, arrows and the label.
fn dimension_geometry(
    shown: &Shown<'_>,
    view: &View<'_>,
    kind: &DimensionKind,
) -> Option<DimGeometry> {
    let line_points = |id| match shown.kind(id) {
        Some(EntityKind::Line { start, end }) => {
            Some((shown.sketch.point(*start)?, shown.sketch.point(*end)?))
        }
        _ => None,
    };
    let screen = |p: Point2| shown.screen(view, p);
    let linear = |a: Pos2, b: Pos2| {
        let along = (b - a).normalized();
        if !along.x.is_finite() {
            return None;
        }
        let n = dimension_side(along);
        let off = n * 22.0;
        let (a2, b2) = (a + off, b + off);
        Some(DimGeometry {
            lines: vec![
                [a + n * 3.0, a2 + n * 4.0],
                [b + n * 3.0, b2 + n * 4.0],
                [a2, b2],
            ],
            arrows: vec![(a2, -along), (b2, along)],
            label: a2 + (b2 - a2) * 0.5 + n * 9.0,
        })
    };
    match *kind {
        DimensionKind::Length(l) => {
            let (a, b) = line_points(l)?;
            linear(screen(a)?, screen(b)?)
        }
        DimensionKind::Distance(a, b)
        | DimensionKind::Horizontal(a, b)
        | DimensionKind::Vertical(a, b) => {
            let pa = shown
                .point(a)
                .filter(|_| matches!(shown.kind(a), Some(EntityKind::Point { .. })))?;
            let pb = match shown.kind(b) {
                Some(EntityKind::Point { .. }) => shown.point(b)?,
                Some(EntityKind::Line { .. }) => {
                    let (l0, l1) = line_points(b)?;
                    let u = (l1 - l0).normalize();
                    l0 + u * (pa - l0).dot(&u)
                }
                _ => return None,
            };
            let pb = match kind {
                DimensionKind::Horizontal(..) => Point2::new(pb.x, pa.y),
                DimensionKind::Vertical(..) => Point2::new(pa.x, pb.y),
                _ => pb,
            };
            linear(screen(pa)?, screen(pb)?)
        }
        DimensionKind::Radius(c) | DimensionKind::Diameter(c) => {
            let (center, radius, mid) = match shown.kind(c)? {
                EntityKind::Circle { center, radius } => (
                    shown.sketch.point(*center)?,
                    *radius,
                    std::f64::consts::FRAC_PI_4,
                ),
                EntityKind::Arc { center, start, end } => {
                    let o = shown.sketch.point(*center)?;
                    let (s, e) = (shown.sketch.point(*start)?, shown.sketch.point(*end)?);
                    let a0 = (s.y - o.y).atan2(s.x - o.x);
                    let a1 = (e.y - o.y).atan2(e.x - o.x);
                    let sweep = (a1 - a0).rem_euclid(std::f64::consts::TAU);
                    (o, (s - o).norm(), a0 + sweep / 2.0)
                }
                _ => return None,
            };
            let dir = Vector2::new(mid.cos(), mid.sin());
            let rim = screen(center + dir * radius)?;
            let c = screen(center)?;
            let out = (rim - c).normalized();
            let label = rim + out * 26.0;
            let mut lines = vec![[c, rim + out * 18.0]];
            if matches!(kind, DimensionKind::Diameter(_)) {
                let far = screen(center - dir * radius)?;
                lines = vec![[far, rim + out * 18.0]];
            }
            Some(DimGeometry {
                lines,
                arrows: vec![(rim, out)],
                label,
            })
        }
        DimensionKind::Angle(a, b) => {
            let (a0, a1) = line_points(a)?;
            let (b0, b1) = line_points(b)?;
            let (sa, sb) = (screen(a0 + (a1 - a0) * 0.5)?, screen(b0 + (b1 - b0) * 0.5)?);
            let label = sa + (sb - sa) * 0.5;
            Some(DimGeometry {
                lines: vec![[sa, label], [sb, label]],
                arrows: Vec::new(),
                label: label + Vec2::new(0.0, -10.0),
            })
        }
    }
}

fn arrow(painter: &egui::Painter, tip: Pos2, dir: Vec2, color: Color32) {
    let back = -dir * 7.0;
    let side = Vec2::new(-dir.y, dir.x) * 3.0;
    painter.add(Shape::convex_polygon(
        vec![tip, tip + back + side, tip + back - side],
        color,
        Stroke::NONE,
    ));
}

/// The value box of a dimension being edited. Enter applies, Esc keeps the value.
fn dimension_box(
    s: &mut SketchSession,
    ui: &mut egui::Ui,
    cx: &mut SketchContext<'_>,
    index: usize,
    at: Pos2,
) {
    let Some(edit) = s.editing.as_mut() else {
        return;
    };
    let mut apply = None;
    let mut close = false;
    egui::Area::new(egui::Id::unique(("sketch_dimension_box", index)))
        .fixed_pos(at - Vec2::new(45.0, 11.0))
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(2)
                .show(ui, |ui| {
                    let field = egui::TextEdit::singleline(&mut edit.text)
                        .desired_width(90.0)
                        .font(egui::TextStyle::Body);
                    let response = ui.add(field);
                    if edit.focus {
                        response.request_focus();
                        edit.focus = false;
                    }
                    if response.lost_focus() {
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            apply = Some(edit.text.clone());
                        } else {
                            close = true;
                        }
                    }
                });
        });
    if let Some(text) = apply {
        if s.set_dimension(cx, index, &text) {
            s.editing = None;
        } else if let Some(DimEdit { focus, .. }) = s.editing.as_mut() {
            *focus = true;
        }
    } else if close {
        s.editing = None;
    }
}

/// Rubber-band preview of the drawing tool's next commit.
fn preview(
    s: &SketchSession,
    shown: &Shown<'_>,
    view: &View<'_>,
    painter: &egui::Painter,
    cursor: Point2,
) {
    let stroke = Stroke::new(1.4, FREE.gamma_multiply(0.8));
    let sc = |p: Point2| shown.screen(view, p);
    let poly = |pts: &[Point2]| {
        let pts: Vec<Pos2> = pts.iter().filter_map(|p| sc(*p)).collect();
        Shape::line(pts, stroke)
    };
    // Snap marker under the cursor for drawing tools.
    let drawing = matches!(
        s.tool,
        Tool::Line | Tool::Rectangle | Tool::Circle | Tool::Arc | Tool::Spline | Tool::Point
    );
    if drawing
        && let Some(Pick::Entity(id)) = s.hover
        && let Some(p) = shown
            .point(id)
            .filter(|_| matches!(shown.kind(id), Some(EntityKind::Point { .. })))
        && let Some(p) = sc(p)
    {
        painter.circle_stroke(p, 6.0, Stroke::new(1.5, SELECTED));
    }
    let first = s.placed.first().map(|p: &Placed| p.at);
    match (s.tool, first) {
        (Tool::Line, Some(a)) => {
            let mut end = cursor;
            let snapped = matches!(s.hover, Some(Pick::Entity(_)));
            let axis = if snapped {
                None
            } else {
                axis_snap(a, &mut end)
            };
            painter.add(poly(&[a, end]));
            if axis.is_some()
                && let Some(m) = sc(a + (end - a) * 0.5)
            {
                painter.text(
                    m + Vec2::new(0.0, -12.0),
                    egui::Align2::CENTER_CENTER,
                    if (end.y - a.y).abs() < 1e-12 {
                        "H"
                    } else {
                        "V"
                    },
                    FontId::proportional(10.0),
                    FREE,
                );
            }
        }
        (Tool::Rectangle, Some(a)) => {
            let b = cursor;
            painter.add(poly(&[
                a,
                Point2::new(b.x, a.y),
                b,
                Point2::new(a.x, b.y),
                a,
            ]));
        }
        (Tool::Circle, Some(c)) => {
            let r = (cursor - c).norm();
            let pts: Vec<Point2> = (0..=64)
                .map(|i| {
                    let t = f64::from(i) / 64.0 * std::f64::consts::TAU;
                    c + Vector2::new(t.cos(), t.sin()) * r
                })
                .collect();
            painter.add(poly(&pts));
        }
        (Tool::Arc, Some(a)) if s.placed.len() == 1 => {
            painter.add(Shape::dashed_line(
                &[sc(a), sc(cursor)]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>(),
                stroke,
                4.0,
                3.0,
            ));
        }
        (Tool::Arc, Some(a)) => {
            let b = s.placed[1].at;
            if let Some((c, ccw)) = arc_through(a, b, cursor) {
                let (from, to) = if ccw { (a, b) } else { (b, a) };
                let a0 = (from.y - c.y).atan2(from.x - c.x);
                let a1 = (to.y - c.y).atan2(to.x - c.x);
                let sweep = (a1 - a0).rem_euclid(std::f64::consts::TAU);
                let r = (from - c).norm();
                let pts: Vec<Point2> = (0..=48)
                    .map(|i| {
                        let t = a0 + sweep * f64::from(i) / 48.0;
                        c + Vector2::new(t.cos(), t.sin()) * r
                    })
                    .collect();
                painter.add(poly(&pts));
            }
        }
        (Tool::Spline, Some(_)) => {
            let mut pts: Vec<Point2> = s.placed.iter().map(|p| p.at).collect();
            pts.push(cursor);
            painter.add(Shape::dashed_line(
                &pts.iter().filter_map(|p| sc(*p)).collect::<Vec<_>>(),
                Stroke::new(1.0, FREE.gamma_multiply(0.6)),
                4.0,
                3.0,
            ));
            for p in pts.iter().filter_map(|p| sc(*p)) {
                painter.rect_filled(Rect::from_center_size(p, Vec2::splat(5.0)), 0.0, FREE);
            }
        }
        (Tool::Constrain(ConstraintTool::Fix), _) | (Tool::Dimension, _) | (Tool::Select, _) => {}
        _ => {}
    }
}

/// Triangulate polygons with holes (even-odd) into a screen mesh.
fn fill(
    loops: &[Vec<Point2>],
    to_screen: impl Fn(Point2) -> Option<Pos2>,
    color: Color32,
) -> Option<egui::Mesh> {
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
    let mut mesh = egui::Mesh::default();
    for face in cdt.inner_faces() {
        let v = face.vertices().map(|v| {
            let p = v.position();
            Point2::new(p.x, p.y)
        });
        let centroid = Point2::new(
            (v[0].x + v[1].x + v[2].x) / 3.0,
            (v[0].y + v[1].y + v[2].y) / 3.0,
        );
        if !inside(centroid) {
            continue;
        }
        let Some(s) = v.iter().map(|p| to_screen(*p)).collect::<Option<Vec<_>>>() else {
            continue;
        };
        let base = mesh.vertices.len() as u32;
        for p in s {
            mesh.colored_vertex(p, color);
        }
        mesh.add_triangle(base, base + 1, base + 2);
    }
    (!mesh.is_empty()).then_some(mesh)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_and_expressions() {
        assert!(is_literal("40 mm"));
        assert!(is_literal("12.5"));
        assert!(is_literal("90 deg"));
        assert!(!is_literal("width / 2"));
        assert!(!is_literal("d3"));
    }

    #[test]
    fn a_square_with_a_hole_fills_only_the_ring() {
        let outer = vec![
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 10.0),
            Point2::new(0.0, 10.0),
        ];
        let hole = vec![
            Point2::new(4.0, 4.0),
            Point2::new(6.0, 4.0),
            Point2::new(6.0, 6.0),
            Point2::new(4.0, 6.0),
        ];
        let mesh = fill(
            &[outer, hole],
            |p| Some(egui::pos2(p.x as f32, p.y as f32)),
            PROFILE,
        )
        .unwrap();
        let area: f32 = mesh
            .indices
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|k| mesh.vertices[t[k] as usize].pos);
                ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() / 2.0
            })
            .sum();
        assert!((area - 96.0).abs() < 1e-3, "{area}");
    }
}
