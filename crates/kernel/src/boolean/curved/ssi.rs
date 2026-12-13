//! Exact surface/surface intersection for the analytic surfaces faces carry.
//!
//! Closed forms cover the cases parametric modeling produces most: plane/plane lines;
//! coaxial surfaces of revolution (a plane across the axis, cylinders, cones, spheres and
//! tori sharing an axis), which meet in circles found by intersecting their profiles in
//! the `(ρ, h)` half-plane; planes along a cylinder's axis (lines) or oblique to it
//! (ellipses); planes through a cone's apex (lines) or a torus's axis (circles); and
//! cylinders with parallel axes (lines). Everything else returns `None` and is traced
//! numerically by the caller.

use c360_core_math::{Aabb3, Frame3, Interval, Point3, Vector2, Vector3};
use c360_geometry::{Circle3, Ellipse3, Line3};
use c360_topology::geom::{EdgeCurve, FaceSurface};

/// One intersection curve with the parameter range of interest.
#[derive(Debug, Clone)]
pub(crate) struct SsiCurve {
    pub curve: EdgeCurve,
    pub range: Interval,
}

/// The intersection of two untrimmed surfaces near a box.
#[derive(Debug, Clone)]
pub(crate) enum Ssi {
    /// The surfaces are the same point set.
    Coincident,
    /// These curves (possibly none).
    Curves(Vec<SsiCurve>),
}

const PARALLEL: f64 = 1e-10;

/// Closed-form intersection of `a` and `b` within `bbox`, or `None` when no closed form
/// applies.
pub(crate) fn analytic(a: &FaceSurface, b: &FaceSurface, bbox: &Aabb3, tol: f64) -> Option<Ssi> {
    if a.same_surface(b, tol) {
        return Some(Ssi::Coincident);
    }
    if let Some(r) = coaxial(a, b, bbox, tol) {
        return Some(r);
    }
    use FaceSurface as S;
    match (a, b) {
        (S::Plane(p), S::Plane(q)) => Some(Ssi::Curves(plane_plane(&p.frame, &q.frame, bbox))),
        (S::Plane(p), S::Cylinder(_)) | (S::Cylinder(_), S::Plane(p)) => {
            let c = if a.is_planar() { b } else { a };
            plane_cylinder(&p.frame, c, bbox, tol)
        }
        (S::Plane(p), S::Cone(_)) | (S::Cone(_), S::Plane(p)) => {
            let c = if a.is_planar() { b } else { a };
            plane_cone_apex(&p.frame, c, bbox, tol)
        }
        (S::Plane(p), S::Torus(_)) | (S::Torus(_), S::Plane(p)) => {
            let t = if a.is_planar() { b } else { a };
            plane_torus_axial(&p.frame, t, tol)
        }
        (S::Cylinder(c1), S::Cylinder(c2)) => cylinders_parallel(c1, c2, bbox, tol),
        _ => None,
    }
}

/// The part of the line `o + t·d` (unit `d`) inside `bbox` expanded by a margin.
fn clip_line(o: Point3, d: Vector3, bbox: &Aabb3) -> Option<SsiCurve> {
    let b = bbox.expanded(1e-3 * bbox.diagonal().max(1.0));
    let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
    for k in 0..3 {
        if d[k].abs() < 1e-300 {
            if o[k] < b.min[k] || o[k] > b.max[k] {
                return None;
            }
            continue;
        }
        let (t0, t1) = ((b.min[k] - o[k]) / d[k], (b.max[k] - o[k]) / d[k]);
        lo = lo.max(t0.min(t1));
        hi = hi.min(t0.max(t1));
    }
    (hi > lo).then(|| SsiCurve {
        curve: EdgeCurve::Line(Line3 {
            origin: o,
            direction: d,
        }),
        range: Interval::new(lo, hi),
    })
}

fn full_circle(center: Point3, normal: Vector3, x_hint: Vector3, radius: f64) -> Option<SsiCurve> {
    let frame =
        Frame3::new(center, normal, x_hint).or_else(|| Frame3::from_normal(center, normal))?;
    Some(SsiCurve {
        curve: EdgeCurve::Circle(Circle3 { frame, radius }),
        range: Interval::new(0.0, std::f64::consts::TAU),
    })
}

