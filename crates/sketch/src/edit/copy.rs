//! Mirror, rectangular pattern and circular pattern: copies of sketch geometry under a
//! reflection, translations or rotations.

use std::collections::BTreeMap;

use c360_core_math::{Point2, Vector2};

use super::{EditError, EditResult};
use crate::constraint::Constraint;
use crate::entity::{Entity, EntityId, EntityKind};
use crate::sketch::{Sketch, SketchError};

/// A rectangular sketch pattern (Fusion's Rectangular Pattern with "Spacing" distance type):
/// `count` copies along `direction`, `spacing` apart, optionally repeated `count_2` times
/// along a second direction. Counts include the original.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectangularPattern {
    /// First direction (need not be unit length; it is normalised).
    pub direction: Vector2,
    /// Instances along the first direction, at least 1.
    pub count: usize,
    /// Distance between instances along the first direction.
    pub spacing: f64,
    /// Second direction, if any.
    pub direction_2: Option<Vector2>,
    /// Instances along the second direction, at least 1.
    pub count_2: usize,
    /// Distance between instances along the second direction.
    pub spacing_2: f64,
}

impl RectangularPattern {
    /// `count` instances along one direction.
    pub fn linear(direction: Vector2, count: usize, spacing: f64) -> Self {
        Self {
            direction,
            count,
            spacing,
            direction_2: None,
            count_2: 1,
            spacing_2: 0.0,
        }
    }
}

/// A circular sketch pattern (Fusion's Circular Pattern): `count` instances, the original
/// included, rotated about `center` and spread evenly over `total_angle` radians
/// (counter-clockwise; `2π` for a full circle, where the last instance does not land on the
/// first).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CircularPattern {
    /// Centre of rotation.
    pub center: Point2,
    /// Instances, at least 1.
    pub count: usize,
    /// Angle covered, radians.
    pub total_angle: f64,
}

/// A 2D map `x ↦ m x + t` with `m` a rotation, possibly composed with a reflection.
#[derive(Debug, Clone, Copy)]
struct Motion {
    m: [[f64; 2]; 2],
    t: Vector2,
    /// Rotation angle of the linear part (of its rotation factor when reflecting).
    angle: f64,
    reflects: bool,
}

impl Motion {
    fn translation(t: Vector2) -> Self {
        Self {
            m: [[1.0, 0.0], [0.0, 1.0]],
            t,
            angle: 0.0,
            reflects: false,
        }
    }

    fn rotation(center: Point2, angle: f64) -> Self {
        let (s, c) = angle.sin_cos();
        let m = [[c, -s], [s, c]];
        let mc = Vector2::new(c * center.x - s * center.y, s * center.x + c * center.y);
        Self {
            m,
            t: center.coords - mc,
            angle,
            reflects: false,
        }
    }

    /// Reflection in the line through `p` with direction angle `phi`.
    fn reflection(p: Point2, phi: f64) -> Self {
        let (s, c) = (2.0 * phi).sin_cos();
        let m = [[c, s], [s, -c]];
        let mp = Vector2::new(c * p.x + s * p.y, s * p.x - c * p.y);
        Self {
            m,
            t: p.coords - mp,
            angle: 2.0 * phi,
            reflects: true,
        }
    }

    fn apply(&self, p: Point2) -> Point2 {
        Point2::new(
            self.m[0][0] * p.x + self.m[0][1] * p.y + self.t.x,
            self.m[1][0] * p.x + self.m[1][1] * p.y + self.t.y,
        )
    }

    /// Whether horizontal stays horizontal and vertical stays vertical.
    fn keeps_axes(&self) -> bool {
        (self.m[0][1].abs() < 1e-12 && self.m[1][0].abs() < 1e-12) && !self.reflects
    }
}

impl Sketch {
    /// The entities a copy of `ids` needs: the entities plus their defining points, in id
    /// order. Fails on missing ids.
    fn copy_set(&self, ids: &[EntityId]) -> Result<Vec<EntityId>, SketchError> {
        let mut set = std::collections::BTreeSet::new();
        for &id in ids {
            let e = self.entity(id).ok_or(SketchError::UnknownEntity(id))?;
            set.insert(id);
            set.extend(e.kind.defining_points());
        }
        Ok(set.into_iter().collect())
    }

