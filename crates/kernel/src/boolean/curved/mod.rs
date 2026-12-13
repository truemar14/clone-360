//! Booleans of solids with curved faces (planes, cylinders, cones, spheres, tori).
//!
//! # Algorithm
//!
//! Tools are applied one at a time. Each pass combines two solids `A` and `B`:
//!
//! 1. **Vertices.** Every point where an edge of one operand meets a face of the other
//!    (closed-form roots of the face's implicit equation along the edge), every vertex
//!    of one operand lying on an edge of the other, and every crossing of edges of
//!    faces on a common surface, goes into one tolerance-welded point pool and splits the
//!    edges it lies on.
//! 2. **Intersection curves.** Each pair of faces meets along the intersection of their
//!    surfaces ([`ssi`]: exact lines, circles and ellipses where a closed form exists,
//!    otherwise marched and fitted with a NURBS curve). The curve is split at the pool
//!    points on it; pieces inside both faces become *cuts* on both. In a valid solid every
//!    end of such a piece is a step-1 vertex, so no further curve/curve intersection is
//!    needed. Faces on a common surface instead take each other's boundary pieces as
//!    cuts.
//! 3. **Split.** Equal pieces from different sources are merged, so each face sees one
//!    graph of boundary pieces (one direction) and cuts (both). [`graph`] traces it into
//!    regions using model-space tangents at the nodes.
//! 4. **Classify and select.** A point inside each region is classified against the
//!    other operand: *on* a face on the same surface (same or opposite orientation), or
//!    *in*/*out* by the generalized winding number of the other operand's tessellation.
//!    Selection is the same table as for planar booleans.
//! 5. **Build.** Adjacent kept regions on the same surface with the same orientation are
//!    merged (unless that would leave a periodic face without a seam), vertices that
//!    only join two pieces of one curve are removed, and the result is assembled into a
//!    [`Solid`] with p-curves fitted per coedge ([`build`]).
//!
//! # Limits
//!
//! Tangential contact between curved faces (a cylinder touching a plane along a line, two
//! spheres touching at a point) is not resolved; such inputs may fail or produce slivers.
//! Faces on one periodic surface whose union would wrap all the way around without a
//! seam stay separate faces.

pub(crate) mod build;
pub(crate) mod face;
pub(crate) mod graph;
pub(crate) mod ssi;

use std::collections::HashMap;

use c360_core_math::{Aabb3, Interval, Point3, Tolerance, Vector3};
use c360_geometry::intersect::{MarchOptions, surface_surface};
use c360_topology::geom::{EdgeCurve, FaceSurface, SamplingTolerance};
use c360_topology::{EdgeId, EntityRef, FaceId, Solid};

use super::{BooleanOp, Class, Pool, select};
use crate::{InputRef, KernelError, KernelWarning, OpOutput, TessellationParams, tessellate};
use face::FaceData;

/// A directed use of a piece: `(piece index, forward)`, forward meaning from `a` to `b`.
pub(crate) type He = (usize, bool);

/// How finely pieces are sampled for parameter-space measurements.
const SAMPLING: SamplingTolerance = SamplingTolerance {
    chord: f64::INFINITY,
    angle: 0.05,
    subdivisions: 1,
};

/// A bounded piece of an exact curve between two pool points.
#[derive(Debug, Clone)]
pub(crate) struct Piece {
    pub curve: EdgeCurve,
    pub t0: f64,
    pub t1: f64,
    /// Pool ids at `t0` and `t1` (equal for a closed piece).
    pub a: usize,
    pub b: usize,
    /// Positions of `a` and `b`.
    pub pa: Point3,
    pub pb: Point3,
    /// How far the curve may deviate from the faces it bounds.
    pub tol: f64,
}

impl Piece {
    pub fn start(&self, fwd: bool) -> usize {
        if fwd { self.a } else { self.b }
    }

    pub fn end(&self, fwd: bool) -> usize {
        if fwd { self.b } else { self.a }
    }

