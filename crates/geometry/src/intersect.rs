//! Intersections between curves and surfaces.
//!
//! These are the general numeric algorithms; they work on any [`Curve3`], [`Curve2`] and
//! [`Surface`] (analytic or NURBS) through the traits alone. Callers that know both
//! operands are analytic (a line and a plane) can use closed forms instead and fall back
//! to these.
//!
//! - [`curve_surface`]: points where a curve pierces or touches a surface.
//! - [`curve_curve3`] and [`curve_curve2`]: points where two curves meet.
//! - [`surface_surface`]: branches of the intersection curve of two surfaces, traced by
//!   marching, each a polyline of points lying on both surfaces with their parameters on
//!   each; [`SsiBranch::fit`] turns a branch into a NURBS curve and two p-curves.
//!
//! # Method
//!
//! Every routine samples the operands to find seeds, then polishes each seed with a
//! damped Gauss–Newton (Levenberg–Marquardt) iteration on the coincidence equations, and
//! accepts a solution only if the operands meet within `tol.linear`. Damping makes the
//! iteration converge (slowly) at tangencies, where plain Newton fails. Features smaller
//! than the sampling (a tiny loop between two samples) can be missed; [`MarchOptions`]
//! and the operands' `sample_hint`s control the resolution.

use c360_core_math::nalgebra::{DMatrix, DVector, SVector};
use c360_core_math::{Interval, Point2, Point3, Tolerance, Vector2, Vector3};

use crate::numeric::{finite_range, wrap};
use crate::{Curve2, Curve3, GeometryError, NurbsCurve2, NurbsCurve3, Surface, SurfaceDomain};

/// Hits closer than this many linear tolerances are reported once.
const DUPLICATE: f64 = 10.0;

/// A point where a curve meets a surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveSurfaceHit {
    /// Curve parameter.
    pub t: f64,
    /// Surface parameters.
    pub uv: Point2,
    /// The point (on the curve).
    pub point: Point3,
}

/// A point where two 3D curves meet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveCurveHit3 {
    /// Parameter on the first curve.
    pub t1: f64,
    /// Parameter on the second curve.
    pub t2: f64,
    /// The point (on the first curve).
    pub point: Point3,
}

/// A point where two 2D curves meet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveCurveHit2 {
    /// Parameter on the first curve.
    pub t1: f64,
    /// Parameter on the second curve.
    pub t2: f64,
    /// The point (on the first curve).
    pub point: Point2,
}

/// Solve `F(x) = 0` in the least-squares sense with Levenberg–Marquardt, starting at
/// `x`. `f` returns the residual and the Jacobian (rows = equations). `project` maps an
/// iterate back into the admissible set (clamping or wrapping parameters). Returns the
/// best iterate and its residual norm.
fn levenberg_marquardt(
    mut x: DVector<f64>,
    f: impl Fn(&DVector<f64>) -> (DVector<f64>, DMatrix<f64>),
    project: impl Fn(&mut DVector<f64>),
    iterations: usize,
) -> (DVector<f64>, f64) {
    let n = x.len();
    let (mut r, mut j) = f(&x);
    let mut cost = r.norm_squared();
    let mut lambda = 1e-6;
    for _ in 0..iterations {
        if cost < 1e-30 {
            break;
        }
        let jt = j.transpose();
        let g = &jt * &r;
        let jtj = &jt * &j;
        let mut improved = false;
        for _ in 0..12 {
            let mut a = jtj.clone();
            let scale = (0..n).map(|i| jtj[(i, i)]).fold(0.0, f64::max).max(1e-300);
            for i in 0..n {
                a[(i, i)] += lambda * jtj[(i, i)].max(1e-12 * scale);
            }
            let Some(step) = a.lu().solve(&(-&g)) else {
                lambda *= 10.0;
                continue;
            };
            let mut cand = &x + &step;
            project(&mut cand);
            let (rc, jc) = f(&cand);
            let c = rc.norm_squared();
            if c < cost {
                let moved = (&cand - &x).norm();
                x = cand;
                r = rc;
                j = jc;
                cost = c;
                lambda = (lambda * 0.2).max(1e-12);
                improved = true;
                if moved <= 1e-15 * (1.0 + x.norm()) {
                    return (x, cost.sqrt());
                }
                break;
            }
            lambda *= 10.0;
        }
        if !improved {
            break;
        }
    }
    (x, cost.sqrt())
}

