//! 3MF (3D Manufacturing Format), core specification 1.3.
//!
//! A 3MF file is a zip package (Open Packaging Conventions) whose root relationship points
//! at an XML model part, normally `/3D/3dmodel.model`. The model lists mesh objects,
//! objects assembled from other objects (`<components>`), and a `<build>` of placed
//! instances.
//!
//! # Reading
//!
//! [`read_3mf`] opens the package, finds the root model through `_rels/.rels` (falling back
//! to `3D/3dmodel.model`), and parses it with a streaming XML reader. Every `<build>` item
//! becomes one [`Mesh`]: components are resolved recursively and every transform
//! (component and item, 3×4 affine matrices) is applied, so the result is what would be
//! printed. Instances with a mirroring transform get their winding flipped so triangles
//! stay counter-clockwise seen from outside. Objects in other model parts referenced with
//! the Production extension's `p:path` attribute are loaded as well.
//!
//! The model's `unit` is honoured and recorded in [`ExchangeDocument::source_unit`].
//! Materials, colours, metadata and other extensions are ignored without error; elements
//! in foreign namespaces are skipped. Objects of type `other` are not part of the print
//! and are skipped with a warning.
//!
//! # Writing
//!
//! [`write_3mf`] writes a minimal core-1.3 package: `[Content_Types].xml`, `_rels/.rels`
//! and `3D/3dmodel.model` with one `<object type="model">` per non-empty [`Mesh`] and one
//! build item per object. The XML is streamed straight into the deflate stream, so large
//! meshes are never held twice in memory. Positions are written in
//! [`ExportOptions::unit`] using the shortest decimal representation that round-trips the
//! `f64` value. Normals are not stored (3MF has none). Triangles that repeat a vertex
//! index are invalid in 3MF and are silently left out.

mod reader;
mod writer;

pub use reader::{MAX_TRIANGLES, MAX_VERTICES, read_3mf};
pub use writer::write_3mf;

use crate::{
    ExchangeDocument, ExportOptions, Exporter, ImportOptions, Importer, IoError, Mesh, Sink, Source,
};

const FORMAT: &str = "3MF";

/// XML namespace of the 3MF core specification.
pub const CORE_NAMESPACE: &str = "http://schemas.microsoft.com/3dmanufacturing/core/2015/02";
/// XML namespace of the 3MF Production extension (`p:path`, `p:UUID`).
pub const PRODUCTION_NAMESPACE: &str =
    "http://schemas.microsoft.com/3dmanufacturing/production/2015/06";
/// OPC relationship type that marks the root 3D model part.
pub const MODEL_RELATIONSHIP_TYPE: &str =
    "http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel";
/// Path of the model part this crate writes (and the conventional one).
pub const DEFAULT_MODEL_PATH: &str = "3D/3dmodel.model";

/// The 3MF format.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThreeMf;

impl ThreeMf {
    /// The 3MF importer.
    pub const IMPORTER: Option<&'static dyn Importer> = Some(&ThreeMf);
    /// The 3MF exporter.
    pub const EXPORTER: Option<&'static dyn Exporter> = Some(&ThreeMf);
}

impl Importer for ThreeMf {
    fn import(
        &self,
        source: &mut dyn Source,
        options: &ImportOptions,
    ) -> Result<ExchangeDocument, IoError> {
        read_3mf(source, options)
    }
}

impl Exporter for ThreeMf {
    fn export(
        &self,
        document: &ExchangeDocument,
        sink: &mut dyn Sink,
        options: &ExportOptions,
    ) -> Result<(), IoError> {
        if document.meshes.iter().all(Mesh::is_empty) {
            return Err(IoError::NothingToWrite(
                "3MF stores triangle meshes; tessellate B-rep bodies first".into(),
            ));
        }
        write_3mf(&document.meshes, &document.name, sink, options.unit)
    }
}

/// A 3MF transform: the 3×4 matrix `m00 m01 m02 m10 m11 m12 m20 m21 m22 m30 m31 m32` that
/// maps a row vector `[x y z 1]` to `[x' y' z']`, i.e. the last row is the translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform3mf(pub [f64; 12]);

