//! Keeps the viewport's render scene in step with the regenerated document.
//!
//! Whenever the shell rebuilds its view ([`Shell::scene_epoch`] changes), every visible
//! body is tessellated by the kernel and every visible sketch becomes a curve set. The
//! sync also translates between render picks ([`SceneItem`]) and the shell's selection
//! ([`EntityRef`]), in both directions.

use std::collections::BTreeMap;

use c360_kernel::{ModelingKernel, TessellationParams};
use c360_model::{BodyId, FeatureId, SketchEntityId};
use c360_render::{BodyStyle, Curve, CurveSet, CurveSetId, InstanceId, MeshData, Scene, SceneItem};

use crate::design::{self, body_node, feature_node, topo_of, topo_ref};
use crate::selection::{EntityKind, EntityRef, SelectionFilter};
use crate::shell::Shell;

/// Sketch curve colour outside sketch mode.
pub const SKETCH_COLOR: [f32; 3] = [0.20, 0.32, 0.55];

/// The mapping between the document and the render scene.
#[derive(Debug, Default)]
pub struct SceneSync {
    epoch: u64,
    bodies: BTreeMap<InstanceId, BodyId>,
    sketches: BTreeMap<CurveSetId, FeatureId>,
}

impl SceneSync {
    /// Rebuild the scene's bodies and sketch curves if the shell's view changed. Returns
    /// whether anything was rebuilt.
    pub fn update(&mut self, scene: &mut Scene, shell: &Shell) -> bool {
        if self.epoch == shell.scene_epoch() {
            return false;
        }
        self.epoch = shell.scene_epoch();
        for &instance in self.bodies.keys() {
            if let Some(mesh) = scene.instance(instance).map(|i| i.mesh) {
                scene.remove_mesh(mesh);
            }
        }
        self.bodies.clear();
        for &set in self.sketches.keys() {
            scene.remove_curves(set);
        }
        self.sketches.clear();

        let kernel = shell.kernel();
        for body in &shell.regen.bodies {
            if !shell.design.is_visible(body_node(body.id)) {
                continue;
            }
            let params = TessellationParams::for_solid(&body.solid);
            let mesh = match kernel.tessellate(&body.solid, &params) {
                Ok(mesh) => MeshData::from_body_mesh(&mesh),
                Err(e) => {
                    log::error!("could not tessellate body {}: {e}", body.id);
                    continue;
                }
            };
            match scene
                .add_mesh(&mesh)
                .and_then(|m| scene.add_instance(m, Default::default(), BodyStyle::default()))
            {
                Ok(instance) => {
                    self.bodies.insert(instance, body.id);
                }
                Err(e) => log::error!("body {} rejected by the renderer: {e}", body.id),
            }
        }
        let active = shell.design.active_sketch;
        for (&feature, geometry) in &shell.regen.sketches {
            let node = feature_node(feature);
            if active == Some(node) || !shell.design.is_visible(node) {
                continue;
            }
            let curves = sketch_curves(geometry, false);
            if curves.is_empty() {
                continue;
            }
            let set = CurveSet {
                curves,
                color: SKETCH_COLOR,
                width: 1.5,
                visible: true,
            };
            match scene.add_curves(&set) {
                Ok(id) => {
                    self.sketches.insert(id, feature);
                }
                Err(e) => log::error!("sketch curves rejected by the renderer: {e}"),
            }
        }
        true
    }

    /// The body drawn by a scene instance.
    pub fn body(&self, instance: InstanceId) -> Option<BodyId> {
        self.bodies.get(&instance).copied()
    }

    /// The scene instance drawing a body.
    pub fn instance(&self, body: BodyId) -> Option<InstanceId> {
        self.bodies
            .iter()
            .find(|(_, b)| **b == body)
            .map(|(i, _)| *i)
    }

    /// The entity a viewport pick stands for, given what the selection filter allows. A
    /// face or edge pick becomes its body when only bodies may be picked.
    pub fn entity(&self, item: SceneItem, filter: SelectionFilter) -> Option<EntityRef> {
        let (body, kind, index) = match item {
            SceneItem::Body(i) => (self.body(i)?, EntityKind::Body, 0),
            SceneItem::Face { instance, face } => (self.body(instance)?, EntityKind::Face, face),
            SceneItem::Edge { instance, edge } => (self.body(instance)?, EntityKind::Edge, edge),
            SceneItem::Vertex { instance, vertex } => {
                (self.body(instance)?, EntityKind::Vertex, vertex)
            }
            SceneItem::Curve { set, .. } => {
                let sketch = *self.sketches.get(&set)?;
                return Some(EntityRef::new(EntityKind::Sketch, feature_node(sketch)));
            }
        };
        if kind == EntityKind::Body || !filter.allows(kind) && filter.allows(EntityKind::Body) {
            return Some(EntityRef::new(EntityKind::Body, body_node(body)));
        }
        Some(topo_ref(kind, body, index))
    }

    /// The scene item highlighting an entity, if it is drawn.
    pub fn item(&self, entity: EntityRef) -> Option<SceneItem> {
        match entity.kind {
            EntityKind::Body => Some(SceneItem::Body(
                self.instance(design::node_body(entity.id)?)?,
            )),
            EntityKind::Face | EntityKind::Edge | EntityKind::Vertex => {
                let (body, index) = topo_of(entity)?;
                let instance = self.instance(body)?;
                Some(match entity.kind {
                    EntityKind::Face => SceneItem::Face {
                        instance,
                        face: index,
                    },
                    EntityKind::Edge => SceneItem::Edge {
                        instance,
                        edge: index,
                    },
                    _ => SceneItem::Vertex {
                        instance,
                        vertex: index,
                    },
                })
            }
            _ => None,
        }
    }

    /// Mirror the shell's selection and hover into the scene for highlighting.
    pub fn sync_selection(&self, scene: &mut Scene, shell: &Shell, viewport_hover: bool) {
        let selected: std::collections::BTreeSet<SceneItem> = shell
            .selection
            .selected()
            .iter()
            .filter_map(|e| self.item(*e))
            .collect();
        if scene.selection.selected != selected {
            scene.selection.selected = selected;
        }
        // The viewport owns the hover while the pointer is over it.
        if !viewport_hover {
            let hovered = shell.selection.hovered().and_then(|e| self.item(e));
            if scene.selection.hovered != hovered {
                scene.selection.hovered = hovered;
            }
        }
    }
}

/// World-space polylines of a solved sketch's curves (construction curves only if
/// `construction`), with the document entity id as the curve id.
pub fn sketch_curves(geometry: &c360_model::SketchGeometry, construction: bool) -> Vec<Curve> {
    geometry
        .entities
        .iter()
        .filter(|(_, e)| {
            geometry
                .sketch
                .entity(**e)
                .is_some_and(|e| e.kind.is_curve() && e.construction == construction)
        })
        .filter_map(|(&id, _)| {
            let points: Vec<_> = geometry
                .curve_polyline(id)
                .into_iter()
                .map(|p| geometry.to_world(p))
                .collect();
            (points.len() >= 2).then_some(Curve {
                id: curve_id(id),
                points,
            })
        })
        .collect()
}

fn curve_id(id: SketchEntityId) -> u32 {
    id.0
}
