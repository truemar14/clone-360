//! B-rep → triangle mesh.
//!
//! The approach follows ADR 0001 (and truck-meshalgo's parameter-space meshing, credited
//! under Apache-2.0, though no code is copied):
//!
//! 1. **Edges first.** Every edge is sampled once ([`Solid::edge_polyline`]) and both faces
//!    that use it take exactly those points, so the mesh is watertight by construction.
//! 2. **Faces in parameter space.** Each face's loops are mapped into `(u, v)` through
//!    their p-curves (planes project), scaled to be roughly isotropic, filled with grid
//!    points where the surface curves, and triangulated with a constrained Delaunay
//!    triangulation (`spade`, built on exact predicates). Triangles outside the trimmed
//!    region are dropped by an even–odd test; triangles that collapse in 3D (at a pole or
//!    apex) are dropped too.
//! 3. **Exact normals.** Vertex normals come from the surface, flipped for reversed faces.

use std::collections::HashMap;

use c360_core_math::{Point2, Point3, Vector3};
use c360_topology::geom::{FaceSurface, SamplingTolerance};
use c360_topology::{BoundaryPoint, EdgeId, FaceId, Solid};
use spade::{ConstrainedDelaunayTriangulation, Triangulation};

use crate::KernelError;

/// How finely to tessellate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TessellationParams {
    /// Maximum distance between a mesh edge and the true geometry (model units).
    pub chord_tolerance: f64,
    /// Maximum angle subtended by one segment of a curved edge or surface (radians).
    pub angle_tolerance: f64,
}

impl Default for TessellationParams {
    /// 0.01 mm chordal and 15° angular deviation (ADR 0001 defaults).
    fn default() -> Self {
        Self {
            chord_tolerance: 0.01,
            angle_tolerance: 15f64.to_radians(),
        }
    }
}

impl TessellationParams {
    /// ADR 0001 viewport defaults sized to a solid: chordal deviation of 0.01 mm or 0.1%
    /// of the bounding-box diagonal, whichever is larger, and 15°.
    pub fn for_solid(solid: &Solid) -> Self {
        let b = solid.bounding_box();
        let diag = if b.is_empty() { 0.0 } else { b.diagonal() };
        Self {
            chord_tolerance: (0.001 * diag).max(0.01),
            ..Self::default()
        }
    }

    fn sampling(&self) -> SamplingTolerance {
        SamplingTolerance::new(self.chord_tolerance, self.angle_tolerance)
    }
}

/// The triangles of one face. Vertices are not shared with other faces, so each face
/// keeps its own exact normals (sharp edges stay sharp).
#[derive(Debug, Clone, PartialEq)]
pub struct FaceMesh {
    /// The face this mesh came from (for picking).
    pub face: FaceId,
    /// Vertex positions.
    pub positions: Vec<Point3>,
    /// Unit outward normals, one per position.
    pub normals: Vec<Vector3>,
    /// Counter-clockwise (seen from outside) triangles indexing `positions`.
    pub triangles: Vec<[u32; 3]>,
}

/// One edge as a polyline, for drawing edges and picking them.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgePolyline {
    /// The edge.
    pub edge: EdgeId,
    /// Points from the edge's start vertex to its end vertex.
    pub points: Vec<Point3>,
}

/// A tessellated solid: per-face triangle meshes and per-edge polylines, in `f64`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BodyMesh {
    /// One mesh per face.
    pub faces: Vec<FaceMesh>,
    /// One polyline per edge.
    pub edges: Vec<EdgePolyline>,
}

impl BodyMesh {
    /// Total number of triangles.
    pub fn triangle_count(&self) -> usize {
        self.faces.iter().map(|f| f.triangles.len()).sum()
    }

