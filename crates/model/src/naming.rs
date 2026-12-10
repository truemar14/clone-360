//! Persistent, topology-stable references to faces, edges and vertices.
//!
//! A kernel's face and edge handles change every time the timeline is regenerated, so
//! features never store them. Instead each B-rep entity gets a **name** derived from how
//! it was made, plus a **fingerprint** of its geometry at the time it was picked:
//!
//! - A face's [`FaceKey`] is *(creating feature, role)*: "end cap of Extrude 1", "side face
//!   swept from sketch curve S7 of Sketch 2", "fillet face rolled along edge *E*",
//!   "instance 3 of face *F* in Pattern 1". Faces that survive a later feature unchanged or
//!   trimmed keep their key.
//! - An edge's [`EdgeKey`] is the set of keys of the faces it separates, a vertex's
//!   [`VertexKey`] the set of keys of the faces meeting there. Edges therefore stay named
//!   when either neighbouring face is modified.
//! - When several entities share one key (a face split in two by a cut, a cylinder seam),
//!   the stored [`Fingerprint`] (centroid, normal or tangent, area or length) picks the
//!   closest candidate.
//!
//! See `crates/model/README.md` for the full scheme and its failure modes.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ids::{ComponentId, FeatureId, SketchEntityId};

/// Why a feature generated a face, independent of any kernel handle.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratedRole {
    /// The face at the profile plane of an extrude (or the start of a revolve).
    StartCap,
    /// The face at the far end of an extrude or revolve.
    EndCap,
    /// A face swept from one profile curve.
    Side {
        /// The sketch curve that was swept.
        curve: SketchEntityId,
        /// Index when one curve produces several faces (e.g. a two-sided extrude).
        #[serde(default)]
        segment: u32,
    },
    /// A face of a hole: `instance` is the hole position, `part` the face within it
    /// (bore wall, bottom, counterbore step, countersink cone, ...).
    Hole {
        /// Which hole position.
        instance: u32,
        /// Which face of that hole.
        part: u32,
    },
    /// Any other generated face, numbered by the kernel in a deterministic order.
    Other(u32),
}

/// What a feature did to an existing entity to produce a new face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DerivedRole {
    /// Rolling-ball fillet along an edge.
    Fillet,
    /// Chamfer along an edge.
    Chamfer,
    /// Inner (offset) face created by a shell.
    ShellOffset,
    /// Mirror image of a face.
    Mirror,
}

/// The role a face plays relative to the feature that created it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaceRole {
    /// Generated from the feature's own inputs (profile curves, hole positions, ...).
    Generated(GeneratedRole),
    /// Generated from an existing edge (fillet and chamfer faces).
    FromEdge {
        /// The edge the face replaces.
        edge: Box<EdgeKey>,
        /// How it was derived.
        role: DerivedRole,
    },
    /// Generated from an existing face (shell offsets, mirror images).
    FromFace {
        /// The source face.
        face: Box<FaceKey>,
        /// How it was derived.
        role: DerivedRole,
    },
    /// A copy of an existing face made by a pattern, mirror or copy.
    Copy {
        /// The source face.
        source: Box<FaceKey>,
        /// Which copy (1-based; 0 is the original).
        instance: u32,
    },
}

/// The persistent name of a face.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FaceKey {
    /// The feature that created the face.
    pub feature: FeatureId,
    /// What the face is to that feature.
    pub role: FaceRole,
}

/// The persistent name of an edge: the faces on either side (one for seam edges).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EdgeKey {
    /// Adjacent face keys, sorted and deduplicated.
    pub faces: Vec<FaceKey>,
}

impl EdgeKey {
    /// Build a key from adjacent faces in any order.
    pub fn new(faces: impl IntoIterator<Item = FaceKey>) -> Self {
        let set: BTreeSet<FaceKey> = faces.into_iter().collect();
        Self {
            faces: set.into_iter().collect(),
        }
    }
}

/// The persistent name of a vertex: the faces meeting at it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct VertexKey {
    /// Face keys meeting at the vertex, sorted and deduplicated.
    pub faces: Vec<FaceKey>,
}

impl VertexKey {
    /// Build a key from incident faces in any order.
    pub fn new(faces: impl IntoIterator<Item = FaceKey>) -> Self {
        let set: BTreeSet<FaceKey> = faces.into_iter().collect();
        Self {
            faces: set.into_iter().collect(),
        }
    }
}

/// The persistent name of any B-rep entity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKey {
    /// A face.
    Face(FaceKey),
    /// An edge.
    Edge(EdgeKey),
    /// A vertex.
    Vertex(VertexKey),
}

