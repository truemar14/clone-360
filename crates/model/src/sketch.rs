//! Sketch data as the document stores it.
//!
//! The document owns the sketch's entities, constraints and driving dimensions so it can
//! save, undo and reference them. Regeneration ([`crate::regen`]) converts them to a
//! `c360_sketch::Sketch`, solves it and finds its regions. [`PassthroughSolver`] and
//! [`find_profiles`] are a constraint-free fallback kept for tests.

use std::collections::{BTreeMap, BTreeSet};

use c360_core_math::Point2;
use serde::{Deserialize, Serialize};

use crate::ids::{FeatureId, ParamId, SketchEntityId};
use crate::naming::PlaneRef;

/// The geometry of a sketch curve, in sketch-plane coordinates (mm).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SketchCurve {
    /// A straight segment between two sketch points.
    Line {
        /// Start point entity.
        start: SketchEntityId,
        /// End point entity.
        end: SketchEntityId,
    },
    /// A counter-clockwise circular arc.
    Arc {
        /// Centre point entity.
        center: SketchEntityId,
        /// Start point entity (on the circle).
        start: SketchEntityId,
        /// End point entity (on the circle).
        end: SketchEntityId,
    },
    /// A full circle.
    Circle {
        /// Centre point entity.
        center: SketchEntityId,
        /// Radius in mm.
        radius: f64,
    },
    /// A clamped uniform B-spline through its control points (first and last are its
    /// ends).
    Spline {
        /// Control point entities, at least two.
        control_points: Vec<SketchEntityId>,
        /// Polynomial degree (clamped to the control point count minus one).
        degree: u32,
    },
}

impl SketchCurve {
    /// The point entities that define this curve.
    pub fn points(&self) -> Vec<SketchEntityId> {
        match self {
            SketchCurve::Line { start, end } => vec![*start, *end],
            SketchCurve::Arc { center, start, end } => vec![*center, *start, *end],
            SketchCurve::Circle { center, .. } => vec![*center],
            SketchCurve::Spline { control_points, .. } => control_points.clone(),
        }
    }
}

/// A sketch entity: a point or a curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SketchEntity {
    /// A point at a position in the sketch plane.
    Point {
        /// Position (mm).
        position: [f64; 2],
    },
    /// A curve; construction curves are ignored when finding profiles.
    Curve {
        /// The geometry.
        curve: SketchCurve,
        /// Construction (reference-only) geometry.
        #[serde(default)]
        construction: bool,
    },
}

/// A geometric constraint between sketch entities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SketchConstraint {
    /// Two points coincide, or a point lies on a curve.
    Coincident(SketchEntityId, SketchEntityId),
    /// A line is horizontal.
    Horizontal(SketchEntityId),
    /// A line is vertical.
    Vertical(SketchEntityId),
    /// Two points lie on one horizontal line.
    HorizontalPoints(SketchEntityId, SketchEntityId),
    /// Two points lie on one vertical line.
    VerticalPoints(SketchEntityId, SketchEntityId),
    /// Two lines lie on the same infinite line.
    Collinear(SketchEntityId, SketchEntityId),
    /// Curvature continuity where two curves meet.
    Curvature(SketchEntityId, SketchEntityId),
    /// Two lines are parallel.
    Parallel(SketchEntityId, SketchEntityId),
    /// Two lines are perpendicular.
    Perpendicular(SketchEntityId, SketchEntityId),
    /// Two curves are tangent.
    Tangent(SketchEntityId, SketchEntityId),
    /// Two curves have equal length or radius.
    Equal(SketchEntityId, SketchEntityId),
    /// Two arcs or circles share a centre.
    Concentric(SketchEntityId, SketchEntityId),
    /// A point is the midpoint of a line.
    Midpoint {
        /// The point.
        point: SketchEntityId,
        /// The line.
        line: SketchEntityId,
    },
    /// Two entities are symmetric about a line.
    Symmetric {
        /// First entity.
        a: SketchEntityId,
        /// Second entity.
        b: SketchEntityId,
        /// Symmetry line.
        line: SketchEntityId,
    },
    /// An entity cannot move.
    Fix(SketchEntityId),
}

