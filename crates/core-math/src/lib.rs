//! Core math for Clone 360: points, vectors, matrices, transforms, tolerances and robust
//! predicates.
//!
//! This is the bottom of the dependency graph. Every crate below `render` does its numeric
//! work through the types re-exported here, so the math backend ([`nalgebra`], `f64`) is
//! chosen exactly once. See `docs/adr/0002` for why nalgebra rather than glam.
//!
//! # API direction
//!
//! - All modeling math is `f64`. Single precision (glam `f32`) appears only inside
//!   `render` when data is uploaded to the GPU.
//! - Points and vectors are distinct types ([`Point3`] vs [`Vector3`]), as in nalgebra.
//! - Geometric comparisons go through [`Tolerance`], never through `==` on floats.
//! - Sign-critical decisions (which side of a line/plane) go through the exact
//!   [`predicates`], never through a naive determinant.
//! - Dense linear algebra (LU/QR/SVD/Cholesky) comes straight from nalgebra.

pub use nalgebra;

/// A position in 2D (sketch plane or surface parameter space).
pub type Point2 = nalgebra::Point2<f64>;
/// A position in 3D model space (millimetres).
pub type Point3 = nalgebra::Point3<f64>;
/// A 2D displacement or direction.
pub type Vector2 = nalgebra::Vector2<f64>;
/// A 3D displacement or direction.
pub type Vector3 = nalgebra::Vector3<f64>;
/// A unit-length 3D direction.
pub type UnitVector3 = nalgebra::Unit<Vector3>;
/// A 3×3 matrix.
pub type Matrix3 = nalgebra::Matrix3<f64>;
/// A 4×4 homogeneous matrix.
pub type Matrix4 = nalgebra::Matrix4<f64>;
/// A rigid placement (rotation + translation), e.g. a component or sketch-plane frame.
pub type Rigid3 = nalgebra::Isometry3<f64>;
/// A general affine transform (allows scale and shear).
pub type Transform3 = nalgebra::Affine3<f64>;

/// Tolerances used when deciding whether two geometric quantities coincide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tolerance {
    /// Two points closer than this are the same point (model units, mm).
    pub linear: f64,
    /// Two directions closer than this angle are parallel (radians).
    pub angular: f64,
}

impl Tolerance {
    /// Default modeling tolerance, comparable to mainstream CAD kernels (1e-6 mm, 1e-9 rad).
    pub const DEFAULT: Self = Self {
        linear: 1e-6,
        angular: 1e-9,
    };

    /// Whether two points coincide within the linear tolerance.
    pub fn points_coincide(&self, a: &Point3, b: &Point3) -> bool {
        nalgebra::distance_squared(a, b) <= self.linear * self.linear
    }

    /// Whether two non-zero vectors are parallel (same or opposite direction) within the
    /// angular tolerance.
    pub fn parallel(&self, a: &Vector3, b: &Vector3) -> bool {
        let sin = a.normalize().cross(&b.normalize()).norm();
        sin <= self.angular.sin()
    }
}

impl Default for Tolerance {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Exact orientation predicates (Shewchuk's adaptive arithmetic via the `robust` crate).
pub mod predicates {
    use super::{Point2, Point3};

    /// Positive if `a`, `b`, `c` are counter-clockwise, negative if clockwise, zero if
    /// collinear. The sign is exact.
    pub fn orient2d(a: &Point2, b: &Point2, c: &Point2) -> f64 {
        let p = |p: &Point2| robust::Coord { x: p.x, y: p.y };
        robust::orient2d(p(a), p(b), p(c))
    }

    /// Positive if `d` lies below the plane through `a`, `b`, `c` (seen counter-clockwise
    /// from above), negative if above, zero if coplanar. The sign is exact.
    pub fn orient3d(a: &Point3, b: &Point3, c: &Point3, d: &Point3) -> f64 {
        let p = |p: &Point3| robust::Coord3D {
            x: p.x,
            y: p.y,
            z: p.z,
        };
        robust::orient3d(p(a), p(b), p(c), p(d))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coincident_points_within_tolerance() {
        let tol = Tolerance::DEFAULT;
        assert!(tol.points_coincide(&Point3::origin(), &Point3::new(1e-8, 1e-8, 1e-8)));
        assert!(!tol.points_coincide(&Point3::origin(), &Point3::new(1e-3, 0.0, 0.0)));
    }

    #[test]
    fn parallel_detects_opposite_directions() {
        let tol = Tolerance::DEFAULT;
        assert!(tol.parallel(&Vector3::x(), &(-Vector3::x() * 4.0)));
        assert!(!tol.parallel(&Vector3::x(), &Vector3::y()));
    }

    #[test]
    fn orient2d_sign() {
        let (a, b) = (Point2::new(0.0, 0.0), Point2::new(1.0, 0.0));
        assert!(predicates::orient2d(&a, &b, &Point2::new(0.0, 1.0)) > 0.0);
        assert!(predicates::orient2d(&a, &b, &Point2::new(0.0, -1.0)) < 0.0);
        assert_eq!(predicates::orient2d(&a, &b, &Point2::new(2.0, 0.0)), 0.0);
    }
}
