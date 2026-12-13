//! The [`Scene`]: what the viewport draws and what picking tests against.
//!
//! A scene holds three kinds of things:
//!
//! - **Meshes** ([`MeshId`]): tessellated geometry, uploaded once and shared.
//! - **Instances** ([`InstanceId`]): a mesh placed with a transform and a [`BodyStyle`]. Two
//!   occurrences of the same component share one mesh and are drawn with GPU instancing.
//! - **Curve sets** ([`CurveSetId`]): free polylines such as sketch curves, construction
//!   lines or axes.
//!
//! plus the current [`Selection`] (selected and hovered items), which the renderer
//! highlights. The scene is plain CPU data; [`ViewportRenderer`](crate::ViewportRenderer)
//! mirrors it on the GPU and only re-uploads geometry that changed.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use c360_core_math::{Point3, Transform3};
use glam::{DMat4, DVec3, Vec3};

use crate::bvh::Bvh;
use crate::mesh::{MeshData, MeshError};

/// Identifies a mesh in a [`Scene`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeshId(u64);

/// Identifies a placed body (an instance of a mesh) in a [`Scene`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InstanceId(u64);

/// Identifies a set of curves in a [`Scene`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CurveSetId(u64);

/// Something in the scene that can be picked, selected or hovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SceneItem {
    /// A whole body.
    Body(InstanceId),
    /// A B-rep face of a body (the caller's face id from [`MeshData::face_ids`]).
    Face {
        /// The body.
        instance: InstanceId,
        /// The caller's face id.
        face: u32,
    },
    /// A B-rep edge of a body.
    Edge {
        /// The body.
        instance: InstanceId,
        /// The caller's edge id.
        edge: u32,
    },
    /// A B-rep vertex of a body.
    Vertex {
        /// The body.
        instance: InstanceId,
        /// The caller's vertex id.
        vertex: u32,
    },
    /// One curve of a curve set.
    Curve {
        /// The curve set.
        set: CurveSetId,
        /// The caller's curve id.
        curve: u32,
    },
}

/// Selected and hovered items. The renderer tints selected items blue and hovered items a
/// lighter blue.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    /// Items in the selection set.
    pub selected: BTreeSet<SceneItem>,
    /// The item under the cursor, if any.
    pub hovered: Option<SceneItem>,
}

/// How one body looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyStyle {
    /// Base colour, sRGB components in 0..=1.
    pub color: [f32; 3],
    /// 1.0 is opaque; lower values draw the body transparent (sorted back to front).
    pub opacity: f32,
    /// Hidden bodies are neither drawn nor picked.
    pub visible: bool,
    /// Draw the body's B-rep edges.
    pub show_edges: bool,
}

impl BodyStyle {
    /// Fusion-like matte light grey.
    pub const DEFAULT_COLOR: [f32; 3] = [0.74, 0.75, 0.77];
}

impl Default for BodyStyle {
    fn default() -> Self {
        Self {
            color: Self::DEFAULT_COLOR,
            opacity: 1.0,
            visible: true,
            show_edges: true,
        }
    }
}

/// A placed body.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// The geometry.
    pub mesh: MeshId,
    /// Placement in model space (component transform).
    pub transform: Transform3,
    /// Appearance.
    pub style: BodyStyle,
}

/// A polyline in a [`CurveSet`].
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    /// Caller-defined id, returned by picking.
    pub id: u32,
    /// At least two points, in model space.
    pub points: Vec<Point3>,
}

/// Free curves (sketch geometry, axes, construction lines) drawn as lines.
#[derive(Debug, Clone, PartialEq)]
pub struct CurveSet {
    /// The curves.
    pub curves: Vec<Curve>,
    /// Line colour, sRGB components in 0..=1.
    pub color: [f32; 3],
    /// Line width in logical pixels.
    pub width: f32,
    /// Hidden sets are neither drawn nor picked.
    pub visible: bool,
}

