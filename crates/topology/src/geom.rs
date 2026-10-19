//! Geometry attached to topology: edge curves, face surfaces and p-curves.
//!
//! Edge curves are `c360-geometry` curves ([`Line3`], [`Circle3`]) wrapped in the closed
//! [`EdgeCurve`] enum. `c360-geometry` does not have surfaces yet, so this module carries
//! a small closed set of analytic surfaces (plane, cylinder, cone, sphere, torus) in
//! [`FaceSurface`]; when the geometry crate publishes its own, the variants will wrap
//! those instead and this module keeps only the enums.
//!
//! Conventions shared by every surface here:
//!
//! - Each surface is placed by a right-handed [`Frame3`]; the seam of a periodic direction
//!   is at parameter 0 (the frame's `x` axis).
//! - The natural normal is `∂S/∂u × ∂S/∂v`; [`FaceSurface::normal_at`] returns it
//!   normalised, computed analytically so it is defined at poles and apexes too.

use std::f64::consts::TAU;

use c360_core_math::{Frame3, Point2, Point3, Similarity3, Vector2, Vector3};
use c360_geometry::{Circle3, Curve3, Line3};

/// How finely curved geometry is sampled for display, meshing and bounding boxes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SamplingTolerance {
    /// Maximum distance between a chord and the true curve (model units).
    pub chord: f64,
    /// Maximum angle subtended by one segment (radians).
    pub angle: f64,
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
    (n as usize).clamp(1, 4096)
}

fn radial(f: &Frame3, u: f64) -> Vector3 {
    f.x.into_inner() * u.cos() + f.y.into_inner() * u.sin()
}

/// The curve underlying an edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgeCurve {
    /// A straight line; edges built by the kernel use `t ∈ [0, 1]` from start to end.
    Line(Line3),
    /// A circle parameterised by angle; arcs are bounded by the edge's parameter range.
    Circle(Circle3),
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

    fn curve(&self) -> &dyn Curve3 {
        match self {
            Self::Line(c) => c,
            Self::Circle(c) => c,
        }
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
        let n = match self {
            Self::Line(_) => 1,
            Self::Circle(c) => {
                let n = arc_segments(c.radius, t1 - t0, opts);
                if (t1 - t0).abs() >= TAU - 1e-9 {
                    n.max(3)
                } else {
                    n
                }
            }
        };
        (0..=n)
            .map(|i| t0 + (t1 - t0) * (i as f64) / (n as f64))
            .collect()
    }

    /// Apply a similarity; parameters are preserved.
    pub fn transformed(&self, xf: &Similarity3) -> Self {
        match self {
            Self::Line(c) => Self::Line(c.transformed(xf)),
            Self::Circle(c) => Self::Circle(c.transformed(xf)),
        }
    }
}

/// An edge's image in a face's `(u, v)` parameter space: `uv(t) = origin + t·dir`, where
/// `t` is the *edge's* parameter. Every analytic edge on the analytic surfaces the kernel
/// builds maps affinely into `(u, v)`, so this one form covers them all for now; NURBS
/// p-curves will add a variant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PCurve {
    /// `(u, v)` at edge parameter `t = 0`.
    pub origin: Point2,
    /// Change of `(u, v)` per unit edge parameter.
    pub dir: Vector2,
}

impl PCurve {
    /// A p-curve from its origin and direction.
    pub const fn new(origin: Point2, dir: Vector2) -> Self {
        Self { origin, dir }
    }

    /// `(u, v)` at edge parameter `t`.
    pub fn uv_at(&self, t: f64) -> Point2 {
        self.origin + self.dir * t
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
        let opts = SamplingTolerance {
            chord: 0.01,
            angle: 0.5,
        };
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
        let opts = SamplingTolerance {
            chord: 10.0,
            angle: 10.0,
        };
        let ts = c.sample_params(0.0, TAU, &opts);
        assert_eq!(ts.len(), 4);
        assert!((c.point_at(ts[0]) - c.point_at(ts[3])).norm() < 1e-12);
    }
}
