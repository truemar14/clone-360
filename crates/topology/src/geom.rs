//! Geometry attached to topology: edge curves, face surfaces and p-curves.
//!
//! Edge curves are `c360-geometry` curves ([`Line3`], [`Circle3`], [`Ellipse3`] and
//! [`NurbsCurve3`]) wrapped in the closed [`EdgeCurve`] enum. `c360-geometry` defines the [`Surface`] trait but no analytic
//! surfaces yet, so this module carries a small closed set (plane, cylinder, cone, sphere,
//! torus) in [`FaceSurface`], which implements that trait. When the geometry crate
//! publishes its own analytic surfaces, the variants will wrap those instead.
//!
//! Conventions shared by every surface here:
//!
//! - Each surface is placed by a right-handed [`Frame3`]; the seam of a periodic direction
//!   is at parameter 0 (the frame's `x` axis).
//! - The natural normal is `∂S/∂u × ∂S/∂v`; [`FaceSurface::normal_at`] returns it
//!   normalised, computed analytically so it is defined at poles and apexes too.
//! - The inherent `point_at`, `normal_at` and `transformed` take `(u, v)` as a [`Point2`]
//!   and are what topology uses; the [`Surface`] trait methods of the same names agree
//!   with them.

use std::f64::consts::TAU;
use std::sync::{Arc, LazyLock};

use c360_core_math::{Aabb3, Frame3, Interval, Point2, Point3, Similarity3, Vector2, Vector3};
use c360_geometry::{
    Circle3, Curve2, Curve3, Ellipse3, Line3, NurbsCurve2, NurbsCurve3, NurbsSurface, Surface,
    SurfaceDomain, SurfaceEval, SurfaceProjection,
};

/// How finely curved geometry is sampled for display, meshing and bounding boxes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SamplingTolerance {
    /// Maximum distance between a chord and the true curve (model units).
    pub chord: f64,
    /// Maximum angle subtended by one segment (radians).
    pub angle: f64,
    /// Every segment count derived from `chord` and `angle` is multiplied by this (at
    /// least 1), so a sampling with `subdivisions = 2` splits each segment of the one with
    /// `subdivisions = 1` exactly in half.
    pub subdivisions: usize,
}

impl SamplingTolerance {
    /// Sampling within `chord` (model units) and `angle` (radians), without extra
    /// subdivision.
    pub const fn new(chord: f64, angle: f64) -> Self {
        Self {
            chord,
            angle,
            subdivisions: 1,
        }
    }
}

/// Number of segments needed to approximate an arc of `radius` spanning `sweep` radians
/// within `opts`.
pub fn arc_segments(radius: f64, sweep: f64, opts: &SamplingTolerance) -> usize {
    let sweep = sweep.abs();
    if sweep.is_nan() || sweep <= 0.0 {
        return 1;
    }
    let mut step = opts.angle;
    if radius > opts.chord {
        step = step.min(2.0 * (1.0 - opts.chord / radius).acos());
    }
    let n = (sweep / step.max(1e-6)).ceil();
    ((n as usize).clamp(1, 4096) * opts.subdivisions.max(1)).min(4096)
}

/// The range of `a·cos t + b·sin t` over `range`.
fn trig_extent(a: f64, b: f64, range: Interval) -> (f64, f64) {
    let f = |t: f64| a * t.cos() + b * t.sin();
    let amp = a.hypot(b);
    if range.length() >= TAU {
        return (-amp, amp);
    }
    let (x, y) = (f(range.min), f(range.max));
    let (mut lo, mut hi) = (x.min(y), x.max(y));
    // Extremes at t = φ + kπ where φ = atan2(b, a).
    let phi = b.atan2(a);
    let pi = std::f64::consts::PI;
    let mut t = phi + ((range.min - phi) / pi).ceil() * pi;
    while t <= range.max {
        lo = lo.min(f(t));
        hi = hi.max(f(t));
        t += pi;
    }
    (lo, hi)
}

/// The range of `c0 + c1·t` over `range`, without `0 · ∞` turning into NaN.
fn linear_extent(c0: f64, c1: f64, range: Interval) -> (f64, f64) {
    if c1 == 0.0 {
        return (c0, c0);
    }
    let (x, y) = (c0 + c1 * range.min, c0 + c1 * range.max);
    (x.min(y), x.max(y))
}

/// A plane through a polygon: `z` along its Newell normal (so the polygon is
/// counter-clockwise about `z`), origin at the first point and `x` towards the first
/// point distinct from it. `None` for an empty polygon.
pub fn polygon_plane(points: &[Point3]) -> Option<Frame3> {
    let mut n = Vector3::zeros();
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        n.x += (a.y - b.y) * (a.z + b.z);
        n.y += (a.z - b.z) * (a.x + b.x);
        n.z += (a.x - b.x) * (a.y + b.y);
    }
    let origin = *points.first()?;
    let x_hint = points
        .iter()
        .map(|p| p - origin)
        .find(|d| d.norm() > 0.0)
        .unwrap_or_else(Vector3::x);
    Frame3::new(origin, n, x_hint).or_else(|| Frame3::from_normal(origin, n))
}

fn radial(f: &Frame3, u: f64) -> Vector3 {
    f.x.into_inner() * u.cos() + f.y.into_inner() * u.sin()
}

/// The curve underlying an edge.
///
/// Cloning is cheap: NURBS curves are shared behind an [`Arc`].
#[derive(Debug, Clone, PartialEq)]
pub enum EdgeCurve {
    /// A straight line; edges built by the kernel use `t ∈ [0, 1]` from start to end.
    Line(Line3),
    /// A circle parameterised by angle; arcs are bounded by the edge's parameter range.
    Circle(Circle3),
    /// An ellipse parameterised by eccentric angle (oblique plane cuts of cylinders).
    Ellipse(Ellipse3),
    /// A NURBS curve (general intersection curves, imported and swept geometry). Not
    /// periodic: closed NURBS edges have equal end points and span the whole domain.
    Nurbs(Arc<NurbsCurve3>),
}

impl EdgeCurve {
    /// The line with `t = 0` at `a` and `t = 1` at `b` (no degeneracy check; topology
    /// guarantees distinct vertices where it matters).
    pub fn line_between(a: Point3, b: Point3) -> Self {
        Self::Line(Line3 {
            origin: a,
            direction: b - a,
        })
    }

    /// The curve as a trait object.
    pub fn curve(&self) -> &dyn Curve3 {
        match self {
            Self::Line(c) => c,
            Self::Circle(c) => c,
            Self::Ellipse(c) => c,
            Self::Nurbs(c) => c.as_ref(),
        }
    }

    /// Whether the curve is periodic in its parameter (circles and ellipses).
    pub fn is_periodic(&self) -> bool {
        matches!(self, Self::Circle(_) | Self::Ellipse(_))
    }

    /// The point at parameter `t`.
    pub fn point_at(&self, t: f64) -> Point3 {
        self.curve().point_at(t)
    }

    /// The first derivative at `t`.
    pub fn tangent_at(&self, t: f64) -> Vector3 {
        self.curve().tangent_at(t)
    }