    /// Parameters sampling the piece, increasing.
    pub fn params(&self) -> Vec<f64> {
        self.curve.sample_params(self.t0, self.t1, &SAMPLING)
    }

    /// Points along the piece in the direction of travel, with exact end points.
    pub fn sample(&self, fwd: bool) -> Vec<Point3> {
        let ts = self.params();
        let n = ts.len();
        let mut pts: Vec<Point3> = ts
            .iter()
            .enumerate()
            .map(|(i, &t)| match i {
                0 => self.pa,
                i if i == n - 1 => self.pb,
                _ => self.curve.point_at(t),
            })
            .collect();
        if !fwd {
            pts.reverse();
        }
        pts
    }

    /// The direction of travel at the start.
    pub fn start_direction(&self, fwd: bool) -> Vector3 {
        let d = if fwd {
            self.curve.tangent_at(self.t0)
        } else {
            -self.curve.tangent_at(self.t1)
        };
        if d.norm() > 1e-12 {
            d
        } else {
            self.point_along(fwd, 1e-3) - self.pool_start(fwd)
        }
    }

    fn pool_start(&self, fwd: bool) -> Point3 {
        if fwd { self.pa } else { self.pb }
    }

    /// The point a fraction `frac` of the parameter range from the start.
    pub fn point_along(&self, fwd: bool, frac: f64) -> Point3 {
        let t = if fwd {
            self.t0 + (self.t1 - self.t0) * frac
        } else {
            self.t1 - (self.t1 - self.t0) * frac
        };
        self.curve.point_at(t)
    }

    pub fn mid(&self) -> Point3 {
        self.curve.point_at(0.5 * (self.t0 + self.t1))
    }

    /// Distance from `p` to the piece.
    pub fn distance(&self, p: &Point3) -> f64 {
        self.curve
            .curve()
            .closest_point(p, Interval::new(self.t0, self.t1))
            .distance
    }
}

/// Where a solution of `implicit(curve(t)) = 0` was found.
enum Roots {
    /// The curve lies in the surface over the whole range.
    Coincident,
    Points(Vec<f64>),
}

/// Parameters in `[t0, t1]` where `curve` meets `surface`, from sign changes of the
/// surface's implicit function along dense samples (bisected to full precision) and
/// near-zero minima (tangential touches).
fn roots(curve: &EdgeCurve, t0: f64, t1: f64, surface: &FaceSurface, tol: f64) -> Roots {
    let dense = SamplingTolerance::new(f64::INFINITY, 0.02);
    let n = (curve.sample_params(t0, t1, &dense).len() * 2).clamp(64, 4096);
    let f = |t: f64| surface.implicit(&curve.point_at(t));
    let ts: Vec<f64> = (0..=n)
        .map(|i| t0 + (t1 - t0) * i as f64 / n as f64)
        .collect();
    let fs: Vec<f64> = ts.iter().map(|&t| f(t)).collect();
    if fs.iter().all(|v| v.abs() <= tol) {
        return Roots::Coincident;
    }
    let mut out: Vec<f64> = Vec::new();
    let push = |t: f64, out: &mut Vec<f64>| {
        let p = curve.point_at(t);
        if out.iter().all(|&s| (curve.point_at(s) - p).norm() > tol) {
            out.push(t);
        }
    };
    for i in 0..=n {
        if fs[i] == 0.0 {
            push(ts[i], &mut out);
        }
        if i < n && fs[i] != 0.0 && fs[i + 1] != 0.0 && (fs[i] > 0.0) != (fs[i + 1] > 0.0) {
            let (mut lo, mut hi, mut flo) = (ts[i], ts[i + 1], fs[i]);
            for _ in 0..100 {
                let mid = 0.5 * (lo + hi);
                let fm = f(mid);
                if fm == 0.0 || mid <= lo || mid >= hi {
                    lo = mid;
                    hi = mid;
                    break;
                }
                if (fm > 0.0) == (flo > 0.0) {
                    lo = mid;
                    flo = fm;
                } else {
                    hi = mid;
                }
            }
            push(0.5 * (lo + hi), &mut out);
        }
        // A touch without a sign change: a near-zero local minimum of |f|.
        if i > 0 && i < n {
            let (l, m, r) = (fs[i - 1].abs(), fs[i].abs(), fs[i + 1].abs());
            if m <= l
                && m <= r
                && (fs[i - 1] > 0.0) == (fs[i + 1] > 0.0)
                && (fs[i] > 0.0) == (fs[i + 1] > 0.0)
                && m <= 1e3 * tol
            {
                // Golden-section search for the minimum of |f|.
                let (mut a, mut b) = (ts[i - 1], ts[i + 1]);
                let g = 0.5 * (5f64.sqrt() - 1.0);
                for _ in 0..80 {
                    let c = b - g * (b - a);
                    let d = a + g * (b - a);
                    if f(c).abs() < f(d).abs() {
                        b = d;
                    } else {
                        a = c;
                    }
                }
                let t = 0.5 * (a + b);
                if f(t).abs() <= tol {
                    push(t, &mut out);
                }
            }
        }
    }
    out.sort_by(f64::total_cmp);
    Roots::Points(out)
}