/// Place a parameter into a range: wrap for periodic directions, clamp otherwise.
fn place(x: f64, range: Interval, period: Option<f64>) -> f64 {
    match period {
        Some(p) if range.length() >= p - 1e-12 => wrap(x, range.min, p),
        _ => range.clamp(x),
    }
}

/// Whether `x` is in `range`, modulo `period` for periodic directions.
fn in_range(x: f64, range: Interval, period: Option<f64>, eps: f64) -> bool {
    match period {
        Some(p) if range.length() >= p - 1e-12 => true,
        Some(p) => {
            let w = wrap(x, range.min - eps, p);
            w <= range.max + eps
        }
        None => range.contains_with(x, eps),
    }
}

/// Points where `curve` (restricted to `range`) meets `surface` (restricted to `domain`).
///
/// Returns the hits sorted by curve parameter, each within `tol.linear` of both
/// operands. Where the curve runs along the surface for a stretch (an overlap), the
/// result is a set of points on that stretch rather than the stretch itself; callers that
/// care test for overlap separately (for example by sampling the curve's distance to the
/// surface).
pub fn curve_surface(
    curve: &dyn Curve3,
    range: Interval,
    surface: &dyn Surface,
    domain: SurfaceDomain,
    tol: &Tolerance,
) -> Vec<CurveSurfaceHit> {
    let range = finite_range(crate::curve::clip_range(
        curve.domain(),
        curve.period(),
        range,
    ));
    if range.is_empty() {
        return Vec::new();
    }
    let dom = crate::surface::clip_domain(surface, domain);
    let dom = SurfaceDomain::new(finite_range(dom.u), finite_range(dom.v));
    let n = (curve.sample_hint() * 4).clamp(32, 1024);
    let ts: Vec<f64> = range.samples(n).collect();
    let pts: Vec<Point3> = ts.iter().map(|&t| curve.point_at(t)).collect();
    let proj: Vec<_> = pts.iter().map(|p| surface.closest_point(p, dom)).collect();
    let (pu, pv) = (surface.period_u(), surface.period_v());
    let mut hits: Vec<CurveSurfaceHit> = Vec::new();
    for i in 0..ts.len() {
        let d = proj[i].distance;
        let left = if i > 0 {
            proj[i - 1].distance
        } else {
            f64::INFINITY
        };
        let right = proj.get(i + 1).map_or(f64::INFINITY, |p| p.distance);
        let seg = [i.checked_sub(1), Some(i + 1)]
            .into_iter()
            .flatten()
            .filter_map(|k| pts.get(k))
            .map(|q| (q - pts[i]).norm())
            .fold(0.0, f64::max);
        if !(d <= left && d <= right && d <= 2.0 * seg + tol.linear) {
            continue;
        }
        let x0 = DVector::from_vec(vec![ts[i], proj[i].u, proj[i].v]);
        let (x, res) = levenberg_marquardt(
            x0,
            |x| {
                let c = curve.eval(x[0]);
                let s = surface.eval(x[1], x[2]);
                let r = c.point - s.point;
                let mut j = DMatrix::zeros(3, 3);
                for k in 0..3 {
                    j[(k, 0)] = c.d1[k];
                    j[(k, 1)] = -s.du[k];
                    j[(k, 2)] = -s.dv[k];
                }
                (DVector::from_column_slice(r.as_slice()), j)
            },
            |x| {
                x[0] = place(x[0], range, curve.period());
                x[1] = place(x[1], dom.u, pu);
                x[2] = place(x[2], dom.v, pv);
            },
            60,
        );
        if res > tol.linear {
            continue;
        }
        let hit = CurveSurfaceHit {
            t: x[0],
            uv: Point2::new(x[1], x[2]),
            point: curve.point_at(x[0]),
        };
        // One geometric point is one hit, whatever parameters the seeds converged to
        // (slow convergence at tangencies, or both ends of a periodic range).
        if hits
            .iter()
            .all(|h| (h.point - hit.point).norm() > DUPLICATE * tol.linear)
        {
            hits.push(hit);
        }
    }
    hits.sort_by(|a, b| a.t.total_cmp(&b.t));
    hits
}

