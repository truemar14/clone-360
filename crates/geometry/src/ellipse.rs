//! Ellipses in 2D and 3D, parameterised by eccentric angle.

use std::f64::consts::TAU;

use c360_core_math::{
    Aabb2, Aabb3, Frame3, Interval, Point2, Point3, Similarity2, Similarity3, Tolerance,
    UnitVector2, Vector2,
};

use crate::GeometryError;
use crate::curve::{Curve2, Curve3, CurveEval2, CurveEval3, Trimmed, clip_range};
use crate::numeric::trig_extent;

/// A full ellipse `C(t) = O + a cos t · x + b sin t · y` in the XY plane of `frame`, with
/// `a ≥ b > 0`.
///
/// `t` is the eccentric angle (not the polar angle of the point). Domain `[0, 2π]`,
/// periodic, counter-clockwise about the frame's Z axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ellipse3 {
    /// Centre at the origin, major axis along `x`, normal along `z`.
    pub frame: Frame3,
    /// Semi-major axis `a`.
    pub major_radius: f64,
    /// Semi-minor axis `b`.
    pub minor_radius: f64,
}

impl Ellipse3 {
    /// An ellipse in the XY plane of `frame` with its major axis along the frame's X axis.
    /// Requires `major_radius ≥ minor_radius > 0`.
    pub fn new(frame: Frame3, major_radius: f64, minor_radius: f64) -> Result<Self, GeometryError> {
        check_radii(major_radius, minor_radius)?;
        Ok(Self {
            frame,
            major_radius,
            minor_radius,
        })
    }

    /// The centre point.
    pub fn center(&self) -> Point3 {
        self.frame.origin
    }

    /// The counter-clockwise arc between two eccentric angles, wrapping through zero when
    /// `end ≤ start`.
    pub fn arc(&self, start: f64, end: f64) -> Trimmed<Self> {
        Trimmed::new(*self, crate::curve::ccw_range(start, end))
    }

    /// The foci, on the major axis.
    pub fn foci(&self) -> [Point3; 2] {
        let c = (self.major_radius.powi(2) - self.minor_radius.powi(2)).sqrt();
        let x = self.frame.x.into_inner();
        [self.frame.origin + x * c, self.frame.origin - x * c]
    }
}

impl Curve3 for Ellipse3 {
    fn domain(&self) -> Interval {
        Interval::new(0.0, TAU)
    }

    fn period(&self) -> Option<f64> {
        Some(TAU)
    }

    fn eval(&self, t: f64) -> CurveEval3 {
        let (s, c) = t.sin_cos();
        let x = self.frame.x.into_inner() * self.major_radius;
        let y = self.frame.y.into_inner() * self.minor_radius;
        CurveEval3 {
            point: self.frame.origin + x * c + y * s,
            d1: y * c - x * s,
            d2: -(x * c + y * s),
        }
    }

    fn bounding_box(&self, range: Interval) -> Aabb3 {
        let range = clip_range(self.domain(), self.period(), range);
        if range.is_empty() {
            return Aabb3::EMPTY;
        }
        let x = self.frame.x.into_inner() * self.major_radius;
        let y = self.frame.y.into_inner() * self.minor_radius;
        let mut b = Aabb3::EMPTY;
        for i in 0..3 {
            let (lo, hi) = trig_extent(x[i], y[i], range);
            b.min[i] = self.frame.origin[i] + lo;
            b.max[i] = self.frame.origin[i] + hi;
        }
        b
    }

    fn sample_hint(&self) -> usize {
        32
    }

    fn transformed(&self, xf: &Similarity3) -> Self {
        Self {
            frame: self.frame.transformed_similarity(xf),
            major_radius: self.major_radius * xf.scaling().abs(),
            minor_radius: self.minor_radius * xf.scaling().abs(),
        }
    }
}

/// A full ellipse `C(t) = center + a cos t · u + b sin t · u⊥` in the plane, where `u` is
/// the unit major axis and `u⊥` it rotated a quarter turn counter-clockwise; `a ≥ b > 0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ellipse2 {
    /// Centre.
    pub center: Point2,
    /// Unit direction of the major axis.
    pub major_axis: UnitVector2,
    /// Semi-major axis `a`.
    pub major_radius: f64,
    /// Semi-minor axis `b`.
    pub minor_radius: f64,
}

impl Ellipse2 {
    /// An ellipse with the given centre, major-axis direction and radii
    /// (`major_radius ≥ minor_radius > 0`).
    pub fn new(
        center: Point2,
        major_axis: Vector2,
        major_radius: f64,
        minor_radius: f64,
    ) -> Result<Self, GeometryError> {
        check_radii(major_radius, minor_radius)?;
        let major_axis = UnitVector2::try_new(major_axis, Tolerance::ZERO_LENGTH)
            .ok_or(GeometryError::Degenerate("ellipse axis is zero"))?;
        Ok(Self {
            center,
            major_axis,
            major_radius,
            minor_radius,
        })
    }

