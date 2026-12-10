//! Geometry: the shape of things, independent of how they are connected.
//!
//! Curves (lines, circles, ellipses, NURBS) and surfaces (planes, cylinders, cones,
//! spheres, tori, NURBS) live here, together with the low-level geometric algorithms the
//! kernel builds on: closest-point projection, point inversion, and curve/surface
//! intersection. `topology` references this geometry; it never re-implements it.
//!
//! # Conventions
//!
//! - All math is `f64` through [`c360_core_math`]. Lengths are millimetres, angles radians.
//! - [`Curve2`], [`Curve3`] and [`Surface`] are object-safe traits so topology can store
//!   `Arc<dyn Curve3>`. Unbounded carrier geometry (an infinite [`Line3`]) is bounded
//!   either by the topology's parameter range or by wrapping it in [`Trimmed`].
//! - Evaluation returns derivatives up to second order in one call ([`Curve3::eval`],
//!   [`Surface::eval`]).
//! - Parameterisations are preserved by [`Curve3::transformed`] (similarities: rigid motion
//!   plus uniform scale). Non-uniform scaling is done by converting to NURBS first.
//! - Projection and inversion are global: they sample the curve/surface to seed Newton's
//!   method, so they do not get stuck in local minima on well-sampled geometry.
//! - NURBS follow *The NURBS Book* (Piegl & Tiller) conventions: clamped knot vectors,
//!   homogeneous control points.
//!
//! # Tolerances
//!
//! Functions that decide whether something is degenerate or coincident take a
//! [`c360_core_math::Tolerance`] explicitly. Iterative solvers converge to
//! [`Tolerance::PARAMETRIC`](c360_core_math::Tolerance::PARAMETRIC) relative parameter
//! change, which is far below modeling tolerance.

mod arclength;
mod circle;
mod curve;
mod ellipse;
pub mod intersect;
mod line;
mod numeric;
mod nurbs;
mod surface;

pub use arclength::ArcLength;
pub use circle::{Circle2, Circle3};
pub use curve::{
    Curve2, Curve3, CurveEval2, CurveEval3, CurveProjection2, CurveProjection3, Trimmed,
};
pub use ellipse::{Ellipse2, Ellipse3};
pub use line::{Line2, Line3};
pub use nurbs::{KnotVector, NurbsCurve, NurbsCurve2, NurbsCurve3, NurbsSurface};
pub use surface::{Surface, SurfaceDomain, SurfaceEval, SurfaceProjection};

/// Errors produced when constructing geometry from invalid input.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum GeometryError {
    /// A curve or surface was given zero length/area or coincident defining points.
    #[error("degenerate geometry: {0}")]
    Degenerate(&'static str),
    /// Input arrays had inconsistent sizes (control points vs. weights vs. knots).
    #[error("invalid input: {0}")]
    InvalidInput(String),
}