impl Transform3mf {
    /// The identity transform.
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);

    /// Parse the `transform` attribute: twelve whitespace-separated finite numbers.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut m = [0.0; 12];
        let mut parts = text.split_ascii_whitespace();
        for (i, slot) in m.iter_mut().enumerate() {
            let part = parts
                .next()
                .ok_or_else(|| format!("transform \"{text}\" has {i} numbers, expected 12"))?;
            *slot = parse_number(part)
                .ok_or_else(|| format!("transform \"{text}\": bad number \"{part}\""))?;
        }
        if parts.next().is_some() {
            return Err(format!("transform \"{text}\" has more than 12 numbers"));
        }
        Ok(Self(m))
    }

    /// Apply to a point.
    pub fn apply(&self, p: &c360_core_math::Point3) -> c360_core_math::Point3 {
        let m = &self.0;
        c360_core_math::Point3::new(
            p.x * m[0] + p.y * m[3] + p.z * m[6] + m[9],
            p.x * m[1] + p.y * m[4] + p.z * m[7] + m[10],
            p.x * m[2] + p.y * m[5] + p.z * m[8] + m[11],
        )
    }

    /// The transform that applies `self` first and then `outer`.
    pub fn then(&self, outer: &Self) -> Self {
        let (a, b) = (&self.0, &outer.0);
        let mut m = [0.0; 12];
        // Linear part: A·B (row-vector convention); translation: tA·B + tB.
        for row in 0..4 {
            for col in 0..3 {
                let mut v = if row == 3 { b[9 + col] } else { 0.0 };
                for k in 0..3 {
                    v += a[row * 3 + k] * b[k * 3 + col];
                }
                m[row * 3 + col] = v;
            }
        }
        Self(m)
    }

    /// Determinant of the linear part; negative for a mirroring transform.
    pub fn determinant(&self) -> f64 {
        let m = &self.0;
        m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
            + m[2] * (m[3] * m[7] - m[4] * m[6])
    }
}

impl Default for Transform3mf {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// Parse a 3MF `ST_Number`, rejecting non-finite values.
fn parse_number(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v: &f64| v.is_finite())
}

#[cfg(test)]
mod tests {
    use c360_core_math::Point3;

    use super::*;

    #[test]
    fn transform_parse_apply_compose() {
        // Rotate 90° about Z (x -> y), then translate by (10, 0, 0).
        let rot = Transform3mf::parse("0 1 0 -1 0 0 0 0 1 0 0 0").unwrap();
        let shift = Transform3mf::parse(" 1 0 0  0 1 0 0 0 1 10 0 0 ").unwrap();
        let p = Point3::new(1.0, 2.0, 3.0);
        assert_eq!(rot.apply(&p), Point3::new(-2.0, 1.0, 3.0));
        let both = rot.then(&shift);
        assert_eq!(both.apply(&p), Point3::new(8.0, 1.0, 3.0));
        assert_eq!(shift.then(&rot).apply(&p), Point3::new(-2.0, 11.0, 3.0));
        assert_eq!(both.determinant(), 1.0);
        let mirror = Transform3mf::parse("-1 0 0 0 1 0 0 0 1 0 0 0").unwrap();
        assert_eq!(mirror.determinant(), -1.0);
        assert_eq!(Transform3mf::IDENTITY.then(&rot), rot);
    }

    #[test]
    fn transform_rejects_bad_text() {
        assert!(Transform3mf::parse("1 0 0").is_err());
        assert!(Transform3mf::parse("1 0 0 0 1 0 0 0 1 0 0 0 0").is_err());
        assert!(Transform3mf::parse("1 0 0 0 1 0 0 0 1 0 0 x").is_err());
        assert!(Transform3mf::parse("1 0 0 0 1 0 0 0 1 0 0 NaN").is_err());
        assert!(Transform3mf::parse("1 0 0 0 1 0 0 0 1 0 0 1e3").is_ok());
    }
}