/// A geometric summary used to tell apart entities that share a key.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Fingerprint {
    /// Centroid (faces, edges) or position (vertices), mm.
    pub centroid: [f64; 3],
    /// Normal at the centroid (faces) or tangent (edges); zero for vertices.
    pub direction: [f64; 3],
    /// Area (faces), length (edges) or zero (vertices).
    pub measure: f64,
}

impl Fingerprint {
    /// A dissimilarity score: 0 for identical fingerprints, growing with distance between
    /// centroids, angle between directions and relative difference in size.
    pub fn distance(&self, other: &Fingerprint) -> f64 {
        let d = |a: [f64; 3], b: [f64; 3]| {
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
        };
        let position = d(self.centroid, other.centroid);
        // Directions are compared up to sign: a reversed face is still the same face.
        let neg = [
            -other.direction[0],
            -other.direction[1],
            -other.direction[2],
        ];
        let direction = d(self.direction, other.direction).min(d(self.direction, neg));
        let scale = self.measure.abs().max(other.measure.abs()).max(1e-9);
        let size = (self.measure - other.measure).abs() / scale;
        position + 10.0 * direction + 10.0 * size
    }
}

/// A stored reference to a face, edge or vertex of the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TopoRef {
    /// The persistent name.
    pub key: EntityKey,
    /// Geometry when the reference was made, for disambiguation and repair.
    pub fingerprint: Fingerprint,
}

impl TopoRef {
    /// Every feature this reference names, directly or through nested keys.
    pub fn features(&self) -> BTreeSet<FeatureId> {
        let mut out = BTreeSet::new();
        self.key.collect_features(&mut out);
        out
    }

    /// Whether this refers to a face.
    pub fn is_face(&self) -> bool {
        matches!(self.key, EntityKey::Face(_))
    }

    /// Whether this refers to an edge.
    pub fn is_edge(&self) -> bool {
        matches!(self.key, EntityKey::Edge(_))
    }
}

impl EntityKey {
    fn collect_features(&self, out: &mut BTreeSet<FeatureId>) {
        match self {
            EntityKey::Face(f) => f.collect_features(out),
            EntityKey::Edge(e) => e.faces.iter().for_each(|f| f.collect_features(out)),
            EntityKey::Vertex(v) => v.faces.iter().for_each(|f| f.collect_features(out)),
        }
    }
}

impl FaceKey {
    fn collect_features(&self, out: &mut BTreeSet<FeatureId>) {
        out.insert(self.feature);
        match &self.role {
            FaceRole::Generated(_) => {}
            FaceRole::FromEdge { edge, .. } => {
                edge.faces.iter().for_each(|f| f.collect_features(out));
            }
            FaceRole::FromFace { face, .. } => face.collect_features(out),
            FaceRole::Copy { source, .. } => source.collect_features(out),
        }
    }
}

impl fmt::Display for FaceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.role {
            FaceRole::Generated(GeneratedRole::StartCap) => write!(f, "{}:start", self.feature),
            FaceRole::Generated(GeneratedRole::EndCap) => write!(f, "{}:end", self.feature),
            FaceRole::Generated(GeneratedRole::Side { curve, segment }) => {
                write!(f, "{}:side({curve}#{segment})", self.feature)
            }
            FaceRole::Generated(GeneratedRole::Hole { instance, part }) => {
                write!(f, "{}:hole({instance}.{part})", self.feature)
            }
            FaceRole::Generated(GeneratedRole::Other(n)) => write!(f, "{}:face{n}", self.feature),
            FaceRole::FromEdge { edge, role } => {
                write!(f, "{}:{role:?}({edge})", self.feature)
            }
            FaceRole::FromFace { face, role } => {
                write!(f, "{}:{role:?}({face})", self.feature)
            }
            FaceRole::Copy { source, instance } => {
                write!(f, "{}:copy{instance}({source})", self.feature)
            }
        }
    }
}

impl fmt::Display for EdgeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("edge[")?;
        for (i, face) in self.faces.iter().enumerate() {
            if i > 0 {
                f.write_str(" | ")?;
            }
            write!(f, "{face}")?;
        }
        f.write_str("]")
    }
}

impl fmt::Display for EntityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EntityKey::Face(k) => write!(f, "face {k}"),
            EntityKey::Edge(k) => write!(f, "{k}"),
            EntityKey::Vertex(k) => {
                f.write_str("vertex[")?;
                for (i, face) in k.faces.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" | ")?;
                    }
                    write!(f, "{face}")?;
                }
                f.write_str("]")
            }
        }
    }
}

/// One of the three principal planes of a component's origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OriginPlane {
    /// The XY plane (normal +Z).
    XY,
    /// The XZ plane: the ground in the Y-up view (normal +Y, sketch y along −Z).
    XZ,
    /// The YZ plane (normal +X, sketch x along −Z).
    YZ,
}

