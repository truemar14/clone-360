//! B-rep entities, the [`Solid`] that owns them, and low-level construction.

use c360_core_math::{Aabb2, Aabb3, Interval, Point3, Similarity3, Tolerance, Vector3};
use c360_geometry::{Surface, SurfaceDomain};

use crate::TopologyError;
use crate::arena::{Arena, Id};
use crate::geom::{EdgeCurve, FaceSurface, PCurve, polygon_plane};

/// Identifies a vertex within a solid.
pub type VertexId = Id<Vertex>;
/// Identifies an edge within a solid.
pub type EdgeId = Id<Edge>;
/// Identifies a coedge (oriented use of an edge by a loop) within a solid.
pub type CoedgeId = Id<Coedge>;
/// Identifies a loop within a solid.
pub type LoopId = Id<Loop>;
/// Identifies a face within a solid.
pub type FaceId = Id<Face>;
/// Identifies a shell within a solid.
pub type ShellId = Id<Shell>;
/// Identifies a lump (one connected volume) within a solid.
pub type LumpId = Id<Lump>;

/// A point where edges meet.
#[derive(Debug, Clone, PartialEq)]
pub struct Vertex {
    /// Position in model space.
    pub point: Point3,
    /// Radius within which the vertex is considered to lie (ADR 0001 tolerance model).
    /// Starts at the linear resolution and may only grow, e.g. for imported data.
    pub tolerance: f64,
}

/// A bounded piece of a curve between two vertices.
///
/// The edge runs from `start` at curve parameter `t_start` to `end` at `t_end`, with
/// `t_start < t_end`. A closed edge (a full circle) has `start == end`.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    /// Underlying curve.
    pub curve: EdgeCurve,
    /// Curve parameter at `start`.
    pub t_start: f64,
    /// Curve parameter at `end`.
    pub t_end: f64,
    /// Vertex at `t_start`.
    pub start: VertexId,
    /// Vertex at `t_end`.
    pub end: VertexId,
    /// The coedges using this edge. Exactly two, with opposite directions, in a valid
    /// closed manifold shell.
    pub coedges: Vec<CoedgeId>,
    /// Maximum deviation of the edge from its curve and faces (only grows).
    pub tolerance: f64,
}

/// One oriented use of an edge by a loop (a half-edge).
#[derive(Debug, Clone, PartialEq)]
pub struct Coedge {
    /// The edge being used.
    pub edge: EdgeId,
    /// `true` if the loop traverses the edge from `start` to `end`.
    pub forward: bool,
    /// The loop this coedge belongs to.
    pub loop_id: LoopId,
    /// Next coedge in the loop.
    pub next: CoedgeId,
    /// Previous coedge in the loop.
    pub prev: CoedgeId,
    /// The edge's image in the face's `(u, v)` parameter space, as a function of the
    /// *edge* parameter. Required on non-planar faces; planar faces project instead.
    pub pcurve: Option<PCurve>,
}

/// A closed boundary of a face.
///
/// A loop is a cycle of coedges, or — directly after [`Solid::mvfs`] or when a ring has
/// been reduced to a point — a single vertex with no coedges.
#[derive(Debug, Clone, PartialEq)]
pub struct Loop {
    /// The face this loop bounds.
    pub face: FaceId,
    /// Any coedge of the cycle; `None` for a vertex loop.
    pub first: Option<CoedgeId>,
    /// The lone vertex of a vertex loop.
    pub vertex: Option<VertexId>,
}

/// A bounded region of a surface.
///
/// Loops are oriented so that the face lies to their left when viewed from the side its
/// outward normal points to: the outer loop runs counter-clockwise, holes clockwise.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    /// Underlying surface; `None` only for faces created by Euler operators that have not
    /// been given geometry yet (treated as planar through their vertices).
    pub surface: Option<FaceSurface>,
    /// `true` if the face's outward normal is the surface's natural normal.
    pub same_sense: bool,
    /// Boundary loops; the first is the outer loop.
    pub loops: Vec<LoopId>,
    /// Owning shell.
    pub shell: ShellId,
    /// Maximum deviation of the face from its surface (only grows).
    pub tolerance: f64,
}