/// What a driving dimension measures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DimensionKind {
    /// Distance between two points (or a point and a line).
    Distance(SketchEntityId, SketchEntityId),
    /// Horizontal distance between two points.
    Horizontal(SketchEntityId, SketchEntityId),
    /// Vertical distance between two points.
    Vertical(SketchEntityId, SketchEntityId),
    /// Length of a line.
    Length(SketchEntityId),
    /// Radius of an arc or circle.
    Radius(SketchEntityId),
    /// Diameter of an arc or circle.
    Diameter(SketchEntityId),
    /// Angle between two lines.
    Angle(SketchEntityId, SketchEntityId),
}

/// A driving dimension whose value comes from a parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SketchDimension {
    /// What it measures.
    pub kind: DimensionKind,
    /// The parameter holding its value.
    pub param: ParamId,
}

/// The stored definition of a sketch feature.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SketchData {
    /// The plane or planar face the sketch lies on.
    pub plane: PlaneRef,
    /// Points and curves by id.
    pub entities: BTreeMap<SketchEntityId, SketchEntity>,
    /// Geometric constraints.
    #[serde(default)]
    pub constraints: Vec<SketchConstraint>,
    /// Driving dimensions.
    #[serde(default)]
    pub dimensions: Vec<SketchDimension>,
    /// Body edges projected into the sketch. Their curves are fixed and follow the edge
    /// when the model changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projections: Vec<ProjectedEdge>,
    next_entity: u32,
}

/// Where a body edge lands on a sketch plane, in sketch coordinates (mm).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProjectedCurve {
    /// A straight edge.
    Line {
        /// Start.
        start: [f64; 2],
        /// End.
        end: [f64; 2],
    },
    /// A circular arc, counter-clockwise from `start` to `end` in the sketch.
    Arc {
        /// Centre.
        center: [f64; 2],
        /// Start.
        start: [f64; 2],
        /// End.
        end: [f64; 2],
    },
    /// A full circle.
    Circle {
        /// Centre.
        center: [f64; 2],
        /// Radius.
        radius: f64,
    },
}

impl ProjectedCurve {
    /// Whether `self` and `other` are the same curve on the sketch plane (a line in
    /// either direction), within `tol` mm.
    pub fn same_as(&self, other: &ProjectedCurve, tol: f64) -> bool {
        let eq = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) <= tol;
        match (*self, *other) {
            (Self::Line { start: a, end: b }, Self::Line { start: c, end: d }) => {
                (eq(a, c) && eq(b, d)) || (eq(a, d) && eq(b, c))
            }
            (
                Self::Arc {
                    center: a,
                    start: b,
                    end: c,
                },
                Self::Arc {
                    center: d,
                    start: e,
                    end: f,
                },
            ) => eq(a, d) && eq(b, e) && eq(c, f),
            (
                Self::Circle {
                    center: a,
                    radius: r,
                },
                Self::Circle {
                    center: b,
                    radius: s,
                },
            ) => eq(a, b) && (r - s).abs() <= tol,
            _ => false,
        }
    }
}

/// A body edge projected onto the sketch plane (Project): regeneration moves the curve's
/// points, and a circle's radius, to where the edge projects now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectedEdge {
    /// The edge.
    pub edge: crate::naming::TopoRef,
    /// The curve that shows it in the sketch.
    pub curve: SketchEntityId,
}

impl SketchData {
    /// The sketch origin: a fixed point at (0, 0) of the sketch plane that every sketch
    /// has, so geometry can be constrained to it. It is not stored in `entities`;
    /// constraints and dimensions may still refer to it.
    pub const ORIGIN: SketchEntityId = SketchEntityId(0);

    /// An empty sketch on `plane`.
    pub fn new(plane: PlaneRef) -> Self {
        Self {
            plane,
            entities: BTreeMap::new(),
            constraints: Vec::new(),
            dimensions: Vec::new(),
            projections: Vec::new(),
            next_entity: 1,
        }
    }

