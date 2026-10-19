//! Circles in 2D and 3D, parameterised by angle. Arcs are [`Trimmed`] circles.

use std::f64::consts::TAU;

use c360_core_math::{
    Aabb2, Aabb3, Frame3, Interval, Point2, Point3, Similarity2, Similarity3, Tolerance, Vector2,
    Vector3, predicates,
};

use crate::GeometryError;
use crate::curve::{
    Curve2, Curve3, CurveEval2, CurveEval3, CurveProjection2, CurveProjection3, Trimmed,
};
use crate::numeric::{trig_extent, wrap};

/// A full circle `C(t) = O + r (cos t · x + sin t · y)` in the XY plane of `frame`.
///
/// The parameter is the angle in radians from the frame's X axis, counter-clockwise about
/// its Z axis; the domain is `[0, 2π]` and the curve is periodic.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Circle3 {
    /// Centre at the origin, plane normal along `z`, angle zero along `x`.
    pub frame: Frame3,
    /// Radius, strictly positive.
    pub radius: f64,
}

impl Circle3 {
    /// A circle of the given radius in the XY plane of `frame`.
    pub fn new(frame: Frame3, radius: f64) -> Result<Self, GeometryError> {
        check_radius(radius)?;
        Ok(Self { frame, radius })
    }

    /// A circle with the given centre, plane normal and radius; angle zero is an arbitrary
    /// but deterministic direction in the plane.
    pub fn from_center_normal(
        center: Point3,
        normal: Vector3,
        radius: f64,
    ) -> Result<Self, GeometryError> {
        let frame = Frame3::from_normal(center, normal)
            .ok_or(GeometryError::Degenerate("circle normal is zero"))?;
        Self::new(frame, radius)
    }

    /// The circle through three points, oriented so that `a → b → c` runs
    /// counter-clockwise and angle zero points at `a`. Fails if the points are collinear
    /// within `tol`.
    pub fn through_points(
        a: &Point3,
        b: &Point3,
        c: &Point3,
        tol: &Tolerance,
    ) -> Result<Self, GeometryError> {
        let (ab, ac) = (b - a, c - a);
        let n = ab.cross(&ac);
        let n2 = n.norm_squared();
        if n.norm() <= tol.linear * ab.norm().max(ac.norm()) {
            return Err(GeometryError::Degenerate("circle through collinear points"));
        }
        // Circumcentre in barycentric-free form.
        let center =
            a + (ac.norm_squared() * n.cross(&ab) + ab.norm_squared() * ac.cross(&n)) / (2.0 * n2);
        let frame = Frame3::new(center, n, a - center)
            .ok_or(GeometryError::Degenerate("circle through collinear points"))?;
        Self::new(frame, (a - center).norm())
    }

    /// The centre point.
    pub fn center(&self) -> Point3 {
        self.frame.origin
    }

    /// The arc from `start` to `end` (radians, `start < end`, at most one turn apart).
    pub fn arc(&self, start: f64, end: f64) -> Trimmed<Self> {
        Trimmed::new(*self, Interval::new(start, end))
    }

    /// The angle of the projection of `p` onto the circle's plane, in `[0, 2π)`. Returns
    /// zero for points on the axis.
    pub fn angle_of(&self, p: &Point3) -> f64 {
        let l = self.frame.to_local(p);
        if l.x == 0.0 && l.y == 0.0 {
            return 0.0;
        }
        l.y.atan2(l.x).rem_euclid(TAU)
    }
}

impl Curve3 for Circle3 {
    fn domain(&self) -> Interval {
        Interval::new(0.0, TAU)
    }

    fn period(&self) -> Option<f64> {
        Some(TAU)
    }

    fn eval(&self, t: f64) -> CurveEval3 {
        let (s, c) = t.sin_cos();
        let (x, y) = (self.frame.x.into_inner(), self.frame.y.into_inner());
        let r = self.radius;
        CurveEval3 {
            point: self.frame.origin + (x * c + y * s) * r,
            d1: (y * c - x * s) * r,
            d2: -(x * c + y * s) * r,
        }
    }

    fn bounding_box(&self, range: Interval) -> Aabb3 {
        let range = crate::curve::clip_range(self.domain(), self.period(), range);
        if range.is_empty() {
            return Aabb3::EMPTY;
        }
        let (x, y) = (self.frame.x.into_inner(), self.frame.y.into_inner());
        let mut b = Aabb3::EMPTY;
        for i in 0..3 {
            let (lo, hi) = trig_extent(self.radius * x[i], self.radius * y[i], range);
            b.min[i] = self.frame.origin[i] + lo;
            b.max[i] = self.frame.origin[i] + hi;
        }
        b
    }

