//! Building a solid from faces described by exact boundary pieces.
//!
//! Local operations (fillet, chamfer, shell, draft) know the topology of their result:
//! which surface each face lies on and which curves bound it. [`Rebuild`] collects that
//! description — points welded in a [`Pool`], curve [`Piece`]s between them, and faces
//! as cycles of directed pieces — and hands it to the curved boolean's assembler, which
//! fits p-curves, groups faces into shells and lumps and emits a [`Solid`].
//!
//! The module also holds the geometric helpers those operations share: the intersection
//! curve of two surfaces through known points, where a curve pierces a surface, and
//! solving for the point where several surfaces meet.

// `FaceSurface` is `Copy` today; the code clones it so that it keeps compiling when a
// NURBS variant makes it a heap type.
#![allow(clippy::clone_on_copy)]

use std::collections::HashMap;
use std::f64::consts::TAU;

use c360_core_math::{Aabb3, Interval, Matrix3, Point2, Point3, Tolerance, Vector3};
use c360_geometry::intersect::{MarchOptions, curve_surface, surface_surface};
use c360_geometry::{Surface, SurfaceDomain};
use c360_topology::geom::{EdgeCurve, FaceSurface};
use c360_topology::{EntityRef, FaceId, Solid};

use crate::boolean::Pool;
use crate::boolean::curved::build::{assemble, history};
use crate::boolean::curved::face::near_copy;
use crate::boolean::curved::ssi::{self, Ssi};
use crate::boolean::curved::{He, Kept, Piece};
use crate::{InputRef, KernelError, Origin, ShapeHistory};

/// A failure while building the result of `op`.
pub(crate) fn failed(
    op: &'static str,
    reason: impl Into<String>,
    at: Option<Point3>,
) -> KernelError {
    KernelError::Failed {
        op,
        stage: "build",
        reason: reason.into(),
        at,
    }
}

/// The description of a solid under construction.
pub(crate) struct Rebuild {
    pub pool: Pool,
    pub pieces: Vec<Piece>,
    pub faces: Vec<Kept>,
    pub tol: f64,
    op: &'static str,
}

impl Rebuild {
    /// An empty description; `op` names the operation in errors.
    pub fn new(op: &'static str, tol: f64) -> Self {
        Self {
            pool: Pool::new(10.0 * tol),
            pieces: Vec::new(),
            faces: Vec::new(),
            tol,
            op,
        }
    }

    pub fn fail(&self, reason: impl Into<String>, at: Option<Point3>) -> KernelError {
        failed(self.op, reason, at)
    }

    /// The pool id of `p`.
    pub fn point(&mut self, p: Point3) -> usize {
        self.pool.add(p)
    }

    /// A piece of `curve` over `[t0, t1]` (increasing) from pool point `a` to `b`.
    pub fn piece_params(
        &mut self,
        curve: EdgeCurve,
        t0: f64,
        t1: f64,
        a: usize,
        b: usize,
    ) -> usize {
        let (pa, pb) = (self.pool.pts[a], self.pool.pts[b]);
        let dev = (curve.point_at(t0) - pa)
            .norm()
            .max((curve.point_at(t1) - pb).norm());
        self.pieces.push(Piece {
            curve,
            t0,
            t1,
            a,
            b,
            pa,
            pb,
            tol: self.tol.max(dev),
        });
        self.pieces.len() - 1
    }

