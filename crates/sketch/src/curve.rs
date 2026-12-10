//! The exact geometry of sketch curves as [`c360_geometry::Curve2`] values.
//!
//! Sketch entities store their curves by reference to point entities (so the solver can move
//! them and constraints can address them). [`Sketch::curve`] resolves those references into
//! a [`SketchCurve`]: a closed enum over the geometry crate's curve types, which every
//! consumer (profiles, editing tools, export, the viewport) evaluates through the
//! [`Curve2`] trait instead of keeping its own curve math.

use c360_core_math::{Aabb2, Interval, Point2, Similarity2, UnitVector2, Vector2};
use c360_geometry::{Circle2, Curve2, CurveEval2, Ellipse2, Line2, Trimmed};

use crate::entity::{EntityId, EntityKind};
use crate::sketch::Sketch;
use crate::spline;

const TAU: f64 = std::f64::consts::TAU;

/// The geometry of one sketch curve, in sketch coordinates.
///
/// Parameterisations (what [`Curve2::point_at`] takes):
///
/// - a line runs from its start point (`t = 0`) to its end point (`t = 1`);
/// - circles and arcs use the polar angle around the centre in radians, measured from the
///   sketch x axis; an arc runs counter-clockwise from its start point's angle (in
///   `(-π, π]`) to that plus its sweep, so its range may extend past `π`;
/// - an ellipse uses the eccentric angle from its major axis (the longer semi-axis), over
///   `[0, 2π]`;
/// - a spline runs over `[0, 1]`.
///
/// Circles and ellipses are periodic, so parameters on them may be shifted by whole turns.
#[derive(Debug, Clone, PartialEq)]
pub enum SketchCurve {
    /// A line segment over `[0, 1]`.
    Line(Trimmed<Line2>),
    /// A full circle.
    Circle(Circle2),
    /// A counter-clockwise circular arc.
    Arc(Trimmed<Circle2>),
    /// A full ellipse.
    Ellipse(Ellipse2),
    /// A clamped uniform B-spline.
    Spline(BSpline2),
}

impl SketchCurve {
    /// The segment from `a` to `b`. A zero-length segment is allowed (sketches can hold one
    /// while being edited); it evaluates to `a` everywhere.
    pub fn line(a: Point2, b: Point2) -> Self {
        Self::Line(Trimmed::new(
            Line2 {
                origin: a,
                direction: b - a,
            },
            Interval::UNIT,
        ))
    }

    /// A circle with angle zero along the sketch x axis. A zero or negative radius is kept
    /// as given (the solver may pass through one).
    pub fn circle(center: Point2, radius: f64) -> Self {
        Self::Circle(Circle2 {
            center,
            radius,
            x_axis: UnitVector2::new_unchecked(Vector2::x()),
        })
    }

    /// The counter-clockwise arc around `center` from `start` to the angle of `end`, with
    /// the radius of `start`. Equal start and end angles make a full turn.
    pub fn arc(center: Point2, start: Point2, end: Point2) -> Self {
        let t0 = (start.y - center.y).atan2(start.x - center.x);
        let sweep = ((end.y - center.y).atan2(end.x - center.x) - t0).rem_euclid(TAU);
        let Self::Circle(circle) = Self::circle(center, (start - center).norm()) else {
            unreachable!()
        };
        Self::Arc(Trimmed::new(
            circle,
            Interval {
                min: t0,
                max: t0 + if sweep > 0.0 { sweep } else { TAU },
            },
        ))
    }

    /// An ellipse from the sketch's description (semi-axis along the local x axis, semi-axis
    /// along the local y axis, rotation of the local x axis). The result's major axis is the
    /// longer of the two, so when `y_radius > x_radius` the parameterisation starts a quarter
    /// turn later than the local x axis.
    pub fn ellipse(center: Point2, x_radius: f64, y_radius: f64, rotation: f64) -> Self {
        let (s, c) = rotation.sin_cos();
        let x = Vector2::new(c, s);
        let (axis, major, minor) = if y_radius > x_radius {
            (Vector2::new(-s, c), y_radius, x_radius)
        } else {
            (x, x_radius, y_radius)
        };
        Self::Ellipse(Ellipse2 {
            center,
            major_axis: UnitVector2::new_unchecked(axis),
            major_radius: major,
            minor_radius: minor,
        })
    }

    /// Whether the curve is closed (a circle or an ellipse).
    pub fn is_closed(&self) -> bool {
        matches!(self, Self::Circle(_) | Self::Ellipse(_))
    }

    /// The start and end point of an open curve, `None` for a closed one.
    pub fn end_points(&self) -> Option<(Point2, Point2)> {
        if self.is_closed() {
            return None;
        }
        let d = self.domain();
        Some((self.point_at(d.min), self.point_at(d.max)))
    }

    /// Bring a parameter into the domain: wrapped by whole turns on closed curves, clamped
    /// on open ones.
    pub fn normalize(&self, t: f64) -> f64 {
        let d = self.domain();
        if self.is_closed() {
            d.min + (t - d.min).rem_euclid(TAU)
        } else {
            d.clamp(t)
        }
    }

