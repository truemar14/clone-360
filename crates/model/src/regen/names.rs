//! Persistent face names on regenerated bodies, and turning picks into [`TopoRef`]s and
//! back.
//!
//! Every body carries a [`FaceKey`] per face. Sweeps name their faces from the profile
//! curves and caps; operations that change a body pass keys on through the kernel's
//! [`ShapeHistory`] (a trimmed face keeps its key) and name the faces they create after
//! what they came from (a fillet face after the edge it replaced, a shell's inner wall
//! after the outer face). An edge is named by the keys of the faces on either side.
//! Several entities may share a key (a face split in two); the stored fingerprint picks
//! the nearest.

use std::collections::BTreeMap;

use c360_core_math::{Point3, Vector3};
use c360_kernel::{InputRef, Origin, ShapeHistory, Solid};
use c360_topology::geom::SamplingTolerance;
use c360_topology::{EdgeId, EntityRef, FaceId};

use super::{Body, Regeneration};
use crate::ids::{BodyId, FeatureId, SketchEntityId};
use crate::naming::{
    DerivedRole, EdgeKey, EntityKey, FaceKey, FaceRole, Fingerprint, GeneratedRole, TopoRef,
};

/// Face names of one solid.
pub type FaceNames = BTreeMap<FaceId, FaceKey>;

/// A solid with its face names.
#[derive(Debug, Clone, Default)]
pub(crate) struct Named {
    pub solid: Solid,
    pub names: FaceNames,
}

fn other(feature: FeatureId, n: u32) -> FaceKey {
    FaceKey {
        feature,
        role: FaceRole::Generated(GeneratedRole::Other(n)),
    }
}

/// Give every face of `solid` without a name one numbered after `feature`.
fn fill(feature: FeatureId, solid: &Solid, names: &mut FaceNames) {
    let mut n = 0;
    for (f, _) in solid.faces() {
        names.entry(f).or_insert_with(|| {
            n += 1;
            other(feature, n)
        });
    }
}

/// Names of solids read from a file (Import STEP): faces numbered in order across all
/// of them, so every face of the feature has its own name.
pub(crate) fn imported(feature: FeatureId, solids: Vec<Solid>) -> Vec<Named> {
    let mut n = 0;
    solids
        .into_iter()
        .map(|solid| {
            let names = solid
                .faces()
                .map(|(f, _)| {
                    n += 1;
                    (f, other(feature, n))
                })
                .collect();
            Named { solid, names }
        })
        .collect()
}

/// Names of a solid an extrude or revolve made.
pub(crate) fn swept(feature: FeatureId, solid: Solid, history: &ShapeHistory) -> Named {
    let mut names = FaceNames::new();
    for (origin, entity) in &history.generated {
        let EntityRef::Face(f) = entity else { continue };
        let role = match origin {
            Origin::Cap { start: true } => GeneratedRole::StartCap,
            Origin::Cap { start: false } => GeneratedRole::EndCap,
            Origin::Profile { source } => GeneratedRole::Side {
                curve: SketchEntityId(u32::try_from(source.0).unwrap_or(u32::MAX)),
                segment: 0,
            },
            _ => continue,
        };
        names.entry(*f).or_insert(FaceKey {
            feature,
            role: FaceRole::Generated(role),
        });
    }
    fill(feature, &solid, &mut names);
    Named { solid, names }
}

/// The key of edge `e` of a named solid.
pub(crate) fn edge_key(n: &Named, e: EdgeId) -> EdgeKey {
    EdgeKey::new(
        n.solid
            .edge_faces(e)
            .into_iter()
            .filter_map(|f| n.names.get(&f).cloned()),
    )
}

/// Names of `solid`, the result of `feature` applied to `inputs` (operand order) with
/// `history`. Faces made from an input edge get `edge_role`, from an input face
/// `face_role`.
pub(crate) fn carried(
    feature: FeatureId,
    solid: Solid,
    history: &ShapeHistory,
    inputs: &[&Named],
    edge_role: Option<DerivedRole>,
    face_role: Option<DerivedRole>,
) -> Named {
    let input_face = |r: &InputRef| -> Option<FaceKey> {
        let EntityRef::Face(f) = r.entity else {
            return None;
        };
        inputs.get(usize::from(r.operand))?.names.get(&f).cloned()
    };
    let mut names = FaceNames::new();
    for (i, o) in &history.modified {
        let EntityRef::Face(f) = o else { continue };
        if let Some(k) = input_face(i) {
            // Deterministic when several inputs merge into one face.
            let e = names.entry(*f).or_insert_with(|| k.clone());
            if k < *e {
                *e = k;
            }
        }
    }
    let mut corner = 0;
    let mut generated: Vec<(FaceId, FaceKey)> = Vec::new();
    for (origin, o) in &history.generated {
        let (EntityRef::Face(f), Origin::Input(i)) = (o, origin) else {
            continue;
        };
        if names.contains_key(f) {
            continue;
        }
        let role = match i.entity {
            EntityRef::Edge(e) => edge_role.and_then(|role| {
                let n = inputs.get(usize::from(i.operand))?;
                Some(FaceRole::FromEdge {
                    edge: Box::new(edge_key(n, e)),
                    role,
                })
            }),
            EntityRef::Face(_) => face_role.and_then(|role| {
                Some(FaceRole::FromFace {
                    face: Box::new(input_face(i)?),
                    role,
                })
            }),
            EntityRef::Vertex(_) => None,
        };
        let key = role.map_or_else(
            || {
                corner += 1;
                other(feature, 1000 + corner)
            },
            |role| FaceKey { feature, role },
        );
        generated.push((*f, key));
    }
    for (f, k) in generated {
        names.entry(f).or_insert(k);
    }
    fill(feature, &solid, &mut names);
    Named { solid, names }
}