/// Seeds for curve/curve intersection: pairs of sample segments that come within the
/// sampling resolution of each other, with the closest parameters between them.
fn curve_pairs<const D: usize>(
    a: &[(f64, SVector<f64, D>)],
    b: &[(f64, SVector<f64, D>)],
    tol: f64,
) -> Vec<(f64, f64)> {
    let seg_len = |s: &[(f64, SVector<f64, D>)]| {
        s.windows(2)
            .map(|w| (w[1].1 - w[0].1).norm())
            .fold(0.0, f64::max)
    };
    // Chords deviate from the curve by much less than their length for smooth curves; use
    // the longest segment as a generous proximity margin.
    let margin = seg_len(a).max(seg_len(b)) + tol;
    let mut out = Vec::new();
    for wa in a.windows(2) {
        let (lo_a, hi_a) = (wa[0].1.inf(&wa[1].1), wa[0].1.sup(&wa[1].1));
        for wb in b.windows(2) {
            let (lo_b, hi_b) = (wb[0].1.inf(&wb[1].1), wb[0].1.sup(&wb[1].1));
            if (0..D).any(|k| lo_a[k] > hi_b[k] + margin || lo_b[k] > hi_a[k] + margin) {
                continue;
            }
            let (s, t) = segment_closest(&wa[0].1, &wa[1].1, &wb[0].1, &wb[1].1);
            out.push((
                wa[0].0 + s * (wa[1].0 - wa[0].0),
                wb[0].0 + t * (wb[1].0 - wb[0].0),
            ));
        }
    }
    out
}