    /// A piece of `curve` from pool point `a` to `b`, as a half-edge running from `a` to
    /// `b`. On a periodic curve the arc through `via` is taken (the shorter one without
    /// it); `a == b` on a periodic curve is the full period.
    pub fn piece(
        &mut self,
        curve: EdgeCurve,
        a: usize,
        b: usize,
        via: Option<Point3>,
    ) -> Result<He, KernelError> {
        let (pa, pb) = (self.pool.pts[a], self.pool.pts[b]);
        let c = curve.curve();
        if curve.is_periodic() {
            let full = Interval::new(0.0, TAU);
            let ta = c.closest_point(&pa, full).t;
            if a == b {
                return Ok((self.piece_params(curve, ta, ta + TAU, a, a), true));
            }
            let tb = c.closest_point(&pb, full).t;
            let fwd_len = (tb - ta).rem_euclid(TAU);
            let forward = match via {
                Some(v) => {
                    let tv = c.closest_point(&v, full).t;
                    (tv - ta).rem_euclid(TAU) < fwd_len
                }
                None => fwd_len <= std::f64::consts::PI,
            };
            if forward {
                Ok((self.piece_params(curve, ta, ta + fwd_len, a, b), true))
            } else {
                let len = (ta - tb).rem_euclid(TAU);
                Ok((self.piece_params(curve, tb, tb + len, b, a), false))
            }
        } else {
            if a == b {
                return Err(self.fail("an edge of zero length", Some(pa)));
            }
            let dom = c.domain();
            let range = if dom.min.is_finite() && dom.max.is_finite() {
                dom
            } else {
                Interval::new(-1e12, 1e12)
            };
            let ta = c.closest_point(&pa, range).t;
            let tb = c.closest_point(&pb, range).t;
            if (ta - tb).abs() <= 1e-15 {
                return Err(self.fail("an edge of zero length", Some(pa)));
            }
            if ta < tb {
                Ok((self.piece_params(curve, ta, tb, a, b), true))
            } else {
                Ok((self.piece_params(curve, tb, ta, b, a), false))
            }
        }
    }

    /// Add a face bounded by `cycles` (outer first), with the inputs it came from.
    pub fn face(
        &mut self,
        surface: FaceSurface,
        same_sense: bool,
        cycles: Vec<Vec<He>>,
        orig: Vec<InputRef>,
    ) {
        let center = self.center(&surface, &cycles);
        self.faces.push(Kept {
            surface,
            same_sense,
            cycles,
            center,
            orig,
        });
    }

    /// Add every face of `solid`, turned inside out if `reversed`; `orig` gives each face's
    /// inputs.
    pub fn add_solid(
        &mut self,
        solid: &Solid,
        reversed: bool,
        orig: &dyn Fn(FaceId) -> Vec<InputRef>,
    ) -> Result<(), KernelError> {
        let mut vid = HashMap::new();
        for (v, vert) in solid.vertices() {
            vid.insert(v, self.point(vert.point));
        }
        let mut eid = HashMap::new();
        for (e, edge) in solid.edges() {
            let id = self.piece_params(
                edge.curve.clone(),
                edge.t_start,
                edge.t_end,
                vid[&edge.start],
                vid[&edge.end],
            );
            eid.insert(e, id);
        }
        for (f, face) in solid.faces() {
            let mut cycles = Vec::new();
            for &l in &face.loops {
                if solid.loop_(l).first.is_none() {
                    return Err(KernelError::Unsupported("faces bounded by a single vertex"));
                }
                let mut c: Vec<He> = solid
                    .loop_coedges(l)
                    .into_iter()
                    .map(|c| {
                        let co = solid.coedge(c);
                        (eid[&co.edge], co.forward != reversed)
                    })
                    .collect();
                if reversed {
                    c.reverse();
                }
                cycles.push(c);
            }
            let surface = solid
                .face_surface(f)
                .ok_or_else(|| KernelError::InvalidInput(format!("{f:?} has no surface")))?;
            self.face(surface, face.same_sense != reversed, cycles, orig(f));
        }
        Ok(())
    }