    /// All triangles as position triples.
    pub fn triangles(&self) -> impl Iterator<Item = [Point3; 3]> + '_ {
        self.faces.iter().flat_map(|f| {
            f.triangles
                .iter()
                .map(|t| t.map(|i| f.positions[i as usize]))
        })
    }

    /// One shared vertex list for the whole body: positions that are bit-identical across
    /// faces are merged (shared edge samples are bit-identical by construction). Useful for
    /// STL/3MF export and for checking watertightness.
    pub fn welded(&self) -> (Vec<Point3>, Vec<[u32; 3]>) {
        let mut index: HashMap<[u64; 3], u32> = HashMap::new();
        let mut positions = Vec::new();
        let mut triangles = Vec::with_capacity(self.triangle_count());
        for tri in self.triangles() {
            triangles.push(tri.map(|p| {
                let key = [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
                *index.entry(key).or_insert_with(|| {
                    positions.push(p);
                    (positions.len() - 1) as u32
                })
            }));
        }
        (positions, triangles)
    }

    /// Whether the welded mesh is closed and consistently oriented: every directed edge
    /// is matched by exactly one opposite directed edge.
    pub fn is_watertight(&self) -> bool {
        let (_, tris) = self.welded();
        let mut directed: HashMap<(u32, u32), i32> = HashMap::new();
        for t in &tris {
            for k in 0..3 {
                *directed.entry((t[k], t[(k + 1) % 3])).or_default() += 1;
            }
        }
        !tris.is_empty()
            && directed
                .iter()
                .all(|(&(a, b), &n)| n == 1 && directed.get(&(b, a)) == Some(&1))
    }
}

/// Tessellate every face and edge of a solid.
pub fn tessellate(solid: &Solid, params: &TessellationParams) -> Result<BodyMesh, KernelError> {
    if !(params.chord_tolerance > 0.0 && params.angle_tolerance > 0.0) {
        return Err(KernelError::InvalidInput(
            "tessellation tolerances must be positive".into(),
        ));
    }
    tessellate_with(solid, &params.sampling())
}

/// [`tessellate`] with explicit sampling (validated by the caller).
pub(crate) fn tessellate_with(
    solid: &Solid,
    opts: &SamplingTolerance,
) -> Result<BodyMesh, KernelError> {
    let mut mesh = BodyMesh::default();
    for (f, _) in solid.faces() {
        mesh.faces.push(mesh_face(solid, f, opts)?);
    }
    for (e, _) in solid.edges() {
        mesh.edges.push(EdgePolyline {
            edge: e,
            points: solid.edge_polyline(e, opts),
        });
    }
    Ok(mesh)
}

fn failed(reason: impl Into<String>) -> KernelError {
    KernelError::Failed {
        op: "tessellate",
        stage: "face",
        reason: reason.into(),
        at: None,
    }
}

/// Values below this are flushed to zero before entering spade, which rejects subnormal
/// coordinates.
fn flush(x: f64) -> f64 {
    if x.abs() < 1e-30 { 0.0 } else { x }
}