impl Default for CurveSet {
    fn default() -> Self {
        Self {
            curves: Vec::new(),
            color: [0.1, 0.1, 0.12],
            width: 1.5,
            visible: true,
        }
    }
}

/// Why a scene edit failed.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SceneError {
    /// The mesh data violates an invariant.
    #[error(transparent)]
    Mesh(#[from] MeshError),
    /// No mesh with that id exists.
    #[error("unknown mesh {0:?}")]
    UnknownMesh(MeshId),
    /// No instance with that id exists.
    #[error("unknown instance {0:?}")]
    UnknownInstance(InstanceId),
    /// A curve has fewer than two points or a non-finite coordinate.
    #[error("curve {0} has fewer than two points or a non-finite coordinate")]
    BadCurve(u32),
}

/// An axis-aligned box in model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    /// Minimum corner.
    pub min: DVec3,
    /// Maximum corner.
    pub max: DVec3,
}

impl Aabb {
    /// The box containing the given points, or `None` for no points.
    pub fn from_points(points: impl IntoIterator<Item = DVec3>) -> Option<Self> {
        points.into_iter().fold(None, |acc, p| {
            Some(match acc {
                None => Self { min: p, max: p },
                Some(b) => Self {
                    min: b.min.min(p),
                    max: b.max.max(p),
                },
            })
        })
    }

    /// The smallest box containing both.
    pub fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// Centre point.
    pub fn center(&self) -> DVec3 {
        (self.min + self.max) * 0.5
    }

    /// Radius of the bounding sphere around [`Aabb::center`].
    pub fn radius(&self) -> f64 {
        (self.max - self.min).length() * 0.5
    }

    /// The eight corners.
    pub fn corners(&self) -> [DVec3; 8] {
        std::array::from_fn(|i| {
            DVec3::new(
                if i & 1 == 0 { self.min.x } else { self.max.x },
                if i & 2 == 0 { self.min.y } else { self.max.y },
                if i & 4 == 0 { self.min.z } else { self.max.z },
            )
        })
    }

    /// The bounds of this box after an affine transform.
    pub fn transformed(&self, m: &DMat4) -> Self {
        Self::from_points(self.corners().map(|c| m.transform_point3(c)))
            .expect("eight corners are never empty")
    }
}

/// One vertex as uploaded to the GPU: position relative to the mesh origin and a packed
/// normal (snorm16 x3 + padding).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuVertex {
    pub position: [f32; 3],
    pub normal: [i16; 4],
}

/// One line segment as uploaded to the GPU (an instance of the line pipeline).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuSegment {
    pub a: [f32; 3],
    pub b: [f32; 3],
}

/// A contiguous run of indices or segments belonging to one caller id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IdRange {
    pub id: u32,
    pub start: u32,
    pub count: u32,
}

/// Find the range for `id` in a slice sorted by id.
pub(crate) fn find_range(ranges: &[IdRange], id: u32) -> Option<IdRange> {
    ranges
        .binary_search_by_key(&id, |r| r.id)
        .ok()
        .map(|i| ranges[i])
}

/// Find the range containing element `index` in a slice sorted by `start`.
pub(crate) fn range_containing(ranges: &[IdRange], index: u32) -> Option<IdRange> {
    let i = ranges
        .partition_point(|r| r.start <= index)
        .checked_sub(1)?;
    let r = ranges[i];
    (index < r.start + r.count).then_some(r)
}

/// Segments of a set of polylines, sorted by id, relative to an origin.
#[derive(Debug, Default)]
pub(crate) struct PolylineSet {
    pub segments: Vec<GpuSegment>,
    /// Sorted by id; also sorted by start because segments are emitted in id order.
    pub ranges: Vec<IdRange>,
}

