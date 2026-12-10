//! NURBS curves and surfaces.
//!
//! Conventions follow *The NURBS Book* (Piegl & Tiller): clamped knot vectors, control
//! points with separate positive weights (evaluated in homogeneous form), knot insertion
//! by Boehm's algorithm. Rational derivatives use the quotient rule on the homogeneous
//! derivatives. The code is written for this crate; no third-party source was copied.
//!
//! - [`KnotVector`]: validation, span lookup, basis functions and their derivatives.
//! - [`NurbsCurve`] ([`NurbsCurve3`], [`NurbsCurve2`]): evaluation, knot insertion,
//!   splitting, reversal, exact conic arcs, interpolation through points.
//! - [`NurbsSurface`]: evaluation with second derivatives, knot insertion, splitting,
//!   iso-curves, and constructors for extrusions, ruled surfaces and surfaces of
//!   revolution.

mod curve;
mod fit;
mod knots;
mod surface;

pub use curve::{NurbsCurve, NurbsCurve2, NurbsCurve3};
pub use knots::KnotVector;
pub use surface::NurbsSurface;
