//! Boolean operations (union, subtract, intersect) on solids bounded by planes.
//!
//! # Algorithm
//!
//! Tools are applied one at a time, folding over `target`. Each pass works on two lists
//! of planar polygonal faces (the accumulated result `A` and the tool `B`) whose vertices
//! live in one shared, tolerance-welded point [`Pool`]:
//!
//! 1. **Intersect.** Every face of `A` is intersected with every face of `B` whose box
//!    overlaps it. Non-parallel planes meet in a line; the parts of that line inside both
//!    polygons become *cut* segments on both faces. For coplanar faces, each face's edges
//!    clipped to the other face become cuts.
//! 2. **Split.** Each face's boundary and cuts are noded into a planar arrangement and
//!    traced into *cells*: polygons with holes that tile the face ([`arrange`]).
//! 3. **Classify.** A point inside each cell is tested against the other solid: *on* a
//!    coplanar face of it (with the same or opposite orientation), or else *in* or *out*
//!    by its generalized winding number (a sum of solid angles, exact for closed shells).
//! 4. **Select.** Union keeps `A` out, `B` out and `A` on-same; intersect keeps `A` in,
//!    `B` in and `A` on-same; subtract keeps `A` out, `A` on-opposite and `B` in, flipped.
//!
//! After the last pass the faces are tidied and turned into a [`Solid`] ([`build`]):
//! T-junctions are split, adjacent coplanar faces merged, collinear vertices removed,
//! and faces grouped into shells and lumps by connectivity and signed volume.
//!
//! # Roadmap for curved faces
//!
//! The pipeline generalises face by face rather than being replaced:
//!
//! - *Intersect*: replace plane–plane lines with analytic surface–surface curves
//!   (plane–cylinder/cone/sphere/torus give lines, circles and ellipses; quadric pairs in
//!   general position need marching with the `c360-geometry` numeric tools), each trimmed
//!   to both faces by intersecting it with their boundaries in parameter space.
//! - *Split*: run the same arrangement in each face's `(u, v)` space with p-curves
//!   instead of 2D projections, handling seams by splitting periodic faces at `u = 0`.
//! - *Classify*: the winding-number test works on any watertight tessellation of the
//!   other solid; the coplanar *on* test becomes a same-surface test.
//! - *Build*: emit circle and NURBS edges with p-curves instead of polygon loops.

mod arrange;
mod build;

use std::collections::HashMap;

use c360_core_math::{Point2, Point3, Tolerance, Vector2, Vector3};
use c360_topology::geom::EdgeCurve;
use c360_topology::{EntityRef, Solid};
use spade::{ConstrainedDelaunayTriangulation, Triangulation};

use crate::{BooleanOp, InputRef, KernelError, KernelWarning, OpOutput};

/// Points shared by all faces of a boolean, welded within a tolerance so that the same
/// position computed twice (say, from both faces meeting at it) gets one id.
pub(crate) struct Pool {
    pub pts: Vec<Point3>,
    grid: HashMap<[i64; 3], Vec<usize>>,
    tol: f64,
    cell: f64,
}

impl Pool {
    fn new(tol: f64) -> Self {
        Self {
            pts: Vec::new(),
            grid: HashMap::new(),
            tol,
            cell: 4.0 * tol,
        }
    }

    fn key(&self, p: &Point3) -> [i64; 3] {
        [p.x, p.y, p.z].map(|c| (c / self.cell).floor() as i64)
    }

    /// The id of a point within the tolerance of `p`, adding `p` if there is none.
    pub fn add(&mut self, p: Point3) -> usize {
        let k = self.key(&p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(ids) = self.grid.get(&[k[0] + dx, k[1] + dy, k[2] + dz]) {
                        for &i in ids {
                            if (self.pts[i] - p).norm() <= self.tol {
                                return i;
                            }
                        }
                    }
                }
            }
        }
        let id = self.pts.len();
        self.pts.push(p);
        self.grid.entry(k).or_default().push(id);
        id
    }
}

/// A planar face as polygons of pool ids.
#[derive(Debug, Clone)]
pub(crate) struct PFace {
    /// The input faces this one came from.
    pub orig: Vec<InputRef>,
    /// Outward unit normal.
    pub normal: Vector3,
    /// A point on the plane, the origin of the 2D frame.
    pub origin: Point3,
    /// 2D frame axes; `e1 × e2 = normal`.
    pub e1: Vector3,
    pub e2: Vector3,
    /// Outer loop first, counter-clockwise about `normal`; holes clockwise.
    pub loops: Vec<Vec<usize>>,
}

