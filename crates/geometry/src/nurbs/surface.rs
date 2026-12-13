//! Non-uniform rational B-spline surfaces.

use std::f64::consts::TAU;

use c360_core_math::{Aabb3, Interval, Point3, Similarity3, Transform3, UnitVector3, Vector3};

use super::curve::NurbsCurve3;
use super::knots::{FAST_DEGREE, KnotVector, binomial};
use crate::surface::{SurfaceDomain, SurfaceEval, clip_domain};
use crate::{Circle3, GeometryError, Surface};
use c360_core_math::Frame3;

/// A tensor-product NURBS surface `S(u, v)`.
///
/// Control points form a grid of `count_u × count_v` points stored row by row: the point
/// with indices `(i, j)` (i along `u`) is at `i * count_v + j`. Knot vectors are clamped,
/// so the surface interpolates the four corner points.
#[derive(Debug, Clone, PartialEq)]
pub struct NurbsSurface {
    knots_u: KnotVector,
    knots_v: KnotVector,
    points: Vec<Point3>,
    weights: Vec<f64>,
}

impl NurbsSurface {
    /// A rational surface; `points` and `weights` are row-major (`i * count_v + j`).
    pub fn new(
        knots_u: KnotVector,
        knots_v: KnotVector,
        points: Vec<Point3>,
        weights: Vec<f64>,
    ) -> Result<Self, GeometryError> {
        let n = knots_u.count() * knots_v.count();
        if points.len() != n || weights.len() != n {
            return Err(GeometryError::InvalidInput(format!(
                "{} points and {} weights for a {}×{} control net",
                points.len(),
                weights.len(),
                knots_u.count(),
                knots_v.count()
            )));
        }
        if weights.iter().any(|w| !(w.is_finite() && *w > 0.0)) {
            return Err(GeometryError::InvalidInput(
                "weights must be positive and finite".into(),
            ));
        }
        if points.iter().any(|p| p.iter().any(|x| !x.is_finite())) {
            return Err(GeometryError::InvalidInput(
                "control points must be finite".into(),
            ));
        }
        Ok(Self {
            knots_u,
            knots_v,
            points,
            weights,
        })
    }

    /// A non-rational surface (all weights 1).
    pub fn bspline(
        knots_u: KnotVector,
        knots_v: KnotVector,
        points: Vec<Point3>,
    ) -> Result<Self, GeometryError> {
        let w = vec![1.0; points.len()];
        Self::new(knots_u, knots_v, points, w)
    }

    /// The bilinear patch through four corners: `(0,0) → p00`, `(1,0) → p10`, `(0,1) → p01`,
    /// `(1,1) → p11`.
    pub fn bilinear(p00: Point3, p10: Point3, p01: Point3, p11: Point3) -> Self {
        let k = KnotVector::new(1, vec![0.0, 0.0, 1.0, 1.0]).expect("valid");
        Self {
            knots_u: k.clone(),
            knots_v: k,
            points: vec![p00, p01, p10, p11],
            weights: vec![1.0; 4],
        }
    }

    /// The surface swept by translating `curve` along `dir`: `S(u, v) = C(u) + v·dir`,
    /// `v ∈ [0, 1]`.
    pub fn extrusion(curve: &NurbsCurve3, dir: Vector3) -> Self {
        let n = curve.control_points().len();
        let mut points = Vec::with_capacity(2 * n);
        let mut weights = Vec::with_capacity(2 * n);
        for (p, &w) in curve.control_points().iter().zip(curve.weights()) {
            points.push(Point3::from(*p));
            points.push(Point3::from(*p) + dir);
            weights.extend([w, w]);
        }
        Self {
            knots_u: curve.knots().clone(),
            knots_v: KnotVector::new(1, vec![0.0, 0.0, 1.0, 1.0]).expect("valid"),
            points,
            weights,
        }
    }