    /// The middle of a face's outline in parameter space.
    fn center(&self, surface: &FaceSurface, cycles: &[Vec<He>]) -> Point2 {
        let mut lo = Point2::new(f64::INFINITY, f64::INFINITY);
        let mut hi = -lo;
        let mut last: Option<Point2> = None;
        for &(id, fwd) in cycles.iter().flatten() {
            for p in self.pieces[id].sample(fwd) {
                let raw = surface.param_of(&p);
                let uv = match last {
                    Some(r) => near_copy(raw, r, surface),
                    None => raw,
                };
                lo = lo.inf(&uv);
                hi = hi.sup(&uv);
                last = Some(uv);
            }
        }
        if lo.x.is_finite() {
            Point2::from((lo.coords + hi.coords) / 2.0)
        } else {
            Point2::origin()
        }
    }

    /// Assemble the faces into a validated solid, with the inputs of each face.
    pub fn finish(
        mut self,
        tol: &Tolerance,
    ) -> Result<(Solid, HashMap<FaceId, Vec<InputRef>>), KernelError> {
        let faces = std::mem::take(&mut self.faces);
        let r = assemble(faces, &mut self.pieces, &self.pool, self.tol)?;
        let mut issues = r.solid.check();
        if issues.is_empty() {
            issues = r.solid.check_geometry(tol);
        }
        if !issues.is_empty() {
            return Err(KernelError::InvalidResult(issues));
        }
        Ok((r.solid, r.origins))
    }
}

/// Shape history of a rebuilt solid: faces from their recorded inputs, edges and
/// vertices matched geometrically against `input`. A face recorded against an input
/// *edge* (a fillet face) or vertex is reported as generated from it.
pub(crate) fn rebuild_history(
    solid: &Solid,
    origins: &HashMap<FaceId, Vec<InputRef>>,
    input: &Solid,
    tol: f64,
) -> ShapeHistory {
    let mut h = history(solid, origins, &[input], tol);
    let (keep, generated): (Vec<_>, Vec<_>) = h.modified.into_iter().partition(|(i, o)| {
        !(matches!(o, EntityRef::Face(_)) && !matches!(i.entity, EntityRef::Face(_)))
    });
    h.modified = keep;
    for (i, o) in generated {
        h.generated.push((Origin::Input(i), o));
    }
    // An input edge or vertex that produced a face is not deleted.
    h.deleted
        .retain(|d| !h.generated.iter().any(|(o, _)| *o == Origin::Input(*d)));
    h
}

/// The gradient of a surface's implicit function at `p` (unit on the surface).
fn gradient(s: &FaceSurface, p: &Point3) -> Vector3 {
    let h = 1e-6 * (1.0 + p.coords.norm());
    let d = |v: Vector3| (s.implicit(&(p + v * h)) - s.implicit(&(p - v * h))) / (2.0 * h);
    Vector3::new(d(Vector3::x()), d(Vector3::y()), d(Vector3::z()))
}

/// The point nearest `start` lying on every surface (and plane `extra`, given as point
/// and unit normal), by damped Gauss–Newton with minimum-norm steps, so that when the
/// surfaces leave a direction free the point does not move along it.
pub(crate) fn meet_surfaces(
    surfaces: &[&FaceSurface],
    extra: &[(Point3, Vector3)],
    start: Point3,
    tol: f64,
) -> Option<Point3> {
    let mut p = start;
    let scale = 1.0 + start.coords.norm();
    for _ in 0..100 {
        let mut rows: Vec<(Vector3, f64)> = surfaces
            .iter()
            .map(|s| (gradient(s, &p), s.implicit(&p)))
            .collect();
        rows.extend(extra.iter().map(|(o, n)| (*n, n.dot(&(p - o)))));
        let worst = rows.iter().map(|r| r.1.abs()).fold(0.0, f64::max);
        if worst <= 1e-12 * scale {
            return Some(p);
        }
        // δ = −Jᵀ (J Jᵀ + μ)⁻¹ r, computed as (JᵀJ + μ)⁻¹ Jᵀ r, which is the same.
        let mut jtj = Matrix3::zeros();
        let mut jtr = Vector3::zeros();
        for (g, r) in &rows {
            jtj += g * g.transpose();
            jtr += g * *r;
        }
        let mu = 1e-12 * (1.0 + jtj.trace());
        let step = (jtj + Matrix3::identity() * mu).try_inverse()? * jtr;
        p -= step;
        if !p.coords.norm().is_finite() {
            return None;
        }
    }
    let worst = surfaces
        .iter()
        .map(|s| s.implicit(&p).abs())
        .chain(extra.iter().map(|(o, n)| n.dot(&(p - o)).abs()))
        .fold(0.0, f64::max);
    (worst <= tol).then_some(p)
}

