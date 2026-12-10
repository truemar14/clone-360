//! Right-handed orthonormal coordinate frames.

use crate::{Point3, Rigid3, Similarity3, Tolerance, UnitVector3, Vector3};
use nalgebra::{Rotation3, Translation3, UnitQuaternion};

/// A right-handed orthonormal coordinate frame: an origin and three unit axes with
/// `x × y = z`.
///
/// Analytic curves and surfaces (circles, planes, cylinders, ...) are placed with a frame;
/// sketches live on the XY plane of one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame3 {
    /// Origin of the frame.
    pub origin: Point3,
    /// First axis.
    pub x: UnitVector3,
    /// Second axis, `z × x`.
    pub y: UnitVector3,
    /// Third axis (the "normal" of the frame's XY plane).
    pub z: UnitVector3,
}

impl Frame3 {
    /// The world frame: origin at zero, axes along X, Y, Z.
    pub fn world() -> Self {
        Self {
            origin: Point3::origin(),
            x: Vector3::x_axis(),
            y: Vector3::y_axis(),
            z: Vector3::z_axis(),
        }
    }

    /// A frame with the given origin and Z axis, and X axis taken from `x_hint` made
    /// perpendicular to Z (Gram–Schmidt). Returns `None` if `z` is zero or `x_hint` is
    /// (nearly) parallel to it.
    pub fn new(origin: Point3, z: Vector3, x_hint: Vector3) -> Option<Self> {
        let z = UnitVector3::try_new(z, Tolerance::ZERO_LENGTH)?;
        let x_perp = x_hint - z.into_inner() * z.dot(&x_hint);
        if x_perp.norm() <= Tolerance::DEFAULT.angular.max(1e-12) * x_hint.norm() {
            return None;
        }
        let x = UnitVector3::try_new(x_perp, Tolerance::ZERO_LENGTH)?;
        let y = UnitVector3::new_normalize(z.cross(&x));
        Some(Self { origin, x, y, z })
    }

    /// A frame with the given origin and Z axis and an arbitrary but deterministic X axis
    /// (the world axis least aligned with Z, made perpendicular). Returns `None` if `z` is
    /// zero.
    pub fn from_normal(origin: Point3, z: Vector3) -> Option<Self> {
        let zn = z.try_normalize(Tolerance::ZERO_LENGTH)?;
        let a = zn.abs();
        let hint = if a.x <= a.y && a.x <= a.z {
            Vector3::x()
        } else if a.y <= a.z {
            Vector3::y()
        } else {
            Vector3::z()
        };
        Self::new(origin, zn, hint)
    }

    /// The frame whose axes and origin are the image of the world frame under `rigid`.
    pub fn from_rigid(rigid: &Rigid3) -> Self {
        Self::world().transformed_rigid(rigid)
    }

    /// The rigid motion that maps the world frame onto this frame, i.e. local → world.
    pub fn to_rigid(&self) -> Rigid3 {
        let m = nalgebra::Matrix3::from_columns(&[
            self.x.into_inner(),
            self.y.into_inner(),
            self.z.into_inner(),
        ]);
        let rot = UnitQuaternion::from_rotation_matrix(&Rotation3::from_matrix_unchecked(m));
        Rigid3::from_parts(Translation3::from(self.origin.coords), rot)
    }

    /// Convert a point from frame-local coordinates to world coordinates.
    pub fn to_world(&self, local: &Point3) -> Point3 {
        self.origin + self.vector_to_world(&local.coords)
    }

    /// Convert a direction from frame-local coordinates to world coordinates.
    pub fn vector_to_world(&self, local: &Vector3) -> Vector3 {
        self.x.into_inner() * local.x
            + self.y.into_inner() * local.y
            + self.z.into_inner() * local.z
    }

    /// Convert a point from world coordinates to frame-local coordinates.
    pub fn to_local(&self, world: &Point3) -> Point3 {
        Point3::from(self.vector_to_local(&(world - self.origin)))
    }

