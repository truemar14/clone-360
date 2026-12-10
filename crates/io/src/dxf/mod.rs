//! DXF (AutoCAD Drawing Exchange Format), ASCII, read and write.
//!
//! # Reading
//!
//! [`read_dxf`] reads ASCII DXF of every version from R12 to 2018 (group-code/value line
//! pairs, LF or CRLF, codes with leading spaces, `999` comments) into one
//! [`Drawing2d`]:
//!
//! - `LINE`, `CIRCLE`, `ARC` (degrees become radians), `ELLIPSE`, `LWPOLYLINE` (bulges,
//!   closed flag), 2D `POLYLINE`/`VERTEX`/`SEQEND`, and `SPLINE` (degree, knots, control
//!   points, weights, fit points, closed flag). The layer comes from group 8.
//! - `INSERT`s are expanded from their `BLOCKS` definitions: translation, rotation,
//!   uniform and non-uniform scale, `MINSERT` arrays, nested blocks, and the layer-`0`
//!   rule (block entities on layer `0` take the insert's layer). Under a non-uniform
//!   scale circles and arcs become ellipses; polylines with arc segments cannot be
//!   represented and are skipped with a warning.
//! - Entities whose extrusion direction is `(0, 0, -1)` (a mirrored OCS, common in files
//!   from mirrored geometry) are converted to the XY plane; other extrusion directions are
//!   not in the drawing plane and are skipped with a warning. Z coordinates are dropped.
//! - Text, dimensions, hatches, 3D entities (`3DFACE`, `MESH`, `SOLID`, `3DSOLID`, 3D
//!   polylines, ...), points and paper-space entities are skipped; the warnings count
//!   them by type.
//! - `$INSUNITS` sets the unit (1 inch, 2 feet, 4 mm, 5 cm, 6 m, 13 µm and the other
//!   codes the DXF reference lists); 0 or unset means [`ImportOptions::unit`]. Everything
//!   is converted to millimetres and the declared unit is recorded in
//!   [`ExchangeDocument::source_unit`].
//! - Binary DXF is [`IoError::Unsupported`]; structural damage (a group code that is not
//!   a number, a value that does not parse, a section cut off by the end of the file) is
//!   [`IoError::Malformed`]. Strings are UTF-8 (2007+) or, failing that, Latin-1 (older
//!   code-page files); `\U+XXXX` escapes are decoded in names.
//!
//! # Writing
//!
//! [`write_dxf`] writes an AutoCAD 2000 (`AC1015`) file: the oldest version with
//! `LWPOLYLINE` and `SPLINE`, and the one every DXF consumer (AutoCAD, LibreCAD, QCAD,
//! Inkscape, Fusion) reads. An R2000 file is only valid with handles, owner handles and
//! the `CLASSES`, `TABLES`, `BLOCKS` and `OBJECTS` scaffolding (model/paper space block
//! records and layouts, root dictionary), which the writer emits following the structure
//! of AutoCAD's and ezdxf's own R2000 output. Lines, circles, arcs, ellipses, polylines
//! (as `LWPOLYLINE` with bulges) and splines are written; every layer used gets a `LAYER`
//! table entry; `$INSUNITS` and `$MEASUREMENT` come from [`ExportOptions::unit`].
//!
//! # Why not the `dxf` crate
//!
//! The `dxf` crate (ixmilia, MIT) reads and writes every entity type, but its dependency
//! tree is 55 crates (`image`, `chrono` with `serde`, `uuid` with `getrandom`, `num`,
//! `itertools`, `encoding_rs`, and a second, 0.1, copy of `num-traits` through
//! `enum_primitive`), its build script generates the entity code from XML specs, and a
//! release build of it alone took 70 s on four cores. We would still have to convert its
//! object model to and from [`Drawing2d`], and the subset we need — eight entity types in,
//! six out, one header variable each way — is a few hundred lines. The hand-written
//! reader is also stricter about never panicking on bad input, which the crate does not
//! promise.

