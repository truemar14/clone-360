//! Infinite straight lines in 2D and 3D. Bounded segments are [`Trimmed`](crate::Trimmed)
//! lines, built with [`Line3::segment`] / [`Line2::segment`].

use c360_core_math::{Aabb2, Aabb3, Interval, Point2, Point3, Similarity2, Similarity3, Tolerance};
use c360_core_math::{Vector2, Vector3};

use crate::GeometryError;
use crate::curve::{
    Curve2, Curve3, CurveEval2, CurveEval3, CurveProjection2, CurveProjection3, Trimmed,
};

/// An infinite line `C(t) = origin + t · direction` in 3D.
///
/// `direction` need not be unit length: [`Line3::through`] makes `t = 0` and `t = 1` the
/// two given points, which is what a sketch segment wants, and keeps the parameterisation
/// unchanged under any affine transform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line3 {
    /// The point at `t = 0`.
    pub origin: Point3,
    /// Velocity `C'(t)`; never zero.
    pub direction: Vector3,
}

impl Line3 {
    /// A line through `origin` with velocity `direction`.
    pub fn new(origin: Point3, direction: Vector3) -> Result<Self, GeometryError> {
        if direction.norm() <= Tolerance::ZERO_LENGTH {
            return Err(GeometryError::Degenerate("line direction is zero"));
        }
        Ok(Self { origin, direction })
    }

    /// The line with `C(0) = a` and `C(1) = b`. Fails if the points coincide within `tol`.
    pub fn through(a: Point3, b: Point3, tol: &Tolerance) -> Result<Self, GeometryError> {
        if tol.points_coincide(&a, &b) {
            return Err(GeometryError::Degenerate("line through coincident points"));
        }
        Ok(Self {
            origin: a,
            direction: b - a,
        })
    }

    /// The segment from `a` (t = 0) to `b` (t = 1).
    pub fn segment(a: Point3, b: Point3, tol: &Tolerance) -> Result<Trimmed<Self>, GeometryError> {
        Ok(Trimmed::new(Self::through(a, b, tol)?, Interval::UNIT))
    }

    /// The unit direction.
    pub fn unit_direction(&self) -> Vector3 {
        self.direction.normalize()
    }

    /// The parameter of the orthogonal projection of `p` onto the line.
    pub fn parameter_at(&self, p: &Point3) -> f64 {
        (p - self.origin).dot(&self.direction) / self.direction.norm_squared()
    }

    /// Distance from `p` to the (infinite) line.
    pub fn distance_to(&self, p: &Point3) -> f64 {
        (p - self.point_at(self.parameter_at(p))).norm()
    }
}

impl Curve3 for Line3 {
    fn domain(&self) -> Interval {
        Interval::UNBOUNDED
    }

    fn eval(&self, t: f64) -> CurveEval3 {
        CurveEval3 {
            point: self.origin + self.direction * t,
            d1: self.direction,
            d2: Vector3::zeros(),
        }
    }

    fn bounding_box(&self, range: Interval) -> Aabb3 {
        if range.is_empty() {
            return Aabb3::EMPTY;
        }
        let mut b = Aabb3::EMPTY;
        for i in 0..3 {
            let (lo, hi) = linear_extent(self.origin[i], self.direction[i], range);
            b.min[i] = lo;
            b.max[i] = hi;
        }
        b
    }

    fn closest_point(&self, p: &Point3, range: Interval) -> CurveProjection3 {
        if range.is_empty() {
            return crate::curve::NO_PROJECTION3;
        }
        let t = range.clamp(self.parameter_at(p));
        let point = self.point_at(t);
        CurveProjection3 {
            t,
            point,
            distance: (point - p).norm(),
        }
    }

    fn sample_hint(&self) -> usize {
        2
    }

    fn transformed(&self, xf: &Similarity3) -> Self {
        Self {
            origin: xf * self.origin,
            direction: xf * self.direction,
        }
    }
}

/// An infinite line `C(t) = origin + t · direction` in 2D. See [`Line3`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line2 {
    /// The point at `t = 0`.
    pub origin: Point2,
    /// Velocity `C'(t)`; never zero.
    pub direction: Vector2,
}

impl Line2 {
    /// A line through `origin` with velocity `direction`.
    pub fn new(origin: Point2, direction: Vector2) -> Result<Self, GeometryError> {
        if direction.norm() <= Tolerance::ZERO_LENGTH {
            return Err(GeometryError::Degenerate("line direction is zero"));
        }
        Ok(Self { origin, direction })
    }

    /// The line with `C(0) = a` and `C(1) = b`. Fails if the points coincide within `tol`.
    pub fn through(a: Point2, b: Point2, tol: &Tolerance) -> Result<Self, GeometryError> {
        if tol.points2_coincide(&a, &b) {
            return Err(GeometryError::Degenerate("line through coincident points"));
        }
        Ok(Self {
            origin: a,
            direction: b - a,
        })
    }

    /// The segment from `a` (t = 0) to `b` (t = 1).
    pub fn segment(a: Point2, b: Point2, tol: &Tolerance) -> Result<Trimmed<Self>, GeometryError> {
        Ok(Trimmed::new(Self::through(a, b, tol)?, Interval::UNIT))
    }

    /// The unit direction.
    pub fn unit_direction(&self) -> Vector2 {
        self.direction.normalize()
    }

