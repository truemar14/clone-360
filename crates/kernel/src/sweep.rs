//! Extrude and revolve.

use c360_core_math::Tolerance;

use crate::primitives::Built;
use crate::{Axis, Extent, KernelError, Profile};

pub(crate) fn extrude(_: &Profile, _: &Extent, _: &Tolerance) -> Result<Built, KernelError> {
    Err(KernelError::Unsupported("extrude"))
}

pub(crate) fn revolve(_: &Profile, _: &Axis, _: f64, _: &Tolerance) -> Result<Built, KernelError> {
    Err(KernelError::Unsupported("revolve"))
}