/// One operand of a pass.
struct Operand<'a> {
    solid: &'a Solid,
    faces: Vec<FaceData>,
}

/// A cut on a face: a piece in the global table.
#[derive(Default)]
struct Cuts(Vec<usize>);

/// The canonical piece table: pieces from different sources that coincide are stored
/// once.
struct Pieces {
    list: Vec<Piece>,
    by_ends: HashMap<(usize, usize), Vec<usize>>,
    tol: f64,
}

impl Pieces {
    /// The canonical id of `p` and whether it runs the same way, adding it if new.
    fn add(&mut self, p: Piece) -> (usize, bool) {
        let key = (p.a.min(p.b), p.a.max(p.b));
        let mid = p.mid();
        if let Some(ids) = self.by_ends.get(&key) {
            for &id in ids {
                let q = &self.list[id];
                let close = 20.0 * self.tol.max(q.tol).max(p.tol);
                if q.distance(&mid) <= close && p.distance(&q.mid()) <= close {
                    let same = if p.a == p.b {
                        // Closed pieces: compare directions at the common point.
                        q.start_direction(true).dot(&p.start_direction(true)) > 0.0
                    } else {
                        q.a == p.a
                    };
                    return (id, same);
                }
            }
        }
        let id = self.list.len();
        self.list.push(p);
        self.by_ends.entry(key).or_default().push(id);
        (id, true)
    }
}

/// Classify `p` (on a face with `surface`, `same_sense`) against `other`.
fn classify(
    p: &Point3,
    surface: &FaceSurface,
    same_sense: bool,
    other: &Operand<'_>,
    triangles: &[[Point3; 3]],
    tol: f64,
    on_tol: f64,
) -> Class {
    // The same test as for co-surface face pairs in `pass`, so a face is only "on" the
    // other operand where it was also split by it.
    for g in &other.faces {
        if g.surface.same_surface(surface, tol) && g.contains(other.solid, p, on_tol) {
            let n1 = face::outward_normal(surface, same_sense, p, tol);
            let n2 = face::outward_normal(&g.surface, g.same_sense, p, tol);
            return if n1.dot(&n2) > 0.0 {
                Class::OnSame
            } else {
                Class::OnOpposite
            };
        }
    }
    if winding(triangles, p) > 0.5 {
        Class::In
    } else {
        Class::Out
    }
}

/// Generalized winding number of a closed triangle mesh around `p`.
pub(crate) fn winding(triangles: &[[Point3; 3]], p: &Point3) -> f64 {
    let mut sum = 0.0;
    for [a, b, c] in triangles {
        let (a, b, c) = (a - p, b - p, c - p);
        let (la, lb, lc) = (a.norm(), b.norm(), c.norm());
        let num = a.dot(&b.cross(&c));
        let den = la * lb * lc + a.dot(&b) * lc + a.dot(&c) * lb + b.dot(&c) * la;
        sum += 2.0 * num.atan2(den);
    }
    sum / (4.0 * std::f64::consts::PI)
}