    /// The parameter of the closest point to `p` within `[t0, t1]`.
    pub fn param_in(&self, p: &Point3, t0: f64, t1: f64) -> f64 {
        self.curve()
            .closest_point(p, c360_core_math::Interval::new(t0, t1))
            .t
    }

    /// Parameters at which to sample `[t0, t1]` (inclusive), meeting `opts`. Full circles
    /// get at least three segments so they never collapse.
    pub fn sample_params(&self, t0: f64, t1: f64, opts: &SamplingTolerance) -> Vec<f64> {
        let full = |n: usize| {
            if (t1 - t0).abs() >= TAU - 1e-9 {
                n.max(3 * opts.subdivisions.max(1))
            } else {
                n
            }
        };
        let n = match self {
            Self::Line(_) => 1,
            Self::Circle(c) => full(arc_segments(c.radius, t1 - t0, opts)),
            // The tightest curvature of an ellipse is at the ends of its major axis,
            // radius b²/a.
            Self::Ellipse(e) => full(arc_segments(
                e.minor_radius * e.minor_radius / e.major_radius,
                t1 - t0,
                opts,
            )),
            Self::Nurbs(c) => nurbs_segments(c, t0, t1, opts),
        };
        (0..=n)
            .map(|i| t0 + (t1 - t0) * (i as f64) / (n as f64))
            .collect()
    }

    /// The exact bounding box of the curve over `[t0, t1]`.
    pub fn bounding_box(&self, t0: f64, t1: f64) -> Aabb3 {
        self.curve().bounding_box(Interval::new(t0, t1))
    }

    /// Apply a similarity; parameters are preserved.
    pub fn transformed(&self, xf: &Similarity3) -> Self {
        match self {
            Self::Line(c) => Self::Line(c.transformed(xf)),
            Self::Circle(c) => Self::Circle(c.transformed(xf)),
            Self::Ellipse(c) => Self::Ellipse(c.transformed(xf)),
            Self::Nurbs(c) => Self::Nurbs(Arc::new(c.transformed(xf))),
        }
    }
}

/// Segments for a NURBS edge over `[t0, t1]`: enough that the tangent turns by at most
/// the angle tolerance and the chord error stays within the chord tolerance, estimated
/// from dense samples of the curvature.
fn nurbs_segments(c: &NurbsCurve3, t0: f64, t1: f64, opts: &SamplingTolerance) -> usize {
    let probe = (c.sample_hint() * 2).clamp(16, 512);
    let mut turn = 0.0;
    let mut max_k: f64 = 0.0;
    let mut length = 0.0;
    let mut prev: Option<(Point3, Vector3)> = None;
    for i in 0..=probe {
        let t = t0 + (t1 - t0) * i as f64 / probe as f64;
        let e = c.eval(t);
        max_k = max_k.max(c.curvature_at(t));
        if let Some((p, d)) = prev {
            length += (e.point - p).norm();
            let (a, b) = (d.norm(), e.d1.norm());
            if a > 0.0 && b > 0.0 {
                turn += (d.dot(&e.d1) / (a * b)).clamp(-1.0, 1.0).acos();
            }
        }
        prev = Some((e.point, e.d1));
    }
    let by_angle = (turn / opts.angle.max(1e-6)).ceil();
    // Sagitta of a chord of length s on radius 1/k is about k s² / 8.
    let by_chord = if max_k > 0.0 && opts.chord.is_finite() {
        (length / (8.0 * opts.chord / max_k).sqrt()).ceil()
    } else {
        0.0
    };
    let n = by_angle.max(by_chord).max(1.0) as usize;
    (n.clamp(1, 4096) * opts.subdivisions.max(1)).min(4096)
}

/// An edge's image in a face's `(u, v)` parameter space, as a function of the *edge's*
/// parameter `t`.
///
/// Most analytic edges on analytic surfaces map affinely (`uv(t) = origin + t·dir`);
/// general intersection curves and plane cuts of spheres and tori need a spline.
#[derive(Debug, Clone, PartialEq)]
pub enum PCurve {
    /// `uv(t) = origin + t·dir`.
    Linear {
        /// `(u, v)` at edge parameter `t = 0`.
        origin: Point2,
        /// Change of `(u, v)` per unit edge parameter.
        dir: Vector2,
    },
    /// A 2D NURBS curve whose parameter is the edge parameter (its domain covers the
    /// edge's range).
    Spline(Arc<NurbsCurve2>),
}

impl PCurve {
    /// The affine p-curve `uv(t) = origin + t·dir`.
    pub const fn new(origin: Point2, dir: Vector2) -> Self {
        Self::Linear { origin, dir }
    }

    /// `(u, v)` at edge parameter `t`.
    pub fn uv_at(&self, t: f64) -> Point2 {
        match self {
            Self::Linear { origin, dir } => origin + dir * t,
            Self::Spline(c) => c.point_at(t),
        }
    }

    /// The p-curve with `u` scaled by `su` and `v` by `sv` (surface parameters scale this
    /// way under a uniform scaling of the model).
    pub fn scaled(&self, su: f64, sv: f64) -> Self {
        let s = |p: Vector2| Vector2::new(p.x * su, p.y * sv);
        match self {
            Self::Linear { origin, dir } => Self::Linear {
                origin: Point2::from(s(origin.coords)),
                dir: s(*dir),
            },
            Self::Spline(c) => Self::Spline(Arc::new(c.map_points(|p| s(*p)))),
        }
    }
}

/// A plane `origin + u·x + v·y` with normal `z`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    /// Placement; `frame.z` is the normal.
    pub frame: Frame3,
}

/// A circular cylinder `origin + r·radial(u) + v·z`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cylinder {
    /// Axis placement; the seam is at `u = 0`.
    pub frame: Frame3,
    /// Radius, strictly positive.
    pub radius: f64,
}

/// A circular cone `origin + (r + v·sin a)·radial(u) + v·cos a·z`; `v` is slant distance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cone {
    /// Axis placement; `origin` is the centre of the reference circle.
    pub frame: Frame3,
    /// Radius of the reference circle at `v = 0`.
    pub radius: f64,
    /// Angle between the generatrix and the axis, in `(−π, π)`; negative when the radius
    /// shrinks with `v`.
    pub half_angle: f64,
}

/// A sphere `center + r(cos v·radial(u) + sin v·z)`; `v` is latitude in `[−π/2, π/2]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sphere {
    /// Centre and orientation; the poles are on `frame.z`.
    pub frame: Frame3,
    /// Radius, strictly positive.
    pub radius: f64,
}

/// A torus `center + (R + r cos v)·radial(u) + r sin v·z`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Torus {
    /// Centre and axis.
    pub frame: Frame3,
    /// Distance from the axis to the tube centre.
    pub major_radius: f64,
    /// Tube radius.
    pub minor_radius: f64,
}