impl PFace {
    /// A face on the plane through `origin` with `normal`, with its frame's `x` along the
    /// first edge of the outer loop.
    fn new(
        orig: Vec<InputRef>,
        normal: Vector3,
        origin: Point3,
        loops: Vec<Vec<usize>>,
        pool: &Pool,
    ) -> Self {
        let outer = &loops[0];
        let e1 = outer
            .iter()
            .map(|&i| {
                let d = pool.pts[i] - origin;
                d - normal * normal.dot(&d)
            })
            .find(|d| d.norm() > 1e-9)
            .or_else(|| {
                let t = if normal.x.abs() < 0.9 {
                    Vector3::x()
                } else {
                    Vector3::y()
                };
                Some(t - normal * normal.dot(&t))
            })
            .map(|d| d.normalize())
            .unwrap_or_else(Vector3::x);
        Self {
            orig,
            normal,
            origin,
            e1,
            e2: normal.cross(&e1),
            loops,
        }
    }

    pub fn to2d(&self, p: &Point3) -> Point2 {
        let d = p - self.origin;
        Point2::new(d.dot(&self.e1), d.dot(&self.e2))
    }

    pub fn to3d(&self, q: &Point2) -> Point3 {
        self.origin + self.e1 * q.x + self.e2 * q.y
    }

    /// Signed distance of `p` from the plane.
    pub fn height(&self, p: &Point3) -> f64 {
        self.normal.dot(&(p - self.origin))
    }

    pub fn loops2d(&self, pool: &Pool) -> Vec<Vec<Point2>> {
        self.loops
            .iter()
            .map(|l| l.iter().map(|&i| self.to2d(&pool.pts[i])).collect())
            .collect()
    }

    fn bbox(&self, pool: &Pool) -> (Point3, Point3) {
        let mut lo = Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut hi = -lo;
        for &i in self.loops.iter().flatten() {
            lo = lo.inf(&pool.pts[i]);
            hi = hi.sup(&pool.pts[i]);
        }
        (lo, hi)
    }

    /// The same face seen from the other side.
    fn flipped(&self) -> Self {
        Self {
            normal: -self.normal,
            e2: -self.e2,
            loops: self
                .loops
                .iter()
                .map(|l| l.iter().rev().copied().collect())
                .collect(),
            ..self.clone()
        }
    }
}

/// Where a point lies relative to a solid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    In,
    Out,
    /// On a boundary face with the same outward normal.
    OnSame,
    /// On a boundary face with the opposite outward normal.
    OnOpposite,
}

pub(crate) fn boolean(
    op: BooleanOp,
    target: &Solid,
    tools: &[Solid],
    tol: &Tolerance,
) -> Result<OpOutput, KernelError> {
    if tools.is_empty() {
        return Err(KernelError::InvalidInput(
            "a boolean needs at least one tool".into(),
        ));
    }
    let t = tol.linear;
    let mut pool = Pool::new(t);
    let mut acc = extract(target, 0, &mut pool)?;
    for (k, tool) in tools.iter().enumerate() {
        let b = extract(tool, k as u16 + 1, &mut pool)?;
        acc = pass(op, acc, b, &mut pool, t)?;
        build::split_t_junctions(&mut acc, &pool, t);
    }
    let faces = build::merge_coplanar(acc, &pool, t);
    let faces = build::remove_collinear(faces, &pool, t);
    let (solid, face_ids) = build::build_solid(&faces, &pool, t)?;
    let inputs: Vec<&Solid> = std::iter::once(target).chain(tools).collect();
    let history = build::history(&solid, &faces, &face_ids, &inputs, t);
    let mut warnings = Vec::new();
    if solid.face_count() == 0 {
        warnings.push(KernelWarning::Note("the boolean result is empty".into()));
    }
    Ok(OpOutput {
        solid,
        history,
        warnings,
    })
}