/// A connected set of faces; closed shells bound volumes.
#[derive(Debug, Clone, PartialEq)]
pub struct Shell {
    /// Faces of the shell.
    pub faces: Vec<FaceId>,
    /// Owning lump.
    pub lump: LumpId,
}

/// One connected volume: an outer shell and zero or more inner (void) shells.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lump {
    /// Shells; the first bounds the lump from outside.
    pub shells: Vec<ShellId>,
}

/// Which kind of entity a [`EntityRef`] points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntityRef {
    /// A vertex.
    Vertex(VertexId),
    /// An edge.
    Edge(EdgeId),
    /// A face.
    Face(FaceId),
}

/// One coedge of a face boundary, as passed to [`Solid::add_face`].
#[derive(Debug, Clone, PartialEq)]
pub struct CoedgeSpec {
    /// Edge to use.
    pub edge: EdgeId,
    /// Traverse the edge from start to end.
    pub forward: bool,
    /// Parameter-space image of the edge on this face.
    pub pcurve: Option<PCurve>,
}

impl CoedgeSpec {
    /// A coedge without a p-curve (planar faces).
    pub const fn new(edge: EdgeId, forward: bool) -> Self {
        Self {
            edge,
            forward,
            pcurve: None,
        }
    }

    /// A coedge with a p-curve.
    pub const fn with_pcurve(edge: EdgeId, forward: bool, pcurve: PCurve) -> Self {
        Self {
            edge,
            forward,
            pcurve: Some(pcurve),
        }
    }
}

/// A boundary representation: arenas of vertices, edges, coedges, loops, faces, shells and
/// lumps, addressed by typed ids.
///
/// This is the value modeling operations take and return. It may hold several lumps (a
/// boolean can split a body in two) or none (an empty result). Cloning is cheap enough to
/// treat solids as immutable values; ids stay valid in the clone.
#[derive(Debug, Clone, Default)]
pub struct Solid {
    pub(crate) vertices: Arena<Vertex>,
    pub(crate) edges: Arena<Edge>,
    pub(crate) coedges: Arena<Coedge>,
    pub(crate) loops: Arena<Loop>,
    pub(crate) faces: Arena<Face>,
    pub(crate) shells: Arena<Shell>,
    pub(crate) lumps: Arena<Lump>,
}

macro_rules! accessors {
    ($($get:ident, $iter:ident, $count:ident, $field:ident, $ty:ty, $id:ty;)*) => {$(
        #[doc = concat!("The ", stringify!($get), " with this id. Panics on a stale id.")]
        pub fn $get(&self, id: $id) -> &$ty {
            &self.$field[id]
        }

        #[doc = concat!("All live ", stringify!($field), " with their ids.")]
        pub fn $iter(&self) -> impl Iterator<Item = ($id, &$ty)> + '_ {
            self.$field.iter()
        }

        #[doc = concat!("Number of live ", stringify!($field), ".")]
        pub fn $count(&self) -> usize {
            self.$field.len()
        }
    )*};
}

impl Solid {
    /// An empty solid.
    pub fn new() -> Self {
        Self::default()
    }

    accessors! {
        vertex, vertices, vertex_count, vertices, Vertex, VertexId;
        edge, edges, edge_count, edges, Edge, EdgeId;
        coedge, coedges, coedge_count, coedges, Coedge, CoedgeId;
        loop_, loops, loop_count, loops, Loop, LoopId;
        face, faces, face_count, faces, Face, FaceId;
        shell, shells, shell_count, shells, Shell, ShellId;
        lump, lumps, lump_count, lumps, Lump, LumpId;
    }

    /// Whether the solid has no faces.
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    /// Mutable access to a face (to set its surface after Euler construction).
    pub fn face_mut(&mut self, id: FaceId) -> &mut Face {
        &mut self.faces[id]
    }

    /// Mutable access to a vertex.
    pub fn vertex_mut(&mut self, id: VertexId) -> &mut Vertex {
        &mut self.vertices[id]
    }

