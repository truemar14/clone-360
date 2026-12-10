//! The parametric curve traits, [`Curve2`] (sketch plane, surface parameter space) and
//! [`Curve3`] (model space), and the [`Trimmed`] wrapper that restricts any curve to a
//! sub-interval of its parameter domain.

use c360_core_math::{
    Aabb2, Aabb3, Interval, Point2, Point3, Similarity2, Similarity3, Tolerance, UnitVector2,
    UnitVector3, Vector2, Vector3,
};

use crate::numeric;

/// A point on a 3D curve with its first and second derivatives with respect to the curve
/// parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveEval3 {
    /// `C(t)`.
    pub point: Point3,
    /// `C'(t)`.
    pub d1: Vector3,
    /// `C''(t)`.
    pub d2: Vector3,
}

/// A point on a 2D curve with its first and second derivatives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveEval2 {
    /// `C(t)`.
    pub point: Point2,
    /// `C'(t)`.
    pub d1: Vector2,
    /// `C''(t)`.
    pub d2: Vector2,
}

/// The result of projecting a point onto a 3D curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveProjection3 {
    /// Curve parameter of the closest point.
    pub t: f64,
    /// The closest point on the curve.
    pub point: Point3,
    /// Distance from the query point to `point`.
    pub distance: f64,
}

/// The result of projecting a point onto a 2D curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveProjection2 {
    /// Curve parameter of the closest point.
    pub t: f64,
    /// The closest point on the curve.
    pub point: Point2,
    /// Distance from the query point to `point`.
    pub distance: f64,
}

/// A parametric curve in 3D model space.
///
/// # Contract
///
/// - The curve is defined for `t` in [`Curve3::domain`]; it may be unbounded (an infinite
///   line). Behaviour outside the domain is unspecified but must not panic.
/// - Derivatives are with respect to the curve's own parameter, which is generally *not*
///   arc length; see [`crate::ArcLength`] for an arc-length reparameterisation.
/// - A periodic curve ([`Curve3::period`] is `Some`) satisfies `C(t + period) = C(t)` for
///   every `t`, and its domain is exactly one period.
/// - The trait is object safe so topology can store `Arc<dyn Curve3>`; methods that return
///   `Self` are excluded from the vtable with `where Self: Sized`.
pub trait Curve3: std::fmt::Debug + Send + Sync {
    /// The natural parameter interval of the curve.
    fn domain(&self) -> Interval;

    /// The period, if the curve is closed and periodic in its parameter.
    fn period(&self) -> Option<f64> {
        None
    }

    /// The point and its first two derivatives at `t`.
    fn eval(&self, t: f64) -> CurveEval3;

    /// The point at parameter `t`.
    fn point_at(&self, t: f64) -> Point3 {
        self.eval(t).point
    }

    /// The first derivative (velocity, *not* normalised) at `t`.
    fn tangent_at(&self, t: f64) -> Vector3 {
        self.eval(t).d1
    }

    /// The second derivative at `t`.
    fn second_derivative_at(&self, t: f64) -> Vector3 {
        self.eval(t).d2
    }

    /// The unit tangent at `t`, or `None` where the curve has zero velocity.
    fn unit_tangent_at(&self, t: f64) -> Option<UnitVector3> {
        UnitVector3::try_new(self.tangent_at(t), Tolerance::ZERO_LENGTH)
    }

    /// Curvature `|C' × C''| / |C'|³` at `t` (zero where the velocity vanishes).
    fn curvature_at(&self, t: f64) -> f64 {
        let e = self.eval(t);
        let s = e.d1.norm();
        if s <= Tolerance::ZERO_LENGTH {
            return 0.0;
        }
        e.d1.cross(&e.d2).norm() / (s * s * s)
    }

    /// A box containing the curve over `range` (clipped to the domain; periodic curves
    /// accept any range up to one period long). Exact for
    /// analytic curves; for NURBS it is the bound of the control points, which is
    /// conservative.
    fn bounding_box(&self, range: Interval) -> Aabb3;

    /// The point of the curve, restricted to `range` (clipped like
    /// [`Curve3::bounding_box`]), nearest to `p`. The returned parameter lies in the clipped
    /// range; if that range is empty, `t` and `point` are NaN and `distance` is infinite.
    ///
    /// The default implementation samples the range ([`Curve3::sample_hint`] samples), then
    /// polishes every sampled local minimum with Newton's method; analytic curves override
    /// it with closed forms. When several points are equally near (the centre of a circle),
    /// any one of them is returned.
    fn closest_point(&self, p: &Point3, range: Interval) -> CurveProjection3 {
        let range = clip_range(self.domain(), self.period(), range);
        let r = numeric::project_on_curve(
            |t| {
                let e = self.eval(t);
                [e.point.coords, e.d1, e.d2]
            },
            &p.coords,
            range,
            self.sample_hint(),
            self.period(),
        );
        let point = self.point_at(r.t);
        CurveProjection3 {
            t: r.t,
            point,
            distance: (point - p).norm(),
        }
    }