fn plane_plane(p: &Frame3, q: &Frame3, bbox: &Aabb3) -> Vec<SsiCurve> {
    let (n1, n2) = (p.z.into_inner(), q.z.into_inner());
    let u = n1.cross(&n2);
    let s = u.norm();
    if s <= PARALLEL {
        return Vec::new();
    }
    let dir = u / s;
    // The point of the line nearest p.origin.
    let d2 = n2.dot(&(q.origin - p.origin));
    let p0 = p.origin + u.cross(&n1) * (d2 / (s * s));
    clip_line(p0, dir, bbox).into_iter().collect()
}

/// A meridian profile of a surface of revolution in the half-plane `(ρ, h)` about the
/// axis `o + h·z`.
#[derive(Debug, Clone, Copy)]
enum Profile {
    /// Points `p + s·d`.
    Line { p: Vector2, d: Vector2 },
    /// A circle.
    Circle { c: Vector2, r: f64 },
}

fn profile(s: &FaceSurface, o: &Point3, z: &Vector3, tol: f64) -> Option<Profile> {
    let f = s.frame();
    let h = |p: &Point3| (p - o).dot(z);
    let on_axis = |p: &Point3| {
        let d = p - o;
        (d - z * d.dot(z)).norm() <= tol
    };
    let aligned = f.z.cross(z).norm() <= 1e-9;
    let sign = if f.z.dot(z) < 0.0 { -1.0 } else { 1.0 };
    match s {
        FaceSurface::Plane(_) => aligned.then(|| Profile::Line {
            p: Vector2::new(0.0, h(&f.origin)),
            d: Vector2::new(1.0, 0.0),
        }),
        FaceSurface::Cylinder(c) => (aligned && on_axis(&f.origin)).then(|| Profile::Line {
            p: Vector2::new(c.radius, h(&f.origin)),
            d: Vector2::new(0.0, 1.0),
        }),
        FaceSurface::Cone(c) => (aligned && on_axis(&f.origin)).then(|| {
            let (sa, ca) = c.half_angle.sin_cos();
            Profile::Line {
                p: Vector2::new(c.radius, h(&f.origin)),
                d: Vector2::new(sa, sign * ca),
            }
        }),
        FaceSurface::Sphere(c) => on_axis(&f.origin).then(|| Profile::Circle {
            c: Vector2::new(0.0, h(&f.origin)),
            r: c.radius,
        }),
        FaceSurface::Torus(t) => (aligned && on_axis(&f.origin)).then(|| Profile::Circle {
            c: Vector2::new(t.major_radius, h(&f.origin)),
            r: t.minor_radius,
        }),
        FaceSurface::Nurbs(_) => None,
    }
}

fn profile_points(a: Profile, b: Profile, tol: f64) -> Vec<Vector2> {
    use Profile::*;
    let cross = |u: Vector2, v: Vector2| u.x * v.y - u.y * v.x;
    match (a, b) {
        (Line { p: p1, d: d1 }, Line { p: p2, d: d2 }) => {
            let den = cross(d1, d2);
            if den.abs() <= PARALLEL * d1.norm() * d2.norm() {
                return Vec::new();
            }
            let s = cross(p2 - p1, d2) / den;
            vec![p1 + d1 * s]
        }
        (Line { p, d }, Circle { c, r }) | (Circle { c, r }, Line { p, d }) => {
            let dn = d.normalize();
            let t0 = (c - p).dot(&dn);
            let foot = p + dn * t0;
            let dist = (c - foot).norm();
            if dist > r + tol {
                Vec::new()
            } else if dist >= r - tol {
                vec![foot]
            } else {
                let h = (r * r - dist * dist).sqrt();
                vec![foot - dn * h, foot + dn * h]
            }
        }
        (Circle { c: c1, r: r1 }, Circle { c: c2, r: r2 }) => {
            let d = (c2 - c1).norm();
            if d <= tol || d > r1 + r2 + tol || d < (r1 - r2).abs() - tol {
                return Vec::new();
            }
            let a = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
            let h2 = r1 * r1 - a * a;
            let e = (c2 - c1) / d;
            let m = c1 + e * a;
            if h2 <= tol * tol {
                return vec![m];
            }
            let h = h2.sqrt();
            let n = Vector2::new(-e.y, e.x);
            vec![m + n * h, m - n * h]
        }
    }
}

