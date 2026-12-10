//! Axis-aligned bounding boxes.

use crate::{Point2, Point3, Transform3, Vector2, Vector3};

macro_rules! aabb_common {
    ($name:ident, $point:ty, $vector:ty, $dim:expr, $inf:expr, $ninf:expr) => {
        impl $name {
            /// The empty box: contains nothing, and is the identity for [`Self::union`].
            pub const EMPTY: Self = Self {
                min: $inf,
                max: $ninf,
            };

            /// The box spanned by two corners, in any order.
            pub fn new(a: $point, b: $point) -> Self {
                Self {
                    min: a.inf(&b),
                    max: a.sup(&b),
                }
            }

            /// The smallest box containing all `points` ([`Self::EMPTY`] if there are none).
            pub fn from_points<'a>(points: impl IntoIterator<Item = &'a $point>) -> Self {
                let mut b = Self::EMPTY;
                for p in points {
                    b.include(p);
                }
                b
            }

            /// Grow the box to contain `p`.
            pub fn include(&mut self, p: &$point) {
                self.min = self.min.inf(p);
                self.max = self.max.sup(p);
            }

            /// Whether the box contains nothing.
            pub fn is_empty(&self) -> bool {
                (0..$dim).any(|i| {
                    self.min[i]
                        .partial_cmp(&self.max[i])
                        .is_none_or(|o| o.is_gt())
                })
            }

            /// The smallest box containing both boxes.
            pub fn union(&self, other: &Self) -> Self {
                Self {
                    min: self.min.inf(&other.min),
                    max: self.max.sup(&other.max),
                }
            }

            /// The overlap of both boxes (possibly empty).
            pub fn intersection(&self, other: &Self) -> Self {
                Self {
                    min: self.min.sup(&other.min),
                    max: self.max.inf(&other.max),
                }
            }

            /// The box grown by `margin` on every side. Use this to make a box robust
            /// against tolerance before an overlap test.
            pub fn expanded(&self, margin: f64) -> Self {
                if self.is_empty() {
                    return *self;
                }
                let m = <$vector>::repeat(margin);
                Self {
                    min: self.min - m,
                    max: self.max + m,
                }
            }

            /// Whether `p` is inside or on the boundary.
            pub fn contains(&self, p: &$point) -> bool {
                (0..$dim).all(|i| self.min[i] <= p[i] && p[i] <= self.max[i])
            }

            /// Whether the two boxes overlap (touching counts).
            pub fn intersects(&self, other: &Self) -> bool {
                (0..$dim).all(|i| self.min[i] <= other.max[i] && other.min[i] <= self.max[i])
            }

            /// The centre point.
            pub fn center(&self) -> $point {
                nalgebra::center(&self.min, &self.max)
            }

            /// `max - min` along each axis.
            pub fn size(&self) -> $vector {
                self.max - self.min
            }

            /// Length of the diagonal (zero for empty boxes).
            pub fn diagonal(&self) -> f64 {
                if self.is_empty() {
                    0.0
                } else {
                    self.size().norm()
                }
            }

            /// Index of the axis along which the box is longest.
            pub fn longest_axis(&self) -> usize {
                self.size().imax()
            }

            /// Squared distance from `p` to the box (zero if inside).
            pub fn distance_squared(&self, p: &$point) -> f64 {
                let mut d = 0.0;
                for i in 0..$dim {
                    let e = (self.min[i] - p[i]).max(p[i] - self.max[i]).max(0.0);
                    d += e * e;
                }
                d
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::EMPTY
            }
        }
    };
}

/// An axis-aligned box in 2D (sketch plane or parameter space).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb2 {
    /// Lower corner.
    pub min: Point2,
    /// Upper corner.
    pub max: Point2,
}

/// An axis-aligned box in 3D model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb3 {
    /// Lower corner.
    pub min: Point3,
    /// Upper corner.
    pub max: Point3,
}

const INF: f64 = f64::INFINITY;
const NINF: f64 = f64::NEG_INFINITY;

