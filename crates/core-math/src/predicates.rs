//! Exact geometric predicates (Shewchuk's adaptive arithmetic via the `robust` crate).
//!
//! The returned magnitudes are approximate, but the *sign* is always exact, so these are
//! safe for topological decisions such as "which side of this line is the point on".

use crate::{Point2, Point3};

fn c2(p: &Point2) -> robust::Coord<f64> {
    robust::Coord { x: p.x, y: p.y }
}

fn c3(p: &Point3) -> robust::Coord3D<f64> {
    robust::Coord3D {
        x: p.x,
        y: p.y,
        z: p.z,
    }
}

/// Positive if `a`, `b`, `c` are counter-clockwise, negative if clockwise, zero if
/// collinear. The sign is exact.
pub fn orient2d(a: &Point2, b: &Point2, c: &Point2) -> f64 {
    robust::orient2d(c2(a), c2(b), c2(c))
}

/// Positive if `d` lies below the plane through `a`, `b`, `c` (seen counter-clockwise
/// from above), negative if above, zero if coplanar. The sign is exact.
pub fn orient3d(a: &Point3, b: &Point3, c: &Point3, d: &Point3) -> f64 {
    robust::orient3d(c3(a), c3(b), c3(c), c3(d))
}

/// Positive if `d` lies inside the circle through `a`, `b`, `c` (which must be
/// counter-clockwise), negative if outside, zero if cocircular. The sign is exact.
pub fn incircle(a: &Point2, b: &Point2, c: &Point2, d: &Point2) -> f64 {
    robust::incircle(c2(a), c2(b), c2(c), c2(d))
}

/// Positive if `e` lies inside the sphere through `a`, `b`, `c`, `d` (with
/// `orient3d(a, b, c, d) > 0`), negative if outside, zero if cospherical. The sign is exact.
pub fn insphere(a: &Point3, b: &Point3, c: &Point3, d: &Point3, e: &Point3) -> f64 {
    robust::insphere(c3(a), c3(b), c3(c), c3(d), c3(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orient2d_sign() {
        let (a, b) = (Point2::new(0.0, 0.0), Point2::new(1.0, 0.0));
        assert!(orient2d(&a, &b, &Point2::new(0.0, 1.0)) > 0.0);
        assert!(orient2d(&a, &b, &Point2::new(0.0, -1.0)) < 0.0);
        assert_eq!(orient2d(&a, &b, &Point2::new(2.0, 0.0)), 0.0);
    }

    #[test]
    fn orient2d_is_exact_near_degenerate() {
        // A point a hair off a long line: naive f64 determinants get this wrong.
        let a = Point2::new(0.5, 0.5);
        let b = Point2::new(12.0, 12.0);
        let c = Point2::new(24.0, 24.0 + 1e-14 * 24.0);
        assert!(orient2d(&a, &b, &c) > 0.0);
    }

    #[test]
    fn orient3d_sign() {
        let a = Point3::new(0.0, 0.0, 0.0);
        let b = Point3::new(1.0, 0.0, 0.0);
        let c = Point3::new(0.0, 1.0, 0.0);
        assert!(orient3d(&a, &b, &c, &Point3::new(0.0, 0.0, -1.0)) > 0.0);
        assert!(orient3d(&a, &b, &c, &Point3::new(0.0, 0.0, 1.0)) < 0.0);
        assert_eq!(orient3d(&a, &b, &c, &Point3::new(3.0, 4.0, 0.0)), 0.0);
    }

    #[test]
    fn incircle_sign() {
        let a = Point2::new(1.0, 0.0);
        let b = Point2::new(0.0, 1.0);
        let c = Point2::new(-1.0, 0.0);
        assert!(incircle(&a, &b, &c, &Point2::new(0.0, 0.0)) > 0.0);
        assert!(incircle(&a, &b, &c, &Point2::new(2.0, 0.0)) < 0.0);
        assert_eq!(incircle(&a, &b, &c, &Point2::new(0.0, -1.0)), 0.0);
    }

    #[test]
    fn insphere_sign() {
        let a = Point3::new(1.0, 0.0, 0.0);
        let b = Point3::new(0.0, 1.0, 0.0);
        let c = Point3::new(-1.0, 0.0, 0.0);
        let d = Point3::new(0.0, 0.0, -1.0);
        assert!(orient3d(&a, &b, &c, &d) > 0.0);
        assert!(insphere(&a, &b, &c, &d, &Point3::origin()) > 0.0);
        assert!(insphere(&a, &b, &c, &d, &Point3::new(0.0, 0.0, 5.0)) < 0.0);
    }
}