fn sampling() -> SamplingTolerance {
    SamplingTolerance::new(f64::INFINITY, 0.2)
}

/// Fingerprint of a face: the middle of its outer boundary, the normal there, and the
/// boundary's length.
fn face_print(s: &Solid, f: FaceId) -> Fingerprint {
    let mut sum = Vector3::zeros();
    let mut n: f64 = 0.0;
    let mut length = 0.0;
    for e in s.face_edges(f) {
        let edge = s.edge(e);
        let ts = edge
            .curve
            .sample_params(edge.t_start, edge.t_end, &sampling());
        let pts: Vec<Point3> = ts.iter().map(|&t| edge.curve.point_at(t)).collect();
        for w in pts.windows(2) {
            length += (w[1] - w[0]).norm();
        }
        for p in &pts {
            sum += p.coords;
            n += 1.0;
        }
    }
    let c = Point3::from(sum / n.max(1.0));
    let normal = s.face_normal_near(f, &c).unwrap_or_else(Vector3::zeros);
    Fingerprint {
        centroid: c.coords.into(),
        direction: normal.into(),
        measure: length,
    }
}

fn edge_print(s: &Solid, e: EdgeId) -> Fingerprint {
    let edge = s.edge(e);
    let ts = edge
        .curve
        .sample_params(edge.t_start, edge.t_end, &sampling());
    let pts: Vec<Point3> = ts.iter().map(|&t| edge.curve.point_at(t)).collect();
    let length: f64 = pts.windows(2).map(|w| (w[1] - w[0]).norm()).sum();
    let tm = 0.5 * (edge.t_start + edge.t_end);
    let d = edge.curve.tangent_at(tm);
    Fingerprint {
        centroid: edge.curve.point_at(tm).coords.into(),
        direction: d.try_normalize(1e-12).unwrap_or_else(Vector3::zeros).into(),
        measure: length,
    }
}

/// How far a fingerprint may be off for a reference to be repaired by position alone.
const REPAIR: f64 = 1.0;

impl Body {
    pub(crate) fn named(&self) -> Named {
        Named {
            solid: self.solid.clone(),
            names: self.faces.clone(),
        }
    }
}

impl Regeneration {
    /// A persistent reference to face `face` of body `body`.
    pub fn face_ref(&self, body: BodyId, face: FaceId) -> Option<TopoRef> {
        let b = self.body(body)?;
        b.solid.faces().any(|(f, _)| f == face).then_some(())?;
        Some(TopoRef {
            key: EntityKey::Face(b.faces.get(&face)?.clone()),
            fingerprint: face_print(&b.solid, face),
        })
    }

    /// A persistent reference to edge `edge` of body `body`.
    pub fn edge_ref(&self, body: BodyId, edge: EdgeId) -> Option<TopoRef> {
        let b = self.body(body)?;
        b.solid.edges().any(|(e, _)| e == edge).then_some(())?;
        Some(TopoRef {
            key: EntityKey::Edge(edge_key(&b.named(), edge)),
            fingerprint: edge_print(&b.solid, edge),
        })
    }

    /// The face a reference names now, and whether it was found only by position.
    pub fn resolve_face(&self, r: &TopoRef) -> Option<(BodyId, FaceId, bool)> {
        let EntityKey::Face(key) = &r.key else {
            return None;
        };
        let mut exact: Option<(f64, BodyId, FaceId)> = None;
        let mut near: Option<(f64, BodyId, FaceId)> = None;
        for b in &self.bodies {
            for (f, _) in b.solid.faces() {
                let d = face_print(&b.solid, f).distance(&r.fingerprint);
                let slot = if b.faces.get(&f) == Some(key) {
                    &mut exact
                } else {
                    &mut near
                };
                if slot.is_none_or(|(e, ..)| d < e) {
                    *slot = Some((d, b.id, f));
                }
            }
        }
        match (exact, near) {
            (Some((_, b, f)), _) => Some((b, f, false)),
            (None, Some((d, b, f))) if d <= REPAIR => Some((b, f, true)),
            _ => None,
        }
    }

    /// The edge a reference names now, and whether it was found only by position.
    pub fn resolve_edge(&self, r: &TopoRef) -> Option<(BodyId, EdgeId, bool)> {
        let EntityKey::Edge(key) = &r.key else {
            return None;
        };
        let mut exact: Option<(f64, BodyId, EdgeId)> = None;
        let mut near: Option<(f64, BodyId, EdgeId)> = None;
        for b in &self.bodies {
            let named = b.named();
            for (e, _) in b.solid.edges() {
                let d = edge_print(&b.solid, e).distance(&r.fingerprint);
                let slot = if edge_key(&named, e) == *key {
                    &mut exact
                } else {
                    &mut near
                };
                if slot.is_none_or(|(x, ..)| d < x) {
                    *slot = Some((d, b.id, e));
                }
            }
        }
        match (exact, near) {
            (Some((_, b, e)), _) => Some((b, e, false)),
            (None, Some((d, b, e))) if d <= REPAIR => Some((b, e, true)),
            _ => None,
        }
    }
}