/// The faces of `solid` as polygons, or `Unsupported` if any face is curved.
fn extract(solid: &Solid, operand: u16, pool: &mut Pool) -> Result<Vec<PFace>, KernelError> {
    const CURVED: &str = "booleans of solids with curved faces or edges";
    if solid
        .edges()
        .any(|(_, e)| !matches!(e.curve, EdgeCurve::Line(_)))
    {
        return Err(KernelError::Unsupported(CURVED));
    }
    let mut out = Vec::new();
    for (f, face) in solid.faces() {
        let surface = solid.face_surface(f).ok_or_else(|| {
            KernelError::InvalidInput(format!("{f:?} has no surface and no outer loop"))
        })?;
        if !surface.is_planar() {
            return Err(KernelError::Unsupported(CURVED));
        }
        let frame = surface.frame();
        let z = frame.z.into_inner();
        let normal = if face.same_sense { z } else { -z };
        if face.loops.iter().any(|&l| solid.loop_(l).first.is_none()) {
            return Err(KernelError::Unsupported(
                "booleans of faces bounded by vertex loops",
            ));
        }
        // Loops that collapse when welded within tolerance are slivers: a collapsed hole
        // is dropped, and a face whose outer loop collapses is dropped with it (its
        // neighbours' edges collapse onto each other in the same way).
        let mut loops = Vec::new();
        for (li, &l) in face.loops.iter().enumerate() {
            let mut ids: Vec<usize> = solid
                .loop_vertices(l)
                .into_iter()
                .map(|v| pool.add(solid.vertex(v).point))
                .collect();
            ids.dedup();
            while ids.len() > 1 && ids.first() == ids.last() {
                ids.pop();
            }
            if ids.len() >= 3 {
                loops.push(ids);
            } else if li == 0 {
                break;
            }
        }
        if loops.is_empty() {
            continue;
        }
        let origin = pool.pts[loops[0][0]];
        out.push(PFace::new(
            vec![InputRef {
                operand,
                entity: EntityRef::Face(f),
            }],
            normal,
            origin,
            loops,
            pool,
        ));
    }
    Ok(out)
}

/// One boolean between the accumulated faces `a` and a tool's faces `b`.
fn pass(
    op: BooleanOp,
    a: Vec<PFace>,
    b: Vec<PFace>,
    pool: &mut Pool,
    tol: f64,
) -> Result<Vec<PFace>, KernelError> {
    let mut cuts_a: Vec<Vec<(usize, usize)>> = vec![Vec::new(); a.len()];
    let mut cuts_b: Vec<Vec<(usize, usize)>> = vec![Vec::new(); b.len()];
    let boxes_a: Vec<_> = a.iter().map(|f| f.bbox(pool)).collect();
    let boxes_b: Vec<_> = b.iter().map(|f| f.bbox(pool)).collect();
    for (i, fa) in a.iter().enumerate() {
        for (j, fb) in b.iter().enumerate() {
            let ((lo1, hi1), (lo2, hi2)) = (boxes_a[i], boxes_b[j]);
            if (0..3).any(|k| lo1[k] > hi2[k] + tol || lo2[k] > hi1[k] + tol) {
                continue;
            }
            intersect_faces(fa, fb, pool, tol, &mut cuts_a[i], &mut cuts_b[j]);
        }
    }

    let side_a = Side::new(&a, pool);
    let side_b = Side::new(&b, pool);
    let mut out = Vec::new();
    for (k, (faces, cuts, other)) in [(&a, &cuts_a, &side_b), (&b, &cuts_b, &side_a)]
        .into_iter()
        .enumerate()
    {
        let is_a = k == 0;
        for (f, c) in faces.iter().zip(cuts) {
            for cell in arrange::cells(f, c, pool, tol)? {
                let class = other.classify(&cell.point, f, pool, tol);
                let (keep, flip) = select(op, is_a, class);
                if !keep {
                    continue;
                }
                let face = PFace {
                    loops: cell.loops,
                    ..f.clone()
                };
                out.push(if flip { face.flipped() } else { face });
            }
        }
    }
    Ok(out)
}

/// Whether a cell of operand `A` (or `B`) with `class` relative to the other operand is
/// kept, and whether it is flipped.
fn select(op: BooleanOp, is_a: bool, class: Class) -> (bool, bool) {
    use Class::*;
    match (op, is_a, class) {
        (BooleanOp::Union, true, Out | OnSame) | (BooleanOp::Union, false, Out) => (true, false),
        (BooleanOp::Intersect, true, In | OnSame) | (BooleanOp::Intersect, false, In) => {
            (true, false)
        }
        (BooleanOp::Subtract, true, Out | OnOpposite) => (true, false),
        (BooleanOp::Subtract, false, In) => (true, true),
        _ => (false, false),
    }
}

