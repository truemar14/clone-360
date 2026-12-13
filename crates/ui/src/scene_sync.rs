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
    /// Mesh bodies; any pick on one selects the whole body.
    meshes: BTreeMap<InstanceId, BodyId>,
    /// What each body and mesh body instance draws, for window selection.
    geometry: BTreeMap<InstanceId, MeshData>,
    sketches: BTreeMap<CurveSetId, FeatureId>,
    /// Shaded, pickable closed regions of each visible sketch; face ids are region indices.
    profiles: BTreeMap<InstanceId, FeatureId>,
}

/// Construction curves of sketches outside sketch mode.
pub const SKETCH_CONSTRUCTION_COLOR: [f32; 3] = [0.89, 0.49, 0.14];

/// Profile shading outside sketch mode.
pub const PROFILE_COLOR: [f32; 3] = [1.0, 0.70, 0.36];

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
        for &instance in self.meshes.keys() {
            if let Some(mesh) = scene.instance(instance).map(|i| i.mesh) {
                scene.remove_mesh(mesh);
            }
        }
        self.meshes.clear();
        self.geometry.clear();
        for &set in self.sketches.keys() {
            scene.remove_curves(set);
        }
        self.sketches.clear();
        for &instance in self.profiles.keys() {
            if let Some(mesh) = scene.instance(instance).map(|i| i.mesh) {
                scene.remove_mesh(mesh);
            }
        }
        self.profiles.clear();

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
                    self.geometry.insert(instance, mesh);
                }
                Err(e) => log::error!("body {} rejected by the renderer: {e}", body.id),
            }
        }
        for body in &shell.regen.meshes {
            if !shell.design.is_visible(body_node(body.id)) {
                continue;
            }
            let mesh = mesh_body_data(&body.mesh);
            match scene
                .add_mesh(&mesh)
                .and_then(|m| scene.add_instance(m, Default::default(), BodyStyle::default()))
            {
                Ok(instance) => {
                    self.meshes.insert(instance, body.id);
                    self.geometry.insert(instance, mesh);
                }
                Err(e) => log::error!("mesh body {} rejected by the renderer: {e}", body.id),
            }
        }
        let active = shell.design.active_sketch;
        for (&feature, geometry) in &shell.regen.sketches {
            let node = feature_node(feature);
            if active == Some(node) || !shell.design.is_visible(node) {
                continue;
            }
            if let Some(mesh) = profile_mesh(geometry) {
                let style = BodyStyle {
                    color: PROFILE_COLOR,
                    opacity: 0.25,
                    visible: true,
                    show_edges: false,
                };
                match scene
                    .add_mesh(&mesh)
                    .and_then(|m| scene.add_instance(m, Default::default(), style))
                {
                    Ok(instance) => {
                        self.profiles.insert(instance, feature);
                    }
                    Err(e) => log::error!("sketch profiles rejected by the renderer: {e}"),
                }
            }
            // Construction curves too, fainter: a construction centreline is the usual
            // revolve axis.
            for (construction, color, width) in [
                (false, SKETCH_COLOR, 1.5),
                (true, SKETCH_CONSTRUCTION_COLOR, 1.0),
            ] {
                let curves = sketch_curves(geometry, construction);
                if curves.is_empty() {
                    continue;
                }
                let set = CurveSet {
                    curves,
                    color,
                    width,
                    visible: true,
                };
                match scene.add_curves(&set) {
                    Ok(id) => {
                        self.sketches.insert(id, feature);
                    }
                    Err(e) => log::error!("sketch curves rejected by the renderer: {e}"),
                }
            }
        }
        true
    }

    /// The solid body drawn by a scene instance.
    pub fn body(&self, instance: InstanceId) -> Option<BodyId> {
        self.bodies.get(&instance).copied()
    }

    /// The scene instance drawing a solid or mesh body.
    pub fn instance(&self, body: BodyId) -> Option<InstanceId> {
        self.bodies
            .iter()
            .chain(&self.meshes)
            .find(|(_, b)| **b == body)
            .map(|(i, _)| *i)
    }

    /// The entity a viewport pick stands for, given what the selection filter allows. A
    /// face or edge pick becomes its body when only bodies may be picked.
    pub fn entity(&self, item: SceneItem, filter: SelectionFilter) -> Option<EntityRef> {
        let mesh_instance = match item {
            SceneItem::Body(i)
            | SceneItem::Face { instance: i, .. }
            | SceneItem::Edge { instance: i, .. }
            | SceneItem::Vertex { instance: i, .. } => self.meshes.get(&i),
            SceneItem::Curve { .. } => None,
        };
        if let Some(&body) = mesh_instance {
            // A mesh body has no faces or edges to pick; it is a body or nothing.
            return filter
                .allows(EntityKind::Body)
                .then(|| EntityRef::new(EntityKind::Body, body_node(body)));
        }
        let (body, kind, index) = match item {
            SceneItem::Body(i) => (self.body(i)?, EntityKind::Body, 0),
            SceneItem::Face { instance, face } if self.profiles.contains_key(&instance) => {
                return Some(design::profile_ref(self.profiles[&instance], face as usize));
            }
            SceneItem::Face { instance, face } => (self.body(instance)?, EntityKind::Face, face),
            SceneItem::Edge { instance, edge } => (self.body(instance)?, EntityKind::Edge, edge),
            SceneItem::Vertex { instance, vertex } => {
                (self.body(instance)?, EntityKind::Vertex, vertex)
            }
            SceneItem::Curve { set, curve } => {
                let sketch = *self.sketches.get(&set)?;
                // A curve when a command asks for sketch geometry, else the whole sketch.
                if filter.allows(EntityKind::SketchEntity) && !filter.allows(EntityKind::Sketch) {
                    return Some(design::sketch_entity_ref(sketch, SketchEntityId(curve)));
                }
                return Some(EntityRef::new(EntityKind::Sketch, feature_node(sketch)));
            }
        };
        if kind == EntityKind::Body || !filter.allows(kind) && filter.allows(EntityKind::Body) {
            return Some(EntityRef::new(EntityKind::Body, body_node(body)));
        }
        Some(topo_ref(kind, body, index))
    }

    /// What a window selection picks: entities the filter allows whose points all lie in
    /// the rectangle (or, for a crossing selection, any of whose points do). Faces, edges
    /// and vertices are chosen when the filter allows them, otherwise whole bodies.
    pub fn window_select(
        &self,
        window: &crate::viewport::WindowPick,
        camera: &c360_render::Camera,
        viewport: c360_render::glam::DVec2,
        filter: SelectionFilter,
    ) -> Vec<EntityRef> {
        use c360_render::glam::DVec3;
        let inside = |p: &c360_core_math::Point3| {
            camera
                .world_to_screen(DVec3::new(p.x, p.y, p.z), viewport)
                .is_some_and(|s| {
                    s.x >= window.min.x
                        && s.x <= window.max.x
                        && s.y >= window.min.y
                        && s.y <= window.max.y
                })
        };
        let hit = |points: &mut dyn Iterator<Item = &c360_core_math::Point3>| {
            let mut any = false;
            let mut all = true;
            for p in points {
                if inside(p) {
                    any = true;
                } else {
                    all = false;
                }
            }
            if window.crossing { any } else { any && all }
        };
        let topo = filter.allows(EntityKind::Face)
            || filter.allows(EntityKind::Edge)
            || filter.allows(EntityKind::Vertex);
        let mut out = Vec::new();
        for (instance, mesh) in &self.geometry {
            if let Some(&body) = self.meshes.get(instance) {
                if filter.allows(EntityKind::Body) && hit(&mut mesh.positions.iter()) {
                    out.push(EntityRef::new(EntityKind::Body, body_node(body)));
                }
                continue;
            }
            let Some(&body) = self.bodies.get(instance) else {
                continue;
            };
            if !topo {
                if filter.allows(EntityKind::Body) && hit(&mut mesh.positions.iter()) {
                    out.push(EntityRef::new(EntityKind::Body, body_node(body)));
                }
                continue;
            }
            if filter.allows(EntityKind::Face) {
                let mut faces: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
                for (t, &face) in mesh.face_ids.iter().enumerate() {
                    faces
                        .entry(face)
                        .or_default()
                        .extend_from_slice(&mesh.indices[3 * t..3 * t + 3]);
                }
                for (face, corners) in faces {
                    if hit(&mut corners.iter().map(|&i| &mesh.positions[i as usize])) {
                        out.push(topo_ref(EntityKind::Face, body, face));
                    }
                }
            }
            if filter.allows(EntityKind::Edge) {
                for edge in &mesh.edges {
                    if hit(&mut edge.points.iter()) {
                        out.push(topo_ref(EntityKind::Edge, body, edge.id));
                    }
                }
            }
            if filter.allows(EntityKind::Vertex) {
                for v in &mesh.vertices {
                    if inside(&v.position) {
                        out.push(topo_ref(EntityKind::Vertex, body, v.id));
                    }
                }
            }
        }
        out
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
            EntityKind::SketchProfile => {
                let (sketch, region) = design::profile_of(entity)?;
                let instance = self
                    .profiles
                    .iter()
                    .find(|(_, f)| **f == sketch)
                    .map(|(i, _)| *i)?;
                Some(SceneItem::Face {
                    instance,
                    face: region as u32,
                })
            }
            EntityKind::SketchEntity => {
                let (sketch, entity) = design::sketch_entity_of(entity)?;
                let set = self
                    .sketches
                    .iter()
                    .find(|(_, f)| **f == sketch)
                    .map(|(s, _)| *s)?;
                Some(SceneItem::Curve {
                    set,
                    curve: curve_id(entity),
                })
            }
            _ => None,
        }
    }

    /// Mirror the shell's selection and hover into the scene for highlighting.
    pub fn sync_selection(&self, scene: &mut Scene, shell: &Shell, viewport_hover: bool) {
        // Profile shading shows (and takes clicks) only while profiles may be picked, so
        // it never hides the body face it lies on from a face or edge pick.
        let profiles = shell.selection.filter().allows(EntityKind::SketchProfile);
        for &instance in self.profiles.keys() {
            if scene
                .instance(instance)
                .is_some_and(|i| i.style.visible != profiles)
                && let Some(i) = scene.instance_mut(instance)
            {
                i.style.visible = profiles;
            }
        }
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

/// A mesh body as the renderer draws it: flat shaded (each triangle its own normal, as
/// Fusion shows mesh facets), one face id for the whole body, no edges.
pub fn mesh_body_data(mesh: &c360_model::MeshData) -> MeshData {
    let mut out = MeshData::default();
    out.positions.reserve(mesh.triangles.len() * 3);
    for i in 0..mesh.triangles.len() {
        let [a, b, c] = mesh
            .triangle(i)
            .map(|p| c360_core_math::Point3::new(p[0], p[1], p[2]));
        let n = (b - a).cross(&(c - a));
        let base = out.positions.len() as u32;
        out.positions.extend([a, b, c]);
        out.normals.extend([n, n, n]);
        out.indices.extend([base, base + 1, base + 2]);
        out.face_ids.push(0);
    }
    out
}

/// A two-sided flat mesh of a sketch's closed regions, one face id per region.
/// How far (mm) profile shading floats off its sketch plane; see [`profile_mesh`].
const PROFILE_LIFT: f64 = 0.01;

fn profile_mesh(geometry: &c360_model::SketchGeometry) -> Option<MeshData> {
    let normal = geometry.frame.z.into_inner();
    let mut mesh = MeshData::default();
    for (index, region) in geometry.regions.iter().enumerate() {
        let loops: Vec<Vec<c360_core_math::Point2>> = std::iter::once(&region.profile.outer)
            .chain(&region.profile.holes)
            .map(|l| l.polyline.clone())
            .collect();
        for t in crate::sketch::triangulate(&loops) {
            // Both windings, so the region shows and picks from either side. Each side is
            // lifted a hair off the plane towards its viewer, so a profile lying on a body
            // face draws over it instead of flickering.
            for (tri, n) in [([t[0], t[1], t[2]], normal), ([t[0], t[2], t[1]], -normal)] {
                let base = mesh.positions.len() as u32;
                for p in tri {
                    mesh.positions.push(geometry.to_world(p) + n * PROFILE_LIFT);
                    mesh.normals.push(n);
                }
                mesh.indices.extend([base, base + 1, base + 2]);
                mesh.face_ids.push(index as u32);
            }
        }
    }
    (!mesh.indices.is_empty()).then_some(mesh)
}

fn curve_id(id: SketchEntityId) -> u32 {
    id.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::tests::box_document;
    use crate::viewport::WindowPick;
    use c360_render::glam::DVec2;

    #[test]
    fn window_selection_picks_what_lies_inside() {
        let shell = Shell::new(box_document(), "Box");
        let mut scene = Scene::new();
        let mut sync = SceneSync::default();
        assert!(sync.update(&mut scene, &shell));
        let size = DVec2::new(800.0, 600.0);
        let mut camera = c360_render::Camera::new();
        camera.fit(scene.bounds().unwrap(), size);
        let all = WindowPick {
            min: DVec2::ZERO,
            max: size,
            crossing: false,
            add: false,
        };
        let picked = sync.window_select(&all, &camera, size, SelectionFilter::ALL);
        let count = |k| picked.iter().filter(|e| e.kind == k).count();
        assert_eq!(
            (
                count(EntityKind::Face),
                count(EntityKind::Edge),
                count(EntityKind::Vertex)
            ),
            (6, 12, 8)
        );
        let bodies = SelectionFilter::of(&[EntityKind::Body]);
        assert_eq!(sync.window_select(&all, &camera, size, bodies).len(), 1);

        // A small window in the middle holds no whole face, but a crossing one touches.
        let middle = WindowPick {
            min: size * 0.45,
            max: size * 0.55,
            crossing: false,
            add: false,
        };
        assert!(
            sync.window_select(&middle, &camera, size, bodies)
                .is_empty()
        );
        let crossing = WindowPick {
            min: DVec2::ZERO,
            max: size * 0.5,
            crossing: true,
            add: false,
        };
        assert_eq!(
            sync.window_select(&crossing, &camera, size, bodies).len(),
            1
        );
    }
}
