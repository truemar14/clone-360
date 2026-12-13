//! Geometry brought in from other files: the `Import` timeline feature.
//!
//! An import stores what it read inside the design, so a `.c360` file never depends on
//! the file it was imported from. [`ImportPayload`] says what kind of data that is; a
//! mesh (Insert Mesh: STL, OBJ, 3MF) regenerates into a [`MeshBody`](crate::regen::MeshBody);
//! exact geometry (Import STEP) is kept as STEP text and regenerates into solid bodies.
//!
//! Mesh arrays are stored packed, as base64 of little-endian numbers, so a mesh of a
//! hundred thousand triangles stays a few megabytes of JSON rather than tens.

use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};

/// A timeline feature holding geometry read from a file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportFeature {
    /// The file name it came from (for display only; the file is not read again).
    pub source: String,
    /// What was imported.
    pub payload: ImportPayload,
}

/// The data an [`ImportFeature`] holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportPayload {
    /// A triangle mesh, in model space and millimetres. Regenerates into a mesh body.
    Mesh(MeshData),
    /// Exact B-rep bodies, stored as STEP (AP242) text in model space and millimetres.
    /// Regenerates into solid bodies, one per stored solid, in file order.
    Step(StepData),
}

/// Solid bodies kept as STEP text. Decoding happens once and is shared by every clone, so
/// regenerating a design does not parse the text again.
#[derive(Clone, Serialize, Deserialize)]
pub struct StepData {
    /// The STEP file text.
    #[serde(with = "shared_text")]
    pub text: Arc<String>,
    #[serde(skip)]
    decoded: Arc<OnceLock<Result<Arc<StepBodies>, String>>>,
}

/// The bodies decoded from [`StepData`].
#[derive(Debug, Clone)]
pub struct StepBodies {
    /// Each body's name and solid, in file order.
    pub bodies: Vec<(String, c360_kernel::Solid)>,
    /// What the translator could not bring across.
    pub warnings: Vec<String>,
}

impl StepData {
    /// Bodies from STEP text.
    pub fn new(text: String) -> Self {
        Self {
            text: Arc::new(text),
            decoded: Arc::default(),
        }
    }

    /// Store `bodies` (name and solid, in model space and millimetres) as STEP text in
    /// one product named `name`. The text is deterministic (fixed timestamp), so the same
    /// bodies always give the same design data.
    pub fn from_bodies(name: &str, bodies: &[(&str, &c360_kernel::Solid)]) -> Result<Self, String> {
        let refs: Vec<_> = bodies
            .iter()
            .map(|(name, solid)| c360_step::topo::BodyRef {
                name,
                solid,
                color: None,
            })
            .collect();
        let brep = c360_step::topo::exchange_from_bodies(name, &refs).map_err(|e| e.to_string())?;
        let options = c360_step::WriteOptions {
            name: name.to_string(),
            timestamp: Some("2026-01-01T00:00:00".into()),
            ..c360_step::WriteOptions::default()
        };
        let text = c360_step::write_step_string(&brep, &options).map_err(|e| e.to_string())?;
        Ok(Self::new(text))
    }

    /// The decoded bodies, or why the text could not be read.
    pub fn bodies(&self) -> Result<Arc<StepBodies>, String> {
        self.decoded
            .get_or_init(|| {
                let result = c360_step::import_bodies(&self.text).map_err(|e| e.to_string())?;
                Ok(Arc::new(StepBodies {
                    bodies: result
                        .bodies
                        .into_iter()
                        .map(|b| (b.name, b.solid))
                        .collect(),
                    warnings: result.warnings,
                }))
            })
            .clone()
    }
}

impl PartialEq for StepData {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.text, &other.text) || self.text == other.text
    }
}

impl std::fmt::Debug for StepData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StepData")
            .field("bytes", &self.text.len())
            .finish_non_exhaustive()
    }
}

mod shared_text {
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(text: &Arc<String>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(text)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<String>, D::Error> {
        String::deserialize(d).map(Arc::new)
    }
}

/// An indexed triangle mesh in model space (mm). Triangles wind counter-clockwise seen
/// from outside. The arrays are shared, so regenerating never copies them.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MeshData {
    /// Vertex positions.
    #[serde(with = "packed_f64")]
    pub positions: Arc<Vec<[f64; 3]>>,
    /// Index triples into `positions`.
    #[serde(with = "packed_u32")]
    pub triangles: Arc<Vec<[u32; 3]>>,
}

impl MeshData {
    /// A mesh from positions and triangles.
    pub fn new(positions: Vec<[f64; 3]>, triangles: Vec<[u32; 3]>) -> Self {
        Self {
            positions: Arc::new(positions),
            triangles: Arc::new(triangles),
        }
    }

    /// Check that every index is in range and every coordinate finite.
    pub fn validate(&self) -> Result<(), String> {
        let n = self.positions.len();
        if self.triangles.is_empty() {
            return Err("the mesh has no triangles".into());
        }
        if let Some(t) = self
            .triangles
            .iter()
            .find(|t| t.iter().any(|&i| i as usize >= n))
        {
            return Err(format!("triangle {t:?} refers to a missing vertex"));
        }
        if self.positions.iter().flatten().any(|v| !v.is_finite()) {
            return Err("the mesh has a coordinate that is not a number".into());
        }
        Ok(())
    }