fn mesh_face(solid: &Solid, f: FaceId, opts: &SamplingTolerance) -> Result<FaceMesh, KernelError> {
    let face = solid.face(f);
    let surface = solid
        .face_surface(f)
        .ok_or_else(|| failed(format!("{f:?} has no surface")))?;
    let (su, sv) = surface.uv_scale();
    let scale = |uv: Point2| Point2::new(flush(uv.x * su), flush(uv.y * sv));

    let mut loops: Vec<Vec<BoundaryPoint>> = Vec::new();
    for &l in &face.loops {
        let b = solid
            .loop_boundary(l, &surface, opts)
            .map_err(|e| failed(e.to_string()))?;
        if b.len() >= 2 {
            loops.push(b);
        }
    }
    let polys: Vec<Vec<Point2>> = loops
        .iter()
        .map(|l| l.iter().map(|b| scale(b.uv)).collect())
        .collect();

    let mut cdt: ConstrainedDelaunayTriangulation<spade::Point2<f64>> =
        ConstrainedDelaunayTriangulation::new();
    // What each CDT vertex stands for: its parameters and, on the boundary, the exact
    // model-space point taken from the edge.
    let mut info: HashMap<usize, (Point2, Option<Point3>)> = HashMap::new();
    let mut insert = |cdt: &mut ConstrainedDelaunayTriangulation<spade::Point2<f64>>,
                      q: Point2,
                      uv: Point2,
                      p: Option<Point3>| {
        cdt.insert(spade::Point2::new(q.x, q.y))
            .inspect(|h| {
                info.entry(h.index()).or_insert((uv, p));
            })
            .map_err(|e| failed(format!("{f:?}: {e:?}")))
    };

    // Interior grid points where the surface curves.
    for p in grid_points(&surface, &loops, &polys, (su, sv), opts) {
        insert(&mut cdt, scale(p), p, None)?;
    }
    // Boundary points and constraints.
    for (lp, poly) in loops.iter().zip(&polys) {
        let mut handles = Vec::with_capacity(lp.len());
        for (b, q) in lp.iter().zip(poly) {
            handles.push(insert(&mut cdt, *q, b.uv, Some(b.point))?);
        }
        for i in 0..handles.len() {
            let (a, b) = (handles[i], handles[(i + 1) % handles.len()]);
            // An empty result means the segment crosses an earlier constraint; the flood
            // fill would then leak across the gap, so fail instead of meshing wrongly.
            if a != b && cdt.try_add_constraint(a, b).is_empty() {
                return Err(failed(format!(
                    "{f:?}: boundary segment crosses another boundary segment in parameter space"
                )));
            }
        }
    }

    let same_sense = face.same_sense;
    let mut out = FaceMesh {
        face: f,
        positions: Vec::new(),
        normals: Vec::new(),
        triangles: Vec::new(),
    };
    let inside = inside_faces(&cdt);
    let mut remap: HashMap<usize, u32> = HashMap::new();
    for tri in cdt.inner_faces() {
        if !inside[tri.fix().index()] {
            continue;
        }
        let vs = tri.vertices();
        let q = vs.map(|v| {
            let p = v.position();
            Point2::new(p.x, p.y)
        });
        let ids = vs.map(|v| v.fix().index());
        let pos = ids.map(|i| {
            let (uv, p) = info[&i];
            p.unwrap_or_else(|| surface.point_at(uv))
        });
        if pos[0] == pos[1] || pos[1] == pos[2] || pos[0] == pos[2] {
            continue; // collapsed at a pole or apex
        }
        let ccw = c360_core_math::predicates::orient2d(&q[0], &q[1], &q[2]) > 0.0;
        let order = if ccw == same_sense {
            [0, 1, 2]
        } else {
            [0, 2, 1]
        };
        let mut t = [0u32; 3];
        for (k, &o) in order.iter().enumerate() {
            let i = ids[o];
            t[k] = *remap.entry(i).or_insert_with(|| {
                let (uv, _) = info[&i];
                let n = surface.normal_at(uv);
                out.positions.push(pos[o]);
                out.normals.push(if same_sense { n } else { -n });
                (out.positions.len() - 1) as u32
            });
        }
        out.triangles.push(t);
    }
    Ok(out)
}

/// Which CDT faces lie inside the trimmed region: flood fill from the convex hull,
/// toggling at every constraint (boundary) edge crossed. Indexed by face handle index.
fn inside_faces(cdt: &ConstrainedDelaunayTriangulation<spade::Point2<f64>>) -> Vec<bool> {
    let n = cdt.num_inner_faces() + 1;
    let mut depth: Vec<Option<u32>> = vec![None; n];
    let mut queue = std::collections::VecDeque::new();
    for f in cdt.inner_faces() {
        for e in f.adjacent_edges() {
            if e.rev().face().fix().is_outer() {
                queue.push_back((f.fix(), u32::from(e.is_constraint_edge())));
            }
        }
    }
    while let Some((f, d)) = queue.pop_front() {
        if depth[f.index()].is_some() {
            continue;
        }
        depth[f.index()] = Some(d);
        for e in cdt.face(f).adjacent_edges() {
            if let Some(nb) = e.rev().face().fix().as_inner()
                && depth[nb.index()].is_none()
            {
                queue.push_back((nb, d + u32::from(e.is_constraint_edge())));
            }
        }
    }
    depth
        .into_iter()
        .map(|d| d.is_some_and(|d| d % 2 == 1))
        .collect()
}

