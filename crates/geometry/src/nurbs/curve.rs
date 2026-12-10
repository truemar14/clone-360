//! Non-uniform rational B-spline curves in 2D and 3D.

use std::f64::consts::{FRAC_PI_2, TAU};

use c360_core_math::nalgebra::SVector;
use c360_core_math::{
    Aabb2, Aabb3, Interval, Point2, Point3, Similarity2, Similarity3, Transform3,
};

use super::knots::{KnotVector, binomial};
use crate::curve::{CurveEval2, CurveEval3, clip_range};
use crate::{Circle3, Curve2, Curve3, Ellipse3, GeometryError};

/// A NURBS curve in `D` dimensions: degree, clamped knots, control points and positive
/// weights. [`NurbsCurve3`] and [`NurbsCurve2`] are the 3D and 2D instances.
///
/// The curve is `C(t) = Σ Nᵢ(t) wᵢ Pᵢ / Σ Nᵢ(t) wᵢ` over the knot vector's domain. It
/// interpolates its first and last control points (clamped knots) and is not periodic;
/// closed curves simply have equal end points.
#[derive(Debug, Clone, PartialEq)]
pub struct NurbsCurve<const D: usize> {
    knots: KnotVector,
    points: Vec<SVector<f64, D>>,
    weights: Vec<f64>,
}

/// A NURBS curve in model space.
pub type NurbsCurve3 = NurbsCurve<3>;
/// A NURBS curve in a plane (sketches, surface parameter space).
pub type NurbsCurve2 = NurbsCurve<2>;

