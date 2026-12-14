//! Keeps the viewport's render scene in step with the regenerated document.
//!
//! Whenever the shell rebuilds its view ([`Shell::scene_epoch`] changes), every visible
//! body is tessellated by the kernel and every visible sketch becomes a curve set. The
//! sync also translates between render picks ([`SceneItem`]) and the shell's selection
//! ([`EntityRef`]), in both directions.

use std::collections::BTreeMap;

use c360_core_math::Transform3;
use c360_kernel::{ModelingKernel, TessellationParams};
use c360_model::{BodyId, FeatureId, SketchEntityId};
use c360_render::{BodyStyle, Curve, CurveSet, CurveSetId, InstanceId, MeshData, Scene, SceneItem};

mod construct;
pub use construct::{CONSTRUCTION_COLOR, ORIGIN_COLOR, display_size};

use crate::design::{self, NodeId, body_node, feature_node, topo_of, topo_ref};
use crate::selection::{EntityKind, EntityRef, SelectionFilter};
use crate::shell::Shell;

/// Sketch curve colour outside sketch mode.
pub const SKETCH_COLOR: [f32; 3] = [0.20, 0.32, 0.55];

/// The mapping between the document and the render scene.
#[derive(Debug, Default)]
pub struct SceneSync {
    epoch: u64,
    /// The scene and motion epochs last drawn by [`SceneSync::apply_motion`].
    motion: (u64, u64),
    /// Solid bodies: the body each scene instance draws, and which placed copy of the
    /// body's component it is (0 for the first, see [`EntityRef::instance`]).
    bodies: BTreeMap<InstanceId, (BodyId, u32)>,
    /// Mesh bodies; any pick on one selects the whole body.
    meshes: BTreeMap<InstanceId, (BodyId, u32)>,
    /// What each body and mesh body instance draws, for window selection.
    geometry: BTreeMap<InstanceId, MeshData>,
    sketches: BTreeMap<CurveSetId, FeatureId>,
    /// Shaded, pickable closed regions of each visible sketch; face ids are region indices.
    profiles: BTreeMap<InstanceId, FeatureId>,
    /// Translucent squares of origin and construction planes.
    construction_quads: BTreeMap<InstanceId, NodeId>,
    /// Outlines of planes, axes and point crosses, one set each.
    construction_curves: BTreeMap<CurveSetId, NodeId>,
    /// The origin's point, axes and planes.
    origin: Vec<construct::OriginEntry>,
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
        for &instance in self.construction_quads.keys() {
            if let Some(mesh) = scene.instance(instance).map(|i| i.mesh) {
                scene.remove_mesh(mesh);
            }
        }
        self.construction_quads.clear();
        for &set in self.construction_curves.keys() {
            scene.remove_curves(set);
        }
        self.construction_curves.clear();
        self.origin.clear();