/// Parameters `(s, t) ∈ [0, 1]²` of the closest points of segments `p0p1` and `q0q1`.
fn segment_closest<const D: usize>(
    p0: &SVector<f64, D>,
    p1: &SVector<f64, D>,
    q0: &SVector<f64, D>,
    q1: &SVector<f64, D>,
) -> (f64, f64) {
    let d1 = p1 - p0;
    let d2 = q1 - q0;
    let r = p0 - q0;
    let (a, e, f) = (d1.dot(&d1), d2.dot(&d2), d2.dot(&r));
    if a <= 1e-300 && e <= 1e-300 {
        return (0.0, 0.0);
    }
    if a <= 1e-300 {
        return (0.0, (f / e).clamp(0.0, 1.0));
    }
    let c = d1.dot(&r);
    if e <= 1e-300 {
        return ((-c / a).clamp(0.0, 1.0), 0.0);
    }
    let b = d1.dot(&d2);
    let den = a * e - b * b;
    let mut s = if den > 1e-300 {
        ((b * f - c * e) / den).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut t = (b * s + f) / e;
    if t < 0.0 {
        t = 0.0;
        s = (-c / a).clamp(0.0, 1.0);
    } else if t > 1.0 {
        t = 1.0;
        s = ((b - c) / a).clamp(0.0, 1.0);
    }
    (s, t)
}

/// Shared implementation of curve/curve intersection in `D` dimensions.
#[allow(clippy::too_many_arguments)]
fn curve_curve<const D: usize>(
    ea: impl Fn(f64) -> [SVector<f64, D>; 2],
    ra: Interval,
    na: usize,
    pa: Option<f64>,
    eb: impl Fn(f64) -> [SVector<f64, D>; 2],
    rb: Interval,
    nb: usize,
    pb: Option<f64>,
    tol: &Tolerance,
) -> Vec<(f64, f64, SVector<f64, D>)> {
    if ra.is_empty() || rb.is_empty() {
        return Vec::new();
    }
    let sa: Vec<_> = ra.samples(na).map(|t| (t, ea(t)[0])).collect();
    let sb: Vec<_> = rb.samples(nb).map(|t| (t, eb(t)[0])).collect();
    let mut hits: Vec<(f64, f64, SVector<f64, D>)> = Vec::new();
    for (t1, t2) in curve_pairs(&sa, &sb, tol.linear) {
        let (x, res) = levenberg_marquardt(
            DVector::from_vec(vec![t1, t2]),
            |x| {
                let [ca, da] = ea(x[0]);
                let [cb, db] = eb(x[1]);
                let r = ca - cb;
                let mut j = DMatrix::zeros(D, 2);
                for k in 0..D {
                    j[(k, 0)] = da[k];
                    j[(k, 1)] = -db[k];
                }
                (DVector::from_column_slice(r.as_slice()), j)
            },
            |x| {
                x[0] = place(x[0], ra, pa);
                x[1] = place(x[1], rb, pb);
            },
            60,
        );
        if res > tol.linear {
            continue;
        }
        let p = ea(x[0])[0];
        if hits
            .iter()
            .all(|h| (h.2 - p).norm() > DUPLICATE * tol.linear)
        {
            hits.push((x[0], x[1], p));
        }
    }
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    hits
}

/// Points where two 3D curves, restricted to `ra` and `rb`, meet within `tol.linear`.
/// Sorted by the first curve's parameter. Overlapping stretches yield sample points on
/// the overlap.
pub fn curve_curve3(
    a: &dyn Curve3,
    ra: Interval,
    b: &dyn Curve3,
    rb: Interval,
    tol: &Tolerance,
) -> Vec<CurveCurveHit3> {
    let ra = finite_range(crate::curve::clip_range(a.domain(), a.period(), ra));
    let rb = finite_range(crate::curve::clip_range(b.domain(), b.period(), rb));
    let n = |c: &dyn Curve3| (c.sample_hint() * 4).clamp(32, 1024);
    curve_curve(
        |t| {
            let e = a.eval(t);
            [e.point.coords, e.d1]
        },
        ra,
        n(a),
        a.period(),
        |t| {
            let e = b.eval(t);
            [e.point.coords, e.d1]
        },
        rb,
        n(b),
        b.period(),
        tol,
    )
    .into_iter()
    .map(|(t1, t2, p)| CurveCurveHit3 {
        t1,
        t2,
        point: Point3::from(p),
    })
    .collect()
}

/// Points where two 2D curves, restricted to `ra` and `rb`, meet within `tol.linear`.
pub fn curve_curve2(
    a: &dyn Curve2,
    ra: Interval,
    b: &dyn Curve2,
    rb: Interval,
    tol: &Tolerance,
) -> Vec<CurveCurveHit2> {
    let ra = finite_range(crate::curve::clip_range(a.domain(), a.period(), ra));
    let rb = finite_range(crate::curve::clip_range(b.domain(), b.period(), rb));
    let n = |c: &dyn Curve2| (c.sample_hint() * 4).clamp(32, 1024);
    curve_curve(
        |t| {
            let e = a.eval(t);
            [e.point.coords, e.d1]
        },
        ra,
        n(a),
        a.period(),
        |t| {
            let e = b.eval(t);
            [e.point.coords, e.d1]
        },
        rb,
        n(b),
        b.period(),
        tol,
    )
    .into_iter()
    .map(|(t1, t2, p)| CurveCurveHit2 {
        t1,
        t2,
        point: Point2::from(p),
    })
    .collect()
}

/// A point on the intersection of two surfaces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SsiPoint {
    /// The point in model space.
    pub point: Point3,
    /// Its parameters on the first surface (continuous along the branch, so periodic
    /// directions may run outside the natural domain by whole periods).
    pub uv_a: Point2,
    /// Its parameters on the second surface (likewise continuous).
    pub uv_b: Point2,
}

/// One connected branch of a surface/surface intersection, as a polyline of points on
/// both surfaces.
#[derive(Debug, Clone, PartialEq)]
pub struct SsiBranch {
    /// Points in order along the branch; for a closed branch the first point is not
    /// repeated at the end.
    pub points: Vec<SsiPoint>,
    /// Whether the branch closes on itself.
    pub closed: bool,
    /// Periods of the first surface's parameters, for unwrapping across the closure.
    pub periods_a: (Option<f64>, Option<f64>),
    /// Periods of the second surface's parameters.
    pub periods_b: (Option<f64>, Option<f64>),
}

/// The intersection curve of a branch and its images on both surfaces, sharing one
/// parameterisation.
#[derive(Debug, Clone, PartialEq)]
pub struct SsiCurves {
    /// The curve in model space.
    pub curve: NurbsCurve3,
    /// Its p-curve on the first surface.
    pub pcurve_a: NurbsCurve2,
    /// Its p-curve on the second surface.
    pub pcurve_b: NurbsCurve2,
}

