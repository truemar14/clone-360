//! Kernel: solid modeling operations.
//!
//! Extrude, revolve, sweep, loft, boolean union/subtract/intersect, fillet, chamfer, shell
//! and draft. Everything above this crate talks to the kernel only through the
//! [`ModelingKernel`] trait, so the implementation can be swapped (our own Rust kernel,
//! or a binding to an external kernel for comparison testing) without touching `model`,
//! `io` or the UI.
//!
//! The kernel also tessellates B-rep bodies into `f64` triangle meshes. Both `io` (STL/3MF
//! export) and `render` consume those meshes, so tessellation must live below them.
//!
//! # API direction
//!
//! - Operations are pure: they take input bodies and parameters and return new bodies or
//!   a [`KernelError`]; they never mutate the document.
//! - Each operation reports which output faces/edges came from which inputs, so `model`
//!   can maintain persistent names across recomputes.
//! - Tolerances come from `c360_core_math::Tolerance` and are passed explicitly.

use c360_core_math::{Tolerance, Vector3};
use c360_topology::Solid;

/// Errors a modeling operation can return.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum KernelError {
    /// The operation is not implemented by this kernel yet.
    #[error("operation not supported by this kernel: {0}")]
    Unsupported(&'static str),
    /// Inputs were geometrically invalid (self-intersecting profile, zero distance, ...).
    #[error("invalid input: {0}")]
    InvalidInput(String),
}

/// Boolean operation kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BooleanOp {
    /// A ∪ B
    Union,
    /// A − B
    Subtract,
    /// A ∩ B
    Intersect,
}

/// The swappable boundary between modeling features and the algorithms that build solids.
///
/// Profiles are passed as solids with a single planar face until a dedicated profile type
/// lands with the sketch → kernel bridge.
pub trait ModelingKernel: std::fmt::Debug + Send + Sync {
    /// Human-readable kernel name, shown in diagnostics.
    fn name(&self) -> &str;

    /// Sweep a planar profile along `direction` by its length.
    fn extrude(
        &self,
        profile: &Solid,
        direction: Vector3,
        tol: Tolerance,
    ) -> Result<Solid, KernelError>;

    /// Combine two solids.
    fn boolean(
        &self,
        op: BooleanOp,
        a: &Solid,
        b: &Solid,
        tol: Tolerance,
    ) -> Result<Solid, KernelError>;
}

/// Placeholder kernel that rejects every operation. Lets the rest of the application be
/// wired up and tested before real algorithms exist.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullKernel;

impl ModelingKernel for NullKernel {
    fn name(&self) -> &str {
        "null"
    }

    fn extrude(&self, _: &Solid, _: Vector3, _: Tolerance) -> Result<Solid, KernelError> {
        Err(KernelError::Unsupported("extrude"))
    }

    fn boolean(
        &self,
        _: BooleanOp,
        _: &Solid,
        _: &Solid,
        _: Tolerance,
    ) -> Result<Solid, KernelError> {
        Err(KernelError::Unsupported("boolean"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_kernel_is_object_safe_and_rejects() {
        let kernel: Box<dyn ModelingKernel> = Box::new(NullKernel);
        let err = kernel
            .extrude(&Solid::default(), Vector3::z(), Tolerance::DEFAULT)
            .unwrap_err();
        assert_eq!(err, KernelError::Unsupported("extrude"));
    }
}