    fn closest_point(&self, p: &Point3, range: Interval) -> CurveProjection3 {
        let range = crate::curve::clip_range(self.domain(), self.period(), range);
        let t = nearest_angle(self.angle_of(p), range, |t| (self.point_at(t) - p).norm());
        let point = self.point_at(t);
        CurveProjection3 {
            t,
            point,
            distance: (point - p).norm(),
        }
    }

    fn sample_hint(&self) -> usize {
        8
    }

    fn transformed(&self, xf: &Similarity3) -> Self {
        Self {
            frame: self.frame.transformed_similarity(xf),
            radius: self.radius * xf.scaling(),
        }
    }
}

/// A full circle `C(t) = center + r (cos t, sin t)` in the plane, counter-clockwise, with
/// angle zero along +X. Domain `[0, 2π]`, periodic.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Circle2 {
    /// Centre.
    pub center: Point2,
    /// Radius, strictly positive.
    pub radius: f64,
}

impl Circle2 {
    /// A circle with the given centre and radius.
    pub fn new(center: Point2, radius: f64) -> Result<Self, GeometryError> {
        check_radius(radius)?;
        Ok(Self { center, radius })
    }

    /// The circle through three points. Fails if they are collinear within `tol`.
    pub fn through_points(
        a: &Point2,
        b: &Point2,
        c: &Point2,
        tol: &Tolerance,
    ) -> Result<Self, GeometryError> {
        let (ab, ac) = (b - a, c - a);
        let d = 2.0 * ab.perp(&ac);
        if predicates::orient2d(a, b, c) == 0.0
            || d.abs() <= 2.0 * tol.linear * ab.norm().max(ac.norm())
        {
            return Err(GeometryError::Degenerate("circle through collinear points"));
        }
        let (b2, c2) = (ab.norm_squared(), ac.norm_squared());
        let center = a + Vector2::new(ac.y * b2 - ab.y * c2, ab.x * c2 - ac.x * b2) / d;
        Self::new(center, (a - center).norm())
    }

    /// The counter-clockwise arc from `start` to `end` (radians, `start < end`).
    pub fn arc(&self, start: f64, end: f64) -> Trimmed<Self> {
        Trimmed::new(*self, Interval::new(start, end))
    }

    /// The angle of `p` around the centre, in `[0, 2π)` (zero at the centre itself).
    pub fn angle_of(&self, p: &Point2) -> f64 {
        let d = p - self.center;
        if d.x == 0.0 && d.y == 0.0 {
            return 0.0;
        }
        d.y.atan2(d.x).rem_euclid(TAU)
    }
}

impl Curve2 for Circle2 {
    fn domain(&self) -> Interval {
        Interval::new(0.0, TAU)
    }

    fn period(&self) -> Option<f64> {
        Some(TAU)
    }

    fn eval(&self, t: f64) -> CurveEval2 {
        let (s, c) = t.sin_cos();
        let r = self.radius;
        CurveEval2 {
            point: self.center + Vector2::new(c, s) * r,
            d1: Vector2::new(-s, c) * r,
            d2: Vector2::new(-c, -s) * r,
        }
    }

    fn bounding_box(&self, range: Interval) -> Aabb2 {
        let range = crate::curve::clip_range(self.domain(), self.period(), range);
        if range.is_empty() {
            return Aabb2::EMPTY;
        }
        let (x0, x1) = trig_extent(self.radius, 0.0, range);
        let (y0, y1) = trig_extent(0.0, self.radius, range);
        Aabb2 {
            min: self.center + Vector2::new(x0, y0),
            max: self.center + Vector2::new(x1, y1),
        }
    }

    fn closest_point(&self, p: &Point2, range: Interval) -> CurveProjection2 {
        let range = crate::curve::clip_range(self.domain(), self.period(), range);
        let t = nearest_angle(self.angle_of(p), range, |t| (self.point_at(t) - p).norm());
        let point = self.point_at(t);
        CurveProjection2 {
            t,
            point,
            distance: (point - p).norm(),
        }
    }

    fn sample_hint(&self) -> usize {
        8
    }

    fn transformed(&self, xf: &Similarity2) -> Self {
        Self {
            center: xf * self.center,
            radius: self.radius * xf.scaling(),
        }
    }
}

fn check_radius(radius: f64) -> Result<(), GeometryError> {
    if radius.is_finite() && radius > Tolerance::ZERO_LENGTH {
        Ok(())
    } else {
        Err(GeometryError::Degenerate(
            "radius must be positive and finite",
        ))
    }
}