impl PolylineSet {
    fn build<'a>(origin: DVec3, lines: impl IntoIterator<Item = (u32, &'a [Point3])>) -> Self {
        let mut lines: Vec<_> = lines.into_iter().collect();
        lines.sort_by_key(|(id, _)| *id);
        let mut set = Self::default();
        for (id, points) in lines {
            let start = set.segments.len() as u32;
            for pair in points.windows(2) {
                set.segments.push(GpuSegment {
                    a: relative(origin, &pair[0]).to_array(),
                    b: relative(origin, &pair[1]).to_array(),
                });
            }
            let count = set.segments.len() as u32 - start;
            match set.ranges.last_mut() {
                // The same id given twice: merge into one range.
                Some(last) if last.id == id => last.count += count,
                _ => set.ranges.push(IdRange { id, start, count }),
            }
        }
        set
    }

    /// The segment endpoints for one id.
    pub fn segments_of(&self, range: IdRange) -> &[GpuSegment] {
        &self.segments[range.start as usize..(range.start + range.count) as usize]
    }
}

fn relative(origin: DVec3, p: &Point3) -> Vec3 {
    (DVec3::new(p.x, p.y, p.z) - origin).as_vec3()
}

/// A mesh prepared for drawing and picking: `f32` data relative to `origin`, triangles
/// sorted by face and segments sorted by edge so that a face or edge is one contiguous
/// range (which is how highlights are drawn).
#[derive(Debug)]
pub(crate) struct MeshGeometry {
    pub origin: DVec3,
    pub vertices: Vec<GpuVertex>,
    pub indices: Vec<u32>,
    /// Index ranges per face (start/count in indices), sorted by face id.
    pub faces: Vec<IdRange>,
    pub edges: PolylineSet,
    pub points: Vec<(u32, Vec3)>,
    /// Bounds relative to `origin`.
    pub local_bounds: Option<Aabb>,
    bvh: OnceLock<Bvh>,
}