    fn add(&mut self, entity: SketchEntity) -> SketchEntityId {
        let id = SketchEntityId(self.next_entity);
        self.next_entity += 1;
        self.entities.insert(id, entity);
        id
    }

    /// Add a point.
    pub fn add_point(&mut self, x: f64, y: f64) -> SketchEntityId {
        self.add(SketchEntity::Point { position: [x, y] })
    }

    /// Add a curve.
    pub fn add_curve(&mut self, curve: SketchCurve) -> SketchEntityId {
        self.add(SketchEntity::Curve {
            curve,
            construction: false,
        })
    }

    /// Add a projected body edge: a fixed curve that follows `edge`. Returns the curve.
    pub fn add_projection(
        &mut self,
        edge: crate::naming::TopoRef,
        at: &ProjectedCurve,
    ) -> SketchEntityId {
        let curve = match *at {
            ProjectedCurve::Line { start, end } => self.add_line(start, end),
            ProjectedCurve::Arc { center, start, end } => self.add_arc(center, start, end),
            ProjectedCurve::Circle { center, radius } => self.add_circle(center, radius),
        };
        let mut fixed = self
            .curve(curve)
            .map(SketchCurve::points)
            .unwrap_or_default();
        fixed.push(curve);
        self.constraints
            .extend(fixed.into_iter().map(SketchConstraint::Fix));
        self.projections.push(ProjectedEdge { edge, curve });
        curve
    }

    /// Where projected curve `curve` is stored now.
    pub fn projected_curve(&self, curve: SketchEntityId) -> Option<ProjectedCurve> {
        let at = |p: SketchEntityId| self.point(p).map(|p| [p.x, p.y]);
        Some(match self.curve(curve)? {
            SketchCurve::Line { start, end } => ProjectedCurve::Line {
                start: at(*start)?,
                end: at(*end)?,
            },
            SketchCurve::Arc { center, start, end } => ProjectedCurve::Arc {
                center: at(*center)?,
                start: at(*start)?,
                end: at(*end)?,
            },
            SketchCurve::Circle { center, radius } => ProjectedCurve::Circle {
                center: at(*center)?,
                radius: *radius,
            },
            SketchCurve::Spline { .. } => return None,
        })
    }

    /// Move projected curve `curve` to `at`. Fails when the curve is gone or is a
    /// different kind of curve.
    pub fn move_projection(
        &mut self,
        curve: SketchEntityId,
        at: &ProjectedCurve,
    ) -> Result<(), String> {
        let Some(SketchEntity::Curve { curve: c, .. }) = self.entities.get_mut(&curve) else {
            return Err("its sketch curve is gone".into());
        };
        let moves: Vec<(SketchEntityId, [f64; 2])> = match (c, *at) {
            (SketchCurve::Line { start, end }, ProjectedCurve::Line { start: a, end: b }) => {
                vec![(*start, a), (*end, b)]
            }
            (
                SketchCurve::Arc { center, start, end },
                ProjectedCurve::Arc {
                    center: c0,
                    start: a,
                    end: b,
                },
            ) => vec![(*center, c0), (*start, a), (*end, b)],
            (
                SketchCurve::Circle { center, radius },
                ProjectedCurve::Circle {
                    center: c0,
                    radius: r,
                },
            ) => {
                *radius = r;
                vec![(*center, c0)]
            }
            _ => return Err("its edge changed shape".into()),
        };
        for (p, at) in moves {
            self.set_point(p, at);
        }
        Ok(())
    }

    /// Add a line between two new points; returns the line id.
    pub fn add_line(&mut self, a: [f64; 2], b: [f64; 2]) -> SketchEntityId {
        let start = self.add_point(a[0], a[1]);
        let end = self.add_point(b[0], b[1]);
        self.add_curve(SketchCurve::Line { start, end })
    }