    /// Arc length over `range` (numerically integrated; exact for lines).
    pub fn length(&self, range: Interval) -> f64 {
        match self {
            Self::Line(l) => l.basis.direction.norm() * range.length(),
            Self::Circle(c) => c.radius.abs() * range.length(),
            Self::Arc(a) => a.basis.radius.abs() * range.length(),
            _ => {
                // Composite Simpson's rule on |C'(t)|.
                let n = 2 * (self.sample_hint() * 4).max(16);
                let h = range.length() / n as f64;
                let speed = |t: f64| self.tangent_at(t).norm();
                let mut sum = speed(range.min) + speed(range.max);
                for i in 1..n {
                    let w = if i % 2 == 1 { 4.0 } else { 2.0 };
                    sum += w * speed(range.min + h * i as f64);
                }
                sum * h / 3.0
            }
        }
    }
}

macro_rules! dispatch {
    ($self:ident, $c:ident => $e:expr) => {
        match $self {
            SketchCurve::Line($c) => $e,
            SketchCurve::Circle($c) => $e,
            SketchCurve::Arc($c) => $e,
            SketchCurve::Ellipse($c) => $e,
            SketchCurve::Spline($c) => $e,
        }
    };
}

impl Curve2 for SketchCurve {
    fn domain(&self) -> Interval {
        dispatch!(self, c => c.domain())
    }

    fn period(&self) -> Option<f64> {
        match self {
            Self::Circle(_) | Self::Ellipse(_) => Some(TAU),
            _ => None,
        }
    }

    fn eval(&self, t: f64) -> CurveEval2 {
        dispatch!(self, c => c.eval(t))
    }

    fn bounding_box(&self, range: Interval) -> Aabb2 {
        dispatch!(self, c => c.bounding_box(range))
    }

    fn closest_point(&self, p: &Point2, range: Interval) -> c360_geometry::CurveProjection2 {
        dispatch!(self, c => c.closest_point(p, range))
    }

    fn sample_hint(&self) -> usize {
        dispatch!(self, c => c.sample_hint())
    }

    fn transformed(&self, xf: &Similarity2) -> Self {
        match self {
            Self::Line(c) => Self::Line(c.transformed(xf)),
            Self::Circle(c) => Self::Circle(c.transformed(xf)),
            Self::Arc(c) => Self::Arc(c.transformed(xf)),
            Self::Ellipse(c) => Self::Ellipse(c.transformed(xf)),
            Self::Spline(c) => Self::Spline(c.transformed(xf)),
        }
    }
}

/// A clamped, uniform, non-rational B-spline over `[0, 1]`: the sketch's control-point
/// spline. The curve starts at the first control point and ends at the last.
#[derive(Debug, Clone, PartialEq)]
pub struct BSpline2 {
    /// Requested polynomial degree (the effective degree is clamped to
    /// `control_points.len() - 1` and at least 1).
    pub degree: u32,
    /// Control points, at least two.
    pub control_points: Vec<Point2>,
}

impl BSpline2 {
    /// A spline through its control polygon. Returns `None` with fewer than two points.
    pub fn new(degree: u32, control_points: Vec<Point2>) -> Option<Self> {
        (control_points.len() >= 2).then_some(Self {
            degree,
            control_points,
        })
    }

    /// The degree actually used for evaluation.
    pub fn effective_degree(&self) -> usize {
        spline::effective_degree(self.control_points.len(), self.degree)
    }

    /// Number of polynomial spans.
    pub fn spans(&self) -> usize {
        self.control_points.len() - self.effective_degree()
    }

    /// The full clamped uniform knot vector on `[0, 1]`.
    pub fn knots(&self) -> Vec<f64> {
        spline::clamped_knots(self.control_points.len(), self.effective_degree())
    }

    fn ctrl(&self) -> Vec<[f64; 2]> {
        self.control_points.iter().map(|p| [p.x, p.y]).collect()
    }
}

impl Curve2 for BSpline2 {
    fn domain(&self) -> Interval {
        Interval::UNIT
    }

    fn eval(&self, t: f64) -> CurveEval2 {
        let [p, d1, d2] = spline::eval2(self.degree, &self.ctrl(), t.clamp(0.0, 1.0));
        CurveEval2 {
            point: Point2::new(p[0], p[1]),
            d1: Vector2::new(d1[0], d1[1]),
            d2: Vector2::new(d2[0], d2[1]),
        }
    }

    fn bounding_box(&self, range: Interval) -> Aabb2 {
        let range = range.intersection(&Interval::UNIT);
        if range.is_empty() {
            return Aabb2::EMPTY;
        }
        if range == Interval::UNIT {
            // The convex hull property: the control polygon bounds the curve.
            return Aabb2::from_points(&self.control_points);
        }
        // Sample densely and pad by the largest deviation a span can have from its chords.
        let n = self.sample_hint() * 8;
        let pts: Vec<Point2> = range.samples(n).map(|t| self.point_at(t)).collect();
        let chord = pts
            .windows(2)
            .map(|w| (w[1] - w[0]).norm())
            .fold(0.0, f64::max);
        Aabb2::from_points(&pts).expanded(chord)
    }

