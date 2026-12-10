//! Running `c360-sketch`'s editing tools (trim, extend, fillet, offset, mirror, patterns,
//! DXF insert, …) on a document sketch.
//!
//! The tools work on a solver [`Sketch`]. [`apply_tool`] builds one from the stored
//! [`SketchData`] the way regeneration does, runs the tool, and writes what it changed
//! back: new points and curves get new document ids, changed curves are rewritten,
//! removed entities go (with their constraints and dimensions), constraints the tool
//! dropped are dropped, and constraints it added become document constraints, or
//! dimensions with a new parameter. The caller saves `data` (the UI does that inside an
//! undoable sketch edit that solves the result first).

use std::collections::BTreeMap;

use c360_core_math::Frame3;
use c360_sketch::{Constraint, ConstraintId, EditError, EditResult, EntityId, EntityKind, Sketch};

use crate::document::Document;
use crate::ids::SketchEntityId;
use crate::regen::build_sketch;
use crate::sketch::{DimensionKind, SketchConstraint, SketchCurve, SketchData, SketchDimension};

/// What a tool did, in document ids.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolOutcome {
    /// New entities (points and curves), in creation order.
    pub created: Vec<SketchEntityId>,
    /// New curves only.
    pub created_curves: Vec<SketchEntityId>,
    /// Entities whose geometry changed.
    pub modified: Vec<SketchEntityId>,
    /// Entities deleted.
    pub removed: Vec<SketchEntityId>,
}

/// A solver sketch built from a document sketch, with the id map both ways.
#[derive(Debug)]
pub struct ToolSketch {
    /// The solver sketch (unsolved: stored positions).
    pub sketch: Sketch,
    to_solver: BTreeMap<SketchEntityId, EntityId>,
    constraints: Vec<Option<ConstraintId>>,
    dimensions: Vec<Option<ConstraintId>>,
}

impl ToolSketch {
    /// Build the solver sketch for `data` on `frame`, with dimension values from `doc`.
    pub fn new(doc: &Document, data: &SketchData, frame: &Frame3) -> Self {
        let values: Vec<Option<f64>> = data
            .dimensions
            .iter()
            .map(|d| doc.parameter_value(d.param).ok())
            .collect();
        let (sketch, to_solver, constraints, dimensions, _) = build_sketch(data, frame, &values);
        Self {
            sketch,
            to_solver,
            constraints,
            dimensions,
        }
    }

    /// The solver entity of a document entity.
    pub fn solver_id(&self, id: SketchEntityId) -> Option<EntityId> {
        self.to_solver.get(&id).copied()
    }

    /// Solver entities of document entities (unknown ids are skipped).
    pub fn solver_ids(&self, ids: &[SketchEntityId]) -> Vec<EntityId> {
        ids.iter().filter_map(|i| self.solver_id(*i)).collect()
    }
}

