//! Curve/curve, curve/surface and surface/surface intersection.

use std::f64::consts::{FRAC_PI_2, TAU};

use c360_core_math::Point2;
use c360_core_math::{Frame3, Interval, Point3, Tolerance, Vector3};
use c360_geometry::intersect::{
    MarchOptions, curve_curve2, curve_curve3, curve_surface, surface_surface,
};
use c360_geometry::{
    Circle2, Circle3, Curve3, Line2, Line3, NurbsCurve3, NurbsSurface, Surface, SurfaceDomain,
};

fn sphere(r: f64) -> NurbsSurface {
    let meridian = Circle3 {
        frame: Frame3::new(Point3::origin(), -Vector3::y(), Vector3::x()).unwrap(),
        radius: r,
    };
    let profile =
        NurbsCurve3::circular_arc(&meridian, Interval::new(-FRAC_PI_2, FRAC_PI_2)).unwrap();
    NurbsSurface::revolution(&profile, Point3::origin(), Vector3::z(), TAU).unwrap()
}

/// A cylinder of radius `r` about the axis through `origin` along `axis`, length `2h`.
fn cylinder(origin: Point3, axis: Vector3, r: f64, h: f64) -> NurbsSurface {
    let frame = Frame3::from_normal(origin - axis.normalize() * h, axis).unwrap();
    let c =
        NurbsCurve3::circular_arc(&Circle3 { frame, radius: r }, Interval::new(0.0, TAU)).unwrap();
    NurbsSurface::extrusion(&c, axis.normalize() * 2.0 * h)
}

fn plane_z(z: f64, half: f64) -> NurbsSurface {
    NurbsSurface::bilinear(
        Point3::new(-half, -half, z),
        Point3::new(half, -half, z),
        Point3::new(-half, half, z),
        Point3::new(half, half, z),
    )
}

#[test]
fn line_pierces_sphere_twice() {
    let s = sphere(2.0);
    let line = Line3 {
        origin: Point3::new(-5.0, 0.3, 0.4),
        direction: Vector3::new(1.0, 0.0, 0.0),
    };
    let hits = curve_surface(
        &line,
        Interval::new(0.0, 10.0),
        &s,
        s.domain(),
        &Tolerance::DEFAULT,
    );
    assert_eq!(hits.len(), 2, "{hits:?}");
    let x = (4.0f64 - 0.09 - 0.16).sqrt();
    assert!((hits[0].point.x + x).abs() < 1e-7);
    assert!((hits[1].point.x - x).abs() < 1e-7);
    for h in &hits {
        assert!((s.point_at(h.uv.x, h.uv.y) - h.point).norm() < 1e-6);
    }
    // A line that misses.
    let miss = Line3 {
        origin: Point3::new(-5.0, 3.0, 0.0),
        direction: Vector3::x(),
    };
    assert!(
        curve_surface(
            &miss,
            Interval::new(0.0, 10.0),
            &s,
            s.domain(),
            &Tolerance::DEFAULT
        )
        .is_empty()
    );
}

#[test]
fn tangent_line_touches_sphere_once() {
    let s = sphere(1.0);
    let line = Line3 {
        origin: Point3::new(-3.0, 0.0, 1.0),
        direction: Vector3::x(),
    };
    let hits = curve_surface(
        &line,
        Interval::new(0.0, 6.0),
        &s,
        s.domain(),
        &Tolerance::with_linear(1e-5),
    );
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].point.x.abs() < 1e-2);
}

#[test]
fn circle_meets_line() {
    let c = Circle3 {
        frame: Frame3::world(),
        radius: 1.0,
    };
    let l = Line3 {
        origin: Point3::new(-2.0, 0.5, 0.0),
        direction: Vector3::x(),
    };
    let hits = curve_curve3(
        &c,
        c.domain(),
        &l,
        Interval::new(0.0, 4.0),
        &Tolerance::DEFAULT,
    );
    assert_eq!(hits.len(), 2, "{hits:?}");
    for h in &hits {
        assert!((h.point.y - 0.5).abs() < 1e-9);
        assert!((h.point.coords.norm() - 1.0).abs() < 1e-9);
    }
    // Skew line passing above: no hit.
    let above = Line3 {
        origin: Point3::new(-2.0, 0.5, 0.1),
        direction: Vector3::x(),
    };
    assert!(
        curve_curve3(
            &c,
            c.domain(),
            &above,
            Interval::new(0.0, 4.0),
            &Tolerance::DEFAULT
        )
        .is_empty()
    );
}