    /// Add a closed polyline through `corners` sharing endpoints; returns the line ids.
    pub fn add_polygon(&mut self, corners: &[[f64; 2]]) -> Vec<SketchEntityId> {
        let points: Vec<_> = corners.iter().map(|c| self.add_point(c[0], c[1])).collect();
        (0..points.len())
            .map(|i| {
                self.add_curve(SketchCurve::Line {
                    start: points[i],
                    end: points[(i + 1) % points.len()],
                })
            })
            .collect()
    }

    /// Add an axis-aligned rectangle from two corners; returns its four line ids.
    pub fn add_rectangle(&mut self, a: [f64; 2], b: [f64; 2]) -> Vec<SketchEntityId> {
        self.add_polygon(&[a, [b[0], a[1]], b, [a[0], b[1]]])
    }

    /// Add a circle with a new centre point; returns the circle id.
    pub fn add_circle(&mut self, center: [f64; 2], radius: f64) -> SketchEntityId {
        let c = self.add_point(center[0], center[1]);
        self.add_curve(SketchCurve::Circle { center: c, radius })
    }

    /// The position of a point entity.
    pub fn point(&self, id: SketchEntityId) -> Option<Point2> {
        match self.entities.get(&id) {
            Some(SketchEntity::Point { position }) => Some(Point2::new(position[0], position[1])),
            _ => None,
        }
    }

    /// Parameters driving this sketch's dimensions.
    pub fn parameters(&self) -> Vec<ParamId> {
        self.dimensions.iter().map(|d| d.param).collect()
    }

    /// Add a counter-clockwise arc about `center` from `start` to `end` (the end is moved
    /// onto the circle through `start`); returns the arc id.
    pub fn add_arc(&mut self, center: [f64; 2], start: [f64; 2], end: [f64; 2]) -> SketchEntityId {
        let r = (start[0] - center[0]).hypot(start[1] - center[1]);
        let (dx, dy) = (end[0] - center[0], end[1] - center[1]);
        let d = dx.hypot(dy).max(f64::MIN_POSITIVE);
        let end = [center[0] + dx / d * r, center[1] + dy / d * r];
        let center = self.add_point(center[0], center[1]);
        let start = self.add_point(start[0], start[1]);
        let end = self.add_point(end[0], end[1]);
        self.add_curve(SketchCurve::Arc { center, start, end })
    }

    /// Add a spline through new control points; returns the spline id.
    pub fn add_spline(&mut self, control_points: &[[f64; 2]], degree: u32) -> SketchEntityId {
        let control_points = control_points
            .iter()
            .map(|p| self.add_point(p[0], p[1]))
            .collect();
        self.add_curve(SketchCurve::Spline {
            control_points,
            degree,
        })
    }

    /// Move a point entity. Returns false if `id` is not a stored point.
    pub fn set_point(&mut self, id: SketchEntityId, position: [f64; 2]) -> bool {
        match self.entities.get_mut(&id) {
            Some(SketchEntity::Point { position: p }) => {
                *p = position;
                true
            }
            _ => false,
        }
    }

    /// The curve stored under `id`, if it is one.
    pub fn curve(&self, id: SketchEntityId) -> Option<&SketchCurve> {
        match self.entities.get(&id) {
            Some(SketchEntity::Curve { curve, .. }) => Some(curve),
            _ => None,
        }
    }

    /// Whether `id` is a construction curve.
    pub fn is_construction(&self, id: SketchEntityId) -> bool {
        matches!(
            self.entities.get(&id),
            Some(SketchEntity::Curve {
                construction: true,
                ..
            })
        )
    }

    /// Mark a curve as construction or normal geometry. Returns false for points.
    pub fn set_construction(&mut self, id: SketchEntityId, value: bool) -> bool {
        match self.entities.get_mut(&id) {
            Some(SketchEntity::Curve { construction, .. }) => {
                *construction = value;
                true
            }
            _ => false,
        }
    }

    /// Curves that use point `id`.
    pub fn curves_using(&self, id: SketchEntityId) -> Vec<SketchEntityId> {
        self.entities
            .iter()
            .filter_map(|(&c, e)| match e {
                SketchEntity::Curve { curve, .. } if curve.points().contains(&id) => Some(c),
                _ => None,
            })
            .collect()
    }