impl SsiBranch {
    /// Cubic interpolants through the branch's points (closing it if closed), all three
    /// parameterised by cumulative chord length from 0.
    pub fn fit(&self) -> Result<SsiCurves, GeometryError> {
        let mut pts = self.points.clone();
        if self.closed {
            pts.push(pts[0]);
            // Keep the p-curves continuous: the closing point gets the same parameter
            // offsets as the last one, i.e. continue the unwrapped parameters.
            let last = pts.len() - 1;
            let prev = pts[last - 1];
            pts[last].uv_a = nearest_copy(pts[last].uv_a, prev.uv_a, self.periods_a);
            pts[last].uv_b = nearest_copy(pts[last].uv_b, prev.uv_b, self.periods_b);
        }
        let mut ts = vec![0.0];
        for w in pts.windows(2) {
            let d = (w[1].point - w[0].point).norm().max(1e-12);
            ts.push(ts[ts.len() - 1] + d);
        }
        let curve = NurbsCurve3::interpolate(
            &pts.iter().map(|p| p.point.coords).collect::<Vec<_>>(),
            3,
            Some(&ts),
        )?;
        let pcurve_a = NurbsCurve2::interpolate(
            &pts.iter().map(|p| p.uv_a.coords).collect::<Vec<_>>(),
            3,
            Some(&ts),
        )?;
        let pcurve_b = NurbsCurve2::interpolate(
            &pts.iter().map(|p| p.uv_b.coords).collect::<Vec<_>>(),
            3,
            Some(&ts),
        )?;
        Ok(SsiCurves {
            curve,
            pcurve_a,
            pcurve_b,
        })
    }
}

/// `uv` shifted by whole periods in each periodic direction to be nearest `reference`.
fn nearest_copy(uv: Point2, reference: Point2, periods: (Option<f64>, Option<f64>)) -> Point2 {
    let shift = |x: f64, r: f64, p: Option<f64>| match p {
        Some(p) => x + ((r - x) / p).round() * p,
        None => x,
    };
    Point2::new(
        shift(uv.x, reference.x, periods.0),
        shift(uv.y, reference.y, periods.1),
    )
}

/// Resolution and step control for [`surface_surface`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarchOptions {
    /// Maximum distance between the true curve and a chord of the traced polyline.
    pub chord: f64,
    /// Maximum turn of the tangent between consecutive points (radians).
    pub max_angle: f64,
    /// Longest step (model units).
    pub max_step: f64,
    /// Seed grid resolution on the first surface (per direction).
    pub grid: usize,
    /// Safety cap on the number of points per branch.
    pub max_points: usize,
}

impl Default for MarchOptions {
    fn default() -> Self {
        Self {
            chord: 1e-4,
            max_angle: 0.1,
            max_step: 1.0,
            grid: 24,
            max_points: 20_000,
        }
    }
}

struct Ssi<'a> {
    a: &'a dyn Surface,
    da: SurfaceDomain,
    b: &'a dyn Surface,
    db: SurfaceDomain,
    tol: Tolerance,
}