/// Triangles of a solid's tessellation fine enough for classifying points well inside
/// regions.
fn classification_mesh(solid: &Solid) -> Result<Vec<[Point3; 3]>, KernelError> {
    let b = solid.bounding_box();
    let diag = if b.is_empty() { 1.0 } else { b.diagonal() };
    let params = TessellationParams {
        chord_tolerance: (diag * 2e-4).max(1e-6),
        angle_tolerance: 0.1,
    };
    Ok(tessellate(solid, &params)?.triangles().collect())
}

/// A region kept in the result.
#[derive(Debug, Clone)]
pub(crate) struct Kept {
    pub surface: FaceSurface,
    pub same_sense: bool,
    pub cycles: Vec<Vec<He>>,
    pub center: c360_core_math::Point2,
    pub orig: Vec<InputRef>,
}

/// The result of one pass: the solid and the original inputs each face came from.
pub(crate) struct PassResult {
    pub solid: Solid,
    pub origins: HashMap<FaceId, Vec<InputRef>>,
}

/// Whether any operand has a face or edge the planar algorithm cannot handle.
pub(crate) fn needs_curved(solids: &[&Solid]) -> bool {
    solids.iter().any(|s| {
        s.edges()
            .any(|(_, e)| !matches!(e.curve, EdgeCurve::Line(_)))
            || s.faces()
                .any(|(f, _)| s.face_surface(f).is_some_and(|x| !x.is_planar()))
    })
}

/// Boolean of solids that may have curved faces.
pub(crate) fn boolean(
    op: BooleanOp,
    target: &Solid,
    tools: &[Solid],
    tol: &Tolerance,
) -> Result<OpOutput, KernelError> {
    let t = tol.linear;
    let mut acc = target.clone();
    let mut origins: HashMap<FaceId, Vec<InputRef>> = target
        .faces()
        .map(|(f, _)| {
            (
                f,
                vec![InputRef {
                    operand: 0,
                    entity: EntityRef::Face(f),
                }],
            )
        })
        .collect();
    for (k, tool) in tools.iter().enumerate() {
        let r = pass(op, &acc, &origins, tool, k as u16 + 1, t)?;
        acc = r.solid;
        origins = r.origins;
    }
    let inputs: Vec<&Solid> = std::iter::once(target).chain(tools).collect();
    let history = build::history(&acc, &origins, &inputs, t);
    let mut warnings = Vec::new();
    if acc.face_count() == 0 {
        warnings.push(KernelWarning::Note("the boolean result is empty".into()));
    }
    Ok(OpOutput {
        solid: acc,
        history,
        warnings,
    })
}

