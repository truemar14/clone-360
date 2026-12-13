//! STEP (ISO 10303-21) exchange of exact geometry.
//!
//! Three layers, each usable on its own:
//!
//! - [`p21`]: the Part 21 clear-text syntax: a streaming parser into untyped instance
//!   records and a streaming writer.
//! - [`read`] and [`write`]: the mapping between STEP entities (AP203, AP214 and AP242
//!   geometry, topology, product structure, assemblies, units and colours) and the neutral
//!   [`BrepExchange`] model in [`brep`].
//! - [`topo`]: conversion between [`BrepExchange`] and `c360_topology::Solid`, the
//!   kernel's B-rep.
//!
//! `io` wraps this crate as its STEP importer/exporter; `model` uses it to store imported
//! bodies (as STEP text) inside a design. The crate sits beside `kernel` in the layering:
//! it depends on `topology` and `geometry` only.

pub mod brep;
mod clamp;
mod heal;
pub mod p21;
pub mod read;
pub mod topo;
pub mod write;

pub use brep::BrepExchange;
pub use read::{ReadResult, read_step};
pub use write::{Schema, StepUnit, WriteOptions, write_step};

/// Errors from reading or writing STEP.
#[derive(Debug, thiserror::Error)]
pub enum StepError {
    /// Underlying read/write failure.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The Part 21 text is malformed.
    #[error("{0}")]
    Syntax(String),
    /// The entities do not form valid geometry or topology.
    #[error("{0}")]
    Invalid(String),
    /// The model uses something this translator cannot represent.
    #[error("{0} is not supported")]
    Unsupported(String),
}

/// Read STEP text from a string (convenience for tests and stored designs).
pub fn read_step_str(text: &str) -> Result<ReadResult, StepError> {
    read_step(&mut std::io::Cursor::new(text.as_bytes()))
}

/// Write STEP text to a string.
pub fn write_step_string(brep: &BrepExchange, options: &WriteOptions) -> Result<String, StepError> {
    let mut out = Vec::new();
    write_step(brep, &mut out, options)?;
    String::from_utf8(out).map_err(|e| StepError::Invalid(e.to_string()))
}

/// Read STEP text and convert every solid in it to a kernel body (assemblies flattened,
/// placements applied). Warnings from reading and from converting are merged. Fails if
/// no solid could be converted.
pub fn import_bodies(text: &str) -> Result<topo::ImportResult, StepError> {
    let read = read_step_str(text)?;
    let mut result = topo::bodies_from_exchange(&read.brep);
    let mut warnings = read.warnings;
    warnings.append(&mut result.warnings);
    result.warnings = warnings;
    if result.bodies.is_empty() {
        let why = result
            .warnings
            .first()
            .map_or_else(|| "it holds no solids".to_string(), Clone::clone);
        return Err(StepError::Invalid(format!("no body could be read: {why}")));
    }
    Ok(result)
}