impl Ssi<'_> {
    /// Polish `(uv_a, uv_b)` onto the intersection; with `plane`, also onto the plane
    /// through `plane.0` normal to `plane.1`.
    fn refine(
        &self,
        uva: Point2,
        uvb: Point2,
        plane: Option<(Point3, Vector3)>,
    ) -> Option<SsiPoint> {
        let (a, b) = (self.a, self.b);
        let rows = if plane.is_some() { 4 } else { 3 };
        let (x, res) = levenberg_marquardt(
            DVector::from_vec(vec![uva.x, uva.y, uvb.x, uvb.y]),
            |x| {
                let ea = a.eval(x[0], x[1]);
                let eb = b.eval(x[2], x[3]);
                let d = ea.point - eb.point;
                let mut r = DVector::zeros(rows);
                let mut j = DMatrix::zeros(rows, 4);
                for k in 0..3 {
                    r[k] = d[k];
                    j[(k, 0)] = ea.du[k];
                    j[(k, 1)] = ea.dv[k];
                    j[(k, 2)] = -eb.du[k];
                    j[(k, 3)] = -eb.dv[k];
                }
                if let Some((p, n)) = plane {
                    r[3] = (ea.point - p).dot(&n);
                    j[(3, 0)] = ea.du.dot(&n);
                    j[(3, 1)] = ea.dv.dot(&n);
                }
                (r, j)
            },
            |x| {
                // Keep non-periodic parameters inside the (finite) natural domains; leave
                // periodic ones continuous.
                let na = a.domain();
                let nb = b.domain();
                if a.period_u().is_none() {
                    x[0] = finite_range(na.u).clamp(x[0]);
                }
                if a.period_v().is_none() {
                    x[1] = finite_range(na.v).clamp(x[1]);
                }
                if b.period_u().is_none() {
                    x[2] = finite_range(nb.u).clamp(x[2]);
                }
                if b.period_v().is_none() {
                    x[3] = finite_range(nb.v).clamp(x[3]);
                }
            },
            50,
        );
        if res > self.tol.linear {
            return None;
        }
        let pa = a.point_at(x[0], x[1]);
        let pb = b.point_at(x[2], x[3]);
        Some(SsiPoint {
            point: Point3::from((pa.coords + pb.coords) / 2.0),
            uv_a: Point2::new(x[0], x[1]),
            uv_b: Point2::new(x[2], x[3]),
        })
    }

    fn inside(&self, p: &SsiPoint) -> bool {
        let eps = 1e-12;
        in_range(p.uv_a.x, self.da.u, self.a.period_u(), eps)
            && in_range(p.uv_a.y, self.da.v, self.a.period_v(), eps)
            && in_range(p.uv_b.x, self.db.u, self.b.period_u(), eps)
            && in_range(p.uv_b.y, self.db.v, self.b.period_v(), eps)
    }

    /// Whether moving from `from` to `to` made a non-periodic parameter jump (the
    /// solver landed on the far side of a closed but non-periodic surface's seam, such as
    /// a full NURBS revolution). Such a step leaves the parameter domain.
    fn jumped(&self, from: &SsiPoint, to: &SsiPoint) -> bool {
        let check = |s: &dyn Surface, a: Point2, b: Point2| {
            let d = s.domain();
            let far = |x: f64, y: f64, r: Interval, p: Option<f64>| {
                p.is_none() && r.is_finite() && (x - y).abs() > 0.25 * r.length()
            };
            far(a.x, b.x, d.u, s.period_u()) || far(a.y, b.y, d.v, s.period_v())
        };
        check(self.a, from.uv_a, to.uv_a) || check(self.b, from.uv_b, to.uv_b)
    }

    /// The unit tangent of the intersection at `p`, or `None` where the surfaces touch.
    fn tangent(&self, p: &SsiPoint) -> Option<Vector3> {
        let na = self.a.normal_at(p.uv_a.x, p.uv_a.y)?;
        let nb = self.b.normal_at(p.uv_b.x, p.uv_b.y)?;
        let t = na.cross(&nb);
        let n = t.norm();
        (n > 1e-9).then(|| t / n)
    }

    /// First-order prediction of the parameters after moving by `d` in model space.
    fn predict(s: &dyn Surface, uv: Point2, d: &Vector3) -> Point2 {
        let e = s.eval(uv.x, uv.y);
        let m = c360_core_math::Matrix2::new(
            e.du.dot(&e.du),
            e.du.dot(&e.dv),
            e.du.dot(&e.dv),
            e.dv.dot(&e.dv),
        );
        let rhs = Vector2::new(e.du.dot(d), e.dv.dot(d));
        match m.try_inverse() {
            Some(inv) => uv + inv * rhs,
            None => uv,
        }
    }

    /// Trace from `start` in direction `sign` until leaving a domain, closing a loop
    /// (returns `true`), losing the curve, or hitting the point cap.
    fn march(&self, start: SsiPoint, sign: f64, opts: &MarchOptions) -> (Vec<SsiPoint>, bool) {
        let mut out = Vec::new();
        let mut cur = start;
        let Some(mut tan) = self.tangent(&cur).map(|t| t * sign) else {
            return (out, false);
        };
        let mut h = opts.max_step.min(0.05 * self.scale()).max(1e-9);
        let min_h = (opts.chord * 1e-3).max(1e-9);
        let mut travelled = 0.0;
        while out.len() < opts.max_points {
            let mut accepted = None;
            while h >= min_h {
                let target = cur.point + tan * h;
                let pa = Self::predict(self.a, cur.uv_a, &(tan * h));
                let pb = Self::predict(self.b, cur.uv_b, &(tan * h));
                if let Some(next) = self.refine(pa, pb, Some((target, tan))) {
                    let step = (next.point - cur.point).norm();
                    if let Some(nt) = self.tangent(&next) {
                        let nt = if nt.dot(&tan) < 0.0 { -nt } else { nt };
                        let turn = nt.dot(&tan).clamp(-1.0, 1.0).acos();
                        // Chord error of an arc turning by `turn` over `step`.
                        let sag = step * turn / 8.0;
                        if turn <= opts.max_angle && sag <= opts.chord && step <= 1.5 * h {
                            accepted = Some((next, nt, turn));
                            break;
                        }
                    }
                }
                h *= 0.5;
            }
            let Some((next, nt, turn)) = accepted else {
                return (out, false);
            };
            if !self.inside(&next) || self.jumped(&cur, &next) {
                // Bisect for the domain boundary.
                let (mut lo, mut hi) = (0.0, h);
                let mut last_in = cur;
                for _ in 0..40 {
                    let mid = 0.5 * (lo + hi);
                    let pa = Self::predict(self.a, cur.uv_a, &(tan * mid));
                    let pb = Self::predict(self.b, cur.uv_b, &(tan * mid));
                    match self.refine(pa, pb, Some((cur.point + tan * mid, tan))) {
                        Some(p) if self.inside(&p) && !self.jumped(&cur, &p) => {
                            lo = mid;
                            last_in = p;
                        }
                        _ => hi = mid,
                    }
                }
                if (last_in.point - cur.point).norm() > self.tol.linear {
                    out.push(last_in);
                }
                return (out, false);
            }
            let step = (next.point - cur.point).norm();
            travelled += step;
            if travelled > 2.5 * h && (next.point - start.point).norm() < 0.75 * h.max(step) {
                // Back at the start (the next step would overshoot it): closed loop. If the
                // start sits on the other side of a non-periodic seam, end on this side's
                // copy of it instead, so parameters stay continuous.
                if self.jumped(&cur, &start) {
                    let d = start.point - cur.point;
                    let pa = Self::predict(self.a, cur.uv_a, &d);
                    let pb = Self::predict(self.b, cur.uv_b, &d);
                    if let Some(end) = self.refine(pa, pb, Some((start.point, tan))) {
                        if !self.jumped(&cur, &end) {
                            out.push(end);
                        }
                    }
                    return (out, false);
                }
                return (out, true);
            }
            out.push(next);
            cur = next;
            tan = nt;
            h = if turn < 0.5 * opts.max_angle {
                (h * 1.5).min(opts.max_step)
            } else {
                h
            };
        }
        (out, false)
    }

    /// A characteristic size of the problem (diagonal of the domain boxes).
    fn scale(&self) -> f64 {
        let ba = self.a.bounding_box(self.da);
        let bb = self.b.bounding_box(self.db);
        let d = ba.intersection(&bb);
        let s = if d.is_empty() {
            ba.diagonal().min(bb.diagonal())
        } else {
            d.diagonal()
        };
        if s.is_finite() && s > 0.0 { s } else { 1.0 }
    }
}