fn pass(
    op: BooleanOp,
    a: &Solid,
    a_origins: &HashMap<FaceId, Vec<InputRef>>,
    b: &Solid,
    b_operand: u16,
    tol: f64,
) -> Result<PassResult, KernelError> {
    let make = |solid: &Solid,
                orig: &dyn Fn(FaceId) -> Vec<InputRef>|
     -> Result<Vec<FaceData>, KernelError> {
        solid
            .faces()
            .map(|(f, _)| FaceData::new(solid, f, orig(f), tol))
            .collect()
    };
    let ops = [
        Operand {
            solid: a,
            faces: make(a, &|f| a_origins.get(&f).cloned().unwrap_or_default())?,
        },
        Operand {
            solid: b,
            faces: make(b, &|f| {
                vec![InputRef {
                    operand: b_operand,
                    entity: EntityRef::Face(f),
                }]
            })?,
        },
    ];
    // Points are welded at the same distance used to put points on edges and faces, so
    // a root that close to a vertex becomes that vertex rather than a sliver.
    let on_tol = 10.0 * tol;
    let mut pool = Pool::new(on_tol);
    let mut vid: [HashMap<c360_topology::VertexId, usize>; 2] = [HashMap::new(), HashMap::new()];
    for (k, o) in ops.iter().enumerate() {
        for (v, vert) in o.solid.vertices() {
            vid[k].insert(v, pool.add(vert.point));
        }
    }
    // Split points per edge: (operand, edge) -> [(t, pool id)].
    let mut splits: HashMap<(usize, EdgeId), Vec<(f64, usize)>> = HashMap::new();

    // 1a. Vertices of one operand on edges of the other.
    for k in 0..2 {
        let (me, other) = (&ops[k], &ops[1 - k]);
        for (e, edge) in me.solid.edges() {
            let bb = edge
                .curve
                .bounding_box(edge.t_start, edge.t_end)
                .expanded(on_tol);
            for (v, vert) in other.solid.vertices() {
                if !bb.contains(&vert.point) {
                    continue;
                }
                let pr = edge
                    .curve
                    .curve()
                    .closest_point(&vert.point, Interval::new(edge.t_start, edge.t_end));
                if pr.distance <= on_tol {
                    splits
                        .entry((k, e))
                        .or_default()
                        .push((pr.t, vid[1 - k][&v]));
                }
            }
        }
    }
    // 1b. Edges of one operand through faces of the other.
    for k in 0..2 {
        let (me, other) = (&ops[k], &ops[1 - k]);
        for (e, edge) in me.solid.edges() {
            let bb = edge
                .curve
                .bounding_box(edge.t_start, edge.t_end)
                .expanded(on_tol);
            for g in &other.faces {
                if !bb.intersects(&g.bbox) {
                    continue;
                }
                let Roots::Points(ts) =
                    roots(&edge.curve, edge.t_start, edge.t_end, &g.surface, tol)
                else {
                    continue;
                };
                for t in ts {
                    let p = edge.curve.point_at(t);
                    if g.contains(other.solid, &p, on_tol) {
                        splits.entry((k, e)).or_default().push((t, pool.add(p)));
                    }
                }
            }
        }
    }
    // 1c. Crossing edges of faces on a common surface.
    let mut co_surface: Vec<(usize, usize)> = Vec::new();
    for (i, f) in ops[0].faces.iter().enumerate() {
        for (j, g) in ops[1].faces.iter().enumerate() {
            if f.bbox.intersects(&g.bbox) && f.surface.same_surface(&g.surface, tol) {
                co_surface.push((i, j));
            }
        }
    }
    for &(i, j) in &co_surface {
        let (f, g) = (&ops[0].faces[i], &ops[1].faces[j]);
        for (ea, _) in f.loops.iter().flatten() {
            let e1 = a.edge(*ea);
            let b1 = e1.curve.bounding_box(e1.t_start, e1.t_end).expanded(on_tol);
            for (eb, _) in g.loops.iter().flatten() {
                let e2 = b.edge(*eb);
                if !b1.intersects(&e2.curve.bounding_box(e2.t_start, e2.t_end)) {
                    continue;
                }
                // Overlapping edges are split by each other's end points (1a) instead.
                // Either may be the shorter one, so test both ways.
                let on = |x: &c360_topology::Edge, y: &c360_topology::Edge| {
                    (1..=5)
                        .map(|s| {
                            x.curve
                                .point_at(x.t_start + (x.t_end - x.t_start) * s as f64 / 6.0)
                        })
                        .filter(|p| {
                            y.curve
                                .curve()
                                .closest_point(p, Interval::new(y.t_start, y.t_end))
                                .distance
                                <= on_tol
                        })
                        .count()
                        >= 2
                };
                let overlap = on(e1, e2) || on(e2, e1);
                if overlap {
                    continue;
                }
                for h in c360_geometry::intersect::curve_curve3(
                    e1.curve.curve(),
                    Interval::new(e1.t_start, e1.t_end),
                    e2.curve.curve(),
                    Interval::new(e2.t_start, e2.t_end),
                    &Tolerance::with_linear(tol),
                ) {
                    let id = pool.add(h.point);
                    splits.entry((0, *ea)).or_default().push((h.t1, id));
                    splits.entry((1, *eb)).or_default().push((h.t2, id));
                }
            }
        }
    }

    // 2. Intersection curves of face pairs on different surfaces.
    let mut ssi_pieces: Vec<(usize, usize, Piece)> = Vec::new();
    for (i, f) in ops[0].faces.iter().enumerate() {
        for (j, g) in ops[1].faces.iter().enumerate() {
            let bb = f.bbox.intersection(&g.bbox);
            if bb.is_empty() || co_surface.contains(&(i, j)) {
                continue;
            }
            let curves = match ssi::analytic(&f.surface, &g.surface, &bb, tol) {
                Some(ssi::Ssi::Coincident) => continue,
                Some(ssi::Ssi::Curves(cs)) => cs
                    .into_iter()
                    .map(|c| (c.curve, c.range, tol))
                    .collect::<Vec<_>>(),
                None => marched(f, g, &bb, &pool, tol)?,
            };
            for (curve, range, ctol) in curves {
                for p in split_curve(&curve, range, ctol, &bb, &mut pool, tol) {
                    let m = p.mid();
                    if (p.pa - p.pb).norm() <= tol && p.a != p.b {
                        continue;
                    }
                    if f.contains(a, &m, on_tol.max(ctol)) && g.contains(b, &m, on_tol.max(ctol)) {
                        ssi_pieces.push((i, j, p));
                    }
                }
            }
        }
    }

    // 3. Canonical pieces: operand edges split at their points, then the cuts.
    let mut table = Pieces {
        list: Vec::new(),
        by_ends: HashMap::new(),
        tol,
    };
    // (operand, edge) -> its pieces in edge order as (canonical id, same direction).
    let mut edge_pieces: HashMap<(usize, EdgeId), Vec<(usize, bool)>> = HashMap::new();
    for (k, o) in ops.iter().enumerate() {
        for (e, edge) in o.solid.edges() {
            let mut pts = splits.remove(&(k, e)).unwrap_or_default();
            let (s, en) = (vid[k][&edge.start], vid[k][&edge.end]);
            pts.retain(|&(t, id)| id != s && id != en && t > edge.t_start && t < edge.t_end);
            pts.sort_by(|x, y| x.0.total_cmp(&y.0));
            pts.dedup_by(|x, y| x.1 == y.1);
            let mut stops = vec![(edge.t_start, s)];
            stops.extend(pts);
            stops.push((edge.t_end, en));
            let mut list = Vec::new();
            for w in stops.windows(2) {
                if w[0].1 == w[1].1 && stops.len() > 2 {
                    continue;
                }
                list.push(table.add(Piece {
                    curve: edge.curve.clone(),
                    t0: w[0].0,
                    t1: w[1].0,
                    a: w[0].1,
                    b: w[1].1,
                    pa: pool.pts[w[0].1],
                    pb: pool.pts[w[1].1],
                    tol: edge.tolerance.max(tol),
                }));
            }
            edge_pieces.insert((k, e), list);
        }
    }
    let mut cuts: [Vec<Cuts>; 2] = [
        (0..ops[0].faces.len()).map(|_| Cuts::default()).collect(),
        (0..ops[1].faces.len()).map(|_| Cuts::default()).collect(),
    ];
    for (i, j, p) in ssi_pieces {
        let (id, _) = table.add(p);
        cuts[0][i].0.push(id);
        cuts[1][j].0.push(id);
    }
    // Boundary half-edges of every face.
    let boundary = |k: usize, f: &FaceData| -> Vec<He> {
        let mut out = Vec::new();
        for lp in &f.loops {
            for &(e, fwd) in lp {
                let ps = &edge_pieces[&(k, e)];
                if fwd {
                    out.extend(ps.iter().map(|&(id, same)| (id, same)));
                } else {
                    out.extend(ps.iter().rev().map(|&(id, same)| (id, !same)));
                }
            }
        }
        out
    };
    for &(i, j) in &co_surface {
        let fa = &ops[0].faces[i];
        let fb = &ops[1].faces[j];
        for (id, _) in boundary(1, fb) {
            if fa.contains(a, &table.list[id].mid(), on_tol) {
                cuts[0][i].0.push(id);
            }
        }
        for (id, _) in boundary(0, fa) {
            if fb.contains(b, &table.list[id].mid(), on_tol) {
                cuts[1][j].0.push(id);
            }
        }
    }

    // 4. Split, classify, select.
    let meshes = [classification_mesh(a)?, classification_mesh(b)?];
    let mut kept: Vec<Kept> = Vec::new();
    for k in 0..2 {
        let is_a = k == 0;
        for (fi, f) in ops[k].faces.iter().enumerate() {
            let bnd = boundary(k, f);
            let mut hes = bnd.clone();
            let mut seen: std::collections::HashSet<usize> = bnd.iter().map(|h| h.0).collect();
            for &c in &cuts[k][fi].0 {
                if seen.insert(c) {
                    hes.push((c, true));
                    hes.push((c, false));
                }
            }
            let sheet = graph::Sheet {
                surface: &f.surface,
                same_sense: f.same_sense,
                center: f.center,
            };
            let regions = graph::regions(&sheet, &hes, &table.list, &pool, tol)?;
            for r in regions {
                let class = classify(
                    &r.point,
                    &f.surface,
                    f.same_sense,
                    &ops[1 - k],
                    &meshes[1 - k],
                    tol,
                    on_tol,
                );
                let (keep, flip) = select(op, is_a, class);
                if !keep {
                    continue;
                }
                let mut cell = Kept {
                    surface: f.surface.clone(),
                    same_sense: f.same_sense,
                    cycles: r.cycles,
                    center: f.center,
                    orig: f.orig.clone(),
                };
                if flip {
                    cell.same_sense = !cell.same_sense;
                    for c in &mut cell.cycles {
                        c.reverse();
                        for h in c.iter_mut() {
                            h.1 = !h.1;
                        }
                    }
                }
                kept.push(cell);
            }
        }
    }

    // 5. Build.
    build::assemble(kept, &mut table.list, &pool, tol)
}