/// Circles where two surfaces of revolution about one axis meet (a plane across the
/// axis counts as one). `None` if the surfaces are not coaxial.
fn coaxial(a: &FaceSurface, b: &FaceSurface, bbox: &Aabb3, tol: f64) -> Option<Ssi> {
    use FaceSurface as S;
    let axis: (Point3, Vector3) = match (a, b) {
        (S::Plane(_), S::Plane(_)) => return None,
        (S::Sphere(s), S::Plane(p)) | (S::Plane(p), S::Sphere(s)) => {
            (s.frame.origin, p.frame.z.into_inner())
        }
        (S::Sphere(s), S::Sphere(t)) => {
            let d = t.frame.origin - s.frame.origin;
            let n = d.norm();
            if n <= tol {
                return Some(Ssi::Curves(Vec::new()));
            }
            (s.frame.origin, d / n)
        }
        (S::Sphere(_), other) | (other, S::Sphere(_)) => other.axis()?,
        (S::Plane(_), other) | (other, S::Plane(_)) => other.axis()?,
        _ => a.axis()?,
    };
    let (o, z) = axis;
    let pa = profile(a, &o, &z, tol)?;
    let pb = profile(b, &o, &z, tol)?;
    // Profiles live in the half-plane ρ ≥ 0; points on the axis are single points (a pole
    // or apex touching the other surface), not curves.
    let mut pts: Vec<Vector2> = Vec::new();
    for q in profile_points(pa, pb, tol) {
        if q.x > tol && pts.iter().all(|r| (r - q).norm() > tol) {
            pts.push(q);
        }
    }
    let x_hint = a.frame().x.into_inner();
    let curves =
        pts.into_iter()
            .filter_map(|q| full_circle(o + z * q.y, z, x_hint, q.x))
            .filter(|c| match &c.curve {
                EdgeCurve::Circle(circle) => c360_geometry::Curve3::bounding_box(circle, c.range)
                    .intersects(&bbox.expanded(tol)),
                _ => true,
            })
            .collect();
    Some(Ssi::Curves(curves))
}

fn plane_cylinder(p: &Frame3, c: &FaceSurface, bbox: &Aabb3, tol: f64) -> Option<Ssi> {
    let FaceSurface::Cylinder(cyl) = c else {
        return None;
    };
    let n = p.z.into_inner();
    let (o, z) = (cyl.frame.origin, cyl.frame.z.into_inner());
    let r = cyl.radius;
    let nz = n.dot(&z);
    if nz.abs() * bbox.diagonal().max(1.0) <= tol {
        // Plane parallel to the axis (to within `tol` over the box): lines where it cuts
        // the cylinder. A nearly parallel plane would give an ellipse too long to
        // evaluate accurately.
        let d = n.dot(&(o - p.origin));
        let foot = o - n * d;
        let w = z.cross(&n).normalize();
        let out = if d.abs() > r + tol {
            Vec::new()
        } else if d.abs() >= r - tol {
            clip_line(foot, z, bbox).into_iter().collect()
        } else {
            let h = (r * r - d * d).sqrt();
            [foot + w * h, foot - w * h]
                .into_iter()
                .filter_map(|q| clip_line(q, z, bbox))
                .collect()
        };
        return Some(Ssi::Curves(out));
    }
    // Oblique: an ellipse centred where the axis pierces the plane, minor axis r across
    // the axis, major axis r / |n·z| along the plane's steepest direction.
    let t = n.dot(&(p.origin - o)) / nz;
    let center = o + z * t;
    let w = z.cross(&n).normalize();
    let m = n.cross(&w).normalize();
    let a = r / nz.abs();
    let e = Ellipse3::new(Frame3::new(center, n, m)?, a, r).ok()?;
    Some(Ssi::Curves(vec![SsiCurve {
        curve: EdgeCurve::Ellipse(e),
        range: Interval::new(0.0, std::f64::consts::TAU),
    }]))
}