    /// Delete entities the way Fusion does: a deleted point takes the curves built on it,
    /// a deleted curve takes its points unless another curve shares them, and every
    /// constraint and dimension on a deleted entity goes too. Returns the parameters of
    /// the dimensions removed, which the caller should delete once the sketch is saved.
    pub fn remove(&mut self, ids: &[SketchEntityId]) -> Vec<ParamId> {
        // The origin is not stored and is never deleted.
        let mut gone: std::collections::BTreeSet<SketchEntityId> = ids
            .iter()
            .copied()
            .filter(|id| self.entities.contains_key(id))
            .collect();
        // Curves on a deleted point.
        let on_deleted: Vec<_> = self
            .entities
            .iter()
            .filter_map(|(&c, e)| match e {
                SketchEntity::Curve { curve, .. }
                    if curve.points().iter().any(|p| gone.contains(p)) =>
                {
                    Some(c)
                }
                _ => None,
            })
            .collect();
        gone.extend(on_deleted);
        // Points only deleted curves used.
        let curves: Vec<SketchCurve> = gone
            .iter()
            .filter_map(|c| self.curve(*c).cloned())
            .collect();
        for curve in curves {
            for p in curve.points() {
                if p != Self::ORIGIN && self.curves_using(p).iter().all(|c| gone.contains(c)) {
                    gone.insert(p);
                }
            }
        }
        for id in &gone {
            self.entities.remove(id);
        }
        self.projections.retain(|p| !gone.contains(&p.curve));
        self.constraints
            .retain(|c| c.entities().iter().all(|e| !gone.contains(e)));
        let mut params = Vec::new();
        self.dimensions.retain(|d| {
            let keep = d.kind.entities().iter().all(|e| !gone.contains(e));
            if !keep {
                params.push(d.param);
            }
            keep
        });
        params
    }
}

impl SketchConstraint {
    /// The entities the constraint refers to.
    pub fn entities(&self) -> Vec<SketchEntityId> {
        use SketchConstraint as C;
        match *self {
            C::Horizontal(a) | C::Vertical(a) | C::Fix(a) => vec![a],
            C::Coincident(a, b)
            | C::HorizontalPoints(a, b)
            | C::VerticalPoints(a, b)
            | C::Collinear(a, b)
            | C::Curvature(a, b)
            | C::Parallel(a, b)
            | C::Perpendicular(a, b)
            | C::Tangent(a, b)
            | C::Equal(a, b)
            | C::Concentric(a, b) => vec![a, b],
            C::Midpoint { point, line } => vec![point, line],
            C::Symmetric { a, b, line } => vec![a, b, line],
        }
    }
}

impl DimensionKind {
    /// The entities the dimension measures.
    pub fn entities(&self) -> Vec<SketchEntityId> {
        use DimensionKind as D;
        match *self {
            D::Length(a) | D::Radius(a) | D::Diameter(a) => vec![a],
            D::Distance(a, b) | D::Horizontal(a, b) | D::Vertical(a, b) | D::Angle(a, b) => {
                vec![a, b]
            }
        }
    }

    /// Whether the dimension is an angle (its parameter is in degrees).
    pub fn is_angle(&self) -> bool {
        matches!(self, DimensionKind::Angle(..))
    }
}

/// A sketch after solving: final point positions and circle radii.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SolvedSketch {
    /// Solved point positions.
    pub points: BTreeMap<SketchEntityId, Point2>,
    /// Solved radii of circles.
    pub radii: BTreeMap<SketchEntityId, f64>,
}

/// Solves a sketch's constraints and dimensions.
pub trait SketchSolver: std::fmt::Debug {
    /// Solve `sketch`, given each dimension's parameter value (internal units, same order
    /// as `sketch.dimensions`). Return final positions or a message for the feature's
    /// error state.
    fn solve(&mut self, sketch: &SketchData, dimensions: &[f64]) -> Result<SolvedSketch, String>;
}

/// A solver that ignores constraints and returns the stored geometry. Used until the
/// `c360-sketch` solver is wired in.
#[derive(Debug, Default, Clone, Copy)]
pub struct PassthroughSolver;