/// The surface underlying a face.
///
/// Cloning is cheap: NURBS surfaces are shared behind an [`Arc`].
#[derive(Debug, Clone, PartialEq)]
pub enum FaceSurface {
    /// A plane.
    Plane(Plane),
    /// A circular cylinder.
    Cylinder(Cylinder),
    /// A circular cone.
    Cone(Cone),
    /// A sphere.
    Sphere(Sphere),
    /// A torus.
    Torus(Torus),
    /// A NURBS surface (lofts, sweeps along curves, imported B-spline faces), in its own
    /// knot parameters. Never periodic: a closed NURBS face carries a seam edge like any
    /// other, and its coedges always carry p-curves (or get them by projection).
    Nurbs(Arc<NurbsSurface>),
}

/// The frame reported for surfaces that have none (NURBS).
static WORLD_FRAME: LazyLock<Frame3> = LazyLock::new(Frame3::world);

impl FaceSurface {
    /// The plane with the given frame.
    pub fn plane(frame: Frame3) -> Self {
        Self::Plane(Plane { frame })
    }

    /// The surface's placement frame.
    pub fn frame(&self) -> &Frame3 {
        match self {
            Self::Plane(s) => &s.frame,
            Self::Cylinder(s) => &s.frame,
            Self::Cone(s) => &s.frame,
            Self::Sphere(s) => &s.frame,
            Self::Torus(s) => &s.frame,
            Self::Nurbs(_) => &WORLD_FRAME,
        }
    }

    /// A NURBS face surface.
    pub fn nurbs(surface: NurbsSurface) -> Self {
        Self::Nurbs(Arc::new(surface))
    }

    /// The NURBS surface, if this is one.
    pub fn as_nurbs(&self) -> Option<&NurbsSurface> {
        match self {
            Self::Nurbs(s) => Some(s),
            _ => None,
        }
    }

    /// Whether this is an analytic surface (anything but NURBS).
    pub fn is_analytic(&self) -> bool {
        !matches!(self, Self::Nurbs(_))
    }

    /// Whether this is a plane.
    pub fn is_planar(&self) -> bool {
        matches!(self, Self::Plane(_))
    }

    /// The point at `(u, v)`.
    pub fn point_at(&self, uv: Point2) -> Point3 {
        let (u, v) = (uv.x, uv.y);
        if let Self::Nurbs(s) = self {
            return Surface::point_at(s.as_ref(), u, v);
        }
        let f = self.frame();
        let (x, y, z) = (f.x.into_inner(), f.y.into_inner(), f.z.into_inner());
        match self {
            Self::Plane(_) => f.origin + x * u + y * v,
            Self::Cylinder(s) => f.origin + radial(f, u) * s.radius + z * v,
            Self::Cone(s) => {
                let (sa, ca) = s.half_angle.sin_cos();
                f.origin + radial(f, u) * (s.radius + v * sa) + z * (v * ca)
            }
            Self::Sphere(s) => f.origin + (radial(f, u) * v.cos() + z * v.sin()) * s.radius,
            Self::Torus(s) => {
                f.origin
                    + radial(f, u) * (s.major_radius + s.minor_radius * v.cos())
                    + z * (s.minor_radius * v.sin())
            }
            Self::Nurbs(_) => unreachable!("handled above"),
        }
    }

    /// The unit natural normal (direction of `∂S/∂u × ∂S/∂v`) at `(u, v)`.
    pub fn normal_at(&self, uv: Point2) -> Vector3 {
        let (u, v) = (uv.x, uv.y);
        if let Self::Nurbs(s) = self {
            return nurbs_normal(s, u, v);
        }
        let f = self.frame();
        let z = f.z.into_inner();
        match self {
            Self::Plane(_) => z,
            Self::Cylinder(_) => radial(f, u),
            Self::Cone(s) => {
                let (sa, ca) = s.half_angle.sin_cos();
                let n = radial(f, u) * ca - z * sa;
                if s.radius + v * sa < 0.0 { -n } else { n }
            }
            Self::Sphere(_) | Self::Torus(_) => radial(f, u) * v.cos() + z * v.sin(),
            Self::Nurbs(_) => unreachable!("handled above"),
        }
    }

    /// The parameters of the surface point closest to `p` (exact for points on the
    /// surface). Periodic `u`, and torus `v`, are returned in `[0, 2π)`.
    pub fn param_of(&self, p: &Point3) -> Point2 {
        if let Self::Nurbs(s) = self {
            return nurbs_project(s, p).uv();
        }
        let l = self.frame().to_local(p);
        let u = l.y.atan2(l.x).rem_euclid(TAU);
        let rho = l.x.hypot(l.y);
        match self {
            Self::Plane(_) => Point2::new(l.x, l.y),
            Self::Cylinder(_) => Point2::new(u, l.z),
            Self::Cone(s) => {
                let (sa, ca) = s.half_angle.sin_cos();
                Point2::new(u, (rho - s.radius) * sa + l.z * ca)
            }
            Self::Sphere(_) => Point2::new(u, l.z.atan2(rho)),
            Self::Torus(s) => Point2::new(u, l.z.atan2(rho - s.major_radius).rem_euclid(TAU)),
            Self::Nurbs(_) => unreachable!("handled above"),
        }
    }

    /// A signed distance-like function that is zero exactly on the surface, positive on
    /// the side the natural normal points to, and has unit gradient on the surface
    /// (exact signed distance for planes, cylinders, spheres and tori; for cones, the
    /// distance to the generator line in the half-plane through the axis; for NURBS, the
    /// signed distance to the surface extended past its edges by tangent planes).
    pub fn implicit(&self, p: &Point3) -> f64 {
        if let Self::Nurbs(s) = self {
            // Over the surface, the offset from the foot point is along the normal, so
            // this is the signed distance. Past an edge the foot point is on the boundary
            // and this is the distance to the tangent plane there: the surface extended
            // by its tangent planes, which keeps the value continuous and its sign stable.
            let pr = nurbs_project(s, p);
            return (p - pr.point).dot(&self.normal_at(pr.uv()));
        }
        let l = self.frame().to_local(p);
        let rho = l.x.hypot(l.y);
        match self {
            Self::Plane(_) => l.z,
            Self::Cylinder(s) => rho - s.radius,
            Self::Cone(s) => {
                let (sa, ca) = s.half_angle.sin_cos();
                (rho - s.radius) * ca - l.z * sa
            }
            Self::Sphere(s) => (l.x * l.x + l.y * l.y + l.z * l.z).sqrt() - s.radius,
            Self::Torus(s) => (rho - s.major_radius).hypot(l.z) - s.minor_radius,
            Self::Nurbs(_) => unreachable!("handled above"),
        }
    }