    /// The ruled surface between two curves with the same degree and knot vector:
    /// `S(u, v) = (1 − v)·A(u) + v·B(u)` in homogeneous form, `v ∈ [0, 1]`.
    pub fn ruled(a: &NurbsCurve3, b: &NurbsCurve3) -> Result<Self, GeometryError> {
        if a.knots() != b.knots() {
            return Err(GeometryError::InvalidInput(
                "ruled surface curves need the same degree and knots".into(),
            ));
        }
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for i in 0..a.control_points().len() {
            points.push(Point3::from(a.control_points()[i]));
            points.push(Point3::from(b.control_points()[i]));
            weights.extend([a.weights()[i], b.weights()[i]]);
        }
        Self::new(
            a.knots().clone(),
            KnotVector::new(1, vec![0.0, 0.0, 1.0, 1.0])?,
            points,
            weights,
        )
    }

    /// The surface of revolution of `profile` about the axis through `origin` along
    /// `axis`, by `angle` radians (in `(0, 2π]`) right-handed about `axis`. `u` follows
    /// the profile and `v` runs over `[0, angle]`, matching the angle at the ends of each
    /// quarter-turn piece.
    pub fn revolution(
        profile: &NurbsCurve3,
        origin: Point3,
        axis: Vector3,
        angle: f64,
    ) -> Result<Self, GeometryError> {
        let z = axis
            .try_normalize(1e-300)
            .ok_or(GeometryError::Degenerate("zero revolution axis"))?;
        if !(angle > 0.0 && angle <= TAU + 1e-12) {
            return Err(GeometryError::InvalidInput(format!(
                "revolution angle {angle} must be in (0, 2π]"
            )));
        }
        let mut rows: Vec<NurbsCurve3> = Vec::new();
        for p in profile.control_points() {
            let p = Point3::from(*p);
            let c = origin + z * z.dot(&(p - origin));
            let r = (p - c).norm();
            if r <= 1e-14 {
                // On the axis: a degenerate "arc" that stays at the point.
                rows.push(
                    NurbsCurve3::circular_arc(
                        &Circle3 {
                            frame: Frame3::from_normal(c, z).expect("unit axis"),
                            radius: 1.0,
                        },
                        Interval::new(0.0, angle),
                    )?
                    .map_points(|_| p.coords),
                );
                continue;
            }
            let frame = Frame3::new(c, z, p - c).expect("point off the axis");
            rows.push(NurbsCurve3::circular_arc(
                &Circle3 { frame, radius: r },
                Interval::new(0.0, angle),
            )?);
        }
        let knots_v = rows[0].knots().clone();
        let nv = knots_v.count();
        let mut points = Vec::with_capacity(rows.len() * nv);
        let mut weights = Vec::with_capacity(rows.len() * nv);
        for (row, &w) in rows.iter().zip(profile.weights()) {
            for j in 0..nv {
                points.push(Point3::from(row.control_points()[j]));
                weights.push(w * row.weights()[j]);
            }
        }
        Self::new(profile.knots().clone(), knots_v, points, weights)
    }

    /// The `u` knot vector.
    pub fn knots_u(&self) -> &KnotVector {
        &self.knots_u
    }

    /// The `v` knot vector.
    pub fn knots_v(&self) -> &KnotVector {
        &self.knots_v
    }

    /// Control points, row-major.
    pub fn control_points(&self) -> &[Point3] {
        &self.points
    }

    /// Weights, row-major.
    pub fn weights(&self) -> &[f64] {
        &self.weights
    }

    /// `(count_u, count_v)`.
    pub fn counts(&self) -> (usize, usize) {
        (self.knots_u.count(), self.knots_v.count())
    }