/// Branches of the intersection of `a` (restricted to `da`) and `b` (restricted to `db`).
///
/// Seeds come from `seeds` (points near the intersection, for example where boundary
/// edges of one face pierce the other surface) and from sign changes of the distance to
/// `b` over a grid on `a`. Each seed is polished and traced in both directions; seeds on
/// an already traced branch are skipped. Domains must be bounded in non-periodic
/// directions.
pub fn surface_surface(
    a: &dyn Surface,
    da: SurfaceDomain,
    b: &dyn Surface,
    db: SurfaceDomain,
    seeds: &[Point3],
    opts: &MarchOptions,
    tol: &Tolerance,
) -> Vec<SsiBranch> {
    let da = crate::surface::clip_domain(a, da);
    let db = crate::surface::clip_domain(b, db);
    let ssi = Ssi {
        a,
        da: SurfaceDomain::new(finite_range(da.u), finite_range(da.v)),
        b,
        db: SurfaceDomain::new(finite_range(db.u), finite_range(db.v)),
        tol: *tol,
    };
    let mut candidates: Vec<SsiPoint> = Vec::new();
    for s in seeds {
        let pa = a.closest_point(s, ssi.da);
        let pb = b.closest_point(s, ssi.db);
        if let Some(p) = ssi.refine(pa.uv(), pb.uv(), None) {
            candidates.push(p);
        }
    }
    // Grid seeds: signed distance to b along grid lines of a.
    let g = opts.grid.max(4);
    let mut grid = vec![vec![(0.0, Point2::origin(), Point2::origin()); g + 1]; g + 1];
    for (i, row) in grid.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            let uv = Point2::new(
                ssi.da.u.lerp(i as f64 / g as f64),
                ssi.da.v.lerp(j as f64 / g as f64),
            );
            let p = a.point_at(uv.x, uv.y);
            let pr = b.closest_point(&p, ssi.db);
            let n = b
                .normal_at(pr.u, pr.v)
                .map_or(Vector3::zeros(), |n| n.into_inner());
            *cell = ((p - pr.point).dot(&n), uv, pr.uv());
        }
    }
    for i in 0..=g {
        for j in 0..=g {
            for (di, dj) in [(1, 0), (0, 1)] {
                let (i2, j2) = (i + di, j + dj);
                if i2 > g || j2 > g {
                    continue;
                }
                let (s1, uv1, w1) = grid[i][j];
                let (s2, uv2, w2) = grid[i2][j2];
                if s1 == 0.0 || (s1 > 0.0) != (s2 > 0.0) {
                    let f = if s1 == s2 { 0.5 } else { s1 / (s1 - s2) };
                    let uv = uv1 + (uv2 - uv1) * f;
                    let w = w1 + (w2 - w1) * f;
                    if let Some(p) = ssi.refine(uv, w, None) {
                        candidates.push(p);
                    }
                }
            }
        }
    }

    let mut branches: Vec<SsiBranch> = Vec::new();
    for seed in candidates {
        if !ssi.inside(&seed) {
            continue;
        }
        let near = |br: &SsiBranch| {
            let mut pts: Vec<SsiPoint> = br.points.clone();
            if br.closed && pts.len() > 1 {
                pts.push(pts[0]);
            }
            pts.windows(2).any(|w| {
                let (s, _) = segment_closest(
                    &w[0].point.coords,
                    &w[1].point.coords,
                    &seed.point.coords,
                    &seed.point.coords,
                );
                let q = w[0].point + (w[1].point - w[0].point) * s;
                (q - seed.point).norm()
                    <= 1e-3 * (w[1].point - w[0].point).norm().max(1e-9) + 10.0 * opts.chord
            }) || br
                .points
                .iter()
                .any(|q| (q.point - seed.point).norm() <= 10.0 * opts.chord)
        };
        if branches.iter().any(near) {
            continue;
        }
        let (fwd, closed) = ssi.march(seed, 1.0, opts);
        let mut points = Vec::new();
        if closed {
            points.push(seed);
            points.extend(fwd);
        } else {
            let (mut back, _) = ssi.march(seed, -1.0, opts);
            back.reverse();
            points.extend(back);
            points.push(seed);
            points.extend(fwd);
        }
        if points.len() >= 2 || closed {
            branches.push(SsiBranch {
                points,
                closed,
                periods_a: (a.period_u(), a.period_v()),
                periods_b: (b.period_u(), b.period_v()),
            });
        }
    }
    branches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_closest_points() {
        let v = |x: f64, y: f64, z: f64| SVector::<f64, 3>::new(x, y, z);
        let (s, t) = segment_closest(
            &v(0., 0., 0.),
            &v(2., 0., 0.),
            &v(1., -1., 1.),
            &v(1., 1., 1.),
        );
        assert!((s - 0.5).abs() < 1e-12 && (t - 0.5).abs() < 1e-12);
        let (s, t) = segment_closest(
            &v(0., 0., 0.),
            &v(1., 0., 0.),
            &v(3., 0., 0.),
            &v(4., 0., 0.),
        );
        assert!((s - 1.0).abs() < 1e-12 && t.abs() < 1e-12);
    }

    #[test]
    fn nearest_copy_unwraps_angles() {
        let tau = std::f64::consts::TAU;
        let p = nearest_copy(
            Point2::new(0.1, 3.0),
            Point2::new(tau - 0.1, 9.0),
            (Some(tau), None),
        );
        assert!((p.x - (tau + 0.1)).abs() < 1e-12);
        assert_eq!(p.y, 3.0);
    }
}