    /// Mutable access to an edge's geometry.
    pub fn edge_mut(&mut self, id: EdgeId) -> &mut Edge {
        &mut self.edges[id]
    }

    /// Mutable access to a coedge (to set its p-curve).
    pub fn coedge_mut(&mut self, id: CoedgeId) -> &mut Coedge {
        &mut self.coedges[id]
    }

    // ----- navigation ---------------------------------------------------------------

    /// Vertex where a coedge starts (in loop direction).
    pub fn coedge_start(&self, c: CoedgeId) -> VertexId {
        let co = &self.coedges[c];
        let e = &self.edges[co.edge];
        if co.forward { e.start } else { e.end }
    }

    /// Vertex where a coedge ends (in loop direction).
    pub fn coedge_end(&self, c: CoedgeId) -> VertexId {
        let co = &self.coedges[c];
        let e = &self.edges[co.edge];
        if co.forward { e.end } else { e.start }
    }

    /// The other coedge of the coedge's edge, if the edge has exactly two.
    pub fn mate(&self, c: CoedgeId) -> Option<CoedgeId> {
        let uses = &self.edges[self.coedges[c].edge].coedges;
        match uses.as_slice() {
            [a, b] if *a == c => Some(*b),
            [a, b] if *b == c => Some(*a),
            _ => None,
        }
    }

    /// Whether a coedge runs along a seam: its edge is used twice by the same face.
    pub fn is_seam(&self, c: CoedgeId) -> bool {
        self.mate(c)
            .is_some_and(|m| self.coedge_face(m) == self.coedge_face(c))
    }

    /// The face a coedge bounds.
    pub fn coedge_face(&self, c: CoedgeId) -> FaceId {
        self.loops[self.coedges[c].loop_id].face
    }

    /// Coedges of a loop in order. Empty for a vertex loop. Stops after visiting as many
    /// coedges as the solid has, so a corrupted cycle cannot hang the caller.
    pub fn loop_coedges(&self, l: LoopId) -> Vec<CoedgeId> {
        let mut out = Vec::new();
        let Some(first) = self.loops[l].first else {
            return out;
        };
        let mut c = first;
        loop {
            out.push(c);
            c = self.coedges[c].next;
            if c == first || out.len() > self.coedges.len() {
                break;
            }
        }
        out
    }

    /// Vertices of a loop in order (the start vertex of each coedge).
    pub fn loop_vertices(&self, l: LoopId) -> Vec<VertexId> {
        let coedges = self.loop_coedges(l);
        if coedges.is_empty() {
            return self.loops[l].vertex.into_iter().collect();
        }
        coedges.into_iter().map(|c| self.coedge_start(c)).collect()
    }

    /// All edges bounding a face (an edge used twice, such as a seam, appears once).
    pub fn face_edges(&self, f: FaceId) -> Vec<EdgeId> {
        let mut out = Vec::new();
        for &l in &self.faces[f].loops {
            for c in self.loop_coedges(l) {
                let e = self.coedges[c].edge;
                if !out.contains(&e) {
                    out.push(e);
                }
            }
        }
        out
    }

    /// The faces adjacent to an edge.
    pub fn edge_faces(&self, e: EdgeId) -> Vec<FaceId> {
        let mut out = Vec::new();
        for &c in &self.edges[e].coedges {
            let f = self.coedge_face(c);
            if !out.contains(&f) {
                out.push(f);
            }
        }
        out
    }

    /// The surface of a face, falling back to the plane through its outer loop (Newell's
    /// method) for faces without geometry.
    pub fn face_surface(&self, f: FaceId) -> Option<FaceSurface> {
        let face = &self.faces[f];
        if let Some(s) = face.surface.clone() {
            return Some(s);
        }
        let outer = *face.loops.first()?;
        let pts: Vec<Point3> = self
            .loop_vertices(outer)
            .into_iter()
            .map(|v| self.vertices[v].point)
            .collect();
        Some(FaceSurface::plane(polygon_plane(&pts)?))
    }