    /// Copy `set` (closed under defining points) through `motion`. Points listed in `keep`
    /// map to themselves. Constraints wholly inside the set are copied when `copy_constraints`
    /// says so. Returns old→new ids.
    fn copy_through(
        &mut self,
        set: &[EntityId],
        motion: &Motion,
        keep: &[EntityId],
        copy_constraints: bool,
        result: &mut EditResult,
    ) -> BTreeMap<EntityId, EntityId> {
        let mut map: BTreeMap<EntityId, EntityId> = BTreeMap::new();
        // Points first, so curves can reference them.
        for &id in set {
            let e = self.entity(id).expect("live").clone();
            if let EntityKind::Point { position } = e.kind {
                if keep.contains(&id) {
                    map.insert(id, id);
                    continue;
                }
                let new = self
                    .add_entity(Entity {
                        kind: EntityKind::Point {
                            position: motion.apply(position),
                        },
                        construction: e.construction,
                        fixed: false,
                    })
                    .expect("point");
                result.created.push(new);
                map.insert(id, new);
            }
        }
        for &id in set {
            let e = self.entity(id).expect("live").clone();
            let m = |p: &EntityId| map[p];
            let kind = match e.kind {
                EntityKind::Point { .. } => continue,
                EntityKind::Line { start, end } => EntityKind::Line {
                    start: m(&start),
                    end: m(&end),
                },
                EntityKind::Circle { center, radius } => EntityKind::Circle {
                    center: m(&center),
                    radius,
                },
                // A reflection turns counter-clockwise into clockwise: swap the ends.
                EntityKind::Arc { center, start, end } => {
                    let (s, t) = if motion.reflects {
                        (end, start)
                    } else {
                        (start, end)
                    };
                    EntityKind::Arc {
                        center: m(&center),
                        start: m(&s),
                        end: m(&t),
                    }
                }
                EntityKind::Ellipse {
                    center,
                    major_radius,
                    minor_radius,
                    rotation,
                } => EntityKind::Ellipse {
                    center: m(&center),
                    major_radius,
                    minor_radius,
                    rotation: if motion.reflects {
                        motion.angle - rotation
                    } else {
                        rotation + motion.angle
                    },
                },
                EntityKind::Spline {
                    control_points,
                    degree,
                } => EntityKind::Spline {
                    control_points: control_points.iter().map(m).collect(),
                    degree,
                },
            };
            let new = self
                .add_entity(Entity {
                    kind,
                    construction: e.construction,
                    fixed: false,
                })
                .expect("copied curve references copied points");
            result.created.push(new);
            map.insert(id, new);
        }
        if copy_constraints {
            let inside: Vec<Constraint> = self
                .constraints()
                .filter(|(_, c)| c.entities().iter().all(|e| map.contains_key(e)))
                .map(|(_, c)| c.clone())
                .collect();
            for c in inside {
                use Constraint::*;
                if !motion.keeps_axes()
                    && matches!(
                        c,
                        Horizontal(_)
                            | Vertical(_)
                            | HorizontalPoints(..)
                            | VerticalPoints(..)
                            | HorizontalDistance { .. }
                            | VerticalDistance { .. }
                    )
                {
                    continue;
                }
                let copied = remap(&c, &map);
                if copied != c {
                    let _ = self.add_constraint(copied);
                }
            }
        }
        map
    }