        let kernel = shell.kernel();
        for body in &shell.regen.bodies {
            if !shell.design.is_visible_in_component(body_node(body.id)) {
                continue;
            }
            let copies = placed_copies(shell, body.component);
            if copies.is_empty() {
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
            let Ok(mesh_id) = scene.add_mesh(&mesh).inspect_err(|e| {
                log::error!("body {} rejected by the renderer: {e}", body.id);
            }) else {
                continue;
            };
            for (tag, offset) in copies {
                match scene.add_instance(mesh_id, offset, BodyStyle::default()) {
                    Ok(instance) => {
                        self.bodies.insert(instance, (body.id, tag));
                        self.geometry.insert(instance, transformed(&mesh, &offset));
                    }
                    Err(e) => log::error!("body {} rejected by the renderer: {e}", body.id),
                }
            }
        }
        for body in &shell.regen.meshes {
            if !shell.design.is_visible_in_component(body_node(body.id)) {
                continue;
            }
            let copies = placed_copies(shell, body.component);
            if copies.is_empty() {
                continue;
            }
            let mesh = mesh_body_data(&body.mesh);
            let Ok(mesh_id) = scene.add_mesh(&mesh).inspect_err(|e| {
                log::error!("mesh body {} rejected by the renderer: {e}", body.id);
            }) else {
                continue;
            };
            for (tag, offset) in copies {
                match scene.add_instance(mesh_id, offset, BodyStyle::default()) {
                    Ok(instance) => {
                        self.meshes.insert(instance, (body.id, tag));
                        self.geometry.insert(instance, transformed(&mesh, &offset));
                    }
                    Err(e) => log::error!("mesh body {} rejected by the renderer: {e}", body.id),
                }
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
                        scene.set_sectioned(instance, false);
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
        self.add_construction(scene, shell);
        true
    }

    /// Draw the bodies of moving components (a drag or Animate Joint) where the motion
    /// has them. Returns whether any transform changed.
    pub fn apply_motion(&mut self, scene: &mut Scene, shell: &Shell) -> bool {
        let key = (self.epoch, shell.motion_epoch());
        if key.1 == 0 || self.motion == key {
            return false;
        }
        self.motion = key;
        let Some(worlds) = shell.motion_worlds() else {
            return false;
        };
        let regen = &shell.regen;
        let component = |body: BodyId| {
            regen
                .body(body)
                .map(|b| b.component)
                .or_else(|| regen.mesh(body).map(|m| m.component))
        };
        for (&instance, &(body, tag)) in self.bodies.iter().chain(&self.meshes) {
            let Some(primary) = component(body).and_then(|c| regen.primary_instance(c)) else {
                continue;
            };
            let index = if tag == 0 { primary } else { tag as usize };
            let (Some(world), Some(stored)) = (worlds.get(index), regen.instances.get(primary))
            else {
                continue;
            };
            if let Some(i) = scene.instance_mut(instance) {
                i.transform = nalgebra_affine(&(world * stored.world.inverse()));
            }
        }
        // Sketches of moving components: profiles move along, curves (which have no
        // transform) hide until the motion ends and the scene is rebuilt.
        let sketch_motion = |feature: FeatureId| {
            let component = shell.document.feature(feature)?.feature.component;
            let primary = regen.primary_instance(component)?;
            let (world, stored) = (worlds.get(primary)?, regen.instances.get(primary)?);
            Some(world * stored.world.inverse())
        };
        for (&instance, &feature) in &self.profiles {
            if let Some(delta) = sketch_motion(feature)
                && let Some(i) = scene.instance_mut(instance)
            {
                i.transform = nalgebra_affine(&delta);
            }
        }
        for (&set, &feature) in &self.sketches {
            let moved = sketch_motion(feature)
                .is_some_and(|d| d.translation.vector.norm() > 1e-9 || d.rotation.angle() > 1e-9);
            if moved {
                scene.set_curves_visible(set, false);
            }
        }
        true
    }

    /// The body instances a left drag may move: copies of components that are placed
    /// and not grounded.
    pub fn draggable(&self, shell: &Shell) -> std::collections::BTreeSet<InstanceId> {
        self.bodies
            .iter()
            .chain(&self.meshes)
            .filter(|(_, (body, copy))| {
                shell.draggable(
                    EntityRef::new(EntityKind::Body, body_node(*body)).on_instance(*copy),
                )
            })
            .map(|(&i, _)| i)
            .collect()
    }

    /// The solid body drawn by a scene instance.
    pub fn body(&self, instance: InstanceId) -> Option<BodyId> {
        self.bodies.get(&instance).map(|(b, _)| *b)
    }

    /// The solid body and placed copy drawn by a scene instance.
    fn body_copy(&self, instance: InstanceId) -> Option<(BodyId, u32)> {
        self.bodies.get(&instance).copied()
    }

    /// The scene instance drawing a solid or mesh body (its first placed copy).
    pub fn instance(&self, body: BodyId) -> Option<InstanceId> {
        self.instance_of(body, 0)
    }

    /// The scene instance drawing one placed copy of a solid or mesh body.
    pub fn instance_of(&self, body: BodyId, copy: u32) -> Option<InstanceId> {
        self.bodies
            .iter()
            .chain(&self.meshes)
            .find(|(_, b)| **b == (body, copy))
            .map(|(i, _)| *i)
    }

    /// The entity a viewport pick stands for, given what the selection filter allows. A
    /// face or edge pick becomes its body when only bodies may be picked.
    pub fn entity(&self, item: SceneItem, filter: SelectionFilter) -> Option<EntityRef> {
        let construction = match item {
            SceneItem::Face { instance, .. } | SceneItem::Body(instance) => {
                self.construction_quads.get(&instance).copied()
            }
            SceneItem::Curve { set, .. } => self.construction_curves.get(&set).copied(),
            _ => None,
        };
        if let Some(node) = construction {
            return filter
                .allows(EntityKind::Construction)
                .then(|| EntityRef::new(EntityKind::Construction, node));
        }
        let mesh_instance = match item {
            SceneItem::Body(i)
            | SceneItem::Face { instance: i, .. }
            | SceneItem::Edge { instance: i, .. }
            | SceneItem::Vertex { instance: i, .. } => self.meshes.get(&i),
            SceneItem::Curve { .. } => None,
        };
        if let Some(&(body, copy)) = mesh_instance {
            // A mesh body has no faces or edges to pick; it is a body or nothing.
            return filter
                .allows(EntityKind::Body)
                .then(|| EntityRef::new(EntityKind::Body, body_node(body)).on_instance(copy));
        }
        let ((body, copy), kind, index) = match item {
            SceneItem::Body(i) => (self.body_copy(i)?, EntityKind::Body, 0),
            SceneItem::Face { instance, face } if self.profiles.contains_key(&instance) => {
                return Some(design::profile_ref(self.profiles[&instance], face as usize));
            }
            SceneItem::Face { instance, face } => {
                (self.body_copy(instance)?, EntityKind::Face, face)
            }
            SceneItem::Edge { instance, edge } => {
                (self.body_copy(instance)?, EntityKind::Edge, edge)
            }
            SceneItem::Vertex { instance, vertex } => {
                (self.body_copy(instance)?, EntityKind::Vertex, vertex)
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
            return Some(EntityRef::new(EntityKind::Body, body_node(body)).on_instance(copy));
        }
        Some(topo_ref(kind, body, index).on_instance(copy))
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
        use c360_render::glam::{DVec2, DVec3};
        let project = |p: &c360_core_math::Point3| {
            camera
                .world_to_screen(DVec3::new(p.x, p.y, p.z), viewport)
                .map(|s| s.truncate())
        };
        let inside = |s: DVec2| {
            s.x >= window.min.x && s.x <= window.max.x && s.y >= window.min.y && s.y <= window.max.y
        };
        // Window: every point projects inside the rectangle.
        let all_inside = |pts: &mut dyn Iterator<Item = Option<DVec2>>| {
            let mut any = false;
            for p in pts {
                match p {
                    Some(p) if inside(p) => any = true,
                    _ => return false,
                }
            }
            any
        };
        // Crossing: some segment or triangle overlaps the rectangle.
        let seg_hits = |a: DVec2, b: DVec2| segment_hits_rect(a, b, window.min, window.max);
        let tri_hits = |a: DVec2, b: DVec2, c: DVec2| {
            seg_hits(a, b)
                || seg_hits(b, c)
                || seg_hits(c, a)
                || point_in_triangle((window.min + window.max) / 2.0, a, b, c)
        };
        let triangles_hit = |screen: &[Option<DVec2>], tris: &mut dyn Iterator<Item = &[u32]>| {
            if window.crossing {
                for t in tris {
                    if let (Some(a), Some(b), Some(c)) = (
                        screen[t[0] as usize],
                        screen[t[1] as usize],
                        screen[t[2] as usize],
                    ) && tri_hits(a, b, c)
                    {
                        return true;
                    }
                }
                false
            } else {
                all_inside(&mut tris.flat_map(|t| t.iter().map(|&i| screen[i as usize])))
            }
        };
        let topo = filter.allows(EntityKind::Face)
            || filter.allows(EntityKind::Edge)
            || filter.allows(EntityKind::Vertex);
        let mut out = Vec::new();
        for (instance, mesh) in &self.geometry {
            let screen: Vec<Option<DVec2>> = mesh.positions.iter().map(project).collect();
            let whole = |out: &mut Vec<EntityRef>, (body, copy): (BodyId, u32)| {
                if filter.allows(EntityKind::Body)
                    && triangles_hit(&screen, &mut mesh.indices.chunks_exact(3))
                {
                    out.push(EntityRef::new(EntityKind::Body, body_node(body)).on_instance(copy));
                }
            };
            if let Some(&body) = self.meshes.get(instance) {
                whole(&mut out, body);
                continue;
            }
            let Some(&(body, copy)) = self.bodies.get(instance) else {
                continue;
            };
            if !topo {
                whole(&mut out, (body, copy));
                continue;
            }
            if filter.allows(EntityKind::Face) {
                let mut faces: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
                for (t, &face) in mesh.face_ids.iter().enumerate() {
                    faces.entry(face).or_default().push(t);
                }
                for (face, tris) in faces {
                    let mut tris = tris.iter().map(|&t| &mesh.indices[3 * t..3 * t + 3]);
                    if triangles_hit(&screen, &mut tris) {
                        out.push(topo_ref(EntityKind::Face, body, face).on_instance(copy));
                    }
                }
            }
            if filter.allows(EntityKind::Edge) {
                for edge in &mesh.edges {
                    let pts: Vec<_> = edge.points.iter().map(project).collect();
                    let hit = if window.crossing {
                        pts.windows(2).any(|w| match (w[0], w[1]) {
                            (Some(a), Some(b)) => seg_hits(a, b),
                            _ => false,
                        }) || pts.iter().flatten().any(|&p| inside(p))
                    } else {
                        all_inside(&mut pts.into_iter())
                    };
                    if hit {
                        out.push(topo_ref(EntityKind::Edge, body, edge.id).on_instance(copy));
                    }
                }
            }
            if filter.allows(EntityKind::Vertex) {
                for v in &mesh.vertices {
                    if project(&v.position).is_some_and(inside) {
                        out.push(topo_ref(EntityKind::Vertex, body, v.id).on_instance(copy));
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
                self.instance_of(design::node_body(entity.id)?, entity.instance)?,
            )),
            EntityKind::Component => None,
            EntityKind::Face | EntityKind::Edge | EntityKind::Vertex => {
                let (body, index) = topo_of(entity)?;
                let instance = self.instance_of(body, entity.instance)?;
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
            EntityKind::Construction => {
                if let Some((&instance, _)) = self
                    .construction_quads
                    .iter()
                    .find(|(_, n)| **n == entity.id)
                {
                    return Some(SceneItem::Face { instance, face: 0 });
                }
                self.construction_curves
                    .iter()
                    .find(|(_, n)| **n == entity.id)
                    .map(|(&set, _)| SceneItem::Curve { set, curve: 0 })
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
        self.sync_construction_visibility(scene, shell);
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

/// The shown placed copies of a component, as (pick tag, offset from where its bodies
/// are stored). The first copy has tag 0.
fn placed_copies(shell: &Shell, component: c360_model::ComponentId) -> Vec<(u32, Transform3)> {
    let regen = &shell.regen;
    let Some(primary) = regen.primary_instance(component) else {
        return Vec::new();
    };
    regen
        .instances_of(component)
        .filter(|(_, i)| shell.design.instance_visible(i))
        .map(|(index, _)| {
            let tag = if index == primary { 0 } else { index as u32 };
            let offset = regen.instance_offset(component, index);
            (tag, nalgebra_affine(&offset))
        })
        .collect()
}

fn nalgebra_affine(iso: &c360_core_math::Rigid3) -> Transform3 {
    Transform3::from_matrix_unchecked(iso.to_homogeneous())
}

/// A copy of a mesh moved by `xf` (for window selection, which works on what is drawn).
fn transformed(mesh: &MeshData, xf: &Transform3) -> MeshData {
    if *xf == Transform3::identity() {
        return mesh.clone();
    }
    let mut out = mesh.clone();
    for p in &mut out.positions {
        *p = xf * *p;
    }
    for n in &mut out.normals {
        *n = xf * *n;
    }
    for e in &mut out.edges {
        for p in &mut e.points {
            *p = xf * *p;
        }
    }
    for v in &mut out.vertices {
        v.position = xf * v.position;
    }
    out
}

fn curve_id(id: SketchEntityId) -> u32 {
    id.0
}

/// Whether segment `a`–`b` touches the axis-aligned rectangle `lo`..`hi`
/// (Liang–Barsky clipping).
fn segment_hits_rect(
    a: c360_render::glam::DVec2,
    b: c360_render::glam::DVec2,
    lo: c360_render::glam::DVec2,
    hi: c360_render::glam::DVec2,
) -> bool {
    let d = b - a;
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (p, q) in [
        (-d.x, a.x - lo.x),
        (d.x, hi.x - a.x),
        (-d.y, a.y - lo.y),
        (d.y, hi.y - a.y),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// Whether `p` lies inside triangle `a b c` (either winding).
fn point_in_triangle(
    p: c360_render::glam::DVec2,
    a: c360_render::glam::DVec2,
    b: c360_render::glam::DVec2,
    c: c360_render::glam::DVec2,
) -> bool {
    // A triangle that projects to a point or a line covers no area (and would otherwise
    // pass the sign test for every point).
    if (b - a).perp_dot(c - a).abs() < 1e-12 {
        return false;
    }
    let side = |u: c360_render::glam::DVec2, v: c360_render::glam::DVec2| (v - u).perp_dot(p - u);
    let (x, y, z) = (side(a, b), side(b, c), side(c, a));
    (x >= 0.0 && y >= 0.0 && z >= 0.0) || (x <= 0.0 && y <= 0.0 && z <= 0.0)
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

        // A small crossing window inside a face's outline, holding none of its
        // corners, still touches the face and the body.
        let inner = WindowPick {
            crossing: true,
            ..middle
        };
        assert_eq!(sync.window_select(&inner, &camera, size, bodies).len(), 1);
        let picked = sync.window_select(&inner, &camera, size, SelectionFilter::ALL);
        assert!(
            picked.iter().any(|e| e.kind == EntityKind::Face),
            "{picked:?}"
        );
        assert!(!picked.iter().any(|e| e.kind == EntityKind::Vertex));
    }

    #[test]
    fn construction_planes_are_drawn_and_picked() {
        let mut doc = box_document();
        let d = doc.length("15 mm").unwrap();
        let plane = doc
            .add_feature(c360_model::Feature {
                name: String::new(),
                component: doc.root_component(),
                kind: c360_model::FeatureKind::ConstructionPlane(
                    c360_model::feature::PlaneDefinition::Offset {
                        plane: c360_model::PlaneRef::Origin {
                            component: doc.root_component(),
                            plane: c360_model::naming::OriginPlane::XZ,
                        },
                        distance: d,
                    },
                ),
            })
            .unwrap();
        let shell = Shell::new(doc, "Box");
        let mut scene = Scene::new();
        let mut sync = SceneSync::default();
        sync.update(&mut scene, &shell);
        // The origin's three planes and the construction plane.
        assert_eq!(sync.construction_quads.len(), 4);
        let (&instance, _) = sync
            .construction_quads
            .iter()
            .find(|(_, n)| **n == feature_node(plane))
            .unwrap();
        let picked = sync
            .entity(SceneItem::Face { instance, face: 0 }, SelectionFilter::ALL)
            .unwrap();
        assert_eq!(
            picked,
            EntityRef::new(EntityKind::Construction, feature_node(plane))
        );
        assert_eq!(
            sync.item(picked),
            Some(SceneItem::Face { instance, face: 0 })
        );
        let faces = SelectionFilter::of(&[EntityKind::Face]);
        assert_eq!(
            sync.entity(SceneItem::Face { instance, face: 0 }, faces),
            None
        );
        let (&set, _) = sync
            .construction_curves
            .iter()
            .find(|(_, n)| **n == feature_node(plane))
            .unwrap();
        assert_eq!(
            sync.entity(SceneItem::Curve { set, curve: 0 }, SelectionFilter::ALL),
            Some(picked)
        );
    }

    #[test]
    fn segments_and_triangles_against_a_rectangle() {
        let (lo, hi) = (DVec2::new(0.0, 0.0), DVec2::new(10.0, 10.0));
        // Straight through, no end inside.
        assert!(segment_hits_rect(
            DVec2::new(-5.0, 5.0),
            DVec2::new(15.0, 5.0),
            lo,
            hi
        ));
        assert!(!segment_hits_rect(
            DVec2::new(-5.0, 15.0),
            DVec2::new(15.0, 15.0),
            lo,
            hi
        ));
        assert!(!segment_hits_rect(
            DVec2::new(-5.0, 0.0),
            DVec2::new(0.0, -5.0),
            lo,
            hi
        ));
        assert!(segment_hits_rect(
            DVec2::new(-1.0, 4.0),
            DVec2::new(4.0, -1.0),
            lo,
            hi
        ));
        let (a, b, c) = (
            DVec2::new(-100.0, -100.0),
            DVec2::new(100.0, -100.0),
            DVec2::new(0.0, 100.0),
        );
        assert!(point_in_triangle(DVec2::new(5.0, 5.0), a, b, c));
        assert!(point_in_triangle(DVec2::new(5.0, 5.0), a, c, b));
        assert!(!point_in_triangle(DVec2::new(90.0, 90.0), a, b, c));
        assert!(
            !point_in_triangle(DVec2::new(90.0, 90.0), a, a, a),
            "degenerate"
        );
    }
}
