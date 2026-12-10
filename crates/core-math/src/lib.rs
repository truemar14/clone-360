//! Core math for Clone 360: points, vectors, matrices, transforms, tolerances, intervals,
//! bounding boxes, coordinate frames and robust predicates.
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

mod aabb;
mod frame;
mod interval;
pub mod predicates;
mod tolerance;

pub use aabb::{Aabb2, Aabb3};
pub use frame::Frame3;
pub use interval::Interval;
pub use tolerance::{Tolerance, approx_eq};

/// A position in 2D (sketch plane or surface parameter space).
pub type Point2 = nalgebra::Point2<f64>;
/// A position in 3D model space (millimetres).
pub type Point3 = nalgebra::Point3<f64>;
/// A 2D displacement or direction.
pub type Vector2 = nalgebra::Vector2<f64>;
/// A 3D displacement or direction.
pub type Vector3 = nalgebra::Vector3<f64>;
/// A 4D vector, used for homogeneous (rational) coordinates `(wx, wy, wz, w)`.
pub type Vector4 = nalgebra::Vector4<f64>;
/// A unit-length 2D direction.
pub type UnitVector2 = nalgebra::Unit<Vector2>;
/// A unit-length 3D direction.
pub type UnitVector3 = nalgebra::Unit<Vector3>;
/// A 2×2 matrix.
pub type Matrix2 = nalgebra::Matrix2<f64>;
/// A 3×3 matrix.
pub type Matrix3 = nalgebra::Matrix3<f64>;
/// A 4×4 homogeneous matrix.
pub type Matrix4 = nalgebra::Matrix4<f64>;
/// A rigid motion of the plane.
pub type Rigid2 = nalgebra::Isometry2<f64>;
/// A rigid motion of the plane followed by a uniform scale.
pub type Similarity2 = nalgebra::Similarity2<f64>;
/// A general affine transform of the plane.
pub type Transform2 = nalgebra::Affine2<f64>;
/// A rigid placement (rotation + translation), e.g. a component or sketch-plane frame.
pub type Rigid3 = nalgebra::Isometry3<f64>;
/// A rigid motion followed by a uniform scale. Analytic curves and surfaces stay analytic
/// under these.
pub type Similarity3 = nalgebra::Similarity3<f64>;
/// A general affine transform (allows scale and shear).
pub type Transform3 = nalgebra::Affine3<f64>;
