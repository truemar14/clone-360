//! Topology: the boundary representation (B-rep) graph.
//!
//! A [`Solid`] owns arenas of entities addressed by typed ids:
//!
//! ```text
//! Solid ─┬─ Lump  (one connected volume: outer shell + void shells)
//!        ├─ Shell (connected set of faces)
//!        ├─ Face  (region of a surface, orientation flag, outer loop + rings)
//!        ├─ Loop  (cycle of coedges)
//!        ├─ Coedge (half-edge: oriented use of an edge by a loop, with its p-curve)
//!        ├─ Edge  (bounded curve between two vertices)
//!        └─ Vertex
//! ```
//!
//! Topology says how pieces connect; their shapes come from `c360-geometry` curves and the
//! analytic surfaces in [`geom`]. Ids are never reused within a solid, so `model` can build
//! persistent naming on top of them and of the kernel's shape history.
//!
//! What lives here:
//!
//! - construction primitives ([`Solid::add_vertex`], [`Solid::add_edge`],
//!   [`Solid::add_face`], ...) that modeling operations in `kernel` use;
//! - Euler operators ([`Solid::mvfs`], [`Solid::mev`], [`Solid::mef`], [`Solid::kemr`],
//!   [`Solid::kfmrh`]);
//! - validity checks ([`Solid::check`], [`Solid::check_geometry`], [`EulerCounts`]);
//! - deterministic edge and loop sampling that the kernel's tessellator builds on.

mod arena;
mod check;
mod euler;
pub mod geom;
mod sample;
mod solid;

pub use arena::{Arena, Id};
pub use check::{EulerCounts, ValidityIssue};
pub use euler::Mvfs;
pub use sample::{BoundaryPoint, signed_area2};
pub use solid::{
    Coedge, CoedgeId, CoedgeSpec, Edge, EdgeId, EntityRef, Face, FaceId, Loop, LoopId, Lump,
    LumpId, Shell, ShellId, Solid, Vertex, VertexId,
};

/// Errors from topological construction and Euler operators.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TopologyError {
    /// An id did not refer to a live entity of this solid.
    #[error("stale or foreign id ({0})")]
    StaleId(&'static str),
    /// A vertex or coedge was not part of the loop an operator was applied to.
    #[error("vertex or coedge is not in the given loop")]
    NotInLoop,
    /// An operator needed an edge with exactly two uses.
    #[error("edge {0:?} is not two-manifold")]
    NonManifold(EdgeId),
    /// A non-planar face's coedge has no p-curve, so its boundary cannot be mapped into
    /// parameter space.
    #[error("coedge {0:?} on a curved face has no p-curve")]
    MissingPCurve(CoedgeId),
    /// The input violates an operator's preconditions.
    #[error("invalid input: {0}")]
    InvalidInput(String),
}