aabb_common!(
    Aabb2,
    Point2,
    Vector2,
    2,
    Point2::new(INF, INF),
    Point2::new(NINF, NINF)
);
aabb_common!(
    Aabb3,
    Point3,
    Vector3,
    3,
    Point3::new(INF, INF, INF),
    Point3::new(NINF, NINF, NINF)
);

impl Aabb3 {
    /// The eight corners (meaningless for an empty box).
    pub fn corners(&self) -> [Point3; 8] {
        let (a, b) = (self.min, self.max);
        [
            Point3::new(a.x, a.y, a.z),
            Point3::new(b.x, a.y, a.z),
            Point3::new(a.x, b.y, a.z),
            Point3::new(b.x, b.y, a.z),
            Point3::new(a.x, a.y, b.z),
            Point3::new(b.x, a.y, b.z),
            Point3::new(a.x, b.y, b.z),
            Point3::new(b.x, b.y, b.z),
        ]
    }

    /// A box containing this box after `xf` (the bounds of its transformed corners).
    /// Exact for axis-aligned scaling, conservative for rotations. Infinite extents stay
    /// infinite where the matrix couples them and never become NaN.
    pub fn transformed(&self, xf: &Transform3) -> Self {
        if self.is_empty() {
            return *self;
        }
        let m = xf.matrix();
        let mut out = Self::EMPTY;
        for i in 0..3 {
            let (mut lo, mut hi) = (m[(i, 3)], m[(i, 3)]);
            for j in 0..3 {
                let c = m[(i, j)];
                if c == 0.0 {
                    continue;
                }
                let (a, b) = (c * self.min[j], c * self.max[j]);
                lo += a.min(b);
                hi += a.max(b);
            }
            out.min[i] = lo;
            out.max[i] = hi;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_box_is_union_identity() {
        let b = Aabb3::new(Point3::new(1.0, 2.0, 3.0), Point3::new(-1.0, 0.0, 5.0));
        assert!(Aabb3::EMPTY.is_empty());
        assert!(!b.is_empty());
        assert_eq!(Aabb3::EMPTY.union(&b), b);
        assert_eq!(b.min, Point3::new(-1.0, 0.0, 3.0));
        assert_eq!(Aabb3::EMPTY.diagonal(), 0.0);
        assert!(Aabb3::from_points(&[]).is_empty());
    }

    #[test]
    fn containment_and_overlap() {
        let a = Aabb2::new(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        let b = Aabb2::new(Point2::new(1.0, 1.0), Point2::new(2.0, 3.0));
        let c = Aabb2::new(Point2::new(1.5, 0.0), Point2::new(2.0, 0.5));
        assert!(a.intersects(&b), "touching boxes overlap");
        assert!(!a.intersects(&c));
        assert!(a.expanded(0.6).intersects(&c));
        assert!(a.intersection(&c).is_empty());
        assert!(a.contains(&Point2::new(0.5, 1.0)));
        assert_eq!(b.longest_axis(), 1);
        assert_eq!(a.distance_squared(&Point2::new(2.0, 0.5)), 1.0);
        assert_eq!(a.distance_squared(&Point2::new(0.5, 0.5)), 0.0);
    }

    #[test]
    fn transformed_box_contains_transformed_corners() {
        let b = Aabb3::new(Point3::origin(), Point3::new(1.0, 2.0, 3.0));
        let xf = Transform3::from_matrix_unchecked(
            nalgebra::Rotation3::from_axis_angle(&Vector3::z_axis(), 0.7).to_homogeneous(),
        );
        let t = b.transformed(&xf);
        for c in b.corners() {
            assert!(t.expanded(1e-12).contains(&(xf * c)));
        }
        let corners = Aabb3::from_points(&b.corners().map(|c| xf * c));
        assert!((t.min - corners.min).norm() < 1e-12 && (t.max - corners.max).norm() < 1e-12);
    }

    #[test]
    fn transformed_infinite_box_has_no_nan() {
        let inf = f64::INFINITY;
        let b = Aabb3::new(Point3::new(-inf, 2.0, 3.0), Point3::new(inf, 2.0, 3.0));
        let t = b.transformed(&Transform3::identity());
        assert_eq!(t, b);
        assert!(!t.is_empty());
    }
}