/// Run `tool` on a solver copy of `data` and write its changes back into `data`
/// (parameters for new dimensions are added to `doc`). `data` is unchanged on error.
pub fn apply_tool(
    doc: &mut Document,
    data: &mut SketchData,
    frame: &Frame3,
    tool: impl FnOnce(&mut ToolSketch) -> Result<EditResult, EditError>,
) -> Result<ToolOutcome, String> {
    let mut ts = ToolSketch::new(doc, data, frame);
    let first_new_constraint = ts.sketch.constraint_capacity();
    let result = tool(&mut ts).map_err(|e| capitalise(&e.to_string()))?;
    let mut work = data.clone();
    let outcome = write_back(doc, &mut work, &ts, &result, first_new_constraint)?;
    *data = work;
    Ok(outcome)
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn write_back(
    doc: &mut Document,
    data: &mut SketchData,
    ts: &ToolSketch,
    result: &EditResult,
    first_new_constraint: usize,
) -> Result<ToolOutcome, String> {
    let sketch = &ts.sketch;
    let mut map: BTreeMap<EntityId, SketchEntityId> =
        ts.to_solver.iter().map(|(d, s)| (*s, *d)).collect();
    let mut out = ToolOutcome::default();

    // Constraints and dimensions the tool removed (or that went with removed entities).
    let gone = |c: &Option<ConstraintId>| c.is_some_and(|c| sketch.constraint(c).is_none());
    let mut keep = ts.constraints.iter().map(|c| !gone(c));
    data.constraints.retain(|_| keep.next().unwrap_or(true));
    let mut keep = ts.dimensions.iter().map(|c| !gone(c));
    data.dimensions.retain(|_| keep.next().unwrap_or(true));

    // New points first, then new curves.
    for &e in &result.created {
        if let Some(EntityKind::Point { position }) = sketch.entity(e).map(|x| &x.kind) {
            let id = data.add_point(position.x, position.y);
            map.insert(e, id);
            out.created.push(id);
        }
    }
    let convert = |kind: &EntityKind, map: &BTreeMap<EntityId, SketchEntityId>| {
        let m = |p: &EntityId| map.get(p).copied().ok_or("a curve lost its point");
        Ok::<_, String>(match kind {
            EntityKind::Point { .. } => unreachable!("curves only"),
            EntityKind::Line { start, end } => SketchCurve::Line {
                start: m(start)?,
                end: m(end)?,
            },
            EntityKind::Arc { center, start, end } => SketchCurve::Arc {
                center: m(center)?,
                start: m(start)?,
                end: m(end)?,
            },
            EntityKind::Circle { center, radius } => SketchCurve::Circle {
                center: m(center)?,
                radius: *radius,
            },
            EntityKind::Spline {
                control_points,
                degree,
            } => SketchCurve::Spline {
                control_points: control_points.iter().map(m).collect::<Result<_, _>>()?,
                degree: *degree,
            },
            EntityKind::Ellipse { .. } => {
                return Err("Ellipses cannot be stored in a sketch yet".into());
            }
        })
    };
    for &e in &result.created {
        let Some(entity) = sketch.entity(e) else {
            continue;
        };
        if entity.kind.is_point() {
            continue;
        }
        let curve = convert(&entity.kind, &map)?;
        let id = data.add_curve(curve);
        data.set_construction(id, entity.construction);
        map.insert(e, id);
        out.created.push(id);
        out.created_curves.push(id);
    }
    for &e in &result.created {
        if sketch.entity(e).is_some_and(|x| x.fixed) {
            data.constraints.push(SketchConstraint::Fix(map[&e]));
        }
    }
    // Changed entities.
    for &e in &result.modified {
        let (Some(entity), Some(&id)) = (sketch.entity(e), map.get(&e)) else {
            continue;
        };
        match &entity.kind {
            EntityKind::Point { position } => {
                data.set_point(id, [position.x, position.y]);
            }
            kind => {
                let curve = convert(kind, &map)?;
                if let Some(crate::sketch::SketchEntity::Curve { curve: c, .. }) =
                    data.entities.get_mut(&id)
                {
                    *c = curve;
                }
            }
        }
        out.modified.push(id);
    }
    // Deleted entities (after the rewrites, so nothing still points at them).
    let removed: Vec<SketchEntityId> = result
        .removed
        .iter()
        .filter_map(|e| map.get(e).copied())
        .collect();
    data.remove(&removed);
    out.removed = removed;

    // Constraints the tool added.
    for i in first_new_constraint..sketch.constraint_capacity() {
        let Some(c) = sketch.constraint(ConstraintId(i as u32)) else {
            continue;
        };
        let m = |e: &EntityId| map.get(e).copied();
        add_constraint(doc, data, c, &m)?;
    }
    Ok(out)
}

fn add_constraint(
    doc: &mut Document,
    data: &mut SketchData,
    c: &Constraint,
    m: &dyn Fn(&EntityId) -> Option<SketchEntityId>,
) -> Result<(), String> {
    use Constraint as C;
    use SketchConstraint as S;
    let two = |a: &EntityId, b: &EntityId| m(a).zip(m(b));
    let geometric = match c {
        C::Coincident(a, b) => two(a, b).map(|(a, b)| S::Coincident(a, b)),
        C::Collinear(a, b) => two(a, b).map(|(a, b)| S::Collinear(a, b)),
        C::Concentric(a, b) => two(a, b).map(|(a, b)| S::Concentric(a, b)),
        C::Parallel(a, b) => two(a, b).map(|(a, b)| S::Parallel(a, b)),
        C::Perpendicular(a, b) => two(a, b).map(|(a, b)| S::Perpendicular(a, b)),
        C::Tangent(a, b) => two(a, b).map(|(a, b)| S::Tangent(a, b)),
        C::Equal(a, b) => two(a, b).map(|(a, b)| S::Equal(a, b)),
        C::Curvature(a, b) => two(a, b).map(|(a, b)| S::Curvature(a, b)),
        C::HorizontalPoints(a, b) => two(a, b).map(|(a, b)| S::HorizontalPoints(a, b)),
        C::VerticalPoints(a, b) => two(a, b).map(|(a, b)| S::VerticalPoints(a, b)),
        C::Horizontal(a) => m(a).map(S::Horizontal),
        C::Vertical(a) => m(a).map(S::Vertical),
        C::Midpoint { point, curve } => {
            two(point, curve).map(|(point, line)| S::Midpoint { point, line })
        }
        C::Symmetric { a, b, axis } => match (m(a), m(b), m(axis)) {
            (Some(a), Some(b), Some(line)) => Some(S::Symmetric { a, b, line }),
            _ => None,
        },
        _ => {
            let value = match c.dimension() {
                Some(c360_sketch::Dimension::Value(v)) => *v,
                _ => return Ok(()),
            };
            let (kind, angle) = match c {
                C::Distance { a, b, .. } => {
                    (two(a, b).map(|(a, b)| DimensionKind::Distance(a, b)), false)
                }
                C::HorizontalDistance { a, b, .. } => (
                    two(a, b).map(|(a, b)| DimensionKind::Horizontal(a, b)),
                    false,
                ),
                C::VerticalDistance { a, b, .. } => {
                    (two(a, b).map(|(a, b)| DimensionKind::Vertical(a, b)), false)
                }
                C::Length { line, .. } => (m(line).map(DimensionKind::Length), false),
                C::Radius { curve, .. } => (m(curve).map(DimensionKind::Radius), false),
                C::Diameter { curve, .. } => (m(curve).map(DimensionKind::Diameter), false),
                C::Angle { a, b, .. } => (two(a, b).map(|(a, b)| DimensionKind::Angle(a, b)), true),
                _ => unreachable!("geometric constraints are handled above"),
            };
            let Some(kind) = kind else {
                return Ok(());
            };
            let param = if angle {
                doc.angle(&format!("{} deg", trim(value.to_degrees())))
            } else {
                doc.length(&format!("{} mm", trim(value)))
            }
            .map_err(|e| e.to_string())?;
            data.dimensions.push(SketchDimension { kind, param });
            return Ok(());
        }
    };
    if let Some(g) = geometric {
        data.constraints.push(g);
    }
    Ok(())
}

/// A value with up to 6 decimals and no trailing zeros.
fn trim(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::naming::{OriginPlane, PlaneRef};
    use c360_core_math::Point2;

    fn data() -> (Document, SketchData) {
        let doc = Document::new();
        let data = SketchData::new(PlaneRef::Origin {
            component: doc.root_component(),
            plane: OriginPlane::XY,
        });
        (doc, data)
    }

    #[test]
    fn fillet_writes_arc_tangents_and_a_radius_dimension() {
        let (mut doc, mut d) = data();
        let lines = d.add_rectangle([0.0, 0.0], [40.0, 20.0]);
        let before = d.entities.len();
        let out = apply_tool(&mut doc, &mut d, &Frame3::world(), |ts| {
            let (a, b) = (
                ts.solver_id(lines[0]).unwrap(),
                ts.solver_id(lines[1]).unwrap(),
            );
            ts.sketch.fillet(a, b, 5.0)
        })
        .unwrap();
        assert_eq!(out.created_curves.len(), 1);
        // The shared corner went; centre + two tangent points + arc came.
        assert_eq!(d.entities.len(), before - 1 + 4);
        assert_eq!(d.dimensions.len(), 1);
        assert_eq!(doc.parameter_value(d.dimensions[0].param).unwrap(), 5.0);
        let tangents = d
            .constraints
            .iter()
            .filter(|c| matches!(c, SketchConstraint::Tangent(..)))
            .count();
        assert_eq!(tangents, 2);
        let SketchCurve::Line { end, .. } = d.curve(lines[0]).unwrap().clone() else {
            panic!()
        };
        assert!((d.point(end).unwrap() - Point2::new(35.0, 0.0)).norm() < 1e-9);
    }

    #[test]
    fn trim_drops_the_length_dimension_of_the_trimmed_line() {
        let (mut doc, mut d) = data();
        let h = d.add_line([0.0, 0.0], [10.0, 0.0]);
        d.add_line([5.0, -1.0], [5.0, 1.0]);
        let param = doc.length("10 mm").unwrap();
        d.dimensions.push(SketchDimension {
            kind: DimensionKind::Length(h),
            param,
        });
        let out = apply_tool(&mut doc, &mut d, &Frame3::world(), |ts| {
            let id = ts.solver_id(h).unwrap();
            ts.sketch.trim(id, Point2::new(8.0, 0.0))
        })
        .unwrap();
        assert!(d.dimensions.is_empty());
        assert_eq!(out.modified, vec![h]);
        let SketchCurve::Line { end, .. } = d.curve(h).unwrap().clone() else {
            panic!()
        };
        assert!((d.point(end).unwrap() - Point2::new(5.0, 0.0)).norm() < 1e-9);
        // The new end is coincident with the cutting line.
        assert!(
            d.constraints
                .iter()
                .any(|c| matches!(c, SketchConstraint::Coincident(p, _) if *p == end))
        );
    }

    #[test]
    fn errors_leave_the_sketch_unchanged() {
        let (mut doc, mut d) = data();
        let lines = d.add_rectangle([0.0, 0.0], [4.0, 2.0]);
        let before = d.clone();
        let err = apply_tool(&mut doc, &mut d, &Frame3::world(), |ts| {
            let (a, b) = (
                ts.solver_id(lines[0]).unwrap(),
                ts.solver_id(lines[1]).unwrap(),
            );
            ts.sketch.fillet(a, b, 50.0)
        })
        .unwrap_err();
        assert!(err.starts_with("The fillet radius"), "{err}");
        assert_eq!(d, before);
    }
}