/// Generator lines where a plane through a cone's apex cuts it; `None` if the plane
/// misses the apex (the conic is traced numerically).
fn plane_cone_apex(p: &Frame3, c: &FaceSurface, bbox: &Aabb3, tol: f64) -> Option<Ssi> {
    let FaceSurface::Cone(cone) = c else {
        return None;
    };
    let (sa, ca) = cone.half_angle.sin_cos();
    if sa.abs() < 1e-12 {
        return None;
    }
    let f = &cone.frame;
    let apex = f.origin + f.z.into_inner() * (-cone.radius / sa * ca);
    let n = p.z.into_inner();
    if n.dot(&(apex - p.origin)).abs() > tol {
        return None;
    }
    // Generator direction g(θ) = sa·radial(θ) + ca·z; solve n·g(θ) = 0.
    let (a, b, cc) = (sa * n.dot(&f.x), sa * n.dot(&f.y), ca * n.dot(&f.z));
    let m = a.hypot(b);
    if m <= 1e-300 {
        // Plane perpendicular to the axis through the apex: only the apex.
        return Some(Ssi::Curves(Vec::new()));
    }
    let ratio = -cc / m;
    if ratio.abs() > 1.0 + 1e-12 {
        return Some(Ssi::Curves(Vec::new()));
    }
    let base = b.atan2(a);
    let delta = ratio.clamp(-1.0, 1.0).acos();
    let mut out = Vec::new();
    for th in [base + delta, base - delta] {
        let g = (f.x.into_inner() * th.cos() + f.y.into_inner() * th.sin()) * sa
            + f.z.into_inner() * ca;
        // The surface is one nappe: the ray from the apex on the side where the radius
        // r + v·sin(α) is positive.
        let g = g.normalize() * sa.signum();
        if out
            .iter()
            .any(|c: &SsiCurve| matches!(&c.curve, EdgeCurve::Line(l) if l.direction.cross(&g).norm() < 1e-12))
        {
            continue;
        }
        out.extend(clip_line(apex, g, bbox).and_then(|mut c| {
            c.range = Interval::new(c.range.min.max(0.0), c.range.max);
            (c.range.max > c.range.min).then_some(c)
        }));
    }
    Some(Ssi::Curves(out))
}

/// Meridian circles where a plane containing a torus's axis cuts it.
fn plane_torus_axial(p: &Frame3, t: &FaceSurface, tol: f64) -> Option<Ssi> {
    let FaceSurface::Torus(torus) = t else {
        return None;
    };
    let f = &torus.frame;
    let n = p.z.into_inner();
    let z = f.z.into_inner();
    if n.dot(&z).abs() > 1e-12 || n.dot(&(f.origin - p.origin)).abs() > tol {
        return None;
    }
    let radial = z.cross(&n).normalize();
    let out = [radial, -radial]
        .into_iter()
        .filter_map(|r| full_circle(f.origin + r * torus.major_radius, n, r, torus.minor_radius))
        .collect();
    Some(Ssi::Curves(out))
}