impl SketchSolver for PassthroughSolver {
    fn solve(&mut self, sketch: &SketchData, _: &[f64]) -> Result<SolvedSketch, String> {
        let mut solved = SolvedSketch::default();
        for (&id, entity) in &sketch.entities {
            match entity {
                SketchEntity::Point { position } => {
                    solved
                        .points
                        .insert(id, Point2::new(position[0], position[1]));
                }
                SketchEntity::Curve {
                    curve: SketchCurve::Circle { radius, .. },
                    ..
                } => {
                    solved.radii.insert(id, *radius);
                }
                SketchEntity::Curve { .. } => {}
            }
        }
        Ok(solved)
    }
}

/// A persistent reference to a closed region of a sketch: the sketch plus the set of
/// curves bounding the region (outer loop and holes). Stable as long as those curves
/// exist, regardless of where the solver moves them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProfileRef {
    /// The sketch feature.
    pub sketch: FeatureId,
    /// Bounding curves, sorted.
    pub curves: Vec<SketchEntityId>,
    /// A point inside the region when it was picked, in whole micrometres of sketch
    /// coordinates. Tells apart regions bounded by the same curves (the lens and the two
    /// crescents of two overlapping circles); `None` takes the first match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<[i64; 2]>,
}

impl ProfileRef {
    /// A reference to the region of `sketch` bounded by `curves`, picked at `seed` (mm).
    pub fn new(sketch: FeatureId, mut curves: Vec<SketchEntityId>, seed: Option<Point2>) -> Self {
        curves.sort();
        curves.dedup();
        Self {
            sketch,
            curves,
            seed: seed.map(|p| [(p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64]),
        }
    }

    /// The seed point in mm, if any.
    pub fn seed_point(&self) -> Option<Point2> {
        self.seed
            .map(|[x, y]| Point2::new(x as f64 / 1000.0, y as f64 / 1000.0))
    }
}

/// One closed loop of curves in traversal order.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileLoop {
    /// Curves in order around the loop.
    pub curves: Vec<SketchEntityId>,
    /// Signed area (positive counter-clockwise), mm².
    pub area: f64,
}

/// A region: an outer loop minus the loops directly inside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// Outer boundary.
    pub outer: ProfileLoop,
    /// Holes.
    pub inner: Vec<ProfileLoop>,
}

impl Profile {
    /// The persistent key of this region's curves.
    pub fn curve_set(&self) -> Vec<SketchEntityId> {
        let mut set: BTreeSet<SketchEntityId> = self.outer.curves.iter().copied().collect();
        for l in &self.inner {
            set.extend(l.curves.iter().copied());
        }
        set.into_iter().collect()
    }
}

/// Sample a loop's curves into a polygon (for area and containment tests).
fn polygon(
    sketch: &SketchData,
    solved: &SolvedSketch,
    curves: &[(SketchEntityId, bool)],
) -> Vec<Point2> {
    let mut out = Vec::new();
    for &(id, forward) in curves {
        let Some(SketchEntity::Curve { curve, .. }) = sketch.entities.get(&id) else {
            continue;
        };
        let pt = |p: &SketchEntityId| solved.points.get(p).copied();
        let mut samples: Vec<Point2> = match curve {
            SketchCurve::Line { start, end } => match (pt(start), pt(end)) {
                (Some(a), Some(b)) => vec![a, b],
                _ => continue,
            },
            SketchCurve::Arc { center, start, end } => {
                let (Some(c), Some(s), Some(e)) = (pt(center), pt(start), pt(end)) else {
                    continue;
                };
                let r = (s - c).norm();
                let a0 = (s.y - c.y).atan2(s.x - c.x);
                let mut a1 = (e.y - c.y).atan2(e.x - c.x);
                if a1 <= a0 {
                    a1 += std::f64::consts::TAU;
                }
                (0..=16)
                    .map(|i| {
                        let a = a0 + (a1 - a0) * f64::from(i) / 16.0;
                        Point2::new(c.x + r * a.cos(), c.y + r * a.sin())
                    })
                    .collect()
            }
            SketchCurve::Circle { center, .. } => {
                let (Some(c), Some(r)) = (pt(center), solved.radii.get(&id)) else {
                    continue;
                };
                (0..64)
                    .map(|i| {
                        let a = std::f64::consts::TAU * f64::from(i) / 64.0;
                        Point2::new(c.x + r * a.cos(), c.y + r * a.sin())
                    })
                    .collect()
            }
            // The control polygon is close enough for area and containment estimates.
            SketchCurve::Spline { control_points, .. } => {
                match control_points.iter().map(pt).collect::<Option<Vec<_>>>() {
                    Some(points) => points,
                    None => continue,
                }
            }
        };
        if !forward {
            samples.reverse();
        }
        // Drop the duplicated joint with the previous curve.
        if out.last() == samples.first() {
            samples.remove(0);
        }
        out.extend(samples);
    }
    out
}