/// The angle in `range` nearest to `theta` on a circle (distance to a point is unimodal in
/// angle, so outside the arc the nearer endpoint wins).
pub(crate) fn nearest_angle(theta: f64, range: Interval, dist: impl Fn(f64) -> f64) -> f64 {
    let t = wrap(theta, range.min, TAU);
    if t <= range.max {
        return t;
    }
    if dist(range.min) <= dist(range.max) {
        range.min
    } else {
        range.max
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tilted() -> Circle3 {
        let frame = Frame3::new(
            Point3::new(1.0, -2.0, 0.5),
            Vector3::new(0.2, 0.4, 1.0),
            Vector3::x(),
        )
        .unwrap();
        Circle3::new(frame, 3.0).unwrap()
    }

    #[test]
    fn quarter_arc_end_point() {
        let c = Circle3::new(Frame3::world(), 2.0).unwrap();
        let arc = c.arc(0.0, std::f64::consts::FRAC_PI_2);
        let end = arc.point_at(arc.domain().max);
        assert!(Tolerance::DEFAULT.points_coincide(&end, &Point3::new(0.0, 2.0, 0.0)));
    }

    #[test]
    fn through_points_recovers_circle() {
        let c = tilted();
        let (a, b, d) = (c.point_at(0.3), c.point_at(2.0), c.point_at(4.0));
        let fit = Circle3::through_points(&a, &b, &d, &Tolerance::DEFAULT).unwrap();
        assert!((fit.radius - 3.0).abs() < 1e-12);
        assert!((fit.center() - c.center()).norm() < 1e-12);
        assert!((fit.frame.z.into_inner() - c.frame.z.into_inner()).norm() < 1e-12);
        assert!(fit.point_at(0.0) == a || (fit.point_at(0.0) - a).norm() < 1e-12);
        let tol = Tolerance::DEFAULT;
        assert!(
            Circle3::through_points(
                &Point3::origin(),
                &Point3::new(1.0, 1.0, 1.0),
                &Point3::new(2.0, 2.0, 2.0),
                &tol
            )
            .is_err()
        );
    }

    #[test]
    fn circle2_through_points() {
        let tol = Tolerance::DEFAULT;
        let c = Circle2::through_points(
            &Point2::new(1.0, 0.0),
            &Point2::new(0.0, 1.0),
            &Point2::new(-1.0, 0.0),
            &tol,
        )
        .unwrap();
        assert!((c.radius - 1.0).abs() < 1e-14 && c.center.coords.norm() < 1e-14);
        assert!(
            Circle2::through_points(
                &Point2::origin(),
                &Point2::new(1.0, 1.0),
                &Point2::new(2.0, 2.0),
                &tol
            )
            .is_err()
        );
    }

    #[test]
    fn projection_onto_arc_picks_endpoint_outside() {
        let c = Circle2::new(Point2::origin(), 1.0).unwrap();
        let arc = c.arc(0.0, 1.0);
        let p = arc.project(&Point2::new(-2.0, 0.1));
        assert_eq!(p.t, 1.0);
        let q = arc.project(&Point2::new(2.0, 2.0 * 0.5f64.tan()));
        assert!((q.t - 0.5).abs() < 1e-14);
        assert!((q.distance - (2.0 / 0.5f64.cos() - 1.0)).abs() < 1e-12);
    }

    #[test]
    fn arc_across_zero_angle() {
        let c = Circle2::new(Point2::origin(), 1.0).unwrap();
        let arc = c.arc(TAU - 0.5, TAU + 0.5);
        let q = arc.project(&Point2::new(3.0, 0.0));
        assert!((q.t - TAU).abs() < 1e-12, "{}", q.t);
        let bb = arc.bounding_box(arc.domain());
        assert!((bb.max.x - 1.0).abs() < 1e-15);
        assert!((bb.min.x - 0.5f64.cos()).abs() < 1e-12);
    }

    #[test]
    fn bounding_box_of_tilted_circle_is_tight() {
        let c = tilted();
        let bb = c.bounding_box(c.domain());
        let mut dense = Aabb3::EMPTY;
        for t in c.domain().samples(10_000) {
            dense.include(&c.point_at(t));
        }
        assert!(bb.expanded(1e-12).contains(&dense.min) && bb.expanded(1e-12).contains(&dense.max));
        assert!((bb.min - dense.min).norm() < 1e-6 && (bb.max - dense.max).norm() < 1e-6);
    }

    #[test]
    fn similarity_scales_radius() {
        let c = tilted();
        let xf = Similarity3::new(
            Vector3::new(4.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.3),
            0.5,
        );
        let m = c.transformed(&xf);
        assert!((m.radius - 1.5).abs() < 1e-15);
        for t in [0.0, 1.0, 5.0] {
            assert!((m.point_at(t) - xf * c.point_at(t)).norm() < 1e-12);
        }
    }
}