    /// Whether `self` and `other` are the same point set (either orientation), within
    /// `tol` (a length) and a matching angular tolerance.
    pub fn same_surface(&self, other: &FaceSurface, tol: f64) -> bool {
        let (fa, fb) = (self.frame(), other.frame());
        let (za, zb) = (fa.z.into_inner(), fb.z.into_inner());
        let parallel = za.cross(&zb).norm() <= 1e-9;
        let on_axis = |p: &Point3, f: &Frame3| {
            let d = p - f.origin;
            (d - f.z.into_inner() * d.dot(&f.z)).norm() <= tol
        };
        let near = |a: f64, b: f64| (a - b).abs() <= tol;
        match (self, other) {
            (Self::Nurbs(a), Self::Nurbs(b)) => {
                Arc::ptr_eq(a, b)
                    || same_nurbs(a, b, tol)
                    || nurbs_lies_on(a, other, tol)
                    || nurbs_lies_on(b, self, tol)
            }
            (Self::Nurbs(a), _) => nurbs_lies_on(a, other, tol),
            (_, Self::Nurbs(b)) => nurbs_lies_on(b, self, tol),
            (Self::Plane(_), Self::Plane(_)) => {
                parallel && za.dot(&(fb.origin - fa.origin)).abs() <= tol
            }
            (Self::Cylinder(a), Self::Cylinder(b)) => {
                parallel && on_axis(&fb.origin, fa) && near(a.radius, b.radius)
            }
            (Self::Sphere(a), Self::Sphere(b)) => {
                (fa.origin - fb.origin).norm() <= tol && near(a.radius, b.radius)
            }
            (Self::Torus(a), Self::Torus(b)) => {
                parallel
                    && (fa.origin - fb.origin).norm() <= tol
                    && near(a.major_radius, b.major_radius)
                    && near(a.minor_radius, b.minor_radius)
            }
            (Self::Cone(a), Self::Cone(b)) => {
                if !(parallel && on_axis(&fb.origin, fa)) {
                    return false;
                }
                // Compare apexes and the half-angle measured against the same axis.
                let apex = |c: &Cone| {
                    let (sa, ca) = c.half_angle.sin_cos();
                    // Radius r + v·sin a reaches zero at v = −r / sin a.
                    if sa.abs() < 1e-12 {
                        None
                    } else {
                        let v = -c.radius / sa;
                        Some(c.frame.origin + c.frame.z.into_inner() * (v * ca))
                    }
                };
                // Signed: how fast the radius grows along the common axis, so cones that
                // share an apex but open in opposite directions differ.
                let slope = |c: &Cone, z: Vector3| {
                    let (sa, ca) = c.half_angle.sin_cos();
                    let ca = if c.frame.z.dot(&z) < 0.0 { -ca } else { ca };
                    sa / ca
                };
                match (apex(a), apex(b)) {
                    (Some(pa), Some(pb)) => {
                        (pa - pb).norm() <= tol && (slope(a, za) - slope(b, za)).abs() <= 1e-9
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The axis of a surface of revolution (cylinder, cone, sphere, torus) as a point and
    /// unit direction; `None` for planes. A sphere's axis is its frame's `z`.
    pub fn axis(&self) -> Option<(Point3, Vector3)> {
        let f = self.frame();
        (!self.is_planar() && self.is_analytic()).then(|| (f.origin, f.z.into_inner()))
    }

    /// Distance from `p` to the (untrimmed) surface.
    pub fn distance_to(&self, p: &Point3) -> f64 {
        (self.point_at(self.param_of(p)) - p).norm()
    }

    /// Unit natural normal at the surface point closest to `p`.
    pub fn normal_near(&self, p: &Point3) -> Vector3 {
        self.normal_at(self.param_of(p))
    }

    /// Approximate lengths in model units per unit of `u` and of `v`, used to make
    /// parameter-space triangulation roughly isotropic.
    pub fn uv_scale(&self) -> (f64, f64) {
        match self {
            Self::Plane(_) => (1.0, 1.0),
            Self::Cylinder(s) => (s.radius, 1.0),
            Self::Cone(s) => (s.radius.abs().max(1e-3), 1.0),
            Self::Sphere(s) => (s.radius, s.radius),
            Self::Torus(s) => (s.major_radius + s.minor_radius, s.minor_radius),
            Self::Nurbs(s) => nurbs_uv_scale(s),
        }
    }

    /// Number of grid steps needed across `u_range × v_range` to meet `opts`. Directions
    /// in which the surface is straight need one step.
    pub fn grid_steps(
        &self,
        u_range: (f64, f64),
        v_range: (f64, f64),
        opts: &SamplingTolerance,
    ) -> (usize, usize) {
        let du = u_range.1 - u_range.0;
        let dv = v_range.1 - v_range.0;
        match self {
            Self::Plane(_) => (1, 1),
            Self::Cylinder(s) => (arc_segments(s.radius, du, opts), 1),
            Self::Cone(s) => {
                let sa = s.half_angle.sin();
                let r = (s.radius + v_range.0 * sa)
                    .abs()
                    .max((s.radius + v_range.1 * sa).abs());
                (arc_segments(r, du, opts), 1)
            }
            Self::Sphere(s) => (
                arc_segments(s.radius, du, opts),
                arc_segments(s.radius, dv, opts),
            ),
            Self::Torus(s) => (
                arc_segments(s.major_radius + s.minor_radius, du, opts),
                arc_segments(s.minor_radius, dv, opts),
            ),
            Self::Nurbs(s) => nurbs_grid_steps(s, u_range, v_range, opts),
        }
    }

    /// Apply a similarity. Angular parameters are preserved; length parameters scale as
    /// [`param_scale`](Self::param_scale) says.
    pub fn transformed(&self, xf: &Similarity3) -> Self {
        if let Self::Nurbs(n) = self {
            return Self::Nurbs(Arc::new(Surface::transformed(n.as_ref(), xf)));
        }
        let s = xf.scaling();
        let frame = self.frame().transformed_similarity(xf);
        match self {
            Self::Plane(_) => Self::Plane(Plane { frame }),
            Self::Cylinder(c) => Self::Cylinder(Cylinder {
                frame,
                radius: c.radius * s,
            }),
            Self::Cone(c) => Self::Cone(Cone {
                frame,
                radius: c.radius * s,
                half_angle: c.half_angle,
            }),
            Self::Sphere(c) => Self::Sphere(Sphere {
                frame,
                radius: c.radius * s,
            }),
            Self::Torus(c) => Self::Torus(Torus {
                frame,
                major_radius: c.major_radius * s,
                minor_radius: c.minor_radius * s,
            }),
            Self::Nurbs(_) => unreachable!("handled above"),
        }
    }

    /// Factors by which a uniform scale `s` multiplies this surface's `(u, v)`.
    pub fn param_scale(&self, s: f64) -> (f64, f64) {
        match self {
            Self::Plane(_) => (s, s),
            Self::Cylinder(_) | Self::Cone(_) => (1.0, s),
            Self::Sphere(_) | Self::Torus(_) | Self::Nurbs(_) => (1.0, 1.0),
        }
    }
}

/// The unit normal of a NURBS surface, taking the limit from inside the domain where
/// the surface is degenerate (a collapsed row of control points, a pole).
fn nurbs_normal(s: &NurbsSurface, u: f64, v: f64) -> Vector3 {
    if let Some(n) = Surface::normal_at(s, u, v) {
        return n.into_inner();
    }
    let d = Surface::domain(s);
    for f in [1e-5, 1e-3, 1e-2] {
        let step =
            |x: f64, r: Interval| r.clamp(x + if x >= r.mid() { -f } else { f } * r.length());
        if let Some(n) = Surface::normal_at(s, step(u, d.u), step(v, d.v)) {
            return n.into_inner();
        }
    }
    Surface::normal_at(s, d.u.mid(), d.v.mid()).map_or_else(Vector3::z, |n| n.into_inner())
}

/// Closest point on a NURBS surface over its whole domain.
///
/// Booleans call this thousands of times, so instead of the geometry crate's dense
/// sampling it starts Newton's method from the parameters (Greville abscissae) of the
/// three control points nearest `p`, plus the domain centre, and keeps the best result.
fn nurbs_project(s: &NurbsSurface, p: &Point3) -> SurfaceProjection {
    let greville = |k: &c360_geometry::KnotVector, i: usize| {
        let deg = k.degree();
        let t = k.knots();
        if deg == 0 {
            return 0.5 * (t[i] + t[i + 1]);
        }
        t[i + 1..=i + deg].iter().sum::<f64>() / deg as f64
    };
    let (_, nv) = s.counts();
    let mut near: Vec<(f64, usize)> = s
        .control_points()
        .iter()
        .enumerate()
        .map(|(k, c)| ((c - p).norm_squared(), k))
        .collect();
    let take = near.len().min(3);
    near.select_nth_unstable_by(take - 1, |a, b| a.0.total_cmp(&b.0));
    let d = Surface::domain(s);
    let mut starts: Vec<(f64, f64)> = near[..take]
        .iter()
        .map(|&(_, k)| (greville(s.knots_u(), k / nv), greville(s.knots_v(), k % nv)))
        .collect();
    starts.push((d.u.mid(), d.v.mid()));
    let mut best: Option<SurfaceProjection> = None;
    for (u, v) in starts {
        let (u, v) = nurbs_newton(s, p, u, v, d);
        let point = Surface::point_at(s, u, v);
        let distance = (point - p).norm();
        if best.is_none_or(|b| distance < b.distance) {
            best = Some(SurfaceProjection {
                u,
                v,
                point,
                distance,
            });
        }
    }
    best.expect("at least one start")
}

/// Minimise `|S(u, v) − p|²` from `(u, v)` with damped Newton steps, clamped to `d`.
fn nurbs_newton(
    s: &NurbsSurface,
    p: &Point3,
    mut u: f64,
    mut v: f64,
    d: SurfaceDomain,
) -> (f64, f64) {
    let eps_u = 1e-12 * d.u.length().max(1.0);
    let eps_v = 1e-12 * d.v.length().max(1.0);
    let dist2 = |u: f64, v: f64| (Surface::point_at(s, u, v) - p).norm_squared();
    let mut current = dist2(u, v);
    for _ in 0..30 {
        let e = s.eval(u, v);
        let r = e.point - p;
        let g = c360_core_math::nalgebra::Vector2::new(r.dot(&e.du), r.dot(&e.dv));
        let jtj = c360_core_math::nalgebra::Matrix2::new(
            e.du.dot(&e.du),
            e.du.dot(&e.dv),
            e.du.dot(&e.dv),
            e.dv.dot(&e.dv),
        );
        let h = jtj
            + c360_core_math::nalgebra::Matrix2::new(
                r.dot(&e.duu),
                r.dot(&e.duv),
                r.dot(&e.duv),
                r.dot(&e.dvv),
            );
        let step = h
            .cholesky()
            .map(|c| c.solve(&-g))
            .or_else(|| jtj.cholesky().map(|c| c.solve(&-g)))
            .unwrap_or_else(|| -g / jtj.trace().max(1e-300));
        let mut lambda = 1.0;
        let mut accepted = None;
        for _ in 0..12 {
            let nu = d.u.clamp(u + lambda * step.x);
            let nv = d.v.clamp(v + lambda * step.y);
            let dd = dist2(nu, nv);
            if dd <= current {
                accepted = Some((nu, nv, dd));
                break;
            }
            lambda *= 0.5;
        }
        let Some((nu, nv, dd)) = accepted else { break };
        let done = (nu - u).abs() <= eps_u && (nv - v).abs() <= eps_v;
        (u, v, current) = (nu, nv, dd);
        if done {
            break;
        }
    }
    (u, v)
}

/// Whether every point of NURBS surface `s` lies on `other` (sampled at every knot
/// span's ends and middle, or on a 9 × 9 grid when there are more). Two surfaces are
/// coincident for a boolean when either lies on the other, whatever their extents.
fn nurbs_lies_on(s: &NurbsSurface, other: &FaceSurface, tol: f64) -> bool {
    let d = Surface::domain(s);
    let ticks = |k: &c360_geometry::KnotVector, r: Interval| -> Vec<f64> {
        let knots: Vec<f64> = k.distinct().iter().map(|(t, _)| *t).collect();
        let out: Vec<f64> = knots
            .windows(2)
            .flat_map(|w| [w[0], 0.5 * (w[0] + w[1])])
            .chain(std::iter::once(r.max))
            .collect();
        if out.len() > 9 {
            (0..9).map(|i| r.lerp(i as f64 / 8.0)).collect()
        } else {
            out
        }
    };
    let (us, vs) = (ticks(s.knots_u(), d.u), ticks(s.knots_v(), d.v));
    us.iter().all(|&u| {
        vs.iter()
            .all(|&v| other.distance_to(&Surface::point_at(s, u, v)) <= tol)
    })
}

/// Whether two NURBS surfaces are the same point set: equal knots and control nets within
/// `tol`, or one the other with `u` or `v` (or both) reversed, or transposed.
fn same_nurbs(a: &NurbsSurface, b: &NurbsSurface, tol: f64) -> bool {
    let close = |x: &NurbsSurface, y: &NurbsSurface| {
        x.counts() == y.counts()
            && x.knots_u().degree() == y.knots_u().degree()
            && x.knots_v().degree() == y.knots_v().degree()
            && x.control_points()
                .iter()
                .zip(y.control_points())
                .all(|(p, q)| (p - q).norm() <= tol)
            && x.weights()
                .iter()
                .zip(y.weights())
                .all(|(p, q)| (p - q).abs() <= 1e-9)
            && {
                // Same geometry needs the same knot spacing, up to an affine change.
                let rel = |k: &[f64]| {
                    let (lo, hi) = (k[0], k[k.len() - 1]);
                    k.iter()
                        .map(move |t| (t - lo) / (hi - lo).max(1e-300))
                        .collect::<Vec<_>>()
                };
                let close_knots = |a: &[f64], b: &[f64]| {
                    a.len() == b.len()
                        && rel(a).iter().zip(rel(b)).all(|(x, y)| (x - y).abs() < 1e-9)
                };
                close_knots(x.knots_u().knots(), y.knots_u().knots())
                    && close_knots(x.knots_v().knots(), y.knots_v().knots())
            }
    };
    if close(a, b) {
        return true;
    }
    let t = b.transposed();
    [b, &t].into_iter().any(|c| {
        let ru = reversed_u(c);
        let rv = reversed_u(&c.transposed()).transposed();
        let ruv = reversed_u(&rv);
        [ru, rv, ruv].iter().any(|r| close(a, r))
    }) || close(a, &t)
}

/// The same surface with `u` running the other way.
fn reversed_u(s: &NurbsSurface) -> NurbsSurface {
    let (nu, nv) = s.counts();
    let idx = |i: usize, j: usize| (nu - 1 - i) * nv + j;
    let points = (0..nu)
        .flat_map(|i| (0..nv).map(move |j| (i, j)))
        .map(|(i, j)| s.control_points()[idx(i, j)])
        .collect();
    let weights = (0..nu)
        .flat_map(|i| (0..nv).map(move |j| (i, j)))
        .map(|(i, j)| s.weights()[idx(i, j)])
        .collect();
    NurbsSurface::new(s.knots_u().reversed(), s.knots_v().clone(), points, weights)
        .expect("a reordered valid net is valid")
}

/// Model units per unit of `u` and `v`: control-polygon length over the knot domain,
/// averaged over the rows of the net.
fn nurbs_uv_scale(s: &NurbsSurface) -> (f64, f64) {
    let (nu, nv) = s.counts();
    let pts = s.control_points();
    let d = Surface::domain(s);
    let mut lu = 0.0;
    for j in 0..nv {
        for i in 1..nu {
            lu += (pts[i * nv + j] - pts[(i - 1) * nv + j]).norm();
        }
    }
    let mut lv = 0.0;
    for i in 0..nu {
        for j in 1..nv {
            lv += (pts[i * nv + j] - pts[i * nv + j - 1]).norm();
        }
    }
    let su = lu / nv as f64 / d.u.length().max(1e-300);
    let sv = lv / nu as f64 / d.v.length().max(1e-300);
    let floor = 1e-6 * (su + sv).max(1e-12);
    (su.max(floor), sv.max(floor))
}

/// Grid steps over `u_range × v_range`: enough for the iso-curves' own turning, for how
/// far the normal turns along each direction (a twisted bilinear patch has straight
/// iso-lines but a turning normal), and at least one per knot span crossed.
fn nurbs_grid_steps(
    s: &NurbsSurface,
    u_range: (f64, f64),
    v_range: (f64, f64),
    opts: &SamplingTolerance,
) -> (usize, usize) {
    let d = Surface::domain(s);
    let clamp = |r: (f64, f64), i: Interval| (i.clamp(r.0.min(r.1)), i.clamp(r.0.max(r.1)));
    let (u0, u1) = clamp(u_range, d.u);
    let (v0, v1) = clamp(v_range, d.v);
    let spans = |k: &c360_geometry::KnotVector, a: f64, b: f64| {
        k.distinct()
            .iter()
            .filter(|(t, _)| *t > a && *t < b)
            .count()
            + 1
    };
    let mut nu = spans(s.knots_u(), u0, u1);
    let mut nv = spans(s.knots_v(), v0, v1);
    if !(u1 > u0 && v1 > v0) {
        return (nu, nv);
    }
    for k in 0..=2 {
        let f = k as f64 / 2.0;
        nu = nu.max(nurbs_segments(&s.iso_v(v0 + (v1 - v0) * f), u0, u1, opts));
        nv = nv.max(nurbs_segments(&s.iso_u(u0 + (u1 - u0) * f), v0, v1, opts));
    }
    // Normal turning on a probe grid.
    let m = 12;
    let normals: Vec<Vector3> = (0..=m)
        .flat_map(|i| (0..=m).map(move |j| (i, j)))
        .map(|(i, j)| {
            let u = u0 + (u1 - u0) * i as f64 / m as f64;
            let v = v0 + (v1 - v0) * j as f64 / m as f64;
            Surface::normal_at(s, u, v).map_or_else(Vector3::zeros, |n| n.into_inner())
        })
        .collect();
    let n_at = |i: usize, j: usize| normals[i * (m + 1) + j];
    let angle = |a: Vector3, b: Vector3| {
        if a.norm() == 0.0 || b.norm() == 0.0 {
            0.0
        } else {
            a.dot(&b).clamp(-1.0, 1.0).acos()
        }
    };
    let (mut turn_u, mut turn_v) = (0.0f64, 0.0f64);
    for a in 0..=m {
        let (mut tu, mut tv) = (0.0, 0.0);
        for b in 0..m {
            tu += angle(n_at(b, a), n_at(b + 1, a));
            tv += angle(n_at(a, b), n_at(a, b + 1));
        }
        turn_u = turn_u.max(tu);
        turn_v = turn_v.max(tv);
    }
    let by_turn = |t: f64| (t / opts.angle.max(1e-6)).ceil() as usize * opts.subdivisions.max(1);
    nu = nu.max(by_turn(turn_u));
    nv = nv.max(by_turn(turn_v));
    (nu.min(512), nv.min(512))
}

impl Surface for FaceSurface {
    fn domain(&self) -> SurfaceDomain {
        if let Self::Nurbs(s) = self {
            return s.domain();
        }
        let all = Interval::UNBOUNDED;
        let turn = Interval::new(0.0, TAU);
        match self {
            Self::Plane(_) => SurfaceDomain::new(all, all),
            Self::Cylinder(_) | Self::Cone(_) => SurfaceDomain::new(turn, all),
            Self::Sphere(_) => SurfaceDomain::new(
                turn,
                Interval::new(-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2),
            ),
            Self::Torus(_) => SurfaceDomain::new(turn, turn),
            Self::Nurbs(_) => unreachable!("handled above"),
        }
    }

    fn period_u(&self) -> Option<f64> {
        (!self.is_planar() && self.is_analytic()).then_some(TAU)
    }

    fn period_v(&self) -> Option<f64> {
        matches!(self, Self::Torus(_)).then_some(TAU)
    }

    fn eval(&self, u: f64, v: f64) -> SurfaceEval {
        if let Self::Nurbs(s) = self {
            return s.eval(u, v);
        }
        let f = self.frame();
        let (x, y, z) = (f.x.into_inner(), f.y.into_inner(), f.z.into_inner());
        let point = self.point_at(Point2::new(u, v));
        let zero = Vector3::zeros();
        if let Self::Plane(_) = self {
            return SurfaceEval {
                point,
                du: x,
                dv: y,
                duu: zero,
                duv: zero,
                dvv: zero,
            };
        }
        // Surfaces of revolution: S = o + ρ(v)·r(u) + h(v)·z with r(u) = x cos u + y sin u.
        let r = radial(f, u);
        let t = -x * u.sin() + y * u.cos();
        let (rho, drho, ddrho, dh, ddh) = match self {
            Self::Cylinder(s) => (s.radius, 0.0, 0.0, 1.0, 0.0),
            Self::Cone(s) => {
                let (sa, ca) = s.half_angle.sin_cos();
                (s.radius + v * sa, sa, 0.0, ca, 0.0)
            }
            Self::Sphere(s) => {
                let (sv, cv) = v.sin_cos();
                let r = s.radius;
                (r * cv, -r * sv, -r * cv, r * cv, -r * sv)
            }
            Self::Torus(s) => {
                let (sv, cv) = v.sin_cos();
                let b = s.minor_radius;
                (s.major_radius + b * cv, -b * sv, -b * cv, b * cv, -b * sv)
            }
            Self::Plane(_) | Self::Nurbs(_) => unreachable!(),
        };
        SurfaceEval {
            point,
            du: t * rho,
            dv: r * drho + z * dh,
            duu: -r * rho,
            duv: t * drho,
            dvv: r * ddrho + z * ddh,
        }
    }

    fn bounding_box(&self, domain: SurfaceDomain) -> Aabb3 {
        if let Self::Nurbs(s) = self {
            return s.bounding_box(domain);
        }
        let nat = self.domain();
        let u = if self.period_u().is_some() {
            domain.u
        } else {
            domain.u.intersection(&nat.u)
        };
        let v = if self.period_v().is_some() {
            domain.v
        } else {
            domain.v.intersection(&nat.v)
        };
        if u.is_empty() || v.is_empty() {
            return Aabb3::EMPTY;
        }
        let f = self.frame();
        let (x, y, z) = (f.x.into_inner(), f.y.into_inner(), f.z.into_inner());
        let mut b = Aabb3::EMPTY;
        for i in 0..3 {
            let (lo, hi) = match self {
                Self::Plane(_) => {
                    let (a0, a1) = linear_extent(0.0, x[i], u);
                    let (b0, b1) = linear_extent(0.0, y[i], v);
                    (a0 + b0, a1 + b1)
                }
                _ => {
                    // Coordinate i is ρ(v)·c(u) + h(v)·z_i with c(u) = x_i cos u + y_i sin u.
                    // For fixed v it is extreme where c is, so take both ends of c's range.
                    let (c0, c1) = trig_extent(x[i], y[i], u);
                    let mut lo = f64::INFINITY;
                    let mut hi = f64::NEG_INFINITY;
                    for c in [c0, c1] {
                        let (l, h) = match self {
                            Self::Cylinder(s) => linear_extent(s.radius * c, z[i], v),
                            Self::Cone(s) => {
                                let (sa, ca) = s.half_angle.sin_cos();
                                linear_extent(s.radius * c, sa * c + ca * z[i], v)
                            }
                            Self::Sphere(s) => {
                                let (l, h) = trig_extent(c, z[i], v);
                                (s.radius * l, s.radius * h)
                            }
                            Self::Torus(s) => {
                                let (l, h) = trig_extent(c, z[i], v);
                                let base = s.major_radius * c;
                                (base + s.minor_radius * l, base + s.minor_radius * h)
                            }
                            Self::Plane(_) | Self::Nurbs(_) => unreachable!(),
                        };
                        lo = lo.min(l);
                        hi = hi.max(h);
                    }
                    (lo, hi)
                }
            };
            b.min[i] = f.origin[i] + lo;
            b.max[i] = f.origin[i] + hi;
        }
        b
    }

    fn sample_hint(&self) -> (usize, usize) {
        match self {
            Self::Nurbs(s) => s.sample_hint(),
            _ => (16, 16),
        }
    }

    fn transformed(&self, xf: &Similarity3) -> Self {
        FaceSurface::transformed(self, xf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use c360_core_math::Tolerance;

    fn frame() -> Frame3 {
        Frame3::new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.2, 0.3, 1.0),
            Vector3::x(),
        )
        .unwrap()
    }

    fn surfaces() -> Vec<FaceSurface> {
        let f = frame();
        vec![
            FaceSurface::plane(f),
            FaceSurface::Cylinder(Cylinder {
                frame: f,
                radius: 2.0,
            }),
            FaceSurface::Cone(Cone {
                frame: f,
                radius: 2.0,
                half_angle: 0.3,
            }),
            FaceSurface::Cone(Cone {
                frame: f,
                radius: 2.0,
                half_angle: -2.5,
            }),
            FaceSurface::Sphere(Sphere {
                frame: f,
                radius: 2.0,
            }),
            FaceSurface::Torus(Torus {
                frame: f,
                major_radius: 3.0,
                minor_radius: 1.0,
            }),
        ]
    }

    fn nurbs() -> FaceSurface {
        use c360_geometry::KnotVector;
        let k = KnotVector::new(2, vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0]).unwrap();
        let mut pts = Vec::new();
        for i in 0..4 {
            for j in 0..4 {
                let (x, y) = (i as f64, j as f64);
                pts.push(Point3::new(x, y, 0.3 * (x * 0.8).sin() * (y * 0.6).cos()));
            }
        }
        FaceSurface::nurbs(NurbsSurface::bspline(k.clone(), k, pts).unwrap())
    }

    #[test]
    fn nurbs_faces_answer_like_analytic_ones() {
        let s = nurbs();
        let tol = Tolerance::DEFAULT;
        for uv in [
            Point2::new(0.3, 0.4),
            Point2::new(1.7, 1.1),
            Point2::new(1.0, 0.0),
        ] {
            let p = s.point_at(uv);
            assert!(
                tol.points_coincide(&s.point_at(s.param_of(&p)), &p),
                "{uv:?}"
            );
            assert!(s.distance_to(&p) < 1e-9);
            let n = s.normal_at(uv);
            assert!((s.implicit(&(p + n * 0.01)) - 0.01).abs() < 1e-6);
            assert!((s.implicit(&(p - n * 0.01)) + 0.01).abs() < 1e-6);
            let h = 1e-6;
            let su = (s.point_at(uv + Vector2::new(h, 0.0))
                - s.point_at(uv - Vector2::new(h, 0.0)))
                / (2.0 * h);
            let sv = (s.point_at(uv + Vector2::new(0.0, h))
                - s.point_at(uv - Vector2::new(0.0, h)))
                / (2.0 * h);
            assert!((su.cross(&sv).normalize() - n).norm() < 1e-6);
        }
        let xf = Similarity3::new(
            Vector3::new(1.0, -2.0, 0.5),
            Vector3::new(0.1, 0.2, 0.3),
            2.5,
        );
        let uv = Point2::new(0.9, 0.3);
        let moved = s.transformed(&xf);
        assert_eq!(s.param_scale(2.5), (1.0, 1.0));
        assert!(tol.points_coincide(&moved.point_at(uv), &xf.transform_point(&s.point_at(uv))));
        assert!(s.same_surface(&nurbs(), 1e-9) && !s.same_surface(&moved, 1e-6));
        let (nu, nv) = s.grid_steps((0.0, 2.0), (0.0, 2.0), &SamplingTolerance::new(0.01, 0.2));
        assert!(nu >= 2 && nv >= 2, "{nu} {nv}");
        assert!(s.axis().is_none() && Surface::period_u(&s).is_none());
    }

    #[test]
    fn param_of_inverts_point_at() {
        let tol = Tolerance::DEFAULT;
        for s in surfaces() {
            for uv in [
                Point2::new(0.3, 0.4),
                Point2::new(5.0, -0.7),
                Point2::new(2.0, 0.6),
            ] {
                let p = s.point_at(uv);
                let back = s.point_at(s.param_of(&p));
                assert!(tol.points_coincide(&p, &back), "{s:?} at {uv:?}");
                assert!(s.distance_to(&p) < 1e-9);
            }
        }
    }

    #[test]
    fn normal_matches_derivative_cross_product() {
        for s in surfaces() {
            let uv = Point2::new(0.7, 0.4);
            let h = 1e-6;
            let du = Vector2::new(h, 0.0);
            let dv = Vector2::new(0.0, h);
            let su = (s.point_at(uv + du) - s.point_at(uv - du)) / (2.0 * h);
            let sv = (s.point_at(uv + dv) - s.point_at(uv - dv)) / (2.0 * h);
            let n = su.cross(&sv).normalize();
            assert!((n - s.normal_at(uv)).norm() < 1e-6, "{s:?}");
        }
    }

    #[test]
    fn surface_trait_derivatives_match_finite_differences() {
        let h = 1e-5;
        for s in surfaces() {
            let (u, v) = (0.7, 0.4);
            let e = Surface::eval(&s, u, v);
            let p = |u: f64, v: f64| s.point_at(Point2::new(u, v));
            assert!((e.point - p(u, v)).norm() < 1e-12);
            let du = (p(u + h, v) - p(u - h, v)) / (2.0 * h);
            let dv = (p(u, v + h) - p(u, v - h)) / (2.0 * h);
            assert!((e.du - du).norm() < 1e-6, "{s:?} du");
            assert!((e.dv - dv).norm() < 1e-6, "{s:?} dv");
            let d = |f: &dyn Fn(f64, f64) -> Vector3, du: f64, dv: f64| {
                (f(u + du, v + dv) - f(u - du, v - dv)) / (2.0 * h)
            };
            let su = |u: f64, v: f64| Surface::eval(&s, u, v).du;
            let sv = |u: f64, v: f64| Surface::eval(&s, u, v).dv;
            assert!((e.duu - d(&su, h, 0.0)).norm() < 1e-5, "{s:?} duu");
            assert!((e.duv - d(&su, 0.0, h)).norm() < 1e-5, "{s:?} duv");
            assert!((e.dvv - d(&sv, 0.0, h)).norm() < 1e-5, "{s:?} dvv");
            let n = Surface::normal_at(&s, u, v).unwrap().into_inner();
            assert!(
                (n - s.normal_at(Point2::new(u, v))).norm() < 1e-9,
                "{s:?} normal"
            );
        }
    }

    #[test]
    fn surface_bounding_box_is_tight_over_partial_domains() {
        let domains = [
            SurfaceDomain::new(Interval::new(0.0, TAU), Interval::new(-0.5, 1.0)),
            SurfaceDomain::new(Interval::new(-0.4, 1.3), Interval::new(0.2, 1.4)),
            SurfaceDomain::new(Interval::new(2.0, 5.5), Interval::new(-1.5, -0.1)),
        ];
        for s in surfaces() {
            for d in domains {
                let b = Surface::bounding_box(&s, d);
                let clip = d.intersection(&s.domain());
                let u = if s.period_u().is_some() { d.u } else { clip.u };
                let v = if s.period_v().is_some() { d.v } else { clip.v };
                let mut dense = Aabb3::EMPTY;
                let n = 400;
                for i in 0..=n {
                    for j in 0..=n {
                        let uv =
                            Point2::new(u.lerp(i as f64 / n as f64), v.lerp(j as f64 / n as f64));
                        let p = s.point_at(uv);
                        assert!(b.expanded(1e-9).contains(&p), "{s:?} {d:?} misses {p:?}");
                        dense.include(&p);
                    }
                }
                // Dense sampling approaches the box from inside.
                assert!(
                    (b.min - dense.min).norm() < 1e-3,
                    "{s:?} {d:?}: {b:?} vs {dense:?}"
                );
                assert!(
                    (b.max - dense.max).norm() < 1e-3,
                    "{s:?} {d:?}: {b:?} vs {dense:?}"
                );
            }
        }
        let unbounded = FaceSurface::Cylinder(Cylinder {
            frame: frame(),
            radius: 1.0,
        });
        let b = Surface::bounding_box(&unbounded, unbounded.domain());
        assert!(b.max.iter().all(|x| *x == f64::INFINITY));
        assert!(b.min.iter().all(|x| *x == f64::NEG_INFINITY));
    }

    #[test]
    fn subdivisions_split_every_segment() {
        let c = EdgeCurve::Circle(Circle3 {
            frame: frame(),
            radius: 3.0,
        });
        let coarse = SamplingTolerance::new(f64::INFINITY, 0.1);
        let fine = SamplingTolerance {
            subdivisions: 2,
            ..coarse
        };
        for (t0, t1) in [(0.0, TAU), (0.3, 1.234), (-1.0, 0.05)] {
            let a = c.sample_params(t0, t1, &coarse);
            let b = c.sample_params(t0, t1, &fine);
            assert_eq!(b.len(), 2 * a.len() - 1);
            for (i, t) in a.iter().enumerate() {
                assert!((b[2 * i] - t).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn polygon_plane_follows_winding() {
        let pts = [
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(2.0, 0.0, 1.0),
            Point3::new(2.0, 1.0, 1.0),
            Point3::new(0.0, 1.0, 1.0),
        ];
        let f = polygon_plane(&pts).unwrap();
        assert!((f.z.into_inner() - Vector3::z()).norm() < 1e-12);
        assert!((f.x.into_inner() - Vector3::x()).norm() < 1e-12);
        let mut rev = pts;
        rev.reverse();
        assert!((polygon_plane(&rev).unwrap().z.into_inner() + Vector3::z()).norm() < 1e-12);
        assert!(polygon_plane(&[]).is_none());
    }

    #[test]
    fn similarity_maps_parameters_predictably() {
        let xf = Similarity3::new(
            Vector3::new(1.0, -2.0, 0.5),
            Vector3::new(0.1, 0.2, 0.3),
            2.5,
        );
        let tol = Tolerance::DEFAULT;
        for s in surfaces() {
            let uv = Point2::new(0.9, 0.3);
            let (su, sv) = s.param_scale(xf.scaling());
            let moved = s.transformed(&xf);
            let expected = xf.transform_point(&s.point_at(uv));
            let got = moved.point_at(Point2::new(uv.x * su, uv.y * sv));
            assert!(tol.points_coincide(&expected, &got), "{s:?}");
        }
    }

    #[test]
    fn arc_segment_count_respects_tolerances() {
        let opts = SamplingTolerance::new(0.01, 0.5);
        let n = arc_segments(10.0, TAU, &opts);
        let step = TAU / n as f64;
        assert!(10.0 * (1.0 - (step / 2.0).cos()) <= 0.01 + 1e-12);
        assert_eq!(arc_segments(0.001, TAU, &opts), 13);
        assert_eq!(arc_segments(1.0, 0.0, &opts), 1);
    }

    #[test]
    fn full_circle_samples_close() {
        let c = EdgeCurve::Circle(Circle3 {
            frame: Frame3::world(),
            radius: 1.0,
        });
        let opts = SamplingTolerance::new(10.0, 10.0);
        let ts = c.sample_params(0.0, TAU, &opts);
        assert_eq!(ts.len(), 4);
        assert!((c.point_at(ts[0]) - c.point_at(ts[3])).norm() < 1e-12);
    }
}