impl<const D: usize> NurbsCurve<D> {
    /// A rational curve. `weights` must be positive and as many as the control points,
    /// which must be `knots.len() − degree − 1`.
    pub fn new(
        knots: KnotVector,
        points: Vec<SVector<f64, D>>,
        weights: Vec<f64>,
    ) -> Result<Self, GeometryError> {
        if points.len() != knots.count() {
            return Err(GeometryError::InvalidInput(format!(
                "{} control points for a knot vector that needs {}",
                points.len(),
                knots.count()
            )));
        }
        if weights.len() != points.len() {
            return Err(GeometryError::InvalidInput(format!(
                "{} weights for {} control points",
                weights.len(),
                points.len()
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
            knots,
            points,
            weights,
        })
    }

    /// A non-rational B-spline (all weights 1).
    pub fn bspline(knots: KnotVector, points: Vec<SVector<f64, D>>) -> Result<Self, GeometryError> {
        let w = vec![1.0; points.len()];
        Self::new(knots, points, w)
    }

    /// The degree.
    pub fn degree(&self) -> usize {
        self.knots.degree()
    }

    /// The knot vector.
    pub fn knots(&self) -> &KnotVector {
        &self.knots
    }

    /// The control points.
    pub fn control_points(&self) -> &[SVector<f64, D>] {
        &self.points
    }

    /// The weights.
    pub fn weights(&self) -> &[f64] {
        &self.weights
    }

    /// Whether any weight differs from the others (a non-rational curve may still be
    /// stored with equal weights other than 1).
    pub fn is_rational(&self) -> bool {
        self.weights.iter().any(|&w| w != self.weights[0])
    }

    /// The parameter domain.
    pub fn param_range(&self) -> Interval {
        self.knots.domain()
    }

    /// Whether the end points coincide within `eps`.
    pub fn is_closed(&self, eps: f64) -> bool {
        (self.points[0] - self.points[self.points.len() - 1]).norm() <= eps
    }

    /// `C(t)` and its derivatives up to order `n` (`out[k]` is the `k`-th derivative).
    /// Outside the domain the end polynomial pieces are extrapolated.
    #[allow(clippy::needless_range_loop)] // Index arithmetic mirrors the formulas.
    pub fn derivatives(&self, t: f64, n: usize) -> Vec<SVector<f64, D>> {
        let p = self.degree();
        let span = self.knots.span(t);
        let nd = self.knots.basis_derivatives(span, t, n);
        // Homogeneous derivatives: A⁽ᵏ⁾ = Σ N⁽ᵏ⁾ w P, w⁽ᵏ⁾ = Σ N⁽ᵏ⁾ w.
        let mut a = vec![SVector::<f64, D>::zeros(); n + 1];
        let mut w = vec![0.0; n + 1];
        for k in 0..=n {
            for j in 0..=p {
                let i = span - p + j;
                let c = nd[k][j] * self.weights[i];
                a[k] += self.points[i] * c;
                w[k] += c;
            }
        }
        // C⁽ᵏ⁾ = (A⁽ᵏ⁾ − Σ_{i=1..k} C(k,i) w⁽ⁱ⁾ C⁽ᵏ⁻ⁱ⁾) / w.
        let mut c: Vec<SVector<f64, D>> = Vec::with_capacity(n + 1);
        for k in 0..=n {
            let mut v = a[k];
            for i in 1..=k {
                v -= c[k - i] * (binomial(k, i) * w[i]);
            }
            c.push(v / w[0]);
        }
        c
    }

    /// The point at `t`.
    pub fn point(&self, t: f64) -> SVector<f64, D> {
        self.derivatives(t, 0)[0]
    }

    /// Insert the knot `t` (inside the domain) `times` times, leaving the curve unchanged.
    /// The multiplicity is capped at the degree.
    pub fn insert_knot(&self, t: f64, times: usize) -> Self {
        let p = self.degree();
        let have = self.knots.multiplicity(t);
        let times = times.min(p.saturating_sub(have));
        let d = self.param_range();
        if times == 0 || t <= d.min || t >= d.max {
            return self.clone();
        }
        let mut cur = self.clone();
        for _ in 0..times {
            cur = cur.insert_once(t);
        }
        cur
    }

    /// Boehm's single knot insertion on homogeneous points.
    fn insert_once(&self, t: f64) -> Self {
        let p = self.degree();
        let u = self.knots.knots();
        let k = self.knots.span(t);
        let hp: Vec<(SVector<f64, D>, f64)> = self
            .points
            .iter()
            .zip(&self.weights)
            .map(|(p, &w)| (p * w, w))
            .collect();
        let mut out: Vec<(SVector<f64, D>, f64)> = Vec::with_capacity(hp.len() + 1);
        for i in 0..=hp.len() {
            let q = if i + p <= k {
                hp[i]
            } else if i > k {
                hp[i - 1]
            } else {
                let a = (t - u[i]) / (u[i + p] - u[i]);
                (
                    hp[i].0 * a + hp[i - 1].0 * (1.0 - a),
                    hp[i].1 * a + hp[i - 1].1 * (1.0 - a),
                )
            };
            out.push(q);
        }
        let knots = KnotVector::new(p, self.knots.with_inserted(t, 1))
            .expect("inserting a knot below full multiplicity keeps the vector valid");
        Self {
            knots,
            points: out.iter().map(|(p, w)| p / *w).collect(),
            weights: out.iter().map(|q| q.1).collect(),
        }
    }

    /// Split at `t` (strictly inside the domain) into the pieces before and after it.
    pub fn split(&self, t: f64) -> Result<(Self, Self), GeometryError> {
        let d = self.param_range();
        if !(t > d.min && t < d.max) {
            return Err(GeometryError::InvalidInput(format!(
                "split parameter {t} is not inside {d:?}"
            )));
        }
        let p = self.degree();
        let full = self.insert_knot(t, p);
        let u = full.knots.knots();
        // Index of the first occurrence of t; the shared control point is at that index − 1.
        let first = u.partition_point(|&k| k < t);
        let cut = first - 1;
        let mut lk: Vec<f64> = u[..first + p].to_vec();
        lk.push(t);
        let mut rk = vec![t];
        rk.extend_from_slice(&u[first..]);
        let left = Self::new(
            KnotVector::new(p, lk)?,
            full.points[..=cut].to_vec(),
            full.weights[..=cut].to_vec(),
        )?;
        let right = Self::new(
            KnotVector::new(p, rk)?,
            full.points[cut..].to_vec(),
            full.weights[cut..].to_vec(),
        )?;
        Ok((left, right))
    }

    /// The piece of the curve over `range` (clipped to the domain), with the same
    /// parameterisation.
    pub fn subcurve(&self, range: Interval) -> Result<Self, GeometryError> {
        let d = self.param_range();
        let r = range.intersection(&d);
        if r.is_empty() || r.length() <= 0.0 {
            return Err(GeometryError::Degenerate("empty sub-curve range"));
        }
        let mut c = self.clone();
        if r.min > d.min {
            c = c.split(r.min)?.1;
        }
        if r.max < d.max {
            c = c.split(r.max)?.0;
        }
        Ok(c)
    }

    /// The same curve traversed backwards: `reversed().point(a + b − t) == point(t)`.
    pub fn reversed(&self) -> Self {
        let mut points = self.points.clone();
        let mut weights = self.weights.clone();
        points.reverse();
        weights.reverse();
        Self {
            knots: self.knots.reversed(),
            points,
            weights,
        }
    }

    /// The same curve with its domain mapped affinely onto `[a, b]`.
    pub fn reparameterized(&self, a: f64, b: f64) -> Result<Self, GeometryError> {
        Ok(Self {
            knots: self.knots.reparameterized(a, b)?,
            ..self.clone()
        })
    }

    /// Apply an affine map to the control points (exact for any affine map).
    pub fn map_points(&self, f: impl Fn(&SVector<f64, D>) -> SVector<f64, D>) -> Self {
        Self {
            points: self.points.iter().map(f).collect(),
            ..self.clone()
        }
    }

    /// Bounds of the control points of the piece over `range` (contains the curve there).
    fn hull(&self, range: Interval) -> (SVector<f64, D>, SVector<f64, D>) {
        let d = self.param_range();
        let r = range.intersection(&d);
        let piece;
        let pts = if r.is_empty() {
            return (
                SVector::repeat(f64::INFINITY),
                SVector::repeat(f64::NEG_INFINITY),
            );
        } else if r.min <= d.min && r.max >= d.max {
            &self.points
        } else if r.length() <= 0.0 {
            let p = self.point(r.min);
            return (p, p);
        } else {
            piece = self.subcurve(r).ok();
            match &piece {
                Some(c) => &c.points,
                None => &self.points,
            }
        };
        let mut lo = SVector::<f64, D>::repeat(f64::INFINITY);
        let mut hi = SVector::<f64, D>::repeat(f64::NEG_INFINITY);
        for p in pts {
            lo = lo.inf(p);
            hi = hi.sup(p);
        }
        (lo, hi)
    }

    /// Samples numeric algorithms should take: a few per polynomial piece.
    fn hint(&self) -> usize {
        (self.knots.distinct().len().saturating_sub(1) * (self.degree() + 1) * 2).clamp(16, 2048)
    }
}

impl NurbsCurve3 {
    /// A rational curve from 3D control points.
    pub fn from_points(
        knots: KnotVector,
        points: &[Point3],
        weights: Vec<f64>,
    ) -> Result<Self, GeometryError> {
        Self::new(knots, points.iter().map(|p| p.coords).collect(), weights)
    }

    /// The straight segment from `a` to `b` on `[0, 1]`, degree 1.
    pub fn line(a: Point3, b: Point3) -> Self {
        Self {
            knots: KnotVector::new(1, vec![0.0, 0.0, 1.0, 1.0]).expect("valid"),
            points: vec![a.coords, b.coords],
            weights: vec![1.0, 1.0],
        }
    }

    /// The exact rational quadratic representation of the arc of `circle` over the angle
    /// range `range` (length at most 2π), parameterised by angle-like `t ∈ range` with
    /// matching end points (the interior parameterisation differs from the angle).
    pub fn circular_arc(circle: &Circle3, range: Interval) -> Result<Self, GeometryError> {
        let e = Ellipse3 {
            frame: circle.frame,
            major_radius: circle.radius,
            minor_radius: circle.radius,
        };
        Self::elliptical_arc(&e, range)
    }

    /// The exact rational quadratic arc of an ellipse over the eccentric-angle range
    /// `range` (length in `(0, 2π]`). Knots are placed at the range's angles so that
    /// `point(range.min)` and `point(range.max)` are the arc's ends.
    pub fn elliptical_arc(e: &Ellipse3, range: Interval) -> Result<Self, GeometryError> {
        let sweep = range.length();
        if !(sweep > 0.0 && sweep <= TAU + 1e-12) {
            return Err(GeometryError::InvalidInput(format!(
                "arc sweep {sweep} must be in (0, 2π]"
            )));
        }
        let pieces = (sweep / FRAC_PI_2 - 1e-9).ceil().max(1.0) as usize;
        let step = sweep / pieces as f64;
        let w1 = (step / 2.0).cos();
        let o = e.frame.origin.coords;
        let (x, y) = (
            e.frame.x.into_inner() * e.major_radius,
            e.frame.y.into_inner() * e.minor_radius,
        );
        let at = |a: f64| o + x * a.cos() + y * a.sin();
        let mut points = vec![at(range.min)];
        let mut weights = vec![1.0];
        let mut knots = vec![range.min; 3];
        for i in 0..pieces {
            let a0 = range.min + step * i as f64;
            let mid = a0 + step / 2.0;
            // The shoulder point: intersection of the end tangents, which for the unit
            // circle is at angle `mid` and distance 1/cos(step/2).
            let shoulder = o + (x * mid.cos() + y * mid.sin()) / w1;
            points.push(shoulder);
            weights.push(w1);
            points.push(at(a0 + step));
            weights.push(1.0);
            if i + 1 < pieces {
                knots.extend([a0 + step, a0 + step]);
            }
        }
        knots.extend([range.max; 3]);
        Self::new(KnotVector::new(2, knots)?, points, weights)
    }

    /// The curve under a similarity.
    pub fn transformed_by(&self, xf: &Similarity3) -> Self {
        self.map_points(|p| xf.transform_point(&Point3::from(*p)).coords)
    }

    /// The curve under a general affine map (non-uniform scale, shear): exact, because
    /// NURBS are affinely invariant.
    pub fn transformed_affine(&self, xf: &Transform3) -> Self {
        self.map_points(|p| xf.transform_point(&Point3::from(*p)).coords)
    }

    /// The control points as points.
    pub fn control_points3(&self) -> Vec<Point3> {
        self.points.iter().map(|p| Point3::from(*p)).collect()
    }
}

impl NurbsCurve2 {
    /// A rational curve from 2D control points.
    pub fn from_points(
        knots: KnotVector,
        points: &[Point2],
        weights: Vec<f64>,
    ) -> Result<Self, GeometryError> {
        Self::new(knots, points.iter().map(|p| p.coords).collect(), weights)
    }

    /// The straight segment from `a` to `b` on `[0, 1]`, degree 1.
    pub fn line(a: Point2, b: Point2) -> Self {
        Self {
            knots: KnotVector::new(1, vec![0.0, 0.0, 1.0, 1.0]).expect("valid"),
            points: vec![a.coords, b.coords],
            weights: vec![1.0, 1.0],
        }
    }
}

impl Curve3 for NurbsCurve3 {
    fn domain(&self) -> Interval {
        self.param_range()
    }

    fn eval(&self, t: f64) -> CurveEval3 {
        let d = self.derivatives(t, 2);
        CurveEval3 {
            point: Point3::from(d[0]),
            d1: d[1],
            d2: d[2],
        }
    }

    fn bounding_box(&self, range: Interval) -> Aabb3 {
        let r = clip_range(self.domain(), None, range);
        if r.is_empty() {
            return Aabb3::EMPTY;
        }
        let (lo, hi) = self.hull(r);
        Aabb3::new(Point3::from(lo), Point3::from(hi))
    }

    fn sample_hint(&self) -> usize {
        self.hint()
    }

    fn transformed(&self, xf: &Similarity3) -> Self {
        self.transformed_by(xf)
    }
}

impl Curve2 for NurbsCurve2 {
    fn domain(&self) -> Interval {
        self.param_range()
    }

    fn eval(&self, t: f64) -> CurveEval2 {
        let d = self.derivatives(t, 2);
        CurveEval2 {
            point: Point2::from(d[0]),
            d1: d[1],
            d2: d[2],
        }
    }

    fn bounding_box(&self, range: Interval) -> Aabb2 {
        let r = clip_range(self.domain(), None, range);
        if r.is_empty() {
            return Aabb2::EMPTY;
        }
        let (lo, hi) = self.hull(r);
        Aabb2::new(Point2::from(lo), Point2::from(hi))
    }

    fn sample_hint(&self) -> usize {
        self.hint()
    }

    fn transformed(&self, xf: &Similarity2) -> Self {
        self.map_points(|p| xf.transform_point(&Point2::from(*p)).coords)
    }
}