    /// The counter-clockwise arc between two eccentric angles, wrapping through zero when
    /// `end ≤ start`.
    pub fn arc(&self, start: f64, end: f64) -> Trimmed<Self> {
        Trimmed::new(*self, crate::curve::ccw_range(start, end))
    }

    fn axes(&self) -> (Vector2, Vector2) {
        let u = self.major_axis.into_inner();
        (
            u * self.major_radius,
            Vector2::new(-u.y, u.x) * self.minor_radius,
        )
    }
}

impl Curve2 for Ellipse2 {
    fn domain(&self) -> Interval {
        Interval::new(0.0, TAU)
    }

    fn period(&self) -> Option<f64> {
        Some(TAU)
    }

    fn eval(&self, t: f64) -> CurveEval2 {
        let (s, c) = t.sin_cos();
        let (x, y) = self.axes();
        CurveEval2 {
            point: self.center + x * c + y * s,
            d1: y * c - x * s,
            d2: -(x * c + y * s),
        }
    }

    fn bounding_box(&self, range: Interval) -> Aabb2 {
        let range = clip_range(self.domain(), self.period(), range);
        if range.is_empty() {
            return Aabb2::EMPTY;
        }
        let (x, y) = self.axes();
        let mut b = Aabb2::EMPTY;
        for i in 0..2 {
            let (lo, hi) = trig_extent(x[i], y[i], range);
            b.min[i] = self.center[i] + lo;
            b.max[i] = self.center[i] + hi;
        }
        b
    }

    fn sample_hint(&self) -> usize {
        32
    }

    fn transformed(&self, xf: &Similarity2) -> Self {
        Self {
            center: xf * self.center,
            major_axis: UnitVector2::new_unchecked(
                (xf.isometry.rotation * self.major_axis.into_inner()) * xf.scaling().signum(),
            ),
            major_radius: self.major_radius * xf.scaling().abs(),
            minor_radius: self.minor_radius * xf.scaling().abs(),
        }
    }
}

fn check_radii(major: f64, minor: f64) -> Result<(), GeometryError> {
    if !(major.is_finite() && minor.is_finite() && minor > Tolerance::ZERO_LENGTH) {
        return Err(GeometryError::Degenerate(
            "ellipse radii must be positive and finite",
        ));
    }
    if major < minor {
        return Err(GeometryError::Degenerate(
            "ellipse major radius is smaller than minor",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use c360_core_math::Vector3;

    #[test]
    fn rejects_bad_radii() {
        let f = Frame3::world();
        assert!(Ellipse3::new(f, 1.0, 2.0).is_err());
        assert!(Ellipse3::new(f, 1.0, 0.0).is_err());
        assert!(Ellipse2::new(Point2::origin(), Vector2::zeros(), 2.0, 1.0).is_err());
    }

    #[test]
    fn foci_sum_of_distances_is_constant() {
        let e = Ellipse3::new(
            Frame3::from_normal(Point3::new(1.0, 1.0, 1.0), Vector3::new(1.0, 0.0, 1.0)).unwrap(),
            5.0,
            3.0,
        )
        .unwrap();
        let [f1, f2] = e.foci();
        for t in [0.0, 0.7, 2.0, 4.4] {
            let p = e.point_at(t);
            assert!(((p - f1).norm() + (p - f2).norm() - 10.0).abs() < 1e-12);
        }
    }

    #[test]
    fn projection_of_eccentric_ellipse() {
        let e = Ellipse2::new(Point2::origin(), Vector2::new(1.0, 1.0), 10.0, 0.5).unwrap();
        // Brute-force reference.
        for q in [
            Point2::new(3.0, 1.0),
            Point2::new(-2.0, 7.0),
            Point2::new(0.1, 0.0),
        ] {
            let proj = e.project(&q);
            let best = e
                .domain()
                .samples(200_000)
                .map(|t| (e.point_at(t) - q).norm())
                .fold(f64::INFINITY, f64::min);
            assert!(
                proj.distance <= best + 1e-9,
                "{q:?}: {} vs {best}",
                proj.distance
            );
        }
    }

    #[test]
    fn ellipse2_bbox_is_tight() {
        let e = Ellipse2::new(Point2::new(1.0, 2.0), Vector2::new(2.0, 1.0), 4.0, 1.0).unwrap();
        let bb = e.bounding_box(Interval::new(0.5, 3.0));
        let mut dense = Aabb2::EMPTY;
        for t in Interval::new(0.5, 3.0).samples(10_000) {
            dense.include(&e.point_at(t));
        }
        assert!((bb.min - dense.min).norm() < 1e-6 && (bb.max - dense.max).norm() < 1e-6);
    }
}