    /// Convert a direction from world coordinates to frame-local coordinates.
    pub fn vector_to_local(&self, world: &Vector3) -> Vector3 {
        Vector3::new(self.x.dot(world), self.y.dot(world), self.z.dot(world))
    }

    /// The frame moved by a rigid motion.
    pub fn transformed_rigid(&self, rigid: &Rigid3) -> Self {
        Self {
            origin: rigid * self.origin,
            x: rigid * self.x,
            y: rigid * self.y,
            z: rigid * self.z,
        }
    }

    /// The frame moved by a similarity. Axes stay unit length (the scale only moves the
    /// origin); callers scale any radii by `sim.scaling().abs()` themselves.
    ///
    /// A negative scale is a point reflection composed with the rotation: `x` and `y` are
    /// negated so that `origin + a·x + b·y` maps to `origin' + |s|(a·x' + b·y')`, and
    /// `z = x × y` keeps the frame right-handed.
    pub fn transformed_similarity(&self, sim: &Similarity3) -> Self {
        let rot = sim.isometry.rotation;
        let sign = if sim.scaling() < 0.0 { -1.0 } else { 1.0 };
        Self {
            origin: sim * self.origin,
            x: UnitVector3::new_unchecked(rot * self.x.into_inner() * sign),
            y: UnitVector3::new_unchecked(rot * self.y.into_inner() * sign),
            z: rot * self.z,
        }
    }

    /// The same plane with its normal flipped (`x` kept, `y` and `z` negated).
    pub fn flipped(&self) -> Self {
        Self {
            origin: self.origin,
            x: self.x,
            y: -self.y,
            z: -self.z,
        }
    }
}

impl Default for Frame3 {
    fn default() -> Self {
        Self::world()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_orthonormal(f: &Frame3) {
        assert!((f.x.cross(&f.y) - f.z.into_inner()).norm() < 1e-12);
        assert!(f.x.dot(&f.y).abs() < 1e-12);
    }

    #[test]
    fn new_orthogonalises_hint() {
        let f = Frame3::new(
            Point3::origin(),
            Vector3::new(0.0, 0.0, 2.0),
            Vector3::new(1.0, 1.0, 1.0),
        )
        .unwrap();
        assert_orthonormal(&f);
        assert!((f.x.into_inner() - Vector3::new(1.0, 1.0, 0.0).normalize()).norm() < 1e-12);
        assert!(Frame3::new(Point3::origin(), Vector3::z(), Vector3::z() * 3.0).is_none());
        assert!(Frame3::new(Point3::origin(), Vector3::zeros(), Vector3::x()).is_none());
    }

    #[test]
    fn from_normal_is_orthonormal_for_all_axes() {
        for z in [
            Vector3::x(),
            Vector3::y(),
            Vector3::z(),
            Vector3::new(1.0, -2.0, 0.5),
        ] {
            let f = Frame3::from_normal(Point3::new(1.0, 2.0, 3.0), z).unwrap();
            assert_orthonormal(&f);
            assert!((f.z.into_inner() - z.normalize()).norm() < 1e-12);
        }
    }

    #[test]
    fn local_world_round_trip() {
        let f =
            Frame3::from_normal(Point3::new(1.0, 2.0, 3.0), Vector3::new(1.0, 1.0, 0.0)).unwrap();
        let p = Point3::new(-4.0, 0.5, 7.0);
        let back = f.to_world(&f.to_local(&p));
        assert!((back - p).norm() < 1e-12);
        let rigid = f.to_rigid();
        assert!(
            (rigid * Point3::new(1.0, 2.0, 3.0) - f.to_world(&Point3::new(1.0, 2.0, 3.0))).norm()
                < 1e-12
        );
        let g = Frame3::from_rigid(&rigid);
        assert!((g.x.into_inner() - f.x.into_inner()).norm() < 1e-12);
        assert!((g.origin - f.origin).norm() < 1e-12);
    }

    #[test]
    fn flipped_stays_right_handed() {
        let f = Frame3::world().flipped();
        assert_orthonormal(&f);
        assert_eq!(f.z.into_inner(), -Vector3::z());
    }
}
