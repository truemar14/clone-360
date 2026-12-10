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
use std::sync::Arc;

use c360_core_math::{Aabb3, Frame3, Interval, Point2, Point3, Similarity3, Vector2, Vector3};
use c360_geometry::{
    Circle3, Curve2, Curve3, Ellipse3, Line3, NurbsCurve2, NurbsCurve3, Surface, SurfaceDomain,
    SurfaceEval,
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
#[derive(Debug, Clone, Copy, PartialEq)]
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
}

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
        }
    }

    /// Whether this is a plane.
    pub fn is_planar(&self) -> bool {
        matches!(self, Self::Plane(_))
    }

    /// The point at `(u, v)`.
    pub fn point_at(&self, uv: Point2) -> Point3 {
        let (u, v) = (uv.x, uv.y);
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
        }
    }

    /// The unit natural normal (direction of `∂S/∂u × ∂S/∂v`) at `(u, v)`.
    pub fn normal_at(&self, uv: Point2) -> Vector3 {
        let (u, v) = (uv.x, uv.y);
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
        }
    }

    /// The parameters of the surface point closest to `p` (exact for points on the
    /// surface). Periodic `u`, and torus `v`, are returned in `[0, 2π)`.
    pub fn param_of(&self, p: &Point3) -> Point2 {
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
        }
    }

    /// A signed distance-like function that is zero exactly on the surface, positive on
    /// the side the natural normal points to, and has unit gradient on the surface
    /// (exact signed distance for planes, cylinders, spheres and tori; for cones, the
    /// distance to the generator line in the half-plane through the axis).
    pub fn implicit(&self, p: &Point3) -> f64 {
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
        (!self.is_planar()).then(|| (f.origin, f.z.into_inner()))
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
        }
    }

    /// Apply a similarity. Angular parameters are preserved; length parameters scale as
    /// [`param_scale`](Self::param_scale) says.
    pub fn transformed(&self, xf: &Similarity3) -> Self {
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
        }
    }

    /// Factors by which a uniform scale `s` multiplies this surface's `(u, v)`.
    pub fn param_scale(&self, s: f64) -> (f64, f64) {
        match self {
            Self::Plane(_) => (s, s),
            Self::Cylinder(_) | Self::Cone(_) => (1.0, s),
            Self::Sphere(_) | Self::Torus(_) => (1.0, 1.0),
        }
    }
}

impl Surface for FaceSurface {
    fn domain(&self) -> SurfaceDomain {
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
        }
    }

    fn period_u(&self) -> Option<f64> {
        (!self.is_planar()).then_some(TAU)
    }

    fn period_v(&self) -> Option<f64> {
        matches!(self, Self::Torus(_)).then_some(TAU)
    }

    fn eval(&self, u: f64, v: f64) -> SurfaceEval {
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
            Self::Plane(_) => unreachable!(),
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
                            Self::Plane(_) => unreachable!(),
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