    /// Outward unit normal of a face at the surface point closest to `p`.
    pub fn face_normal_near(&self, f: FaceId, p: &Point3) -> Option<Vector3> {
        let n = self.face_surface(f)?.normal_near(p);
        Some(if self.faces[f].same_sense { n } else { -n })
    }

    /// Axis-aligned bounding box of the solid: its vertices, edges and the parts of curved
    /// surfaces its faces span ([`Aabb3::EMPTY`] for an empty solid). Exact for the
    /// analytic geometry topology carries, except that a curved face is bounded over the
    /// `(u, v)` rectangle around its boundary rather than its exact trimmed region.
    pub fn bounding_box(&self) -> Aabb3 {
        let mut b = Aabb3::EMPTY;
        for (_, v) in self.vertices.iter() {
            b.include(&v.point);
        }
        for (_, e) in self.edges.iter() {
            b = b.union(&e.curve.bounding_box(e.t_start, e.t_end));
        }
        for (_, face) in self.faces.iter() {
            let Some(surface) = face.surface.clone().filter(|s| !s.is_planar()) else {
                continue;
            };
            // Affine p-curves are bounded by their end points, splines by their hulls.
            let mut uv = Aabb2::EMPTY;
            let mut complete = true;
            for &l in &face.loops {
                for c in self.loop_coedges(l) {
                    let co = &self.coedges[c];
                    let Some(pc) = &co.pcurve else {
                        complete = false;
                        continue;
                    };
                    let e = &self.edges[co.edge];
                    match pc {
                        PCurve::Linear { .. } => {
                            uv.include(&pc.uv_at(e.t_start));
                            uv.include(&pc.uv_at(e.t_end));
                        }
                        PCurve::Spline(c) => {
                            let bb = c360_geometry::Curve2::bounding_box(
                                c.as_ref(),
                                Interval::new(e.t_start, e.t_end),
                            );
                            uv.include(&bb.min);
                            uv.include(&bb.max);
                        }
                    }
                }
            }
            if complete && !uv.is_empty() {
                let domain = SurfaceDomain::new(
                    Interval::new(uv.min.x, uv.max.x),
                    Interval::new(uv.min.y, uv.max.y),
                );
                b = b.union(&Surface::bounding_box(&surface, domain));
            } else if !complete && !surface.is_analytic() {
                // A NURBS face without p-curves: its whole control hull bounds it.
                b = b.union(&Surface::bounding_box(&surface, Surface::domain(&surface)));
            }
        }
        b
    }

    // ----- construction ---------------------------------------------------------------

    /// Create an empty lump.
    pub fn add_lump(&mut self) -> LumpId {
        self.lumps.insert(Lump::default())
    }

    /// Create an empty shell in a lump. The first shell added to a lump is its outer shell.
    pub fn add_shell(&mut self, lump: LumpId) -> ShellId {
        let s = self.shells.insert(Shell {
            faces: Vec::new(),
            lump,
        });
        self.lumps[lump].shells.push(s);
        s
    }

    /// Create a vertex.
    pub fn add_vertex(&mut self, point: Point3) -> VertexId {
        self.vertices.insert(Vertex {
            point,
            tolerance: Tolerance::DEFAULT.linear,
        })
    }

    /// Create an edge on `curve` from `start` (at `t_start`) to `end` (at `t_end`).
    pub fn add_edge(
        &mut self,
        curve: EdgeCurve,
        t_start: f64,
        t_end: f64,
        start: VertexId,
        end: VertexId,
    ) -> Result<EdgeId, TopologyError> {
        if t_start.is_nan() || t_end.is_nan() || t_start >= t_end {
            return Err(TopologyError::InvalidInput(format!(
                "edge parameter range [{t_start}, {t_end}] is empty"
            )));
        }
        if !self.vertices.contains(start) || !self.vertices.contains(end) {
            return Err(TopologyError::StaleId("edge vertex"));
        }
        Ok(self.edges.insert(Edge {
            curve,
            t_start,
            t_end,
            start,
            end,
            coedges: Vec::new(),
            tolerance: Tolerance::DEFAULT.linear,
        }))
    }