/// One of the three principal axes of a component's origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OriginAxis {
    /// The X axis.
    X,
    /// The Y axis.
    Y,
    /// The Z axis.
    Z,
}

/// A reference to something planar: an origin plane, a construction plane or a planar
/// face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaneRef {
    /// A principal plane of a component's origin.
    Origin {
        /// The component whose origin it is.
        component: ComponentId,
        /// Which plane.
        plane: OriginPlane,
    },
    /// The plane produced by a construction-plane feature.
    Construction(FeatureId),
    /// A planar B-rep face.
    Face(TopoRef),
}

/// A reference to something linear: an origin axis, a construction axis or a straight
/// edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisRef {
    /// A principal axis of a component's origin.
    Origin {
        /// The component whose origin it is.
        component: ComponentId,
        /// Which axis.
        axis: OriginAxis,
    },
    /// The axis produced by a construction-axis feature.
    Construction(FeatureId),
    /// A straight B-rep edge (or the axis of a circular edge or cylindrical face).
    Entity(TopoRef),
    /// A line in a sketch.
    SketchLine {
        /// The sketch feature.
        sketch: FeatureId,
        /// The line entity.
        line: SketchEntityId,
    },
}

/// A reference to a point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointRef {
    /// A component's origin point.
    Origin(ComponentId),
    /// The point produced by a construction-point feature.
    Construction(FeatureId),
    /// A B-rep vertex.
    Vertex(TopoRef),
    /// A point in a sketch.
    SketchPoint {
        /// The sketch feature.
        sketch: FeatureId,
        /// The point entity.
        point: SketchEntityId,
    },
}

impl PlaneRef {
    /// Features this reference depends on.
    pub fn features(&self) -> BTreeSet<FeatureId> {
        match self {
            PlaneRef::Origin { .. } => BTreeSet::new(),
            PlaneRef::Construction(f) => BTreeSet::from([*f]),
            PlaneRef::Face(r) => r.features(),
        }
    }
}

impl AxisRef {
    /// Features this reference depends on.
    pub fn features(&self) -> BTreeSet<FeatureId> {
        match self {
            AxisRef::Origin { .. } => BTreeSet::new(),
            AxisRef::Construction(f) => BTreeSet::from([*f]),
            AxisRef::Entity(r) => r.features(),
            AxisRef::SketchLine { sketch, .. } => BTreeSet::from([*sketch]),
        }
    }
}

impl PointRef {
    /// Features this reference depends on.
    pub fn features(&self) -> BTreeSet<FeatureId> {
        match self {
            PointRef::Origin(_) => BTreeSet::new(),
            PointRef::Construction(f) => BTreeSet::from([*f]),
            PointRef::Vertex(r) => r.features(),
            PointRef::SketchPoint { sketch, .. } => BTreeSet::from([*sketch]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(feature: u64, role: GeneratedRole) -> FaceKey {
        FaceKey {
            feature: FeatureId(feature),
            role: FaceRole::Generated(role),
        }
    }

    #[test]
    fn edge_keys_are_order_independent() {
        let a = face(1, GeneratedRole::EndCap);
        let b = face(
            1,
            GeneratedRole::Side {
                curve: SketchEntityId(3),
                segment: 0,
            },
        );
        assert_eq!(
            EdgeKey::new([a.clone(), b.clone()]),
            EdgeKey::new([b, a.clone()])
        );
        assert_eq!(EdgeKey::new([a.clone(), a]).faces.len(), 1);
    }

    #[test]
    fn nested_keys_report_every_feature() {
        let cap = face(1, GeneratedRole::EndCap);
        let side = face(2, GeneratedRole::Other(0));
        let fillet = FaceKey {
            feature: FeatureId(5),
            role: FaceRole::FromEdge {
                edge: Box::new(EdgeKey::new([cap, side])),
                role: DerivedRole::Fillet,
            },
        };
        let r = TopoRef {
            key: EntityKey::Face(fillet),
            fingerprint: Fingerprint::default(),
        };
        let features: Vec<_> = r.features().into_iter().map(|f| f.0).collect();
        assert_eq!(features, [1, 2, 5]);
    }

    #[test]
    fn fingerprint_distance_prefers_the_closer_candidate() {
        let picked = Fingerprint {
            centroid: [10.0, 0.0, 5.0],
            direction: [0.0, 0.0, 1.0],
            measure: 100.0,
        };
        let near = Fingerprint {
            centroid: [10.5, 0.0, 5.0],
            direction: [0.0, 0.0, -1.0],
            measure: 90.0,
        };
        let far = Fingerprint {
            centroid: [-10.0, 0.0, 5.0],
            ..picked
        };
        assert!(picked.distance(&near) < picked.distance(&far));
        assert_eq!(picked.distance(&picked), 0.0);
    }
}