/// Grid points strictly inside the face and away from its boundary. Steps follow the
/// surface's curvature; along the straight direction of a cylinder or cone, rows are
/// spaced a few cells apart so that triangles stay local around holes.
fn grid_points(
    surface: &FaceSurface,
    loops: &[Vec<BoundaryPoint>],
    polys: &[Vec<Point2>],
    (su, sv): (f64, f64),
    opts: &SamplingTolerance,
) -> Vec<Point2> {
    let mut lo = Point2::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for b in loops.iter().flatten() {
        lo = lo.inf(&b.uv);
        hi = hi.sup(&b.uv);
    }
    if !(lo.x.is_finite() && hi.x.is_finite()) {
        return Vec::new();
    }
    let (mut nu, mut nv) = surface.grid_steps((lo.x, hi.x), (lo.y, hi.y), opts);
    if nu <= 1 && nv <= 1 {
        return Vec::new();
    }
    // A ruled surface (cylinder, cone) needs no rows along its straight direction for
    // accuracy, but without them a face with holes or a ragged boundary gets triangles
    // spanning a wide angle. Rows at most a few cells apart keep triangles local.
    let rows = |n: usize, len: f64, cell: f64| {
        if n <= 1 && cell > 0.0 {
            ((len / (4.0 * cell)).ceil() as usize).clamp(2, 256)
        } else {
            n
        }
    };
    nv = rows(nv, (hi.y - lo.y) * sv, (hi.x - lo.x) * su / nu as f64);
    nu = rows(nu, (hi.x - lo.x) * su, (hi.y - lo.y) * sv / nv as f64);
    let du = (hi.x - lo.x) / nu as f64;
    let dv = (hi.y - lo.y) / nv as f64;
    let clearance = 0.3 * (du * su).min(dv * sv);
    let segments: Vec<(Point2, Point2)> = polys
        .iter()
        .flat_map(|p| (0..p.len()).map(move |i| (p[i], p[(i + 1) % p.len()])))
        .collect();
    let near = SegmentGrid::new(
        &segments,
        lo,
        (du * su, dv * sv),
        (nu, nv),
        (su, sv),
        clearance,
    );

    let mut out = Vec::new();
    let mut xs = Vec::new();
    for j in 1..nv {
        let v = lo.y + dv * j as f64;
        let y = v * sv;
        // Even–odd crossings of this row with the boundary.
        xs.clear();
        for (a, b) in &segments {
            if (a.y > y) != (b.y > y) {
                xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
            }
        }
        xs.sort_by(f64::total_cmp);
        for i in 1..nu {
            let u = lo.x + du * i as f64;
            let q = Point2::new(u * su, y);
            let crossings = xs.iter().filter(|&&x| x > q.x).count();
            if crossings % 2 == 1 && near.distance(&segments, &q) > clearance {
                out.push(Point2::new(u, v));
            }
        }
    }
    out
}

/// Boundary segments bucketed by grid cell, so clearance checks only look nearby.
struct SegmentGrid {
    origin: Point2,
    cell: (f64, f64),
    dims: (usize, usize),
    buckets: Vec<Vec<usize>>,
}

impl SegmentGrid {
    fn new(
        segments: &[(Point2, Point2)],
        lo_uv: Point2,
        cell: (f64, f64),
        (nu, nv): (usize, usize),
        (su, sv): (f64, f64),
        margin: f64,
    ) -> Self {
        let origin = Point2::new(lo_uv.x * su, lo_uv.y * sv);
        let dims = (nu + 1, nv + 1);
        let mut grid = Self {
            origin,
            cell,
            dims,
            buckets: vec![Vec::new(); dims.0 * dims.1],
        };
        for (k, (a, b)) in segments.iter().enumerate() {
            let (i0, j0) = grid.cell_of(&Point2::new(a.x.min(b.x) - margin, a.y.min(b.y) - margin));
            let (i1, j1) = grid.cell_of(&Point2::new(a.x.max(b.x) + margin, a.y.max(b.y) + margin));
            for i in i0..=i1 {
                for j in j0..=j1 {
                    grid.buckets[j * dims.0 + i].push(k);
                }
            }
        }
        grid
    }

    fn cell_of(&self, p: &Point2) -> (usize, usize) {
        let f =
            |x: f64, o: f64, c: f64, n: usize| (((x - o) / c).floor().max(0.0) as usize).min(n - 1);
        (
            f(p.x, self.origin.x, self.cell.0, self.dims.0),
            f(p.y, self.origin.y, self.cell.1, self.dims.1),
        )
    }

    /// Distance from `p` to the nearest segment registered in its cell (infinite if none,
    /// which means farther than the margin).
    fn distance(&self, segments: &[(Point2, Point2)], p: &Point2) -> f64 {
        let (i, j) = self.cell_of(p);
        self.buckets[j * self.dims.0 + i]
            .iter()
            .map(|&k| {
                let (a, b) = segments[k];
                let ab = b - a;
                let t = ((p - a).dot(&ab) / ab.norm_squared().max(1e-300)).clamp(0.0, 1.0);
                (a + ab * t - p).norm()
            })
            .fold(f64::INFINITY, f64::min)
    }
}