#[test]
fn planar_curves_meet() {
    let c = Circle2::new(Point2::new(0.0, 0.0), 2.0).unwrap();
    let l = Line2 {
        origin: Point2::new(0.0, -5.0),
        direction: c360_core_math::Vector2::new(0.0, 1.0),
    };
    let hits = curve_curve2(
        &c,
        Interval::new(0.0, TAU),
        &l,
        Interval::new(0.0, 10.0),
        &Tolerance::DEFAULT,
    );
    assert_eq!(hits.len(), 2);
    assert!((hits[0].point.y.abs() - 2.0).abs() < 1e-9);
}

#[test]
fn plane_cuts_sphere_in_a_circle() {
    let s = sphere(1.0);
    let p = plane_z(0.5, 2.0);
    let branches = surface_surface(
        &s,
        s.domain(),
        &p,
        p.domain(),
        &[],
        &MarchOptions::default(),
        &Tolerance::DEFAULT,
    );
    // The NURBS sphere is closed but not periodic, so the circle is one branch that ends
    // on both sides of the surface's seam.
    assert_eq!(branches.len(), 1, "{branches:?}");
    let b = &branches[0];
    let (first, last) = (b.points[0].point, b.points[b.points.len() - 1].point);
    assert!(
        b.closed || (first - last).norm() < 1e-6,
        "{first:?} {last:?}"
    );
    let r = 0.75f64.sqrt();
    for q in &b.points {
        assert!((q.point.z - 0.5).abs() < 1e-7);
        assert!((q.point.x.hypot(q.point.y) - r).abs() < 1e-7);
    }
    // The fitted curve stays on both surfaces.
    let fit = b.fit().unwrap();
    let d = fit.curve.domain();
    for t in d.samples(200) {
        let q = fit.curve.point_at(t);
        assert!((q.z - 0.5).abs() < 1e-6);
        assert!((q.x.hypot(q.y) - r).abs() < 1e-6, "{}", q.x.hypot(q.y) - r);
        let ua = c360_geometry::Curve2::point_at(&fit.pcurve_a, t);
        assert!((s.point_at(ua.x, ua.y) - q).norm() < 1e-5);
    }
}

#[test]
fn crossing_cylinders_give_two_loops() {
    let a = cylinder(Point3::origin(), Vector3::z(), 1.0, 3.0);
    let b = cylinder(Point3::origin(), Vector3::x(), 0.8, 3.0);
    let branches = surface_surface(
        &a,
        a.domain(),
        &b,
        b.domain(),
        &[],
        &MarchOptions::default(),
        &Tolerance::DEFAULT,
    );
    // NURBS cylinders are not periodic, so each of the two loops is cut where it crosses
    // either surface's seam; together the pieces cover both loops once.
    assert!(branches.len() >= 2, "{}", branches.len());
    let mut length = 0.0;
    for br in &branches {
        for q in &br.points {
            let p = q.point;
            assert!((p.x.hypot(p.y) - 1.0).abs() < 1e-7);
            assert!((p.y.hypot(p.z) - 0.8).abs() < 1e-7);
        }
        let mut pts: Vec<Point3> = br.points.iter().map(|q| q.point).collect();
        if br.closed {
            pts.push(pts[0]);
        }
        length += pts.windows(2).map(|w| (w[1] - w[0]).norm()).sum::<f64>();
    }
    // Expected: two loops x = ±sqrt(1 − y²), y = 0.8 cos θ, z = 0.8 sin θ.
    let n = 20_000;
    let point = |th: f64| {
        let (y, z) = (0.8 * th.cos(), 0.8 * th.sin());
        Point3::new((1.0 - y * y).sqrt(), y, z)
    };
    let loop_len: f64 = (0..n)
        .map(|i| {
            let (a, b) = (TAU * i as f64 / n as f64, TAU * (i + 1) as f64 / n as f64);
            (point(b) - point(a)).norm()
        })
        .sum();
    assert!(
        (length - 2.0 * loop_len).abs() < 1e-3 * loop_len,
        "{length} vs {}",
        2.0 * loop_len
    );
}