/// Whether two faces lie on one plane (either orientation): normals nearly parallel and
/// every vertex of each within `tol` of the other's plane. Shared by intersection,
/// classification and merging so that they agree on which faces are coplanar.
pub(crate) fn same_plane(f: &PFace, g: &PFace, pool: &Pool, tol: f64) -> bool {
    f.normal.dot(&g.normal).abs() > 1.0 - 1e-6
        && g.loops
            .iter()
            .flatten()
            .all(|&v| f.height(&pool.pts[v]).abs() <= tol)
        && f.loops
            .iter()
            .flatten()
            .all(|&v| g.height(&pool.pts[v]).abs() <= tol)
}

fn cross2(a: &Vector2, b: &Vector2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// Add the cuts that faces `fa` and `fb` make on each other.
fn intersect_faces(
    fa: &PFace,
    fb: &PFace,
    pool: &mut Pool,
    tol: f64,
    cuts_a: &mut Vec<(usize, usize)>,
    cuts_b: &mut Vec<(usize, usize)>,
) {
    if same_plane(fa, fb, pool, tol) {
        clip_edges(fb, fa, pool, tol, cuts_a);
        clip_edges(fa, fb, pool, tol, cuts_b);
        return;
    }
    let u = fa.normal.cross(&fb.normal);
    let s = u.norm();
    if s <= 1e-9 {
        return;
    }
    let dir = u / s;
    // The point of the intersection line nearest fa.origin: with d2 the height of fa.origin
    // below fb, x = d2 (u × n1) / |u|² lies on both planes.
    let d2 = fb.normal.dot(&(fb.origin - fa.origin));
    let p0 = fa.origin + u.cross(&fa.normal) * (d2 / (s * s));
    let ia = line_intervals(fa, &p0, &dir, pool);
    if ia.is_empty() {
        return;
    }
    let ib = line_intervals(fb, &p0, &dir, pool);
    for (t0, t1) in intersect_intervals(&ia, &ib) {
        if t1 - t0 <= tol {
            continue;
        }
        let (p, q) = (pool.add(p0 + dir * t0), pool.add(p0 + dir * t1));
        if p != q {
            cuts_a.push((p, q));
            cuts_b.push((p, q));
        }
    }
}

/// Add to `cuts` the parts of `src`'s edges inside the coplanar face `dst`.
fn clip_edges(src: &PFace, dst: &PFace, pool: &mut Pool, tol: f64, cuts: &mut Vec<(usize, usize)>) {
    for lp in &src.loops {
        for k in 0..lp.len() {
            let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
            let (p, q) = (pool.pts[a], pool.pts[b]);
            let len = (q - p).norm();
            if len <= tol {
                continue;
            }
            let dir = (q - p) / len;
            for (t0, t1) in intersect_intervals(&line_intervals(dst, &p, &dir, pool), &[(0.0, len)])
            {
                if t1 - t0 <= tol {
                    continue;
                }
                let i0 = if t0 <= tol { a } else { pool.add(p + dir * t0) };
                let i1 = if t1 >= len - tol {
                    b
                } else {
                    pool.add(p + dir * t1)
                };
                if i0 != i1 {
                    cuts.push((i0, i1));
                }
            }
        }
    }
}

/// Parameter intervals of the line `p0 + t·dir` (`dir` in the face's plane) inside the
/// face, boundary included. Crossings are counted twice, treating points exactly on the
/// line once as above it and once as below, and the results are merged, so that a line
/// running along an edge yields that edge whichever side the face is on.
fn line_intervals(f: &PFace, p0: &Point3, dir: &Vector3, pool: &Pool) -> Vec<(f64, f64)> {
    let q0 = f.to2d(p0);
    let qd = Vector2::new(dir.dot(&f.e1), dir.dot(&f.e2));
    let n2 = qd.norm_squared();
    if n2 < 1e-24 {
        return Vec::new();
    }
    let loops = f.loops2d(pool);
    let mut all = Vec::new();
    for on_counts_above in [false, true] {
        let above = |s: f64| if on_counts_above { s >= 0.0 } else { s > 0.0 };
        let mut ts = Vec::new();
        for lp in &loops {
            for k in 0..lp.len() {
                let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
                let (sa, sb) = (cross2(&qd, &(a - q0)), cross2(&qd, &(b - q0)));
                if above(sa) == above(sb) || sa == sb {
                    continue;
                }
                let x = a + (b - a) * (sa / (sa - sb));
                ts.push((x - q0).dot(&qd) / n2);
            }
        }
        ts.sort_by(f64::total_cmp);
        all.extend(ts.chunks_exact(2).map(|c| (c[0], c[1])));
    }
    merge_intervals(all)
}

fn merge_intervals(mut v: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (a, b) in v {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

fn intersect_intervals(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for &(a0, a1) in a {
        for &(b0, b1) in b {
            let (lo, hi) = (a0.max(b0), a1.min(b1));
            if lo < hi {
                out.push((lo, hi));
            }
        }
    }
    out
}

/// Even-odd point-in-polygon over all loops (outer and holes).
pub(crate) fn point_in_loops(p: &Point2, loops: &[Vec<Point2>]) -> bool {
    let mut inside = false;
    for lp in loops {
        for k in 0..lp.len() {
            let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
            if (a.y > p.y) != (b.y > p.y) {
                let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
                if p.x < x {
                    inside = !inside;
                }
            }
        }
    }
    inside
}

/// Twice the signed area of a polygon.
pub(crate) fn area2(poly: &[Point2]) -> f64 {
    (0..poly.len())
        .map(|i| cross2(&poly[i].coords, &poly[(i + 1) % poly.len()].coords))
        .sum()
}

/// Triangles exactly covering a polygon with holes (constrained Delaunay, kept by
/// centroid inside test).
pub(crate) fn triangulate(loops: &[Vec<Point2>]) -> Vec<[Point2; 3]> {
    let mut cdt: ConstrainedDelaunayTriangulation<spade::Point2<f64>> =
        ConstrainedDelaunayTriangulation::new();
    for lp in loops {
        let hs: Vec<_> = lp
            .iter()
            .filter_map(|p| cdt.insert(spade::Point2::new(p.x, p.y)).ok())
            .collect();
        for k in 0..hs.len() {
            let (a, b) = (hs[k], hs[(k + 1) % hs.len()]);
            if a != b {
                cdt.try_add_constraint(a, b);
            }
        }
    }
    cdt.inner_faces()
        .filter_map(|t| {
            let v = t.vertices().map(|v| {
                let p = v.position();
                Point2::new(p.x, p.y)
            });
            let c = Point2::from((v[0].coords + v[1].coords + v[2].coords) / 3.0);
            point_in_loops(&c, loops).then_some(v)
        })
        .collect()
}

/// One operand prepared for point classification.
pub(crate) struct Side<'a> {
    faces: &'a [PFace],
    loops2d: Vec<Vec<Vec<Point2>>>,
    /// Triangles of every face, counter-clockwise about its outward normal.
    triangles: Vec<[Point3; 3]>,
}

impl<'a> Side<'a> {
    pub fn new(faces: &'a [PFace], pool: &Pool) -> Self {
        let loops2d: Vec<_> = faces.iter().map(|f| f.loops2d(pool)).collect();
        let triangles = faces
            .iter()
            .zip(&loops2d)
            .flat_map(|(f, l)| triangulate(l).into_iter().map(|t| t.map(|q| f.to3d(&q))))
            .collect();
        Self {
            faces,
            loops2d,
            triangles,
        }
    }

    /// Generalized winding number of the faces around `p`: 1 inside a closed outward
    /// shell, 0 outside.
    pub fn winding(&self, p: &Point3) -> f64 {
        let mut sum = 0.0;
        for [a, b, c] in &self.triangles {
            let (a, b, c) = (a - p, b - p, c - p);
            let (la, lb, lc) = (a.norm(), b.norm(), c.norm());
            let num = a.dot(&b.cross(&c));
            let den = la * lb * lc + a.dot(&b) * lc + a.dot(&c) * lb + b.dot(&c) * la;
            sum += 2.0 * num.atan2(den);
        }
        sum / (4.0 * std::f64::consts::PI)
    }

    /// Classify a point lying on face `f`.
    fn classify(&self, p: &Point3, f: &PFace, pool: &Pool, tol: f64) -> Class {
        for (g, loops) in self.faces.iter().zip(&self.loops2d) {
            let d = g.normal.dot(&f.normal);
            if g.height(p).abs() <= tol
                && same_plane(f, g, pool, tol)
                && point_in_loops(&g.to2d(p), loops)
            {
                return if d > 0.0 {
                    Class::OnSame
                } else {
                    Class::OnOpposite
                };
            }
        }
        if self.winding(p) > 0.5 {
            Class::In
        } else {
            Class::Out
        }
    }
}
