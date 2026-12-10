//! Sketch: 2D entities on a plane, geometric/dimensional constraints, the constraint solver,
//! and profile extraction.
//!
//! A [`Sketch`] lives on a [`SketchPlane`] and owns [`Entity`]s (points, lines, arcs,
//! circles, ellipses, splines) addressed by stable [`EntityId`]s, plus [`Constraint`]s
//! between them matching Fusion 360's set (coincident, collinear, concentric, midpoint,
//! parallel, perpendicular, horizontal, vertical, tangent, equal, symmetric, curvature, and
//! distance/length/radius/diameter/angle dimensions). The [`Solver`] moves entities until the
//! constraints hold and reports degrees of freedom, redundant and conflicting constraints.
//!
//! The solver design (substitution, minimum-norm damped Gauss–Newton, rank analysis) is
//! documented in `crates/sketch/README.md`.
//!
//! ```
//! use c360_core_math::Point2;
//! use c360_sketch::{Constraint, ConstraintSolver, SolveRequest, SolveStatus, Sketch, Solver};
//!
//! let mut sketch = Sketch::default();
//! let [bottom, right, ..] = sketch.add_rectangle(Point2::new(0.0, 0.0), Point2::new(9.0, 4.0));
//! sketch.add_constraint(Constraint::Length { line: bottom, value: 10.0.into() }).unwrap();
//! sketch.add_constraint(Constraint::Length { line: right, value: 5.0.into() }).unwrap();
//! let report = Solver::default().solve(&mut sketch, &SolveRequest::default());
//! assert_eq!(report.status, SolveStatus::Solved);
//! assert_eq!(report.dof, Some(2)); // the rectangle can still translate
//! ```

mod constraint;
mod curve;
mod dual;
mod edit;
mod entity;
mod fit;
mod profile;
mod sketch;
mod solver;
mod spline;

pub use constraint::{Constraint, ConstraintId, Dimension, NoParameters, ParameterResolver};
pub use curve::{BSpline2, SketchCurve};
pub use edit::{CircularPattern, EditError, EditResult, Projectable, RectangularPattern};
pub use entity::{Entity, EntityId, EntityKind};
pub use fit::fit_spline;
pub use profile::{Profile, ProfileCurve, ProfileLoop};
pub use sketch::{Sketch, SketchError, SketchPlane};
pub use solver::{
    ConstraintSolver, SkipReason, SolveReport, SolveRequest, SolveStatus, Solver, SolverConfig,
};