    /// Partial derivatives `∂^(k+l) S / ∂u^k ∂v^l` for `k + l ≤ n`; `out[k][l]`.
    #[allow(clippy::needless_range_loop)] // Index arithmetic mirrors the formulas.
    pub fn derivatives(&self, u: f64, v: f64, n: usize) -> Vec<Vec<Vector3>> {
        let (p, q) = (self.knots_u.degree(), self.knots_v.degree());
        let nv = self.knots_v.count();
        let su = self.knots_u.span(u);
        let sv = self.knots_v.span(v);
        let bu = self.knots_u.basis_derivatives(su, u, n);
        let bv = self.knots_v.basis_derivatives(sv, v, n);
        let mut a = vec![vec![Vector3::zeros(); n + 1]; n + 1];
        let mut w = vec![vec![0.0; n + 1]; n + 1];
        for k in 0..=n {
            for l in 0..=(n - k) {
                for i in 0..=p {
                    let row = (su - p + i) * nv;
                    for j in 0..=q {
                        let idx = row + sv - q + j;
                        let c = bu[k][i] * bv[l][j] * self.weights[idx];
                        a[k][l] += self.points[idx].coords * c;
                        w[k][l] += c;
                    }
                }
            }
        }
        let mut s = vec![vec![Vector3::zeros(); n + 1]; n + 1];
        for k in 0..=n {
            for l in 0..=(n - k) {
                let mut v = a[k][l];
                for j in 1..=l {
                    v -= s[k][l - j] * (binomial(l, j) * w[0][j]);
                }
                for i in 1..=k {
                    v -= s[k - i][l] * (binomial(k, i) * w[i][0]);
                    let mut v2 = Vector3::zeros();
                    for j in 1..=l {
                        v2 += s[k - i][l - j] * (binomial(l, j) * w[i][j]);
                    }
                    v -= v2 * binomial(k, i);
                }
                s[k][l] = v / w[0][0];
            }
        }
        s
    }

    /// Point and derivatives up to order 2 without allocating; `None` above
    /// [`FAST_DEGREE`].
    #[allow(clippy::needless_range_loop)] // Index arithmetic mirrors the formulas.
    fn eval_fast(&self, u: f64, v: f64) -> Option<SurfaceEval> {
        let (p, q) = (self.knots_u.degree(), self.knots_v.degree());
        let mut bu = [[0.0; FAST_DEGREE + 1]; 3];
        let mut bv = [[0.0; FAST_DEGREE + 1]; 3];
        let su = self.knots_u.span(u);
        let sv = self.knots_v.span(v);
        if !(self.knots_u.basis_derivatives2(su, u, &mut bu)
            && self.knots_v.basis_derivatives2(sv, v, &mut bv))
        {
            return None;
        }
        let nv = self.knots_v.count();
        // Homogeneous sums a[k][l] = Σ N⁽ᵏ⁾ M⁽ˡ⁾ w P and w[k][l] = Σ N⁽ᵏ⁾ M⁽ˡ⁾ w, k + l ≤ 2.
        let mut a = [[Vector3::zeros(); 3]; 3];
        let mut w = [[0.0f64; 3]; 3];
        for i in 0..=p {
            let row = (su - p + i) * nv;
            for j in 0..=q {
                let idx = row + sv - q + j;
                let wt = self.weights[idx];
                let pt = self.points[idx].coords * wt;
                for k in 0..3 {
                    let nk = bu[k][i];
                    if nk == 0.0 {
                        continue;
                    }
                    for l in 0..(3 - k) {
                        let c = nk * bv[l][j];
                        a[k][l] += pt * c;
                        w[k][l] += wt * c;
                    }
                }
            }
        }
        // Rational derivatives (The NURBS Book, A4.4) for n = 2.
        let mut s = [[Vector3::zeros(); 3]; 3];
        for k in 0..3 {
            for l in 0..(3 - k) {
                let mut v = a[k][l];
                for j in 1..=l {
                    v -= s[k][l - j] * (binomial(l, j) * w[0][j]);
                }
                for i in 1..=k {
                    v -= s[k - i][l] * (binomial(k, i) * w[i][0]);
                    let mut v2 = Vector3::zeros();
                    for j in 1..=l {
                        v2 += s[k - i][l - j] * (binomial(l, j) * w[i][j]);
                    }
                    v -= v2 * binomial(k, i);
                }
                s[k][l] = v / w[0][0];
            }
        }
        Some(SurfaceEval {
            point: Point3::from(s[0][0]),
            du: s[1][0],
            dv: s[0][1],
            duu: s[2][0],
            duv: s[1][1],
            dvv: s[0][2],
        })
    }