    /// The unit normal pointing to the left of the direction of travel.
    pub fn left_normal(&self) -> Vector2 {
        let d = self.unit_direction();
        Vector2::new(-d.y, d.x)
    }

    /// The parameter of the orthogonal projection of `p` onto the line.
    pub fn parameter_at(&self, p: &Point2) -> f64 {
        (p - self.origin).dot(&self.direction) / self.direction.norm_squared()
    }

    /// Signed distance from `p` to the line, positive on the left.
    pub fn signed_distance(&self, p: &Point2) -> f64 {
        (p - self.origin).dot(&self.left_normal())
    }
}

impl Curve2 for Line2 {
    fn domain(&self) -> Interval {
        Interval::UNBOUNDED
    }

    fn eval(&self, t: f64) -> CurveEval2 {
        CurveEval2 {
            point: self.origin + self.direction * t,
            d1: self.direction,
            d2: Vector2::zeros(),
        }
    }

    fn bounding_box(&self, range: Interval) -> Aabb2 {
        if range.is_empty() {
            return Aabb2::EMPTY;
        }
        let mut b = Aabb2::EMPTY;
        for i in 0..2 {
            let (lo, hi) = linear_extent(self.origin[i], self.direction[i], range);
            b.min[i] = lo;
            b.max[i] = hi;
        }
        b
    }

    fn closest_point(&self, p: &Point2, range: Interval) -> CurveProjection2 {
        if range.is_empty() {
            return crate::curve::NO_PROJECTION2;
        }
        let t = range.clamp(self.parameter_at(p));
        let point = self.point_at(t);
        CurveProjection2 {
            t,
            point,
            distance: (point - p).norm(),
        }
    }

    fn sample_hint(&self) -> usize {
        2
    }

    fn transformed(&self, xf: &Similarity2) -> Self {
        Self {
            origin: xf * self.origin,
            direction: xf * self.direction,
        }
    }
}

/// The range of `o + d·t` over `t ∈ range`, handling infinite ranges without producing NaN
/// for `d = 0`.
fn linear_extent(o: f64, d: f64, range: Interval) -> (f64, f64) {
    if d == 0.0 {
        return (o, o);
    }
    let a = o + d * range.min;
    let b = o + d * range.max;
    (a.min(b), a.max(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_endpoints_and_midpoint() {
        let tol = Tolerance::DEFAULT;
        let seg = Line3::segment(Point3::origin(), Point3::new(2.0, 0.0, 0.0), &tol).unwrap();
        assert_eq!(seg.point_at(0.5), Point3::new(1.0, 0.0, 0.0));
        assert_eq!(seg.domain(), Interval::UNIT);
        let bb = seg.bounding_box(seg.domain());
        assert_eq!(bb.min, Point3::origin());
        assert_eq!(bb.max, Point3::new(2.0, 0.0, 0.0));
    }

    #[test]
    fn degenerate_line_rejected() {
        let tol = Tolerance::DEFAULT;
        let p = Point3::new(1.0, 1.0, 1.0);
        assert!(Line3::through(p, p + Vector3::new(1e-9, 0.0, 0.0), &tol).is_err());
        assert!(Line3::new(p, Vector3::zeros()).is_err());
        assert!(Line2::new(Point2::origin(), Vector2::zeros()).is_err());
    }

    #[test]
    fn projection_clamps_to_segment() {
        let tol = Tolerance::DEFAULT;
        let seg = Line3::segment(Point3::origin(), Point3::new(1.0, 0.0, 0.0), &tol).unwrap();
        let mid = seg.project(&Point3::new(0.25, 3.0, 4.0));
        assert!((mid.t - 0.25).abs() < 1e-15 && (mid.distance - 5.0).abs() < 1e-12);
        let past = seg.project(&Point3::new(7.0, 0.0, 0.0));
        assert_eq!(past.t, 1.0);
        let line = seg.basis;
        assert!((line.project(&Point3::new(7.0, 0.0, 0.0)).t - 7.0).abs() < 1e-15);
    }

    #[test]
    fn unbounded_box_has_no_nan() {
        let line = Line3::new(Point3::new(1.0, 2.0, 3.0), Vector3::x()).unwrap();
        let bb = line.bounding_box(line.domain());
        assert_eq!(bb.min.y, 2.0);
        assert_eq!(bb.max.z, 3.0);
        assert!(bb.min.x.is_infinite() && bb.max.x.is_infinite());
    }

    #[test]
    fn line2_signed_distance_is_left_positive() {
        let l = Line2::new(Point2::origin(), Vector2::new(2.0, 0.0)).unwrap();
        assert!((l.signed_distance(&Point2::new(5.0, 3.0)) - 3.0).abs() < 1e-15);
        assert!((l.signed_distance(&Point2::new(5.0, -1.0)) + 1.0).abs() < 1e-15);
    }

    #[test]
    fn similarity_preserves_parameterisation() {
        let tol = Tolerance::DEFAULT;
        let line =
            Line3::through(Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 2.0, 0.0), &tol).unwrap();
        let xf = Similarity3::new(
            Vector3::new(1.0, 2.0, 3.0),
            Vector3::new(0.3, -0.2, 1.0),
            2.5,
        );
        let moved = line.transformed(&xf);
        for t in [-1.0, 0.0, 0.3, 4.0] {
            assert!((moved.point_at(t) - xf * line.point_at(t)).norm() < 1e-12);
        }
    }
}