    /// Mirror: copy `ids` (curves and points) reflected in line `axis` (Fusion's Mirror).
    /// Each copied point gets a symmetric constraint with its original about the axis, and
    /// copied circles and ellipses an equal constraint; points on the axis are shared rather
    /// than copied, so a half profile mirrors into a closed one.
    pub fn mirror(&mut self, ids: &[EntityId], axis: EntityId) -> Result<EditResult, EditError> {
        let Some(EntityKind::Line { start, end }) = self.entity(axis).map(|e| e.kind.clone())
        else {
            return Err(match self.entity(axis) {
                None => SketchError::UnknownEntity(axis).into(),
                Some(e) => EditError::UnsupportedCurve {
                    tool: "mirror axis",
                    kind: e.kind.name(),
                },
            });
        };
        let (a, b) = (
            self.point(start).expect("line end"),
            self.point(end).expect("line end"),
        );
        let d = b - a;
        if d.norm() <= self.edit_tol() {
            return Err(EditError::InvalidInput("zero-length mirror line"));
        }
        let mut set = self.copy_set(ids)?;
        set.retain(|e| *e != axis);
        let n = Vector2::new(-d.y, d.x) / d.norm();
        let tol = 10.0 * self.edit_tol();
        let keep: Vec<EntityId> = set
            .iter()
            .copied()
            .filter(|p| self.point(*p).is_some_and(|q| (q - a).dot(&n).abs() <= tol))
            .collect();
        let motion = Motion::reflection(a, d.y.atan2(d.x));
        let mut result = EditResult::default();
        let map = self.copy_through(&set, &motion, &keep, false, &mut result);
        for (&old, &new) in &map {
            if old == new {
                continue;
            }
            let c = match self.entity(old).map(|e| &e.kind) {
                Some(EntityKind::Point { .. }) => Constraint::Symmetric {
                    a: old,
                    b: new,
                    axis,
                },
                Some(EntityKind::Circle { .. } | EntityKind::Ellipse { .. }) => {
                    Constraint::Equal(old, new)
                }
                _ => continue,
            };
            let _ = self.add_constraint(c);
        }
        Ok(result)
    }

    /// Rectangular pattern: copies of `ids` on a grid. The original is the first instance
    /// and is not copied. Constraints between the patterned entities are copied onto each
    /// instance.
    pub fn rectangular_pattern(
        &mut self,
        ids: &[EntityId],
        pattern: &RectangularPattern,
    ) -> Result<EditResult, EditError> {
        let unit = |v: Vector2| {
            let n = v.norm();
            (n > 0.0 && n.is_finite())
                .then(|| v / n)
                .ok_or(EditError::InvalidInput("pattern direction is zero"))
        };
        if pattern.count == 0 || pattern.count_2 == 0 {
            return Err(EditError::InvalidInput("pattern count must be at least 1"));
        }
        let d1 = unit(pattern.direction)?;
        let d2 = match pattern.direction_2 {
            Some(v) => unit(v)?,
            None => Vector2::zeros(),
        };
        let count_2 = if pattern.direction_2.is_some() {
            pattern.count_2
        } else {
            1
        };
        let set = self.copy_set(ids)?;
        let mut result = EditResult::default();
        for j in 0..count_2 {
            for i in 0..pattern.count {
                if i == 0 && j == 0 {
                    continue;
                }
                let t = d1 * (pattern.spacing * i as f64) + d2 * (pattern.spacing_2 * j as f64);
                self.copy_through(&set, &Motion::translation(t), &[], true, &mut result);
            }
        }
        Ok(result)
    }

    /// Circular pattern: copies of `ids` rotated about a centre. The original is the first
    /// instance and is not copied. Constraints between the patterned entities are copied
    /// onto each instance (except horizontal/vertical ones, which rotation breaks).
    pub fn circular_pattern(
        &mut self,
        ids: &[EntityId],
        pattern: &CircularPattern,
    ) -> Result<EditResult, EditError> {
        if pattern.count == 0 {
            return Err(EditError::InvalidInput("pattern count must be at least 1"));
        }
        if !pattern.total_angle.is_finite() || pattern.total_angle == 0.0 {
            return Err(EditError::InvalidInput("pattern angle must be non-zero"));
        }
        let full = (pattern.total_angle.abs() - std::f64::consts::TAU).abs() < 1e-9;
        let step = if full || pattern.count == 1 {
            pattern.total_angle / pattern.count as f64
        } else {
            pattern.total_angle / (pattern.count - 1) as f64
        };
        let set = self.copy_set(ids)?;
        let mut result = EditResult::default();
        for i in 1..pattern.count {
            let motion = Motion::rotation(pattern.center, step * i as f64);
            self.copy_through(&set, &motion, &[], true, &mut result);
        }
        Ok(result)
    }
}