    /// [`Curve3::closest_point`] over the whole domain.
    fn project(&self, p: &Point3) -> CurveProjection3 {
        self.closest_point(p, self.domain())
    }

    /// The parameter at which the curve passes through `p`, if it does within
    /// `tol.linear` (point inversion).
    fn parameter_of(&self, p: &Point3, tol: &Tolerance) -> Option<f64> {
        let proj = self.project(p);
        (proj.distance <= tol.linear).then_some(proj.t)
    }

    /// How many samples numeric algorithms should take over the domain to resolve the
    /// curve's shape (seeding projections, subdivision). Analytic curves need few.
    fn sample_hint(&self) -> usize {
        16
    }

    /// The curve moved by a rigid motion and uniform scale. The parameterisation is
    /// preserved: `transformed(xf).point_at(t) == xf * point_at(t)`.
    fn transformed(&self, xf: &Similarity3) -> Self
    where
        Self: Sized;
}

/// A parametric curve in a 2D plane (a sketch plane or a surface's parameter space).
///
/// Same contract as [`Curve3`].
pub trait Curve2: std::fmt::Debug + Send + Sync {
    /// The natural parameter interval of the curve.
    fn domain(&self) -> Interval;

    /// The period, if the curve is closed and periodic in its parameter.
    fn period(&self) -> Option<f64> {
        None
    }

    /// The point and its first two derivatives at `t`.
    fn eval(&self, t: f64) -> CurveEval2;

    /// The point at parameter `t`.
    fn point_at(&self, t: f64) -> Point2 {
        self.eval(t).point
    }

    /// The first derivative (velocity, *not* normalised) at `t`.
    fn tangent_at(&self, t: f64) -> Vector2 {
        self.eval(t).d1
    }

    /// The second derivative at `t`.
    fn second_derivative_at(&self, t: f64) -> Vector2 {
        self.eval(t).d2
    }

    /// The unit tangent at `t`, or `None` where the curve has zero velocity.
    fn unit_tangent_at(&self, t: f64) -> Option<UnitVector2> {
        UnitVector2::try_new(self.tangent_at(t), Tolerance::ZERO_LENGTH)
    }

    /// Signed curvature `(C' × C'') / |C'|³` at `t`: positive where the curve turns left
    /// (counter-clockwise).
    fn curvature_at(&self, t: f64) -> f64 {
        let e = self.eval(t);
        let s = e.d1.norm();
        if s <= Tolerance::ZERO_LENGTH {
            return 0.0;
        }
        e.d1.perp(&e.d2) / (s * s * s)
    }

    /// A box containing the curve over `range` (intersected with the domain).
    fn bounding_box(&self, range: Interval) -> Aabb2;

    /// The point of the curve, restricted to `range`, nearest to `p`. See
    /// [`Curve3::closest_point`].
    fn closest_point(&self, p: &Point2, range: Interval) -> CurveProjection2 {
        let range = clip_range(self.domain(), self.period(), range);
        let r = numeric::project_on_curve(
            |t| {
                let e = self.eval(t);
                [e.point.coords, e.d1, e.d2]
            },
            &p.coords,
            range,
            self.sample_hint(),
            self.period(),
        );
        let point = self.point_at(r.t);
        CurveProjection2 {
            t: r.t,
            point,
            distance: (point - p).norm(),
        }
    }

    /// [`Curve2::closest_point`] over the whole domain.
    fn project(&self, p: &Point2) -> CurveProjection2 {
        self.closest_point(p, self.domain())
    }

    /// The parameter at which the curve passes through `p`, if it does within
    /// `tol.linear`.
    fn parameter_of(&self, p: &Point2, tol: &Tolerance) -> Option<f64> {
        let proj = self.project(p);
        (proj.distance <= tol.linear).then_some(proj.t)
    }

    /// How many samples numeric algorithms should take over the domain.
    fn sample_hint(&self) -> usize {
        16
    }

    /// The curve moved by a rigid motion and uniform scale, preserving parameterisation.
    fn transformed(&self, xf: &Similarity2) -> Self
    where
        Self: Sized;
}

/// Restrict a query range to where a curve is defined. Periodic curves are defined
/// everywhere, so their ranges are only shortened to at most one period; others are
/// intersected with the domain.
pub(crate) fn clip_range(domain: Interval, period: Option<f64>, range: Interval) -> Interval {
    match period {
        _ if range.is_empty() => Interval::EMPTY,
        // An unbounded query on a periodic curve means "anywhere": one full period.
        Some(_) if !range.min.is_finite() => domain,
        Some(p) if range.length() > p => Interval {
            min: range.min,
            max: range.min + p,
        },
        Some(_) => range,
        None => range.intersection(&domain),
    }
}