    /// Create a straight edge between two vertices.
    pub fn add_line_edge(
        &mut self,
        start: VertexId,
        end: VertexId,
    ) -> Result<EdgeId, TopologyError> {
        let (a, b) = (self.vertex(start).point, self.vertex(end).point);
        self.add_edge(EdgeCurve::line_between(a, b), 0.0, 1.0, start, end)
    }

    /// Create a face in `shell` bounded by `loops` (outer first). Each loop must be a
    /// connected cycle: every coedge ends where the next starts.
    pub fn add_face(
        &mut self,
        shell: ShellId,
        surface: FaceSurface,
        same_sense: bool,
        loops: &[Vec<CoedgeSpec>],
    ) -> Result<FaceId, TopologyError> {
        if !self.shells.contains(shell) {
            return Err(TopologyError::StaleId("face shell"));
        }
        // Validate before mutating anything.
        for (li, specs) in loops.iter().enumerate() {
            if specs.is_empty() {
                return Err(TopologyError::InvalidInput(format!("loop {li} is empty")));
            }
            for (i, s) in specs.iter().enumerate() {
                let next = &specs[(i + 1) % specs.len()];
                let e = self
                    .edges
                    .get(s.edge)
                    .ok_or(TopologyError::StaleId("loop edge"))?;
                let n = self
                    .edges
                    .get(next.edge)
                    .ok_or(TopologyError::StaleId("loop edge"))?;
                let end = if s.forward { e.end } else { e.start };
                let next_start = if next.forward { n.start } else { n.end };
                if end != next_start {
                    return Err(TopologyError::InvalidInput(format!(
                        "loop {li} is not connected after coedge {i}"
                    )));
                }
            }
        }
        let face = self.faces.insert(Face {
            surface: Some(surface),
            same_sense,
            loops: Vec::with_capacity(loops.len()),
            shell,
            tolerance: Tolerance::DEFAULT.linear,
        });
        for specs in loops {
            let l = self.loops.insert(Loop {
                face,
                first: None,
                vertex: None,
            });
            let base = self.coedges.next_id().index();
            let n = specs.len() as u32;
            for (i, s) in specs.iter().enumerate() {
                let i = i as u32;
                let c = self.coedges.insert(Coedge {
                    edge: s.edge,
                    forward: s.forward,
                    loop_id: l,
                    next: Id::new(base + (i + 1) % n),
                    prev: Id::new(base + (i + n - 1) % n),
                    pcurve: s.pcurve.clone(),
                });
                self.edges[s.edge].coedges.push(c);
            }
            self.loops[l].first = Some(Id::new(base));
            self.faces[face].loops.push(l);
        }
        self.shells[shell].faces.push(face);
        Ok(face)
    }

    /// Apply a similarity (rigid motion plus positive uniform scale) in place. Ids are
    /// unchanged.
    pub fn transform(&mut self, t: &Similarity3) -> Result<(), TopologyError> {
        let s = t.scaling();
        if !(s > 0.0 && s.is_finite()) {
            return Err(TopologyError::InvalidInput(format!(
                "scale factor {s} must be positive"
            )));
        }
        // Tolerances are lengths, so they scale with the geometry.
        for (_, v) in self.vertices.iter_mut() {
            v.point = t.transform_point(&v.point);
            v.tolerance *= s;
        }
        for (_, e) in self.edges.iter_mut() {
            e.curve = e.curve.transformed(t);
            e.tolerance *= s;
        }
        for (_, f) in self.faces.iter_mut() {
            f.tolerance *= s;
            let Some(surface) = f.surface.clone() else {
                continue;
            };
            f.surface = Some(surface.transformed(t));
            let (su, sv) = surface.param_scale(s);
            if (su, sv) == (1.0, 1.0) {
                continue;
            }
            for &l in &f.loops {
                let Some(first) = self.loops[l].first else {
                    continue;
                };
                let mut c = first;
                loop {
                    let co = &mut self.coedges[c];
                    if let Some(pc) = &mut co.pcurve {
                        *pc = pc.scaled(su, sv);
                    }
                    c = co.next;
                    if c == first {
                        break;
                    }
                }
            }
        }
        Ok(())
    }
}
