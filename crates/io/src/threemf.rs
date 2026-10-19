//! 3MF. Placeholder until the 3MF reader and writer land.

use crate::{Exporter, Importer};

/// The 3MF format.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThreeMf;

impl ThreeMf {
    /// Importer, once implemented.
    pub const IMPORTER: Option<&'static dyn Importer> = None;
    /// Exporter, once implemented.
    pub const EXPORTER: Option<&'static dyn Exporter> = None;
}