/// `c` with every entity replaced through `map`.
fn remap(c: &Constraint, map: &BTreeMap<EntityId, EntityId>) -> Constraint {
    use Constraint::*;
    let m = |e: &EntityId| map[e];
    match c {
        Coincident(a, b) => Coincident(m(a), m(b)),
        Collinear(a, b) => Collinear(m(a), m(b)),
        Concentric(a, b) => Concentric(m(a), m(b)),
        Midpoint { point, curve } => Midpoint {
            point: m(point),
            curve: m(curve),
        },
        Parallel(a, b) => Parallel(m(a), m(b)),
        Perpendicular(a, b) => Perpendicular(m(a), m(b)),
        Horizontal(a) => Horizontal(m(a)),
        Vertical(a) => Vertical(m(a)),
        HorizontalPoints(a, b) => HorizontalPoints(m(a), m(b)),
        VerticalPoints(a, b) => VerticalPoints(m(a), m(b)),
        Tangent(a, b) => Tangent(m(a), m(b)),
        Equal(a, b) => Equal(m(a), m(b)),
        Symmetric { a, b, axis } => Symmetric {
            a: m(a),
            b: m(b),
            axis: m(axis),
        },
        Curvature(a, b) => Curvature(m(a), m(b)),
        Distance { a, b, value } => Distance {
            a: m(a),
            b: m(b),
            value: value.clone(),
        },
        Length { line, value } => Length {
            line: m(line),
            value: value.clone(),
        },
        HorizontalDistance { a, b, value } => HorizontalDistance {
            a: m(a),
            b: m(b),
            value: value.clone(),
        },
        VerticalDistance { a, b, value } => VerticalDistance {
            a: m(a),
            b: m(b),
            value: value.clone(),
        },
        Radius { curve, value } => Radius {
            curve: m(curve),
            value: value.clone(),
        },
        Diameter { curve, value } => Diameter {
            curve: m(curve),
            value: value.clone(),
        },
        Angle { a, b, value } => Angle {
            a: m(a),
            b: m(b),
            value: value.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::SketchCurve;
    use crate::edit::assert_close;
    use crate::{ConstraintSolver, SolveRequest, SolveStatus, Solver};
    use c360_geometry::Curve2;

    #[test]
    fn mirror_half_profile_closes_it() {
        let mut s = Sketch::default();
        let axis = s.add_line_between(Point2::new(0.0, -10.0), Point2::new(0.0, 10.0));
        s.set_construction(axis, true).unwrap();
        s.set_fixed(axis, true).unwrap();
        // An open "C": (0,0) → (4,0) → arc up to (0,4)... built as polyline + arc.
        let lines = s.add_polyline(
            &[
                Point2::new(0.0, 0.0),
                Point2::new(4.0, 0.0),
                Point2::new(4.0, 3.0),
            ],
            false,
        );
        let EntityKind::Line { end: top, .. } = s.entity(lines[1]).unwrap().kind else {
            unreachable!()
        };
        let c = s.add_point(Point2::new(0.0, 3.0));
        let apex = s.add_point(Point2::new(0.0, 7.0));
        let arc = s
            .add_entity(Entity::new(EntityKind::Arc {
                center: c,
                start: top,
                end: apex,
            }))
            .unwrap();
        let before = s.entity_count();
        let r = s.mirror(&[lines[0], lines[1], arc], axis).unwrap();
        // Points on the axis ((0,0), the arc centre and apex) are shared: copies are
        // (4,0), (4,3) and three curves.
        assert_eq!(s.entity_count() - before, 5);
        let curves: Vec<_> = r.created_curves(&s).collect();
        assert_eq!(curves.len(), 3);
        let mirrored_arc = s.curve(curves[2]).unwrap();
        let SketchCurve::Arc(g) = &mirrored_arc else {
            panic!()
        };
        assert_close(g.basis.center, Point2::new(0.0, 3.0));
        let (p, q) = mirrored_arc.end_points().unwrap();
        assert_close(p, Point2::new(0.0, 7.0));
        assert_close(q, Point2::new(-4.0, 3.0));
        let profiles = s.profiles();
        assert_eq!(profiles.len(), 1);
        let expected = 2.0 * (12.0 + std::f64::consts::PI * 16.0 / 4.0);
        assert!((profiles[0].area() - expected).abs() < 0.05);
        let report = Solver::default().solve(&mut s, &SolveRequest::default());
        assert_eq!(report.status, SolveStatus::Solved);
        // Moving an original point drags its mirror image.
        let EntityKind::Line { end: corner, .. } = s.entity(lines[0]).unwrap().kind else {
            unreachable!()
        };
        s.set_point(corner, Point2::new(5.0, 0.0)).unwrap();
        let drag = Solver::default().solve(
            &mut s,
            &SolveRequest {
                drag: &[(corner, Point2::new(5.0, 0.0))],
                ..SolveRequest::default()
            },
        );
        let EntityKind::Line { end: image, .. } = s.entity(curves[0]).unwrap().kind else {
            unreachable!()
        };
        assert_eq!(drag.status, SolveStatus::Solved);
        assert!((s.point(image).unwrap().x + s.point(corner).unwrap().x).abs() < 1e-6);
    }

    #[test]
    fn rectangular_pattern_copies_geometry_and_constraints() {
        let mut s = Sketch::default();
        let c = s.add_circle(Point2::new(1.0, 1.0), 0.5);
        s.add_constraint(Constraint::Radius {
            curve: c,
            value: 0.5.into(),
        })
        .unwrap();
        let r = s
            .rectangular_pattern(
                &[c],
                &RectangularPattern {
                    direction: Vector2::new(2.0, 0.0),
                    count: 3,
                    spacing: 2.0,
                    direction_2: Some(Vector2::new(0.0, 1.0)),
                    count_2: 2,
                    spacing_2: 3.0,
                },
            )
            .unwrap();
        let circles: Vec<_> = r.created_curves(&s).collect();
        assert_eq!(circles.len(), 5);
        let centers: Vec<Point2> = circles
            .iter()
            .map(|id| match s.curve(*id).unwrap() {
                SketchCurve::Circle(g) => g.center,
                _ => panic!(),
            })
            .collect();
        assert!(
            centers
                .iter()
                .any(|p| (p - Point2::new(5.0, 4.0)).norm() < 1e-12)
        );
        let radii = s
            .constraints()
            .filter(|(_, c)| matches!(c, Constraint::Radius { .. }))
            .count();
        assert_eq!(radii, 6);
    }

    #[test]
    fn circular_pattern_full_turn() {
        let mut s = Sketch::default();
        let l = s.add_line_between(Point2::new(2.0, 0.0), Point2::new(3.0, 0.0));
        s.add_constraint(Constraint::Horizontal(l)).unwrap();
        let e = s.add_ellipse(Point2::new(5.0, 0.0), 1.0, 0.5, 0.0);
        let r = s
            .circular_pattern(
                &[l, e],
                &CircularPattern {
                    center: Point2::origin(),
                    count: 4,
                    total_angle: std::f64::consts::TAU,
                },
            )
            .unwrap();
        let curves: Vec<_> = r.created_curves(&s).collect();
        assert_eq!(curves.len(), 6);
        let (a, b) = s.curve(curves[0]).unwrap().end_points().unwrap();
        assert_close(a, Point2::new(0.0, 2.0));
        assert_close(b, Point2::new(0.0, 3.0));
        // The rotated ellipse's major axis follows the rotation.
        let ell = s.curve(curves[1]).unwrap();
        assert_close(ell.point_at(0.0), Point2::new(0.0, 6.0));
        // Horizontal is copied only onto the half-turn copy, where it still holds.
        let horizontals = s
            .constraints()
            .filter(|(_, c)| matches!(c, Constraint::Horizontal(_)))
            .count();
        assert_eq!(horizontals, 2);
    }
}
