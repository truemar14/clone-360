//! Geometry: the shape of things, independent of how they are connected.
//!
//! Curves (lines, circular arcs, ellipses, NURBS) and surfaces (planes, cylinders, cones,
//! spheres, tori, NURBS) live here. `topology` references them; it never re-implements
//! them.
//!
//! # API direction
//!
//! - [`Curve3`] and (later) `Surface` are object-safe traits so topology can store
//!   `Arc<dyn Curve3>`; analytic types implement them directly, and the closed set is also
//!   exposed as enums for fast matching in the kernel.
//! - Evaluation is parametric: `point_at(t)`, derivatives, closest-point projection,
//!   parameter ranges.
//! - NURBS follow *The NURBS Book* (Piegl & Tiller) conventions: clamped knot vectors,
//!   homogeneous control points.
//! - No intersection algorithms here; those belong in `kernel`.

use c360_core_math::{Point3, Vector3};

/// Errors produced when constructing geometry from invalid input.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum GeometryError {
    /// A curve or surface was given zero length/area or coincident defining points.
    #[error("degenerate geometry: {0}")]
    Degenerate(&'static str),
}

/// A parametric curve in 3D space.
pub trait Curve3: std::fmt::Debug + Send + Sync {
    /// The valid parameter interval `(start, end)`.
    fn domain(&self) -> (f64, f64);
    /// The point at parameter `t`.
    fn point_at(&self, t: f64) -> Point3;
    /// The first derivative at parameter `t`.
    fn tangent_at(&self, t: f64) -> Vector3;
}

/// A bounded straight line segment, parameterised on `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineSegment {
    /// Start point (t = 0).
    pub start: Point3,
    /// End point (t = 1).
    pub end: Point3,
}

impl LineSegment {
    /// Create a segment, rejecting coincident endpoints.
    pub fn new(start: Point3, end: Point3) -> Result<Self, GeometryError> {
        if start == end {
            return Err(GeometryError::Degenerate("line segment endpoints coincide"));
        }
        Ok(Self { start, end })
    }
}

impl Curve3 for LineSegment {
    fn domain(&self) -> (f64, f64) {
        (0.0, 1.0)
    }

    fn point_at(&self, t: f64) -> Point3 {
        self.start + (self.end - self.start) * t
    }

    fn tangent_at(&self, _t: f64) -> Vector3 {
        self.end - self.start
    }
}

/// A circular arc in the plane through `center` with normal `normal`, parameterised by
/// angle in radians from `x_axis`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CircularArc {
    /// Centre of the circle.
    pub center: Point3,
    /// Unit normal of the arc plane.
    pub normal: Vector3,
    /// Unit direction of angle zero, perpendicular to `normal`.
    pub x_axis: Vector3,
    /// Radius, strictly positive.
    pub radius: f64,
    /// Start angle (radians).
    pub start_angle: f64,
    /// End angle (radians), greater than `start_angle`.
    pub end_angle: f64,
}

impl Curve3 for CircularArc {
    fn domain(&self) -> (f64, f64) {
        (self.start_angle, self.end_angle)
    }

    fn point_at(&self, t: f64) -> Point3 {
        let y_axis = self.normal.cross(&self.x_axis);
        self.center + (self.x_axis * t.cos() + y_axis * t.sin()) * self.radius
    }

    fn tangent_at(&self, t: f64) -> Vector3 {
        let y_axis = self.normal.cross(&self.x_axis);
        (y_axis * t.cos() - self.x_axis * t.sin()) * self.radius
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use c360_core_math::Tolerance;

    #[test]
    fn line_midpoint() {
        let line = LineSegment::new(Point3::origin(), Point3::new(2.0, 0.0, 0.0)).unwrap();
        assert_eq!(line.point_at(0.5), Point3::new(1.0, 0.0, 0.0));
    }

    #[test]
    fn degenerate_line_rejected() {
        assert!(LineSegment::new(Point3::new(1.0, 1.0, 1.0), Point3::new(1.0, 1.0, 1.0)).is_err());
    }

    #[test]
    fn quarter_arc_end_point() {
        let arc = CircularArc {
            center: Point3::origin(),
            normal: Vector3::z(),
            x_axis: Vector3::x(),
            radius: 2.0,
            start_angle: 0.0,
            end_angle: std::f64::consts::FRAC_PI_2,
        };
        let end = arc.point_at(arc.domain().1);
        assert!(Tolerance::DEFAULT.points_coincide(&end, &Point3::new(0.0, 2.0, 0.0)));
    }
}
