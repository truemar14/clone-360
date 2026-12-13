//! Project: body edges, or a face's boundary, drawn into the sketch as fixed curves that
//! follow the model.

use c360_model::regen::project_edge;
use c360_topology::{EdgeId, FaceId};

use super::{SketchContext, SketchSession};
use crate::design;
use crate::selection::{EntityKind, EntityRef};

impl SketchSession {
    /// Project body edge `e`, or every edge of body face `e`, into the sketch. Edges
    /// already projected are skipped; edges that can't be projected are reported.
    pub fn project(&mut self, e: EntityRef, cx: &mut SketchContext<'_>) {
        let Some((body, index)) = design::topo_of(e) else {
            return;
        };
        let (Some(b), Some(frame)) = (
            cx.regen.body(body),
            cx.regen.sketches.get(&self.feature).map(|g| g.frame),
        ) else {
            return;
        };
        let edges = match e.kind {
            EntityKind::Edge => vec![EdgeId::new(index)],
            EntityKind::Face => b.solid.face_edges(FaceId::new(index)),
            _ => return,
        };
        let mut adds = Vec::new();
        let mut skipped = None;
        for edge in edges {
            let Some(r) = cx.regen.edge_ref(body, edge) else {
                skipped = Some("the edge has no stable name".to_string());
                continue;
            };
            match project_edge(&b.solid, edge, &frame) {
                Ok(at) => adds.push((r, at)),
                Err(m) => skipped = Some(m.to_lowercase()),
            }
        }
        if adds.is_empty() {
            *cx.message = Some(skipped.unwrap_or_else(|| "Nothing to project".into()));
            return;
        }
        // Each edge is projected once, and two edges landing on the same curve (the top
        // and bottom of a face square to the sketch) give one.
        if let Some(data) = self.data(cx.document) {
            let mut taken: Vec<_> = data
                .projections
                .iter()
                .filter_map(|p| data.projected_curve(p.curve))
                .collect();
            adds.retain(|(r, at)| {
                let fresh = !data.projections.iter().any(|p| p.edge == *r)
                    && !taken.iter().any(|t| t.same_as(at, 1e-6));
                if fresh {
                    taken.push(*at);
                }
                fresh
            });
        }
        if adds.is_empty() {
            *cx.message = Some("That is already projected".into());
            return;
        }
        let done = self.commit(cx, "Project", |_, data| {
            for (r, at) in &adds {
                data.add_projection(r.clone(), at);
            }
            Ok(())
        });
        if done.is_some()
            && let Some(m) = skipped
        {
            *cx.message = Some(format!("Some edges were left out: {m}"));
        }
    }
}