    /// Corner positions of triangle `i`.
    pub fn triangle(&self, i: usize) -> [[f64; 3]; 3] {
        self.triangles[i].map(|v| self.positions[v as usize])
    }
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding.
fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn decode(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(format!("invalid base64 character {:?}", c as char)),
        };
        acc = acc << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

mod packed_f64 {
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Arc<Vec<[f64; 3]>>, s: S) -> Result<S::Ok, S::Error> {
        let bytes: Vec<u8> = v.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
        s.serialize_str(&super::encode(&bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<[f64; 3]>>, D::Error> {
        let text = String::deserialize(d)?;
        let bytes = super::decode(&text).map_err(serde::de::Error::custom)?;
        if bytes.len() % 24 != 0 {
            return Err(serde::de::Error::custom("mesh positions are truncated"));
        }
        let f = |b: &[u8]| f64::from_le_bytes(b.try_into().expect("8 bytes"));
        Ok(Arc::new(
            bytes
                .chunks_exact(24)
                .map(|c| [f(&c[0..8]), f(&c[8..16]), f(&c[16..24])])
                .collect(),
        ))
    }
}

mod packed_u32 {
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Arc<Vec<[u32; 3]>>, s: S) -> Result<S::Ok, S::Error> {
        let bytes: Vec<u8> = v.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
        s.serialize_str(&super::encode(&bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<[u32; 3]>>, D::Error> {
        let text = String::deserialize(d)?;
        let bytes = super::decode(&text).map_err(serde::de::Error::custom)?;
        if bytes.len() % 12 != 0 {
            return Err(serde::de::Error::custom("mesh triangles are truncated"));
        }
        let u = |b: &[u8]| u32::from_le_bytes(b.try_into().expect("4 bytes"));
        Ok(Arc::new(
            bytes
                .chunks_exact(12)
                .map(|c| [u(&c[0..4]), u(&c[4..8]), u(&c[8..12])])
                .collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips_every_length() {
        for n in 0..20 {
            let bytes: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            let text = encode(&bytes);
            assert_eq!(text.len() % 4, 0);
            assert_eq!(decode(&text).unwrap(), bytes, "length {n}");
        }
        assert_eq!(encode(b"Man"), "TWFu");
        assert_eq!(encode(b"Ma"), "TWE=");
        assert!(decode("TW!u").is_err());
    }

    #[test]
    fn mesh_payload_round_trips_through_json_exactly() {
        let mesh = MeshData::new(
            vec![
                [0.0, 0.0, 0.0],
                [1.0 / 3.0, -2.5, 1e-300],
                [7.0, 8.0, f64::MAX],
            ],
            vec![[0, 1, 2]],
        );
        let feature = ImportFeature {
            source: "part.stl".into(),
            payload: ImportPayload::Mesh(mesh),
        };
        let json = serde_json::to_string(&feature).unwrap();
        assert!(json.contains("\"mesh\""), "{json}");
        let back: ImportFeature = serde_json::from_str(&json).unwrap();
        assert_eq!(back, feature);
    }

    #[test]
    fn step_payload_regenerates_named_bodies_and_survives_json() {
        use c360_core_math::{Frame3, Tolerance, Vector3};
        use c360_kernel::{ModelingKernel, Primitive, RustKernel};

        let kernel = RustKernel;
        let cube = kernel
            .primitive(
                &Primitive::Box {
                    frame: Frame3::world(),
                    size: Vector3::new(10.0, 20.0, 30.0),
                },
                Tolerance::DEFAULT,
            )
            .unwrap()
            .solid;
        let pin = kernel
            .primitive(
                &Primitive::Cylinder {
                    frame: Frame3::world(),
                    radius: 2.0,
                    height: 50.0,
                },
                Tolerance::DEFAULT,
            )
            .unwrap()
            .solid;
        let data = StepData::from_bodies("Bracket", &[("Plate", &cube), ("Pin", &pin)]).unwrap();
        // Deterministic: the same bodies give the same text.
        let again = StepData::from_bodies("Bracket", &[("Plate", &cube), ("Pin", &pin)]).unwrap();
        assert_eq!(data.text, again.text);

        let mut doc = crate::Document::new();
        let component = doc.root_component();
        let id = doc
            .add_feature(crate::Feature {
                name: String::new(),
                component,
                kind: crate::FeatureKind::Import(ImportFeature {
                    source: "bracket.step".into(),
                    payload: ImportPayload::Step(data.clone()),
                }),
            })
            .unwrap();
        let regen = crate::regenerate(&doc, &kernel);
        assert_eq!(regen.bodies.len(), 2);
        assert_eq!(regen.status(id), &crate::FeatureStatus::Ok);
        let names: Vec<String> = regen.bodies.iter().map(|b| doc.body_name(b.id)).collect();
        assert_eq!(names, ["Plate", "Pin"]);
        let volume: f64 = regen
            .bodies
            .iter()
            .map(|b| {
                kernel
                    .mass_properties(&b.solid, Tolerance::DEFAULT)
                    .unwrap()
                    .volume
            })
            .sum();
        let expected = 6000.0 + std::f64::consts::PI * 4.0 * 50.0;
        assert!((volume - expected).abs() < 1e-5 * expected, "{volume}");
        assert_eq!(doc.feature(id).unwrap().feature.kind.type_name(), "STEP");

        let feature = ImportFeature {
            source: "bracket.step".into(),
            payload: ImportPayload::Step(data),
        };
        let json = serde_json::to_string(&feature).unwrap();
        assert!(json.contains("\"step\""), "{json}");
        let back: ImportFeature = serde_json::from_str(&json).unwrap();
        assert_eq!(back, feature);

        // Text that is not STEP is an error at regeneration, not a panic.
        let broken = StepData::new("not a step file".into());
        assert!(broken.bodies().is_err());
    }

    #[test]
    fn validate_catches_bad_indices() {
        let mut m = MeshData::new(vec![[0.0; 3]; 3], vec![[0, 1, 2]]);
        assert!(m.validate().is_ok());
        m.triangles = Arc::new(vec![[0, 1, 3]]);
        assert!(m.validate().is_err());
        assert!(MeshData::default().validate().is_err());
    }
}
