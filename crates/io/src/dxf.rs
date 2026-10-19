//! DXF. Placeholder until the DXF reader and writer land.

use crate::{Exporter, Importer};

/// The DXF format.
#[derive(Debug, Clone, Copy, Default)]
pub struct Dxf;

impl Dxf {
    /// Importer, once implemented.
    pub const IMPORTER: Option<&'static dyn Importer> = None;
    /// Exporter, once implemented.
    pub const EXPORTER: Option<&'static dyn Exporter> = None;
}