    fn insert_u_once(&self, t: f64) -> Self {
        let (nu, nv) = self.counts();
        let mut cols: Vec<NurbsCurve3> = Vec::with_capacity(nv);
        for j in 0..nv {
            let pts = (0..nu).map(|i| self.points[i * nv + j].coords).collect();
            let ws = (0..nu).map(|i| self.weights[i * nv + j]).collect();
            let c = NurbsCurve3::new(self.knots_u.clone(), pts, ws).expect("valid column");
            cols.push(c.insert_knot(t, 1));
        }
        let knots_u = cols[0].knots().clone();
        let nu2 = knots_u.count();
        let mut points = vec![Point3::origin(); nu2 * nv];
        let mut weights = vec![0.0; nu2 * nv];
        for (j, c) in cols.iter().enumerate() {
            for i in 0..nu2 {
                points[i * nv + j] = Point3::from(c.control_points()[i]);
                weights[i * nv + j] = c.weights()[i];
            }
        }
        Self {
            knots_u,
            knots_v: self.knots_v.clone(),
            points,
            weights,
        }
    }

    /// Swap the roles of `u` and `v`.
    pub fn transposed(&self) -> Self {
        let (nu, nv) = self.counts();
        let mut points = Vec::with_capacity(nu * nv);
        let mut weights = Vec::with_capacity(nu * nv);
        for j in 0..nv {
            for i in 0..nu {
                points.push(self.points[i * nv + j]);
                weights.push(self.weights[i * nv + j]);
            }
        }
        Self {
            knots_u: self.knots_v.clone(),
            knots_v: self.knots_u.clone(),
            points,
            weights,
        }
    }

    /// Insert the `u` knot `t` (inside the domain) `times` times, capped at the degree.
    pub fn insert_knot_u(&self, t: f64, times: usize) -> Self {
        let have = self.knots_u.multiplicity(t);
        let times = times.min(self.knots_u.degree().saturating_sub(have));
        let d = self.knots_u.domain();
        if t <= d.min || t >= d.max {
            return self.clone();
        }
        let mut s = self.clone();
        for _ in 0..times {
            s = s.insert_u_once(t);
        }
        s
    }

    /// Insert the `v` knot `t` `times` times, capped at the degree.
    pub fn insert_knot_v(&self, t: f64, times: usize) -> Self {
        self.transposed().insert_knot_u(t, times).transposed()
    }

    /// Split at `u = t` into the parts before and after.
    pub fn split_u(&self, t: f64) -> Result<(Self, Self), GeometryError> {
        let d = self.knots_u.domain();
        if !(t > d.min && t < d.max) {
            return Err(GeometryError::InvalidInput(format!(
                "split parameter {t} is not inside {d:?}"
            )));
        }
        let (nu, nv) = self.counts();
        let mut left_cols = Vec::with_capacity(nv);
        let mut right_cols = Vec::with_capacity(nv);
        for j in 0..nv {
            let pts = (0..nu).map(|i| self.points[i * nv + j].coords).collect();
            let ws = (0..nu).map(|i| self.weights[i * nv + j]).collect();
            let (l, r) = NurbsCurve3::new(self.knots_u.clone(), pts, ws)?.split(t)?;
            left_cols.push(l);
            right_cols.push(r);
        }
        let assemble = |cols: &[NurbsCurve3]| -> Result<Self, GeometryError> {
            let k = cols[0].knots().clone();
            let n = k.count();
            let mut points = vec![Point3::origin(); n * nv];
            let mut weights = vec![0.0; n * nv];
            for (j, c) in cols.iter().enumerate() {
                for i in 0..n {
                    points[i * nv + j] = Point3::from(c.control_points()[i]);
                    weights[i * nv + j] = c.weights()[i];
                }
            }
            Self::new(k, self.knots_v.clone(), points, weights)
        };
        Ok((assemble(&left_cols)?, assemble(&right_cols)?))
    }

    /// Split at `v = t`.
    pub fn split_v(&self, t: f64) -> Result<(Self, Self), GeometryError> {
        let (a, b) = self.transposed().split_u(t)?;
        Ok((a.transposed(), b.transposed()))
    }

    /// The patch over `domain` (clipped to the surface's domain).
    pub fn subsurface(&self, domain: SurfaceDomain) -> Result<Self, GeometryError> {
        let d = self.domain();
        let r = domain.intersection(&d);
        if r.is_empty() || r.u.length() <= 0.0 || r.v.length() <= 0.0 {
            return Err(GeometryError::Degenerate("empty sub-surface domain"));
        }
        let mut s = self.clone();
        if r.u.min > d.u.min {
            s = s.split_u(r.u.min)?.1;
        }
        if r.u.max < d.u.max {
            s = s.split_u(r.u.max)?.0;
        }
        if r.v.min > d.v.min {
            s = s.split_v(r.v.min)?.1;
        }
        if r.v.max < d.v.max {
            s = s.split_v(r.v.max)?.0;
        }
        Ok(s)
    }