/// Split a curve at the pool points on it (within `bb`), adding end points for open
/// curves and a start point for closed ones without any.
fn split_curve(
    curve: &EdgeCurve,
    range: Interval,
    ctol: f64,
    bb: &Aabb3,
    pool: &mut Pool,
    tol: f64,
) -> Vec<Piece> {
    let near = bb.expanded(10.0 * tol.max(ctol));
    let on = 10.0 * tol.max(ctol);
    let mut pts: Vec<(f64, usize)> = Vec::new();
    for (id, p) in pool.pts.iter().enumerate() {
        if !near.contains(p) {
            continue;
        }
        let pr = curve.curve().closest_point(p, range);
        if pr.distance <= on {
            pts.push((pr.t, id));
        }
    }
    let periodic = curve.is_periodic() && range.length() >= std::f64::consts::TAU - 1e-12;
    let closed_nurbs = matches!(curve, EdgeCurve::Nurbs(_))
        && (curve.point_at(range.min) - curve.point_at(range.max)).norm() <= tol;
    let mut out = Vec::new();
    let make = |t0: f64, t1: f64, a: usize, b: usize, pool: &Pool| Piece {
        curve: curve.clone(),
        t0,
        t1,
        a,
        b,
        pa: pool.pts[a],
        pb: pool.pts[b],
        tol: ctol.max(tol),
    };
    if periodic {
        // Parameters relative to the first point, one turn.
        pts.sort_by(|x, y| x.0.total_cmp(&y.0));
        pts.dedup_by(|x, y| x.1 == y.1);
        if pts.is_empty() {
            let id = pool.add(curve.point_at(range.min));
            pts.push((range.min, id));
        }
        let n = pts.len();
        for i in 0..n {
            let (t0, a) = pts[i];
            let (mut t1, b) = if i + 1 < n {
                pts[i + 1]
            } else {
                (pts[0].0 + std::f64::consts::TAU, pts[0].1)
            };
            if t1 <= t0 {
                t1 += std::f64::consts::TAU;
            }
            out.push(make(t0, t1, a, b, pool));
        }
        return out;
    }
    let start = pool.add(curve.point_at(range.min));
    let end = if closed_nurbs {
        start
    } else {
        pool.add(curve.point_at(range.max))
    };
    pts.retain(|&(t, id)| id != start && id != end && t > range.min && t < range.max);
    pts.sort_by(|x, y| x.0.total_cmp(&y.0));
    pts.dedup_by(|x, y| x.1 == y.1);
    let mut stops = vec![(range.min, start)];
    stops.extend(pts);
    stops.push((range.max, end));
    for w in stops.windows(2) {
        if w[1].0 > w[0].0 {
            out.push(make(w[0].0, w[1].0, w[0].1, w[1].1, pool));
        }
    }
    out
}

