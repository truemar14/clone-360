//! Features that change existing bodies: fillet, chamfer, shell and draft.
//!
//! Each resolves its edge or face references against the bodies built so far, runs the
//! kernel once per body it touches, and replaces those bodies only when every one of
//! them succeeded, so a failing feature contributes nothing.

use std::collections::BTreeMap;

use c360_kernel::{ChamferSpec, DraftSpec, FilletRadius, OpResult, Solid};
use c360_topology::{EdgeId, FaceId};

use super::names::{self, Named};
use super::{Outcome, Regen, kernel_message};
use crate::feature::{ChamferFeature, ChamferKind, DraftFeature, FilletFeature, ShellFeature};
use crate::ids::{BodyId, FeatureId};
use crate::naming::{DerivedRole, EntityKey, TopoRef};

/// What a reference list resolved to, body by body.
type ByBody<T> = BTreeMap<BodyId, Vec<T>>;

impl Regen<'_> {
    /// Resolve references with `resolve`, grouped by body, with warnings for references
    /// that were lost or found again only by position.
    fn group<T: PartialEq>(
        &self,
        refs: &[TopoRef],
        what: &str,
        resolve: impl Fn(&TopoRef) -> Option<(BodyId, T, bool)>,
        warnings: &mut Vec<String>,
    ) -> Result<ByBody<T>, String> {
        let mut out: ByBody<T> = BTreeMap::new();
        let (mut lost, mut repaired) = (0, 0);
        for r in refs {
            match resolve(r) {
                Some((b, x, by_position)) => {
                    repaired += usize::from(by_position);
                    let list = out.entry(b).or_default();
                    if !list.contains(&x) {
                        list.push(x);
                    }
                }
                None => lost += 1,
            }
        }
        if out.is_empty() && !refs.is_empty() {
            return Err(format!("none of its {what}s exist any more"));
        }
        if lost > 0 {
            warnings.push(format!("{lost} {what}(s) no longer exist and were skipped"));
        }
        if repaired > 0 {
            warnings.push(format!("{repaired} {what}(s) were found again by position"));
        }
        Ok(out)
    }

    /// The edges to fillet or chamfer: edge references, plus every sharp edge of each
    /// referenced face (picking a face rounds its boundary, as in Fusion).
    fn blend_edges(
        &self,
        refs: &[TopoRef],
        warnings: &mut Vec<String>,
    ) -> Result<ByBody<EdgeId>, String> {
        let (faces, edges): (Vec<TopoRef>, Vec<TopoRef>) = refs
            .iter()
            .cloned()
            .partition(|r| matches!(r.key, EntityKey::Face(_)));
        let mut out = if edges.is_empty() {
            ByBody::new()
        } else {
            self.group(&edges, "edge", |r| self.out.resolve_edge(r), warnings)?
        };
        if !faces.is_empty() {
            let by_face = self.group(&faces, "face", |r| self.out.resolve_face(r), warnings)?;
            for (body, faces) in by_face {
                let Some(b) = self.out.body(body) else {
                    continue;
                };
                let list = out.entry(body).or_default();
                for f in faces {
                    for e in b.solid.face_edges(f) {
                        if !list.contains(&e) && !c360_kernel::is_smooth_edge(&b.solid, e) {
                            list.push(e);
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// Run `op` on every body in `groups` and replace the bodies with the results.
    fn modify<T>(
        &mut self,
        id: FeatureId,
        groups: ByBody<T>,
        roles: (Option<DerivedRole>, Option<DerivedRole>),
        op: impl Fn(&Solid, &[T]) -> OpResult,
    ) -> Result<(), String> {
        let mut results = Vec::new();
        for (body, items) in &groups {
            let index = self
                .out
                .bodies
                .iter()
                .position(|b| b.id == *body)
                .ok_or("a body it changes is gone")?;
            let input: Named = self.out.bodies[index].named();
            let out = op(&input.solid, items).map_err(|e| kernel_message(&e))?;
            let named = names::carried(id, out.solid, &out.history, &[&input], roles.0, roles.1);
            results.push((index, named));
        }
        for (index, named) in results {
            self.out.bodies[index].set(named);
        }
        Ok(())
    }

    pub(super) fn fillet(&mut self, id: FeatureId, f: &FilletFeature) -> Outcome {
        let mut warnings = Vec::new();
        if f.edges.is_empty() {
            return Err("no edges are selected".into());
        }
        let radius = self.value(f.radius)?;
        let groups = self.blend_edges(&f.edges, &mut warnings)?;
        let (kernel, tol) = (self.kernel, self.tol);
        self.modify(
            id,
            groups,
            (Some(DerivedRole::Fillet), None),
            |s, edges: &[EdgeId]| kernel.fillet(s, edges, &FilletRadius::Constant(radius), tol),
        )?;
        Ok(warnings)
    }

    pub(super) fn chamfer(&mut self, id: FeatureId, c: &ChamferFeature) -> Outcome {
        let mut warnings = Vec::new();
        if c.edges.is_empty() {
            return Err("no edges are selected".into());
        }
        let spec = match &c.kind {
            ChamferKind::EqualDistance { distance } => {
                ChamferSpec::EqualDistance(self.value(*distance)?)
            }
            ChamferKind::TwoDistances { first, second } => {
                ChamferSpec::TwoDistances(self.value(*first)?, self.value(*second)?)
            }
            ChamferKind::DistanceAngle { distance, angle } => {
                ChamferSpec::DistanceAngle(self.value(*distance)?, self.value(*angle)?)
            }
        };
        let groups = self.blend_edges(&c.edges, &mut warnings)?;
        let (kernel, tol) = (self.kernel, self.tol);
        self.modify(
            id,
            groups,
            (Some(DerivedRole::Chamfer), None),
            |s, edges: &[EdgeId]| kernel.chamfer(s, edges, &spec, tol),
        )?;
        Ok(warnings)
    }

    pub(super) fn shell(&mut self, id: FeatureId, s: &ShellFeature) -> Outcome {
        let mut warnings = Vec::new();
        let inside = self.value(s.inside_thickness)?;
        let outside = match s.outside_thickness {
            Some(p) => self.value(p)?,
            None => 0.0,
        };
        let eps = self.tol.linear;
        let thickness = match (inside.abs() > eps, outside.abs() > eps) {
            (true, false) => inside,
            (false, true) => -outside,
            (true, true) => {
                return Err("shelling inside and outside at once is not supported yet".into());
            }
            (false, false) => return Err("the shell thickness is zero".into()),
        };
        let mut groups: ByBody<FaceId> = self.group(
            &s.faces,
            "face",
            |r| self.out.resolve_face(r),
            &mut warnings,
        )?;
        for b in &s.bodies {
            if self.out.body(*b).is_some() {
                groups.entry(*b).or_default();
            } else {
                warnings.push("a body to shell no longer exists".into());
            }
        }
        if groups.is_empty() {
            return Err("select faces to remove or a body to hollow".into());
        }
        let (kernel, tol) = (self.kernel, self.tol);
        self.modify(
            id,
            groups,
            (None, Some(DerivedRole::ShellOffset)),
            |b, faces: &[FaceId]| kernel.shell(b, faces, thickness, tol),
        )?;
        Ok(warnings)
    }

    pub(super) fn draft(&mut self, id: FeatureId, d: &DraftFeature) -> Outcome {
        let mut warnings = Vec::new();
        if d.faces.is_empty() {
            return Err("no faces are selected".into());
        }
        let plane = self.plane(&d.plane)?;
        let pull = if d.flip { -plane.z } else { plane.z };
        let spec = DraftSpec {
            pull,
            neutral: plane.origin,
            angle: self.value(d.angle)?,
        };
        let groups = self.group(
            &d.faces,
            "face",
            |r| self.out.resolve_face(r),
            &mut warnings,
        )?;
        let (kernel, tol) = (self.kernel, self.tol);
        self.modify(id, groups, (None, None), |b, faces: &[FaceId]| {
            kernel.draft(b, faces, &spec, tol)
        })?;
        Ok(warnings)
    }
}
