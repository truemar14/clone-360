//! STEP (ISO 10303-21): AP203/AP214/AP242 import, AP214/AP242 export.
//!
//! The translator lives in `c360-step`; this module adapts it to the [`Importer`] and
//! [`Exporter`] traits and converts between kernel bodies and [`ExchangeDocument`]s.

use c360_step::topo::{self, BodyRef, ImportResult};
pub use c360_step::topo::{AssemblyImport, ImportedOccurrence, ImportedPart, OccurrenceRef};
use c360_step::{Schema, StepError, StepUnit, WriteOptions};
use c360_topology::Solid;

use crate::{
    ExchangeDocument, ExportOptions, Exporter, ImportOptions, Importer, IoError, LengthUnit, Sink,
    Source, StepSchema,
};

/// The STEP format.
#[derive(Debug, Clone, Copy, Default)]
pub struct Step;

impl Step {
    /// The importer.
    pub const IMPORTER: Option<&'static dyn Importer> = Some(&Step);
    /// The exporter.
    pub const EXPORTER: Option<&'static dyn Exporter> = Some(&Step);
}

fn io_error(e: StepError) -> IoError {
    match e {
        StepError::Io(e) => IoError::Io(e),
        StepError::Syntax(m) | StepError::Invalid(m) => IoError::malformed("STEP", m),
        StepError::Unsupported(m) => IoError::Unsupported(m),
    }
}

impl Importer for Step {
    fn import(
        &self,
        source: &mut dyn Source,
        _options: &ImportOptions,
    ) -> Result<ExchangeDocument, IoError> {
        let r = c360_step::read_step(source).map_err(io_error)?;
        Ok(ExchangeDocument {
            name: r.name,
            brep: r.brep,
            source_unit: r.length_unit_mm.and_then(LengthUnit::from_mm),
            warnings: r.warnings,
            ..Default::default()
        })
    }
}

/// The STEP unit for a length unit.
pub fn step_unit(unit: LengthUnit) -> StepUnit {
    match unit {
        LengthUnit::Micrometer => StepUnit::Micrometre,
        LengthUnit::Millimeter => StepUnit::Millimetre,
        LengthUnit::Centimeter => StepUnit::Centimetre,
        LengthUnit::Meter => StepUnit::Metre,
        LengthUnit::Inch => StepUnit::Inch,
        LengthUnit::Foot => StepUnit::Foot,
    }
}

/// `c360-step` write options from exchange export options.
pub fn write_options(document: &ExchangeDocument, options: &ExportOptions) -> WriteOptions {
    WriteOptions {
        schema: match options.step_schema {
            StepSchema::Ap214 => Schema::Ap214,
            StepSchema::Ap242 => Schema::Ap242,
        },
        unit: step_unit(options.unit),
        name: document.name.clone(),
        author: options.author.clone(),
        organization: options.organization.clone(),
        timestamp: None,
    }
}

impl Exporter for Step {
    fn export(
        &self,
        document: &ExchangeDocument,
        sink: &mut dyn Sink,
        options: &ExportOptions,
    ) -> Result<(), IoError> {
        if document.brep.solids.is_empty() {
            return Err(IoError::NothingToWrite(
                "STEP stores exact bodies; the document has none (meshes cannot be written \
                 to STEP)"
                    .into(),
            ));
        }
        c360_step::write_step(&document.brep, sink, &write_options(document, options))
            .map_err(io_error)
    }
}

/// An exchange document holding `bodies` as exact B-rep solids of one product named
/// `name`, ready for [`Step`]'s exporter.
pub fn document_from_bodies(
    name: &str,
    bodies: &[(&str, &Solid)],
) -> Result<ExchangeDocument, IoError> {
    let refs: Vec<BodyRef<'_>> = bodies
        .iter()
        .map(|(n, s)| BodyRef {
            name: n,
            solid: s,
            color: None,
        })
        .collect();
    let brep = topo::exchange_from_bodies(name, &refs).map_err(io_error)?;
    Ok(ExchangeDocument {
        name: name.to_string(),
        brep,
        ..Default::default()
    })
}

/// A product to export with [`document_from_assembly`]: part number, name, and its own
/// named bodies in its own coordinates.
pub type AssemblyProduct<'a> = (&'a str, &'a str, Vec<(&'a str, &'a Solid)>);

/// An exchange document holding an assembly: `products` placed in each other by
/// `occurrences` (indices into `products`). Products nothing places are the roots.
pub fn document_from_assembly(
    name: &str,
    products: &[AssemblyProduct<'_>],
    occurrences: &[OccurrenceRef],
) -> Result<ExchangeDocument, IoError> {
    let refs: Vec<topo::ProductRef<'_>> = products
        .iter()
        .map(|(id, product, bodies)| topo::ProductRef {
            id,
            name: product,
            bodies: bodies
                .iter()
                .map(|(n, s)| BodyRef {
                    name: n,
                    solid: s,
                    color: None,
                })
                .collect(),
        })
        .collect();
    let brep = topo::exchange_from_assembly(&refs, occurrences).map_err(io_error)?;
    Ok(ExchangeDocument {
        name: name.to_string(),
        brep,
        ..Default::default()
    })
}

/// The product structure of an imported document, each product's bodies converted once
/// in its own coordinates (for importing an assembly as components).
pub fn assembly_from_document(document: &ExchangeDocument) -> topo::AssemblyImport {
    topo::assembly_from_exchange(&document.brep)
}

/// Kernel bodies for every placed solid of an imported document; solids that cannot be
/// converted are listed in the result's warnings.
pub fn bodies_from_document(document: &ExchangeDocument) -> ImportResult {
    topo::bodies_from_exchange(&document.brep)
}