/// Trace the intersection of two faces' surfaces numerically and fit each branch with a
/// cubic NURBS curve; returns the curves with their fit tolerance.
fn marched(
    f: &FaceData,
    g: &FaceData,
    bb: &Aabb3,
    pool: &Pool,
    tol: f64,
) -> Result<Vec<(EdgeCurve, Interval, f64)>, KernelError> {
    let domain = |fd: &FaceData| {
        let mut lo = c360_core_math::Point2::new(f64::INFINITY, f64::INFINITY);
        let mut hi = -lo;
        for q in fd.polys.iter().flatten() {
            lo = lo.inf(q);
            hi = hi.sup(q);
        }
        let m = 1e-6 * (hi - lo).norm().max(1.0);
        c360_geometry::SurfaceDomain::new(
            Interval::new(lo.x - m, hi.x + m),
            Interval::new(lo.y - m, hi.y + m),
        )
    };
    let seeds: Vec<Point3> = pool
        .pts
        .iter()
        .filter(|p| {
            bb.contains(p)
                && f.surface.implicit(p).abs() <= 10.0 * tol
                && g.surface.implicit(p).abs() <= 10.0 * tol
        })
        .copied()
        .collect();
    let size = bb.diagonal().max(1e-3);
    let opts = MarchOptions {
        chord: (size * 1e-6).max(tol),
        max_angle: 0.05,
        max_step: size / 20.0,
        grid: 32,
        max_points: 20_000,
    };
    let branches = surface_surface(
        &f.surface,
        domain(f),
        &g.surface,
        domain(g),
        &seeds,
        &opts,
        &Tolerance::with_linear(tol),
    );
    let mut out = Vec::new();
    for br in branches {
        if br.points.len() < 2 {
            continue;
        }
        let fit = br.fit().map_err(|e| KernelError::Failed {
            op: "boolean",
            stage: "intersect",
            reason: format!("could not fit an intersection curve: {e}"),
            at: br.points.first().map(|p| p.point),
        })?;
        let curve = fit.curve;
        // Measure how far the fit strays from both surfaces between the traced points.
        let d = curve.param_range();
        let err = d
            .samples(4 * br.points.len())
            .map(|t| {
                let p = c360_geometry::Curve3::point_at(&curve, t);
                f.surface
                    .implicit(&p)
                    .abs()
                    .max(g.surface.implicit(&p).abs())
            })
            .fold(0.0, f64::max);
        out.push((
            EdgeCurve::Nurbs(std::sync::Arc::new(curve)),
            d,
            err.max(tol),
        ));
    }
    Ok(out)
}