#[test]
fn branches_stop_at_domain_boundaries() {
    let s = sphere(1.0);
    let p = plane_z(0.0, 2.0);
    // Only a quarter of the sphere's longitude range (v is the revolution angle).
    let d = SurfaceDomain::new(s.domain().u, Interval::new(0.0, FRAC_PI_2));
    let branches = surface_surface(
        &s,
        d,
        &p,
        p.domain(),
        &[],
        &MarchOptions::default(),
        &Tolerance::DEFAULT,
    );
    assert_eq!(branches.len(), 1);
    let b = &branches[0];
    assert!(!b.closed);
    let first = b.points.first().unwrap().point;
    let last = b.points.last().unwrap().point;
    // A quarter of the equator: from +x to +y.
    let ends = [first, last];
    assert!(
        ends.iter()
            .any(|e| (e - Point3::new(1.0, 0.0, 0.0)).norm() < 1e-5),
        "{ends:?}"
    );
    assert!(
        ends.iter()
            .any(|e| (e - Point3::new(0.0, 1.0, 0.0)).norm() < 1e-5),
        "{ends:?}"
    );
}

#[test]
fn seam_and_tangent_hits_are_reported_once() {
    // A full circle meets the plane x = 1 only at its seam point (1, 0, 0).
    let c = Circle3 {
        frame: Frame3::world(),
        radius: 1.0,
    };
    let plane = NurbsSurface::bilinear(
        Point3::new(1.0, -2.0, -2.0),
        Point3::new(1.0, 2.0, -2.0),
        Point3::new(1.0, -2.0, 2.0),
        Point3::new(1.0, 2.0, 2.0),
    );
    let hits = curve_surface(
        &c,
        c.domain(),
        &plane,
        plane.domain(),
        &Tolerance::with_linear(1e-5),
    );
    assert_eq!(hits.len(), 1, "{hits:?}");
    let l = Line3 {
        origin: Point3::new(1.0, -3.0, 0.0),
        direction: Vector3::y(),
    };
    let hits = curve_curve3(
        &c,
        c.domain(),
        &l,
        Interval::new(0.0, 6.0),
        &Tolerance::with_linear(1e-5),
    );
    assert_eq!(hits.len(), 1, "{hits:?}");
}

#[test]
fn zero_width_domains_have_bounding_boxes_covering_the_iso_curve() {
    let p = plane_z(0.0, 1.0);
    let b = p.bounding_box(SurfaceDomain::new(
        Interval::new(0.5, 0.5),
        Interval::new(0.0, 1.0),
    ));
    assert!(b.contains(&p.point_at(0.5, 0.0)) && b.contains(&p.point_at(0.5, 1.0)));
}

#[test]
fn closed_loops_are_traced_once_with_large_steps() {
    let s = sphere(1.0);
    let p = plane_z(0.3, 2.0);
    let opts = MarchOptions {
        max_step: 10.0,
        grid: 40,
        ..MarchOptions::default()
    };
    let branches = surface_surface(
        &s,
        s.domain(),
        &p,
        p.domain(),
        &[],
        &opts,
        &Tolerance::DEFAULT,
    );
    assert_eq!(branches.len(), 1);
    // A planar p-curve closes without a spurious jump.
    let fit = branches[0].fit().unwrap();
    let d = fit.pcurve_b.param_range();
    let (a, b) = (
        c360_geometry::Curve2::point_at(&fit.pcurve_b, d.min),
        c360_geometry::Curve2::point_at(&fit.pcurve_b, d.max),
    );
    assert!((a - b).norm() < 1e-9);
}