    fn sample_hint(&self) -> usize {
        (self.spans() * 8).max(16)
    }

    fn transformed(&self, xf: &Similarity2) -> Self {
        Self {
            degree: self.degree,
            control_points: self.control_points.iter().map(|p| xf * p).collect(),
        }
    }
}

impl Sketch {
    /// The exact geometry of a curve entity, or `None` for points and for missing or
    /// broken entities (a curve whose defining points were removed through
    /// [`entity_mut`](Self::entity_mut)).
    pub fn curve(&self, id: EntityId) -> Option<SketchCurve> {
        let pt = |p: EntityId| self.point(p);
        Some(match &self.entity(id)?.kind {
            EntityKind::Point { .. } => return None,
            &EntityKind::Line { start, end } => SketchCurve::line(pt(start)?, pt(end)?),
            &EntityKind::Circle { center, radius } => SketchCurve::circle(pt(center)?, radius),
            &EntityKind::Arc { center, start, end } => {
                SketchCurve::arc(pt(center)?, pt(start)?, pt(end)?)
            }
            &EntityKind::Ellipse {
                center,
                major_radius,
                minor_radius,
                rotation,
            } => SketchCurve::ellipse(pt(center)?, major_radius, minor_radius, rotation),
            EntityKind::Spline {
                control_points,
                degree,
            } => SketchCurve::Spline(BSpline2::new(
                *degree,
                control_points
                    .iter()
                    .map(|&p| pt(p))
                    .collect::<Option<Vec<_>>>()?,
            )?),
        })
    }

    /// The point at parameter `t` on a curve entity (see [`SketchCurve`] for the
    /// parameterisations), or `None` for points and missing or broken entities.
    pub fn curve_point(&self, id: EntityId, t: f64) -> Option<Point2> {
        self.curve(id).map(|c| c.point_at(t))
    }

    /// The parameter range of a curve entity (see [`SketchCurve`]).
    pub fn curve_domain(&self, id: EntityId) -> Option<(f64, f64)> {
        self.curve(id).map(|c| {
            let d = c.domain();
            (d.min, d.max)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Point2, b: Point2) -> bool {
        (a - b).norm() < 1e-12
    }

    #[test]
    fn line_and_arc_keep_the_sketch_parameterisation() {
        let l = SketchCurve::line(Point2::new(1.0, 1.0), Point2::new(3.0, 2.0));
        assert!(close(l.point_at(0.5), Point2::new(2.0, 1.5)));
        assert_eq!(l.domain(), Interval::UNIT);

        let a = SketchCurve::arc(
            Point2::origin(),
            Point2::new(0.0, -2.0),
            Point2::new(0.0, 2.0),
        );
        let d = a.domain();
        assert!((d.min + std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!((d.length() - std::f64::consts::PI).abs() < 1e-12);
        assert!(close(a.point_at(0.0), Point2::new(2.0, 0.0)));
        assert_eq!(
            a.end_points()
                .map(|(s, _)| close(s, Point2::new(0.0, -2.0))),
            Some(true)
        );
    }

    #[test]
    fn ellipse_with_longer_local_y_axis_is_normalised() {
        let e = SketchCurve::ellipse(Point2::origin(), 1.0, 3.0, 0.0);
        let SketchCurve::Ellipse(g) = &e else {
            unreachable!()
        };
        assert_eq!((g.major_radius, g.minor_radius), (3.0, 1.0));
        // Parameter 0 is on the major axis.
        assert!(close(e.point_at(0.0), Point2::new(0.0, 3.0)));
        assert!(close(
            e.point_at(std::f64::consts::FRAC_PI_2),
            Point2::new(-1.0, 0.0)
        ));
    }

    #[test]
    fn spline_bounds_and_length() {
        let s = BSpline2::new(
            3,
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 2.0),
                Point2::new(3.0, 2.0),
                Point2::new(4.0, 0.0),
            ],
        )
        .unwrap();
        let b = s.bounding_box(Interval::new(0.25, 0.75));
        for t in Interval::new(0.25, 0.75).samples(50) {
            assert!(b.contains(&s.point_at(t)));
        }
        let c = SketchCurve::Spline(s);
        let n = 4000;
        let poly: f64 = (0..n)
            .map(|i| {
                let (a, b) = (i as f64 / n as f64, (i + 1) as f64 / n as f64);
                (c.point_at(b) - c.point_at(a)).norm()
            })
            .sum();
        assert!((c.length(Interval::UNIT) - poly).abs() < 1e-6);
    }

    #[test]
    fn closest_point_on_trimmed_arc() {
        let a = SketchCurve::arc(
            Point2::origin(),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
        );
        let p = a.project(&Point2::new(-1.0, -0.1));
        // Outside the quarter arc the nearest point is an end.
        assert!(close(p.point, Point2::new(1.0, 0.0)) || close(p.point, Point2::new(0.0, 1.0)));
        let q = a.project(&Point2::new(2.0, 2.0));
        assert!((q.t - std::f64::consts::FRAC_PI_4).abs() < 1e-9);
    }
}