mod geom;
mod reader;
mod writer;

pub use reader::read_dxf;
pub use writer::write_dxf;

#[cfg(doc)]
use crate::Drawing2d;
use crate::{
    ExchangeDocument, ExportOptions, Exporter, ImportOptions, Importer, IoError, LengthUnit, Sink,
    Source,
};

const FORMAT: &str = "DXF";

/// The DXF format.
#[derive(Debug, Clone, Copy, Default)]
pub struct Dxf;

impl Dxf {
    /// The DXF importer.
    pub const IMPORTER: Option<&'static dyn Importer> = Some(&Dxf);
    /// The DXF exporter.
    pub const EXPORTER: Option<&'static dyn Exporter> = Some(&Dxf);
}

impl Importer for Dxf {
    fn import(
        &self,
        source: &mut dyn Source,
        options: &ImportOptions,
    ) -> Result<ExchangeDocument, IoError> {
        read_dxf(source, options)
    }
}

impl Exporter for Dxf {
    fn export(
        &self,
        document: &ExchangeDocument,
        sink: &mut dyn Sink,
        options: &ExportOptions,
    ) -> Result<(), IoError> {
        if document.drawings.iter().all(|d| d.entities.is_empty()) {
            return Err(IoError::NothingToWrite(
                "DXF stores 2D drawings; project or section the model into a drawing first".into(),
            ));
        }
        write_dxf(&document.drawings, sink, options.unit)
    }
}

/// The `$INSUNITS` code for a unit.
pub fn insunits_code(unit: LengthUnit) -> i64 {
    match unit {
        LengthUnit::Inch => 1,
        LengthUnit::Foot => 2,
        LengthUnit::Millimeter => 4,
        LengthUnit::Centimeter => 5,
        LengthUnit::Meter => 6,
        LengthUnit::Micrometer => 13,
    }
}

/// The unit an `$INSUNITS` code stands for, if it is one of [`LengthUnit`]'s.
pub fn insunits_unit(code: i64) -> Option<LengthUnit> {
    Some(match code {
        1 => LengthUnit::Inch,
        2 => LengthUnit::Foot,
        4 => LengthUnit::Millimeter,
        5 => LengthUnit::Centimeter,
        6 => LengthUnit::Meter,
        13 => LengthUnit::Micrometer,
        _ => return None,
    })
}

/// Name and size in millimetres of every `$INSUNITS` code except 0 (unitless).
fn insunits_mm(code: i64) -> Option<(&'static str, f64)> {
    Some(match code {
        1 => ("inches", 25.4),
        2 => ("feet", 304.8),
        3 => ("miles", 1_609_344.0),
        4 => ("millimetres", 1.0),
        5 => ("centimetres", 10.0),
        6 => ("metres", 1000.0),
        7 => ("kilometres", 1e6),
        8 => ("microinches", 25.4e-6),
        9 => ("mils", 25.4e-3),
        10 => ("yards", 914.4),
        11 => ("ångströms", 1e-7),
        12 => ("nanometres", 1e-6),
        13 => ("micrometres", 1e-3),
        14 => ("decimetres", 100.0),
        15 => ("decametres", 1e4),
        16 => ("hectometres", 1e5),
        17 => ("gigametres", 1e12),
        18 => ("astronomical units", 1.495_978_707e14),
        19 => ("light years", 9.460_730_472_580_8e18),
        20 => ("parsecs", 3.085_677_581_491_367e19),
        21 => ("US survey feet", 1200.0 / 3937.0 * 1000.0),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_codes_round_trip() {
        for unit in LengthUnit::ALL {
            let code = insunits_code(unit);
            assert_eq!(insunits_unit(code), Some(unit));
            let (_, mm) = insunits_mm(code).unwrap();
            assert!((mm - unit.to_mm()).abs() < 1e-12 * mm);
        }
        assert_eq!(insunits_unit(0), None);
        assert!(insunits_mm(0).is_none() && insunits_mm(3).is_some());
    }
}