fn signed_area(poly: &[Point2]) -> f64 {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        / 2.0
}

fn contains(poly: &[Point2], p: Point2) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

/// Find the closed regions of a solved sketch.
///
/// Circles are loops on their own; lines and arcs form loops when they chain end to end
/// through shared point entities (or points within 1e-6 mm). Loops nested inside another
/// loop become holes of the smallest loop containing them. Intersecting curves are not
/// split; that needs the real sketch crate's region finder.
pub fn find_profiles(sketch: &SketchData, solved: &SolvedSketch) -> Vec<Profile> {
    const EPS: f64 = 1e-6;
    let mut loops: Vec<(Vec<(SketchEntityId, bool)>, Vec<Point2>)> = Vec::new();

    // Canonical endpoint ids so coincident-but-distinct points join.
    let point_ids: Vec<SketchEntityId> = solved.points.keys().copied().collect();
    let canonical = |p: SketchEntityId| -> SketchEntityId {
        let Some(pos) = solved.points.get(&p) else {
            return p;
        };
        point_ids
            .iter()
            .copied()
            .find(|q| (solved.points[q] - pos).norm() <= EPS)
            .unwrap_or(p)
    };

    let mut open: BTreeMap<SketchEntityId, (SketchEntityId, SketchEntityId)> = BTreeMap::new();
    for (&id, entity) in &sketch.entities {
        let SketchEntity::Curve {
            curve,
            construction: false,
        } = entity
        else {
            continue;
        };
        match curve {
            SketchCurve::Circle { .. } => {
                let path = vec![(id, true)];
                let poly = polygon(sketch, solved, &path);
                if poly.len() >= 3 {
                    loops.push((path, poly));
                }
            }
            SketchCurve::Line { start, end } | SketchCurve::Arc { start, end, .. } => {
                open.insert(id, (canonical(*start), canonical(*end)));
            }
            SketchCurve::Spline { control_points, .. } => {
                if let (Some(s), Some(e)) = (control_points.first(), control_points.last()) {
                    open.insert(id, (canonical(*s), canonical(*e)));
                }
            }
        }
    }

    // Walk chains through vertices of degree two.
    let mut used = BTreeSet::new();
    for (&first, &(s0, e0)) in &open {
        if used.contains(&first) {
            continue;
        }
        let mut path = vec![(first, true)];
        let mut visited = BTreeSet::from([first]);
        let mut at = e0;
        let closed = loop {
            if at == s0 {
                break true;
            }
            let next = open.iter().find(|(id, (s, e))| {
                !visited.contains(*id) && !used.contains(*id) && (*s == at || *e == at)
            });
            match next {
                Some((&id, &(s, e))) => {
                    let forward = s == at;
                    path.push((id, forward));
                    visited.insert(id);
                    at = if forward { e } else { s };
                }
                None => break false,
            }
        };
        if closed {
            used.extend(visited);
            let poly = polygon(sketch, solved, &path);
            if poly.len() >= 3 && signed_area(&poly).abs() > EPS {
                loops.push((path, poly));
            }
        }
    }

    // Nest loops: each loop's parent is the smallest loop containing it.
    let areas: Vec<f64> = loops.iter().map(|(_, p)| signed_area(p)).collect();
    let parent: Vec<Option<usize>> = (0..loops.len())
        .map(|i| {
            (0..loops.len())
                .filter(|&j| j != i && areas[j].abs() > areas[i].abs())
                .filter(|&j| contains(&loops[j].1, loops[i].1[0]))
                .min_by(|&a, &b| areas[a].abs().total_cmp(&areas[b].abs()))
        })
        .collect();
    let to_loop = |i: usize| ProfileLoop {
        curves: loops[i].0.iter().map(|(c, _)| *c).collect(),
        area: areas[i],
    };
    (0..loops.len())
        .map(|i| Profile {
            outer: to_loop(i),
            inner: (0..loops.len())
                .filter(|&j| parent[j] == Some(i))
                .map(to_loop)
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {

    #[test]
    fn removing_a_line_from_the_origin_keeps_origin_constraints() {
        let mut d = SketchData::new(PlaneRef::Origin {
            component: crate::ids::ComponentId(0),
            plane: crate::naming::OriginPlane::XY,
        });
        let p = d.add_point(3.0, 4.0);
        d.constraints
            .push(SketchConstraint::Coincident(p, SketchData::ORIGIN));
        let end = d.add_point(10.0, 0.0);
        let line = d.add_curve(SketchCurve::Line {
            start: SketchData::ORIGIN,
            end,
        });
        d.remove(&[line]);
        assert!(d.curve(line).is_none());
        assert!(d.point(end).is_none(), "its own end point goes");
        assert_eq!(d.constraints.len(), 1, "the origin constraint stays");
    }

    use super::*;
    use crate::ids::ComponentId;
    use crate::naming::OriginPlane;

    fn sketch() -> SketchData {
        SketchData::new(PlaneRef::Origin {
            component: ComponentId(1),
            plane: OriginPlane::XY,
        })
    }

    #[test]
    fn rectangle_with_hole_gives_two_regions() {
        let mut s = sketch();
        let rect = s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
        let hole = s.add_circle([20.0, 10.0], 5.0);
        let solved = PassthroughSolver.solve(&s, &[]).unwrap();
        let profiles = find_profiles(&s, &solved);
        assert_eq!(profiles.len(), 2);
        let outer = profiles
            .iter()
            .find(|p| p.outer.curves.len() == 4)
            .expect("rectangle region");
        assert!((outer.outer.area.abs() - 800.0).abs() < 1e-9);
        assert_eq!(outer.inner.len(), 1);
        assert_eq!(outer.inner[0].curves, [hole]);
        let mut expected = rect.clone();
        expected.push(hole);
        expected.sort();
        assert_eq!(outer.curve_set(), expected);
        let disc = profiles.iter().find(|p| p.outer.curves == [hole]).unwrap();
        assert!(disc.inner.is_empty());
    }

    #[test]
    fn open_chains_and_construction_curves_are_not_profiles() {
        let mut s = sketch();
        s.add_line([0.0, 0.0], [10.0, 0.0]);
        let c = s.add_circle([0.0, 0.0], 3.0);
        if let Some(SketchEntity::Curve { construction, .. }) = s.entities.get_mut(&c) {
            *construction = true;
        }
        let solved = PassthroughSolver.solve(&s, &[]).unwrap();
        assert!(find_profiles(&s, &solved).is_empty());
    }

    #[test]
    fn separate_points_at_the_same_spot_still_close_a_loop() {
        let mut s = sketch();
        s.add_line([0.0, 0.0], [10.0, 0.0]);
        s.add_line([10.0, 0.0], [0.0, 10.0]);
        s.add_line([0.0, 10.0], [0.0, 0.0]);
        let solved = PassthroughSolver.solve(&s, &[]).unwrap();
        let profiles = find_profiles(&s, &solved);
        assert_eq!(profiles.len(), 1);
        assert!((profiles[0].outer.area.abs() - 50.0).abs() < 1e-9);
    }
}