/// The counter-clockwise angular range from `start` to `end`, adding whole turns to `end`
/// until it is greater than `start` (so `(5.5, 0.5)` is `[5.5, 0.5 + 2π]`).
pub(crate) fn ccw_range(start: f64, mut end: f64) -> Interval {
    let tau = std::f64::consts::TAU;
    if end <= start {
        end += ((start - end) / tau).floor() * tau + tau;
    }
    Interval {
        min: start,
        max: end,
    }
}

/// Intersect a query range with a trim range on a curve that may be periodic: the query
/// is first shifted by whole periods to overlap the trim if it can.
pub(crate) fn trim_intersection(period: Option<f64>, trim: Interval, query: Interval) -> Interval {
    let direct = query.intersection(&trim);
    let Some(p) = period else { return direct };
    if !direct.is_empty() || !query.is_finite() {
        return direct;
    }
    let k = ((trim.min - query.min) / p).ceil();
    for shift in [k * p, (k - 1.0) * p] {
        let q = Interval {
            min: query.min + shift,
            max: query.max + shift,
        };
        let r = q.intersection(&trim);
        if !r.is_empty() {
            return r;
        }
    }
    direct
}

/// The projection result for an empty query range: no point, infinite distance.
pub(crate) const NO_PROJECTION3: CurveProjection3 = CurveProjection3 {
    t: f64::NAN,
    point: Point3::new(f64::NAN, f64::NAN, f64::NAN),
    distance: f64::INFINITY,
};

/// The 2D counterpart of [`NO_PROJECTION3`].
pub(crate) const NO_PROJECTION2: CurveProjection2 = CurveProjection2 {
    t: f64::NAN,
    point: Point2::new(f64::NAN, f64::NAN),
    distance: f64::INFINITY,
};

/// A curve restricted to a sub-interval of its parameter domain: a line segment, a
/// circular arc, a piece of a spline.
///
/// The parameterisation is the basis curve's own (no rescaling to `[0, 1]`), so parameters
/// can be passed between the trimmed and untrimmed curve unchanged.
#[derive(Debug, Clone, PartialEq)]
pub struct Trimmed<C> {
    /// The underlying (carrier) curve.
    pub basis: C,
    /// The kept parameter interval, inside the basis domain.
    pub range: Interval,
}

impl<C> Trimmed<C> {
    /// Restrict `basis` to `range`. For periodic curves `range.max` may exceed the domain's
    /// end (an arc crossing angle zero is `[5.5, 7.0]` on a circle); its length must not
    /// exceed one period. Queries on a trimmed periodic curve are shifted by whole periods
    /// to meet the trim range, so `[0, 0.5]` addresses the same piece as `[2π, 2π + 0.5]`.
    pub fn new(basis: C, range: Interval) -> Self {
        Self { basis, range }
    }
}

impl<C: Curve3> Curve3 for Trimmed<C> {
    fn domain(&self) -> Interval {
        self.range
    }

    fn eval(&self, t: f64) -> CurveEval3 {
        self.basis.eval(t)
    }

    fn bounding_box(&self, range: Interval) -> Aabb3 {
        let r = trim_intersection(self.basis.period(), self.range, range);
        if r.is_empty() {
            return Aabb3::EMPTY;
        }
        self.basis.bounding_box(r)
    }

    fn closest_point(&self, p: &Point3, range: Interval) -> CurveProjection3 {
        let r = trim_intersection(self.basis.period(), self.range, range);
        if r.is_empty() {
            return NO_PROJECTION3;
        }
        self.basis.closest_point(p, r)
    }

    fn sample_hint(&self) -> usize {
        self.basis.sample_hint()
    }

    fn transformed(&self, xf: &Similarity3) -> Self {
        Self {
            basis: self.basis.transformed(xf),
            range: self.range,
        }
    }
}

impl<C: Curve2> Curve2 for Trimmed<C> {
    fn domain(&self) -> Interval {
        self.range
    }

    fn eval(&self, t: f64) -> CurveEval2 {
        self.basis.eval(t)
    }

    fn bounding_box(&self, range: Interval) -> Aabb2 {
        let r = trim_intersection(self.basis.period(), self.range, range);
        if r.is_empty() {
            return Aabb2::EMPTY;
        }
        self.basis.bounding_box(r)
    }

    fn closest_point(&self, p: &Point2, range: Interval) -> CurveProjection2 {
        let r = trim_intersection(self.basis.period(), self.range, range);
        if r.is_empty() {
            return NO_PROJECTION2;
        }
        self.basis.closest_point(p, r)
    }

    fn sample_hint(&self) -> usize {
        self.basis.sample_hint()
    }

    fn transformed(&self, xf: &Similarity2) -> Self {
        Self {
            basis: self.basis.transformed(xf),
            range: self.range,
        }
    }
}