/// Whether the curve between parameters `t0` and `t1` lies on `s` within `tol`.
pub(crate) fn curve_on_surface(c: &EdgeCurve, t0: f64, t1: f64, s: &FaceSurface, tol: f64) -> bool {
    (0..=8).all(|i| {
        let t = t0 + (t1 - t0) * i as f64 / 8.0;
        s.implicit(&c.point_at(t)).abs() <= tol
    })
}

/// Where `curve` meets surface `s`, nearest `near`, searching parameters in `range`.
pub(crate) fn pierce(
    curve: &EdgeCurve,
    range: Interval,
    s: &FaceSurface,
    near: &Point3,
    tol: f64,
) -> Option<Point3> {
    let big = 1e6;
    let domain = match s {
        FaceSurface::Plane(_) => {
            SurfaceDomain::new(Interval::new(-big, big), Interval::new(-big, big))
        }
        _ => SurfaceDomain::new(Interval::new(0.0, TAU), Interval::new(-big, big)),
    };
    let domain = match s {
        FaceSurface::Sphere(_) => SurfaceDomain::new(
            Interval::new(0.0, TAU),
            Interval::new(-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2),
        ),
        FaceSurface::Torus(_) => {
            SurfaceDomain::new(Interval::new(0.0, TAU), Interval::new(0.0, TAU))
        }
        _ => domain,
    };
    // Bisect sign changes of the implicit function along the curve first: exact and
    // cheap for the analytic surfaces faces carry.
    let n = 512;
    let f = |t: f64| s.implicit(&curve.point_at(t));
    let mut best: Option<Point3> = None;
    let consider = |p: Point3, best: &mut Option<Point3>| {
        if best.is_none_or(|b| (p - near).norm() < (b - near).norm()) {
            *best = Some(p);
        }
    };
    let mut prev = (range.min, f(range.min));
    for i in 1..=n {
        let t = range.min + (range.max - range.min) * i as f64 / n as f64;
        let ft = f(t);
        if prev.1 == 0.0 {
            consider(curve.point_at(prev.0), &mut best);
        } else if ft != 0.0 && (ft > 0.0) != (prev.1 > 0.0) {
            let (mut lo, mut hi, mut flo) = (prev.0, t, prev.1);
            for _ in 0..200 {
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
            consider(curve.point_at(0.5 * (lo + hi)), &mut best);
        }
        prev = (t, ft);
    }
    if prev.1 == 0.0 {
        consider(curve.point_at(prev.0), &mut best);
    }
    if best.is_none() {
        // A tangential touch: fall back to the general solver.
        for hit in curve_surface(
            curve.curve(),
            range,
            s,
            domain,
            &Tolerance::with_linear(tol),
        ) {
            consider(hit.point, &mut best);
        }
    }
    best
}

/// The curve where surfaces `a` and `b` meet that passes through `pa` and `pb` (equal
/// for a closed curve), near `box_`. Closed forms first, then marching.
pub(crate) fn meeting_curve(
    a: &FaceSurface,
    b: &FaceSurface,
    pa: &Point3,
    pb: &Point3,
    via: Option<&Point3>,
    box_: &Aabb3,
    tol: f64,
) -> Option<EdgeCurve> {
    let on = |c: &EdgeCurve, p: &Point3| {
        let dom = c.curve().domain();
        let range = if dom.min.is_finite() && dom.max.is_finite() {
            dom
        } else {
            Interval::new(-1e12, 1e12)
        };
        c.curve().closest_point(p, range).distance
    };
    let accept = 100.0 * tol;
    let mut bb = *box_;
    bb.include(pa);
    bb.include(pb);
    let bb = bb.expanded(bb.diagonal().max(1.0) * 0.1);
    if let Some(Ssi::Curves(cs)) = ssi::analytic(a, b, &bb, tol) {
        let best = cs
            .into_iter()
            .map(|c| {
                let d = on(&c.curve, pa)
                    .max(on(&c.curve, pb))
                    .max(via.map_or(0.0, |v| on(&c.curve, v)));
                (d, c.curve)
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((d, c)) = best
            && d <= accept
        {
            return Some(c);
        }
    }
    // March.
    let size = bb.diagonal().max(1e-3);
    let opts = MarchOptions {
        chord: (size * 1e-6).max(tol),
        max_angle: 0.05,
        max_step: size / 20.0,
        grid: 16,
        max_points: 20_000,
    };
    let dom = |s: &FaceSurface| {
        // Parameter box of the region around the points.
        let mut lo = Point2::new(f64::INFINITY, f64::INFINITY);
        let mut hi = -lo;
        let mut reference: Option<Point2> = None;
        let corners = [bb.min, bb.max];
        let mut pts: Vec<Point3> = vec![*pa, *pb];
        pts.extend(via.copied());
        for i in 0..8 {
            pts.push(Point3::new(
                corners[i & 1].x,
                corners[(i >> 1) & 1].y,
                corners[(i >> 2) & 1].z,
            ));
        }
        for p in &pts {
            let raw = s.param_of(p);
            let uv = match reference {
                Some(r) => near_copy(raw, r, s),
                None => raw,
            };
            reference.get_or_insert(uv);
            lo = lo.inf(&uv);
            hi = hi.sup(&uv);
        }
        let m = 0.05 * (hi - lo).norm().max(1e-3);
        let (pu, pv) = crate::boolean::curved::face::periods(s);
        let iv = |l: f64, h: f64, p: Option<f64>| match p {
            Some(per) if h - l + 2.0 * m >= per => Interval::new(l, l + per),
            _ => Interval::new(l - m, h + m),
        };
        SurfaceDomain::new(iv(lo.x, hi.x, pu), iv(lo.y, hi.y, pv))
    };
    let mut seeds = vec![*pa, *pb];
    seeds.extend(via.copied());
    let branches = surface_surface(
        a,
        dom(a),
        b,
        dom(b),
        &seeds,
        &opts,
        &Tolerance::with_linear(tol),
    );
    let mut best: Option<(f64, EdgeCurve)> = None;
    for br in branches {
        if br.points.len() < 2 {
            continue;
        }
        let Ok(fit) = br.fit() else { continue };
        let c = EdgeCurve::Nurbs(std::sync::Arc::new(fit.curve));
        let d = on(&c, pa).max(on(&c, pb));
        if best.as_ref().is_none_or(|(e, _)| d < *e) {
            best = Some((d, c));
        }
    }
    best.and_then(|(d, c)| (d <= accept).then_some(c))
}

/// Whether two unit normals are parallel (either way) within an angle tolerance.
pub(crate) fn parallel(a: &Vector3, b: &Vector3) -> bool {
    a.cross(b).norm() <= 1e-9
}

/// A unit vector perpendicular to `v`.
pub(crate) fn perpendicular(v: &Vector3) -> Vector3 {
    let t = if v.x.abs() < 0.9 {
        Vector3::x()
    } else {
        Vector3::y()
    };
    (t - v * v.dot(&t)).normalize()
}

/// The surface's domain trait object, for the geometry crate's solvers.
#[allow(dead_code)]
pub(crate) fn as_surface(s: &FaceSurface) -> &dyn Surface {
    s
}
