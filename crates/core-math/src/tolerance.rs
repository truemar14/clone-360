//! Modeling tolerances.

use crate::{Point2, Point3, Vector3};

/// Tolerances used when deciding whether two geometric quantities coincide.
///
/// Every algorithm that compares geometry takes a `Tolerance` explicitly rather than using
/// a hidden epsilon, so callers (and tests) can tighten or loosen it.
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

    /// Convergence threshold in parameter space for iterative solvers, relative to the size
    /// of the parameter interval. Distinct from [`Tolerance::linear`], which is a model-space
    /// distance.
    pub const PARAMETRIC: f64 = 1e-12;

    /// Lengths below this are treated as exactly zero (division guards, degenerate
    /// derivatives). Much smaller than [`Tolerance::DEFAULT`]'s linear tolerance.
    pub const ZERO_LENGTH: f64 = 1e-14;

    /// A tolerance with the given linear value and the default angular value.
    pub const fn with_linear(linear: f64) -> Self {
        Self {
            linear,
            angular: Self::DEFAULT.angular,
        }
    }

    /// Whether two points coincide within the linear tolerance.
    pub fn points_coincide(&self, a: &Point3, b: &Point3) -> bool {
        nalgebra::distance_squared(a, b) <= self.linear * self.linear
    }

    /// Whether two 2D points coincide within the linear tolerance.
    pub fn points2_coincide(&self, a: &Point2, b: &Point2) -> bool {
        nalgebra::distance_squared(a, b) <= self.linear * self.linear
    }

    /// Whether a length is zero within the linear tolerance.
    pub fn is_zero_length(&self, length: f64) -> bool {
        length.abs() <= self.linear
    }

    /// Whether two non-zero vectors are parallel (same or opposite direction) within the
    /// angular tolerance.
    pub fn parallel(&self, a: &Vector3, b: &Vector3) -> bool {
        let sin = a.normalize().cross(&b.normalize()).norm();
        sin <= self.angular.sin()
    }

    /// Whether two non-zero vectors are perpendicular within the angular tolerance.
    pub fn perpendicular(&self, a: &Vector3, b: &Vector3) -> bool {
        let cos = a.normalize().dot(&b.normalize()).abs();
        cos <= self.angular.sin()
    }
}

impl Default for Tolerance {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Whether two scalars are equal within an absolute tolerance `eps`.
pub fn approx_eq(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coincident_points_within_tolerance() {
        let tol = Tolerance::DEFAULT;
        assert!(tol.points_coincide(&Point3::origin(), &Point3::new(1e-8, 1e-8, 1e-8)));
        assert!(!tol.points_coincide(&Point3::origin(), &Point3::new(1e-3, 0.0, 0.0)));
        assert!(tol.points2_coincide(&Point2::origin(), &Point2::new(1e-7, 0.0)));
    }

    #[test]
    fn parallel_detects_opposite_directions() {
        let tol = Tolerance::DEFAULT;
        assert!(tol.parallel(&Vector3::x(), &(-Vector3::x() * 4.0)));
        assert!(!tol.parallel(&Vector3::x(), &Vector3::y()));
        assert!(tol.perpendicular(&Vector3::x(), &Vector3::y()));
        assert!(!tol.perpendicular(&Vector3::x(), &Vector3::new(1.0, 1.0, 0.0)));
    }

    #[test]
    fn scalar_comparisons() {
        assert!(approx_eq(1.0, 1.0 + 1e-10, 1e-9));
        assert!(!approx_eq(1.0, 1.1, 1e-9));
        assert!(Tolerance::DEFAULT.is_zero_length(5e-7));
        assert!(!Tolerance::with_linear(1e-9).is_zero_length(5e-7));
    }
}