/// Lines where two cylinders with parallel, distinct axes meet.
fn cylinders_parallel(
    a: &c360_topology::geom::Cylinder,
    b: &c360_topology::geom::Cylinder,
    bbox: &Aabb3,
    tol: f64,
) -> Option<Ssi> {
    let z = a.frame.z.into_inner();
    if z.cross(&b.frame.z).norm() > 1e-9 {
        return None;
    }
    let d = b.frame.origin - a.frame.origin;
    let d = d - z * d.dot(&z);
    let dist = d.norm();
    if dist <= tol {
        return Some(Ssi::Curves(Vec::new()));
    }
    let (r1, r2) = (a.radius, b.radius);
    if dist > r1 + r2 + tol || dist < (r1 - r2).abs() - tol {
        return Some(Ssi::Curves(Vec::new()));
    }
    let e = d / dist;
    let x = (r1 * r1 - r2 * r2 + dist * dist) / (2.0 * dist);
    let h2 = r1 * r1 - x * x;
    let w = z.cross(&e);
    let base = a.frame.origin + e * x;
    let pts = if h2 <= tol * tol {
        vec![base]
    } else {
        let h = h2.sqrt();
        vec![base + w * h, base - w * h]
    };
    Some(Ssi::Curves(
        pts.into_iter()
            .filter_map(|q| clip_line(q, z, bbox))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use c360_topology::geom::{Cone, Cylinder, Sphere, Torus};

    fn bbox() -> Aabb3 {
        Aabb3::new(
            Point3::new(-10.0, -10.0, -10.0),
            Point3::new(10.0, 10.0, 10.0),
        )
    }

    fn check_on_both(a: &FaceSurface, b: &FaceSurface, expect: usize) {
        let Some(Ssi::Curves(cs)) = analytic(a, b, &bbox(), 1e-9) else {
            panic!("no closed form for {a:?} {b:?}");
        };
        assert_eq!(cs.len(), expect, "{a:?} {b:?}: {cs:?}");
        for c in &cs {
            for t in c.range.samples(16) {
                let p = c.curve.curve().point_at(t);
                assert!(a.implicit(&p).abs() < 1e-9, "{a:?} at {p:?}");
                assert!(b.implicit(&p).abs() < 1e-9, "{b:?} at {p:?}");
            }
        }
    }

    fn frame(o: Point3, z: Vector3) -> Frame3 {
        Frame3::from_normal(o, z).unwrap()
    }

    #[test]
    fn closed_forms_lie_on_both_surfaces() {
        let cyl = FaceSurface::Cylinder(Cylinder {
            frame: frame(Point3::new(0.5, 0.0, 0.0), Vector3::z()),
            radius: 2.0,
        });
        let plane = |o: Point3, n: Vector3| FaceSurface::plane(frame(o, n));
        // Across the axis: a circle; along it: two lines; oblique: an ellipse.
        check_on_both(&cyl, &plane(Point3::new(0.0, 0.0, 1.0), Vector3::z()), 1);
        check_on_both(&cyl, &plane(Point3::new(1.0, 0.0, 0.0), Vector3::x()), 2);
        check_on_both(
            &plane(Point3::origin(), Vector3::new(0.3, 0.2, 1.0)),
            &cyl,
            1,
        );
        let sphere = FaceSurface::Sphere(Sphere {
            frame: frame(Point3::new(0.0, 1.0, 0.0), Vector3::x()),
            radius: 3.0,
        });
        check_on_both(
            &sphere,
            &plane(Point3::new(0.0, 0.0, 1.0), Vector3::new(0.2, 1.0, 0.4)),
            1,
        );
        let cone = FaceSurface::Cone(Cone {
            frame: frame(Point3::new(0.5, 0.0, -2.0), Vector3::z()),
            radius: 3.0,
            half_angle: -0.4,
        });
        check_on_both(&cone, &plane(Point3::new(0.0, 0.0, 0.0), Vector3::z()), 1);
        check_on_both(&cone, &cyl, 1);
        let torus = FaceSurface::Torus(Torus {
            frame: frame(Point3::new(0.5, 0.0, 0.0), Vector3::z()),
            major_radius: 4.0,
            minor_radius: 1.0,
        });
        check_on_both(&torus, &plane(Point3::new(0.0, 0.0, 0.5), Vector3::z()), 2);
        check_on_both(&torus, &plane(Point3::new(0.5, 0.0, 0.0), Vector3::y()), 2);
        let wide = FaceSurface::Cylinder(Cylinder {
            frame: frame(Point3::new(0.5, 0.0, 3.0), Vector3::z()),
            radius: 3.5,
        });
        check_on_both(&torus, &wide, 2);
        let s2 = FaceSurface::Sphere(Sphere {
            frame: frame(Point3::new(0.5, 0.0, 1.0), Vector3::z()),
            radius: 2.5,
        });
        check_on_both(&s2, &cyl, 2);
        check_on_both(&s2, &sphere, 1);
        let cyl2 = FaceSurface::Cylinder(Cylinder {
            frame: frame(Point3::new(2.0, 1.0, 0.0), Vector3::z()),
            radius: 1.5,
        });
        check_on_both(&cyl, &cyl2, 2);
        // A plane through the apex of the cone.
        let apex_z = -2.0 + 3.0 / 0.4f64.tan();
        check_on_both(
            &cone,
            &plane(Point3::new(0.5, 0.0, apex_z), Vector3::x()),
            2,
        );
    }

    #[test]
    fn cones_sharing_an_apex_differ_by_opening() {
        let up = FaceSurface::Cone(Cone {
            frame: Frame3::world(),
            radius: 1.0,
            half_angle: 0.4,
        });
        // Apex at z = −1/tan 0.4 for both; this one opens downwards.
        let apex = -1.0 / 0.4f64.tan();
        let down = FaceSurface::Cone(Cone {
            frame: frame(Point3::new(0.0, 0.0, 2.0 * apex), Vector3::z()),
            radius: 1.0,
            half_angle: -0.4,
        });
        assert!(!up.same_surface(&down, 1e-9));
        // The same cone as `up`, described from a frame pointing the other way.
        let flipped = FaceSurface::Cone(Cone {
            frame: Frame3::world().flipped(),
            radius: 1.0,
            half_angle: -0.4,
        });
        assert!(up.same_surface(&flipped, 1e-9));
    }

    #[test]
    fn coincident_and_unsupported_pairs() {
        let s = FaceSurface::Sphere(Sphere {
            frame: Frame3::world(),
            radius: 1.0,
        });
        assert!(matches!(
            analytic(&s, &s, &bbox(), 1e-9),
            Some(Ssi::Coincident)
        ));
        let c1 = FaceSurface::Cylinder(Cylinder {
            frame: Frame3::world(),
            radius: 1.0,
        });
        let c2 = FaceSurface::Cylinder(Cylinder {
            frame: frame(Point3::origin(), Vector3::x()),
            radius: 0.5,
        });
        assert!(analytic(&c1, &c2, &bbox(), 1e-9).is_none());
    }
}
