//! The parametric [`Surface`] trait.

use c360_core_math::{
    Aabb3, Interval, Point2, Point3, Similarity3, Tolerance, UnitVector3, Vector3,
};

use crate::numeric;

/// A rectangular parameter domain `u × v`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceDomain {
    /// Range of the first parameter.
    pub u: Interval,
    /// Range of the second parameter.
    pub v: Interval,
}

impl SurfaceDomain {
    /// The domain `u × v`.
    pub fn new(u: Interval, v: Interval) -> Self {
        Self { u, v }
    }

    /// Whether `(u, v)` lies in the domain.
    pub fn contains(&self, u: f64, v: f64) -> bool {
        self.u.contains(u) && self.v.contains(v)
    }

    /// The overlap of two domains.
    pub fn intersection(&self, other: &Self) -> Self {
        Self {
            u: self.u.intersection(&other.u),
            v: self.v.intersection(&other.v),
        }
    }

    /// Whether either range is empty.
    pub fn is_empty(&self) -> bool {
        self.u.is_empty() || self.v.is_empty()
    }
}

/// A point on a surface with its partial derivatives up to second order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceEval {
    /// `S(u, v)`.
    pub point: Point3,
    /// `∂S/∂u`.
    pub du: Vector3,
    /// `∂S/∂v`.
    pub dv: Vector3,
    /// `∂²S/∂u²`.
    pub duu: Vector3,
    /// `∂²S/∂u∂v`.
    pub duv: Vector3,
    /// `∂²S/∂v²`.
    pub dvv: Vector3,
}

impl SurfaceEval {
    /// The unit normal `Su × Sv / |Su × Sv|`, or `None` at a singular point (a sphere's
    /// pole, a cone's apex).
    pub fn normal(&self) -> Option<UnitVector3> {
        UnitVector3::try_new(self.du.cross(&self.dv), Tolerance::ZERO_LENGTH)
    }
}

/// The result of projecting a point onto a surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceProjection {
    /// First parameter of the closest point.
    pub u: f64,
    /// Second parameter of the closest point.
    pub v: f64,
    /// The closest point on the surface.
    pub point: Point3,
    /// Distance from the query point to `point`.
    pub distance: f64,
}

impl SurfaceProjection {
    /// `(u, v)` as a point in parameter space.
    pub fn uv(&self) -> Point2 {
        Point2::new(self.u, self.v)
    }
}

/// A parametric surface `S(u, v)` in model space.
///
/// # Contract
///
/// - Defined on [`Surface::domain`], which may be unbounded in either direction (planes,
///   cylinders).
/// - The geometric normal is `Su × Sv`; for closed analytic surfaces it points outward.
///   Faces in `topology` carry their own orientation flag on top of this.
/// - Periodic directions satisfy `S(u + period_u, v) = S(u, v)`; the domain is exactly one
///   period in that direction.
/// - Object safe; methods returning `Self` are excluded from the vtable.
pub trait Surface: std::fmt::Debug + Send + Sync {
    /// The natural parameter domain.
    fn domain(&self) -> SurfaceDomain;

    /// The period in `u`, if the surface is closed in `u`.
    fn period_u(&self) -> Option<f64> {
        None
    }

    /// The period in `v`, if the surface is closed in `v`.
    fn period_v(&self) -> Option<f64> {
        None
    }

    /// Point and partial derivatives up to second order at `(u, v)`.
    fn eval(&self, u: f64, v: f64) -> SurfaceEval;

    /// The point at `(u, v)`.
    fn point_at(&self, u: f64, v: f64) -> Point3 {
        self.eval(u, v).point
    }

    /// The unit normal at `(u, v)`, or `None` at a singular point.
    fn normal_at(&self, u: f64, v: f64) -> Option<UnitVector3> {
        self.eval(u, v).normal()
    }

    /// A box containing the surface over `domain` (intersected with the natural domain).
    fn bounding_box(&self, domain: SurfaceDomain) -> Aabb3;

    /// The point of the surface, restricted to `domain`, nearest to `p`.
    ///
    /// The default implementation samples a grid ([`Surface::sample_hint`]) and polishes
    /// the best grid points with a damped Newton iteration; analytic surfaces override it
    /// with closed forms.
    fn closest_point(&self, p: &Point3, domain: SurfaceDomain) -> SurfaceProjection {
        let d = clip_domain(self, domain);
        let eval = |u: f64, v: f64| {
            let e = self.eval(u, v);
            [e.point.coords, e.du, e.dv, e.duu, e.duv, e.dvv]
        };
        let r = numeric::project_on_surface(
            &eval,
            &p.coords,
            d.u,
            d.v,
            self.sample_hint(),
            (self.period_u(), self.period_v()),
        );
        let point = self.point_at(r.u, r.v);
        SurfaceProjection {
            u: r.u,
            v: r.v,
            point,
            distance: (point - p).norm(),
        }
    }

    /// [`Surface::closest_point`] over the natural domain.
    fn project(&self, p: &Point3) -> SurfaceProjection {
        self.closest_point(p, self.domain())
    }

    /// Inverse evaluation: the `(u, v)` at which the surface passes through `p`, if it does
    /// within `tol.linear`.
    fn parameters_of(&self, p: &Point3, tol: &Tolerance) -> Option<Point2> {
        let proj = self.project(p);
        (proj.distance <= tol.linear).then(|| proj.uv())
    }

    /// Grid resolution `(nu, nv)` numeric algorithms should use over the natural domain.
    fn sample_hint(&self) -> (usize, usize) {
        (16, 16)
    }

    /// The surface moved by a rigid motion and uniform scale, preserving parameterisation.
    fn transformed(&self, xf: &Similarity3) -> Self
    where
        Self: Sized;
}

/// Clip a query domain like [`crate::curve::clip_range`], per direction.
pub(crate) fn clip_domain<S: Surface + ?Sized>(s: &S, d: SurfaceDomain) -> SurfaceDomain {
    let nat = s.domain();
    SurfaceDomain {
        u: crate::curve::clip_range(nat.u, s.period_u(), d.u),
        v: crate::curve::clip_range(nat.v, s.period_v(), d.v),
    }
}
