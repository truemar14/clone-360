//! STEP (ISO 10303-21). Placeholder until the Part 21 reader lands.

use crate::{Exporter, Importer};

/// The STEP format.
#[derive(Debug, Clone, Copy, Default)]
pub struct Step;

impl Step {
    /// Importer, once implemented.
    pub const IMPORTER: Option<&'static dyn Importer> = None;
    /// Exporter, once implemented.
    pub const EXPORTER: Option<&'static dyn Exporter> = None;
}