impl MeshGeometry {
    pub fn new(mesh: &MeshData) -> Result<Self, MeshError> {
        mesh.validate()?;
        let origin = mesh
            .bounds()
            .map(|(lo, hi)| DVec3::new(lo.x + hi.x, lo.y + hi.y, lo.z + hi.z) * 0.5)
            .unwrap_or(DVec3::ZERO);
        let vertices = mesh
            .positions
            .iter()
            .zip(&mesh.normals)
            .map(|(p, n)| {
                let n = n.try_normalize(1e-30).unwrap_or_default();
                let pack = |c: f64| (c.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                GpuVertex {
                    position: relative(origin, p).to_array(),
                    normal: [pack(n.x), pack(n.y), pack(n.z), 0],
                }
            })
            .collect();
        // Stable sort of triangles by face id keeps the tessellator's order inside a face.
        let mut order: Vec<u32> = (0..mesh.triangle_count() as u32).collect();
        order.sort_by_key(|&t| mesh.face_ids[t as usize]);
        let mut indices = Vec::with_capacity(mesh.indices.len());
        let mut faces: Vec<IdRange> = Vec::new();
        for t in order {
            let id = mesh.face_ids[t as usize];
            let start = indices.len() as u32;
            indices.extend_from_slice(&mesh.indices[3 * t as usize..3 * t as usize + 3]);
            match faces.last_mut() {
                Some(last) if last.id == id => last.count += 3,
                _ => faces.push(IdRange {
                    id,
                    start,
                    count: 3,
                }),
            }
        }
        let edges = PolylineSet::build(
            origin,
            mesh.edges.iter().map(|e| (e.id, e.points.as_slice())),
        );
        let points = mesh
            .vertices
            .iter()
            .map(|v| (v.id, relative(origin, &v.position)))
            .collect();
        let local_bounds = mesh.bounds().map(|(lo, hi)| Aabb {
            min: DVec3::new(lo.x, lo.y, lo.z) - origin,
            max: DVec3::new(hi.x, hi.y, hi.z) - origin,
        });
        Ok(Self {
            origin,
            vertices,
            indices,
            faces,
            edges,
            points,
            local_bounds,
            bvh: OnceLock::new(),
        })
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// The bounding-volume hierarchy over the triangles, built on first use.
    pub fn bvh(&self) -> &Bvh {
        self.bvh
            .get_or_init(|| Bvh::build(&self.vertices, &self.indices))
    }

    /// The face id of a triangle (by index into the sorted triangle list).
    pub fn face_of_triangle(&self, triangle: u32) -> Option<u32> {
        range_containing(&self.faces, triangle * 3).map(|r| r.id)
    }
}

/// A curve set prepared for drawing and picking.
#[derive(Debug)]
pub(crate) struct CurveGeometry {
    pub origin: DVec3,
    pub lines: PolylineSet,
    pub bounds: Option<Aabb>,
}

impl CurveGeometry {
    fn new(set: &CurveSet) -> Result<Self, SceneError> {
        if let Some(bad) = set.curves.iter().find(|c| {
            c.points.len() < 2 || c.points.iter().any(|p| !p.iter().all(|v| v.is_finite()))
        }) {
            return Err(SceneError::BadCurve(bad.id));
        }
        let bounds = Aabb::from_points(
            set.curves
                .iter()
                .flat_map(|c| &c.points)
                .map(|p| DVec3::new(p.x, p.y, p.z)),
        );
        let origin = bounds.map(|b| b.center()).unwrap_or(DVec3::ZERO);
        let lines = PolylineSet::build(
            origin,
            set.curves.iter().map(|c| (c.id, c.points.as_slice())),
        );
        Ok(Self {
            origin,
            lines,
            bounds,
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CurveSetEntry {
    pub color: [f32; 3],
    pub width: f32,
    pub visible: bool,
    pub geometry: Arc<CurveGeometry>,
}

/// Everything the viewport draws. See the [module docs](self).
#[derive(Debug, Default, Clone)]
pub struct Scene {
    next_id: u64,
    revision: u64,
    pub(crate) meshes: BTreeMap<MeshId, Arc<MeshGeometry>>,
    pub(crate) instances: BTreeMap<InstanceId, Instance>,
    pub(crate) curve_sets: BTreeMap<CurveSetId, CurveSetEntry>,
    /// Selected and hovered items.
    pub selection: Selection,
    /// Instances drawn but skipped by picking.
    unpickable: BTreeSet<InstanceId>,
    /// Instances a section plane leaves whole (construction planes, sketch profiles).
    uncut: BTreeSet<InstanceId>,
    /// A section plane cutting the bodies (Section Analysis), if any.
    pub section: Option<SectionPlane>,
}

/// A plane that cuts the bodies away on one side: what lies on the side `normal` points
/// to is neither drawn nor picked, and the cut shows the solid's inside.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SectionPlane {
    /// A point on the plane.
    pub point: DVec3,
    /// Unit normal, pointing into the half that is cut away.
    pub normal: DVec3,
}

impl SectionPlane {
    /// Whether `p` lies in the cut-away half.
    pub fn removes(&self, p: DVec3) -> bool {
        (p - self.point).dot(self.normal) > 0.0
    }
}

impl Scene {
    /// An empty scene.
    pub fn new() -> Self {
        Self::default()
    }

    fn next(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// A counter that changes whenever geometry, instances or curve sets may have changed
    /// (not on selection changes). Callers use it to cache work such as hover picking.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn touch(&mut self) {
        self.revision += 1;
    }

    /// Add tessellated geometry. It is not drawn until an instance references it.
    pub fn add_mesh(&mut self, mesh: &MeshData) -> Result<MeshId, SceneError> {
        self.touch();
        let geometry = Arc::new(MeshGeometry::new(mesh)?);
        let id = MeshId(self.next());
        self.meshes.insert(id, geometry);
        Ok(id)
    }

    /// Replace a mesh's geometry in place (e.g. after a feature edit); every instance of
    /// it updates.
    pub fn replace_mesh(&mut self, id: MeshId, mesh: &MeshData) -> Result<(), SceneError> {
        self.touch();
        let slot = self
            .meshes
            .get_mut(&id)
            .ok_or(SceneError::UnknownMesh(id))?;
        *slot = Arc::new(MeshGeometry::new(mesh)?);
        Ok(())
    }

    /// Remove a mesh and every instance of it.
    pub fn remove_mesh(&mut self, id: MeshId) {
        self.touch();
        self.meshes.remove(&id);
        let gone: Vec<_> = self
            .instances
            .iter()
            .filter(|(_, inst)| inst.mesh == id)
            .map(|(&k, _)| k)
            .collect();
        for instance in gone {
            self.remove_instance(instance);
        }
    }

    /// Number of triangles in a mesh.
    pub fn mesh_triangle_count(&self, id: MeshId) -> Option<usize> {
        self.meshes.get(&id).map(|m| m.triangle_count())
    }

    /// Place a mesh in the scene.
    pub fn add_instance(
        &mut self,
        mesh: MeshId,
        transform: Transform3,
        style: BodyStyle,
    ) -> Result<InstanceId, SceneError> {
        self.touch();
        if !self.meshes.contains_key(&mesh) {
            return Err(SceneError::UnknownMesh(mesh));
        }
        let id = InstanceId(self.next());
        self.instances.insert(
            id,
            Instance {
                mesh,
                transform,
                style,
            },
        );
        Ok(id)
    }

    /// Add a mesh and one default-styled instance of it at the identity transform.
    pub fn add_body(&mut self, mesh: &MeshData) -> Result<InstanceId, SceneError> {
        let mesh = self.add_mesh(mesh)?;
        self.add_instance(mesh, Transform3::identity(), BodyStyle::default())
    }

    /// A placed body.
    pub fn instance(&self, id: InstanceId) -> Option<&Instance> {
        self.instances.get(&id)
    }

    /// A placed body, for changing its transform or style.
    pub fn instance_mut(&mut self, id: InstanceId) -> Option<&mut Instance> {
        self.touch();
        self.instances.get_mut(&id)
    }

    /// All placed bodies.
    pub fn instances(&self) -> impl Iterator<Item = (InstanceId, &Instance)> {
        self.instances.iter().map(|(&k, v)| (k, v))
    }

    /// Remove a placed body (its mesh stays). Selection entries for it are dropped.
    pub fn remove_instance(&mut self, id: InstanceId) {
        self.touch();
        self.instances.remove(&id);
        self.unpickable.remove(&id);
        self.uncut.remove(&id);
        let refers = |item: &SceneItem| match *item {
            SceneItem::Body(i)
            | SceneItem::Face { instance: i, .. }
            | SceneItem::Edge { instance: i, .. }
            | SceneItem::Vertex { instance: i, .. } => i == id,
            SceneItem::Curve { .. } => false,
        };
        self.selection.selected.retain(|item| !refers(item));
        if self.selection.hovered.as_ref().is_some_and(refers) {
            self.selection.hovered = None;
        }
    }

    /// Add a set of curves.
    pub fn add_curves(&mut self, set: &CurveSet) -> Result<CurveSetId, SceneError> {
        self.touch();
        let entry = CurveSetEntry {
            color: set.color,
            width: set.width,
            visible: set.visible,
            geometry: Arc::new(CurveGeometry::new(set)?),
        };
        let id = CurveSetId(self.next());
        self.curve_sets.insert(id, entry);
        Ok(id)
    }

    /// Show or hide a curve set.
    pub fn set_curves_visible(&mut self, id: CurveSetId, visible: bool) {
        self.touch();
        if let Some(entry) = self.curve_sets.get_mut(&id) {
            entry.visible = visible;
        }
    }

    /// Whether a curve set is shown (`None` if there is no such set).
    pub fn curves_visible(&self, id: CurveSetId) -> Option<bool> {
        self.curve_sets.get(&id).map(|entry| entry.visible)
    }

    /// Let picking find an instance (the default) or skip it while it stays drawn, as
    /// for a translucent plane in front of the faces a click is meant for.
    pub fn set_pickable(&mut self, id: InstanceId, pickable: bool) {
        if pickable {
            self.unpickable.remove(&id);
        } else {
            self.unpickable.insert(id);
        }
    }

    /// Let a section plane cut an instance (the default, for bodies) or leave it whole,
    /// as for construction planes and sketch profiles.
    pub fn set_sectioned(&mut self, id: InstanceId, sectioned: bool) {
        if sectioned {
            self.uncut.remove(&id);
        } else {
            self.uncut.insert(id);
        }
    }

    /// Whether a section plane cuts an instance.
    pub fn is_sectioned(&self, id: InstanceId) -> bool {
        !self.uncut.contains(&id)
    }

    /// Whether picking considers an instance.
    pub fn is_pickable(&self, id: InstanceId) -> bool {
        !self.unpickable.contains(&id)
    }

    /// Remove a curve set.
    pub fn remove_curves(&mut self, id: CurveSetId) {
        self.touch();
        self.curve_sets.remove(&id);
        let refers = |item: &SceneItem| matches!(*item, SceneItem::Curve { set, .. } if set == id);
        self.selection.selected.retain(|item| !refers(item));
        if self.selection.hovered.as_ref().is_some_and(refers) {
            self.selection.hovered = None;
        }
    }

    /// Remove everything.
    pub fn clear(&mut self) {
        let (next_id, revision) = (self.next_id, self.revision);
        *self = Self::default();
        self.next_id = next_id;
        self.revision = revision + 1;
    }

    /// Bounds of all visible bodies and curves in model space, or `None` if nothing is
    /// visible.
    pub fn bounds(&self) -> Option<Aabb> {
        let bodies = self
            .instances
            .values()
            .filter(|i| i.style.visible)
            .filter_map(|inst| {
                let mesh = self.meshes.get(&inst.mesh)?;
                let local = mesh.local_bounds?;
                Some(local.transformed(
                    &(to_dmat4(&inst.transform) * DMat4::from_translation(mesh.origin)),
                ))
            });
        let curves = self
            .curve_sets
            .values()
            .filter(|c| c.visible)
            .filter_map(|c| c.geometry.bounds);
        bodies.chain(curves).reduce(Aabb::union)
    }

    /// The area-weighted average normal of a body's face in model space (unit length), or
    /// `None` if the body or face does not exist or the face has no overall direction
    /// (degenerate, or curved all the way round like a full cylinder side). Used for
    /// "look at" on a selected face.
    pub fn face_normal(&self, instance: InstanceId, face: u32) -> Option<DVec3> {
        let (m, mesh, indices) = self.face_triangles(instance, face)?;
        let (sum, area) = indices
            .chunks_exact(3)
            .map(|t| {
                let [a, b, c] =
                    [0, 1, 2].map(|k| Vec3::from(mesh.vertices[t[k] as usize].position));
                (b - a).cross(c - a).as_dvec3()
            })
            .fold((DVec3::ZERO, 0.0), |(sum, area), n| {
                (sum + n, area + n.length())
            });
        // Opposite sides of a closed or wrapped face cancel up to f32 rounding; treat a
        // sum that is tiny relative to the face's area as "no direction".
        if sum.length() <= area * 1e-3 {
            return None;
        }
        let normal_matrix = glam::DMat3::from_mat4(m).inverse().transpose();
        (normal_matrix * sum).try_normalize()
    }

    /// The model-space bounds of a body's face, or `None` if it does not exist.
    pub fn face_bounds(&self, instance: InstanceId, face: u32) -> Option<Aabb> {
        let (m, mesh, indices) = self.face_triangles(instance, face)?;
        Aabb::from_points(indices.iter().map(|&i| {
            m.transform_point3(Vec3::from(mesh.vertices[i as usize].position).as_dvec3())
        }))
    }

    /// An instance's matrix, mesh and the triangle indices of one of its faces.
    fn face_triangles(
        &self,
        instance: InstanceId,
        face: u32,
    ) -> Option<(DMat4, &Arc<MeshGeometry>, &[u32])> {
        let inst = self.instances.get(&instance)?;
        let (m, mesh) = self.instance_matrix(inst)?;
        let range = find_range(&mesh.faces, face)?;
        let indices = &mesh.indices[range.start as usize..(range.start + range.count) as usize];
        Some((m, mesh, indices))
    }

    /// The model-space transform of an instance including its mesh origin offset, i.e. the
    /// matrix that maps the mesh's GPU (origin-relative) coordinates to model space.
    pub(crate) fn instance_matrix(&self, inst: &Instance) -> Option<(DMat4, &Arc<MeshGeometry>)> {
        let mesh = self.meshes.get(&inst.mesh)?;
        Some((
            to_dmat4(&inst.transform) * DMat4::from_translation(mesh.origin),
            mesh,
        ))
    }
}

/// Convert a core-math affine transform to glam.
pub(crate) fn to_dmat4(t: &Transform3) -> DMat4 {
    let m = t.to_homogeneous();
    // nalgebra is column-major like glam; `as_slice` yields columns in order.
    DMat4::from_cols_slice(m.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;
    use c360_core_math::{Vector3, nalgebra};

    fn unit_box() -> MeshData {
        MeshData::cuboid(Point3::new(9.0, 9.0, 9.0), Point3::new(11.0, 11.0, 11.0))
    }

    #[test]
    fn mesh_geometry_is_origin_relative_and_face_sorted() {
        let mut mesh = unit_box();
        // Shuffle triangles so faces are interleaved; geometry must regroup them.
        mesh.indices.rotate_left(3);
        mesh.face_ids.rotate_left(1);
        let g = MeshGeometry::new(&mesh).unwrap();
        assert_eq!(g.origin, DVec3::splat(10.0));
        assert!(
            g.vertices
                .iter()
                .all(|v| v.position.iter().all(|c| c.abs() <= 1.0))
        );
        assert_eq!(g.faces.len(), 6);
        for (k, r) in g.faces.iter().enumerate() {
            assert_eq!(r.id, k as u32);
            assert_eq!(r.count, 6);
        }
        assert_eq!(g.face_of_triangle(0), Some(0));
        assert_eq!(g.face_of_triangle(11), Some(5));
        assert_eq!(g.face_of_triangle(12), None);
        assert_eq!(g.edges.ranges.len(), 12);
        assert_eq!(g.edges.segments.len(), 12);
    }

    #[test]
    fn scene_bounds_follow_instance_transforms() {
        let mut scene = Scene::new();
        assert_eq!(scene.bounds(), None);
        let mesh = scene.add_mesh(&unit_box()).unwrap();
        let shift = nalgebra::convert(nalgebra::Translation3::new(100.0, 0.0, 0.0));
        let a = scene
            .add_instance(mesh, Transform3::identity(), BodyStyle::default())
            .unwrap();
        scene
            .add_instance(mesh, shift, BodyStyle::default())
            .unwrap();
        let b = scene.bounds().unwrap();
        assert!((b.min - DVec3::splat(9.0)).length() < 1e-9);
        assert!((b.max - DVec3::new(111.0, 11.0, 11.0)).length() < 1e-9);
        let before = scene.revision();
        scene.instance_mut(a).unwrap().style.visible = false;
        assert!(scene.revision() > before);
        assert!((scene.bounds().unwrap().min.x - 109.0).abs() < 1e-9);
    }

    #[test]
    fn removing_things_cleans_up_selection() {
        let mut scene = Scene::new();
        let body = scene.add_body(&unit_box()).unwrap();
        let mesh = scene.instance(body).unwrap().mesh;
        scene.selection.selected.insert(SceneItem::Face {
            instance: body,
            face: 2,
        });
        scene.selection.hovered = Some(SceneItem::Body(body));
        scene.remove_mesh(mesh);
        assert!(scene.instance(body).is_none());
        assert!(scene.selection.selected.is_empty());
        assert!(scene.selection.hovered.is_none());
        assert_eq!(
            scene.add_instance(mesh, Transform3::identity(), BodyStyle::default()),
            Err(SceneError::UnknownMesh(mesh))
        );
    }

    #[test]
    fn curves_validate_and_bound() {
        let mut scene = Scene::new();
        let bad = CurveSet {
            curves: vec![Curve {
                id: 7,
                points: vec![Point3::origin()],
            }],
            ..Default::default()
        };
        assert_eq!(scene.add_curves(&bad), Err(SceneError::BadCurve(7)));
        let good = CurveSet {
            curves: vec![Curve {
                id: 1,
                points: vec![Point3::new(-5.0, 0.0, 0.0), Point3::new(5.0, 2.0, 0.0)],
            }],
            ..Default::default()
        };
        scene.add_curves(&good).unwrap();
        let b = scene.bounds().unwrap();
        assert_eq!(b.min, DVec3::new(-5.0, 0.0, 0.0));
        assert_eq!(b.max, DVec3::new(5.0, 2.0, 0.0));
    }

    #[test]
    fn transform_conversion_matches_nalgebra() {
        let t: Transform3 = nalgebra::convert(nalgebra::Isometry3::new(
            Vector3::new(1.0, 2.0, 3.0),
            Vector3::new(0.3, -0.2, 0.9),
        ));
        let p = Point3::new(0.5, -4.0, 2.0);
        let expected = t.transform_point(&p);
        let got = to_dmat4(&t).transform_point3(DVec3::new(p.x, p.y, p.z));
        assert!((got - DVec3::new(expected.x, expected.y, expected.z)).length() < 1e-12);
    }

    #[test]
    fn face_normals_follow_transforms() {
        let mut scene = Scene::new();
        let mesh = scene.add_mesh(&unit_box()).unwrap();
        let turn: Transform3 = nalgebra::convert(nalgebra::Rotation3::from_axis_angle(
            &Vector3::z_axis(),
            std::f64::consts::FRAC_PI_2,
        ));
        let id = scene
            .add_instance(mesh, turn, BodyStyle::default())
            .unwrap();
        // Face 1 is +X; a quarter turn about Z points it along +Y.
        let n = scene.face_normal(id, 1).unwrap();
        assert!((n - DVec3::Y).length() < 1e-6, "{n}");
        assert!(scene.face_normal(id, 42).is_none());
        let b = scene.face_bounds(id, 1).unwrap();
        assert!((b.min.y - b.max.y).abs() < 1e-6, "{b:?}");
    }

    #[test]
    fn wrapped_faces_have_no_normal() {
        let mut scene = Scene::new();
        let cylinder = MeshData::cylinder(Point3::new(3.0, 1.0, -2.0), 5.0, 10.0, 1, 48);
        let id = scene.add_body(&cylinder).unwrap();
        // Face 0 is the side, which wraps all the way round; the caps are flat.
        assert!(scene.face_normal(id, 0).is_none());
        let cap = scene.face_normal(id, 1).unwrap();
        assert!(cap.y.abs() > 0.999, "{cap}");
    }

    #[test]
    fn range_lookup() {
        let ranges = [
            IdRange {
                id: 2,
                start: 0,
                count: 3,
            },
            IdRange {
                id: 5,
                start: 3,
                count: 6,
            },
        ];
        assert_eq!(find_range(&ranges, 5).unwrap().start, 3);
        assert!(find_range(&ranges, 4).is_none());
        assert_eq!(range_containing(&ranges, 2).unwrap().id, 2);
        assert_eq!(range_containing(&ranges, 8).unwrap().id, 5);
        assert!(range_containing(&ranges, 9).is_none());
    }
}