    /// The iso-parametric curve at `u = t` (a curve in `v`).
    pub fn iso_u(&self, t: f64) -> NurbsCurve3 {
        let (p, nu, nv) = (self.knots_u.degree(), self.counts().0, self.counts().1);
        let _ = nu;
        let span = self.knots_u.span(t);
        let b = self.knots_u.basis(span, t);
        let mut pts = Vec::with_capacity(nv);
        let mut ws = Vec::with_capacity(nv);
        for j in 0..nv {
            let mut hp = Vector3::zeros();
            let mut w = 0.0;
            for (k, bk) in b.iter().enumerate() {
                let idx = (span - p + k) * nv + j;
                hp += self.points[idx].coords * (bk * self.weights[idx]);
                w += bk * self.weights[idx];
            }
            pts.push(hp / w);
            ws.push(w);
        }
        NurbsCurve3::new(self.knots_v.clone(), pts, ws).expect("iso curve of a valid surface")
    }

    /// The iso-parametric curve at `v = t` (a curve in `u`).
    pub fn iso_v(&self, t: f64) -> NurbsCurve3 {
        self.transposed().iso_u(t)
    }

    /// The surface under a general affine map (exact).
    pub fn transformed_affine(&self, xf: &Transform3) -> Self {
        Self {
            points: self.points.iter().map(|p| xf.transform_point(p)).collect(),
            ..self.clone()
        }
    }

    /// The surface with each control point mapped by `f` (affine maps are exact).
    pub fn map_points(&self, f: impl Fn(&Point3) -> Point3) -> Self {
        Self {
            points: self.points.iter().map(f).collect(),
            ..self.clone()
        }
    }
}

impl Surface for NurbsSurface {
    fn domain(&self) -> SurfaceDomain {
        SurfaceDomain::new(self.knots_u.domain(), self.knots_v.domain())
    }

    fn eval(&self, u: f64, v: f64) -> SurfaceEval {
        if let Some(e) = self.eval_fast(u, v) {
            return e;
        }
        let d = self.derivatives(u, v, 2);
        SurfaceEval {
            point: Point3::from(d[0][0]),
            du: d[1][0],
            dv: d[0][1],
            duu: d[2][0],
            duv: d[1][1],
            dvv: d[0][2],
        }
    }

    fn normal_at(&self, u: f64, v: f64) -> Option<UnitVector3> {
        let e = self.eval(u, v);
        e.normal().or_else(|| {
            // Degenerate edge (a collapsed row of control points): step slightly inside.
            let d = self.domain();
            let h = 1e-7;
            let uu =
                d.u.clamp(u + if u >= d.u.mid() { -h } else { h } * d.u.length());
            let vv =
                d.v.clamp(v + if v >= d.v.mid() { -h } else { h } * d.v.length());
            self.eval(uu, vv).normal()
        })
    }

    fn bounding_box(&self, domain: SurfaceDomain) -> Aabb3 {
        let d = clip_domain(self, domain);
        if d.is_empty() {
            return Aabb3::EMPTY;
        }
        let full = self.domain();
        let pts = if d.u.min <= full.u.min
            && d.u.max >= full.u.max
            && d.v.min <= full.v.min
            && d.v.max >= full.v.max
        {
            self.points.clone()
        } else {
            match self.subsurface(d) {
                Ok(s) => s.points,
                // A zero-width domain (an iso-curve): the whole hull is a safe bound.
                Err(_) => self.points.clone(),
            }
        };
        Aabb3::from_points(&pts)
    }

    fn sample_hint(&self) -> (usize, usize) {
        let f = |k: &KnotVector| {
            (k.distinct().len().saturating_sub(1) * (k.degree() + 1) * 2).clamp(8, 256)
        };
        (f(&self.knots_u), f(&self.knots_v))
    }

    fn transformed(&self, xf: &Similarity3) -> Self {
        self.map_points(|p| xf.transform_point(p))
    }
}
