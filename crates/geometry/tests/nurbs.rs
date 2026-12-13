//! NURBS curves and surfaces: evaluation, derivatives, knot operations, exact conics,
//! fitting and constructors.

mod common;

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use c360_core_math::nalgebra::SVector;
use c360_core_math::{Frame3, Interval, Point2, Point3, Similarity3, Vector3};
use c360_geometry::{
    Circle3, Curve2, Curve3, Ellipse3, KnotVector, NurbsCurve2, NurbsCurve3, NurbsSurface, Surface,
    SurfaceDomain,
};
use common::{assert_close3, check_curve2_derivatives, check_curve3_derivatives};

fn frame() -> Frame3 {
    Frame3::new(
        Point3::new(1.0, -2.0, 0.5),
        Vector3::new(0.3, 0.2, 1.0),
        Vector3::new(1.0, 0.4, 0.0),
    )
    .unwrap()
}

fn wavy() -> NurbsCurve3 {
    let kv = KnotVector::new(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0],
    )
    .unwrap();
    let pts = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 2.0, 0.0),
        Point3::new(2.0, -1.0, 1.0),
        Point3::new(3.0, 0.5, 2.0),
        Point3::new(4.0, 2.0, 1.0),
        Point3::new(5.0, 0.0, -1.0),
        Point3::new(6.0, 1.0, 0.0),
    ];
    NurbsCurve3::from_points(kv, &pts, vec![1.0, 0.7, 2.0, 1.0, 0.5, 1.5, 1.0]).unwrap()
}

#[test]
fn rational_curve_derivatives_match_finite_differences() {
    let c = wavy();
    for i in 1..20 {
        let t = i as f64 / 20.0 + 0.013;
        if t < 0.999 {
            check_curve3_derivatives(&c, t);
        }
    }
}

#[test]
fn circular_arcs_are_exact() {
    let circle = Circle3 {
        frame: frame(),
        radius: 2.5,
    };
    for (a, b) in [(0.0, TAU), (0.3, 2.0), (-1.0, 4.0), (5.0, 5.0 + PI)] {
        let n = NurbsCurve3::circular_arc(&circle, Interval::new(a, b)).unwrap();
        assert!((n.point_at(a) - circle.point_at(a)).norm() < 1e-12);
        assert!((n.point_at(b) - circle.point_at(b)).norm() < 1e-12);
        for t in Interval::new(a, b).samples(50) {
            let p = n.point_at(t);
            let l = circle.frame.to_local(&p);
            assert!(l.z.abs() < 1e-12, "off plane");
            assert!((l.x.hypot(l.y) - 2.5).abs() < 1e-12, "off circle at {t}");
        }
        check_curve3_derivatives(&n, a + 0.37 * (b - a));
    }
}

#[test]
fn elliptical_arcs_are_exact() {
    let e = Ellipse3::new(frame(), 3.0, 1.0).unwrap();
    let n = NurbsCurve3::elliptical_arc(&e, Interval::new(0.0, TAU)).unwrap();
    for t in Interval::new(0.0, TAU).samples(64) {
        let l = e.frame.to_local(&n.point_at(t));
        assert!(((l.x / 3.0).powi(2) + l.y.powi(2) - 1.0).abs() < 1e-12);
        assert!(l.z.abs() < 1e-12);
    }
    assert!(n.is_closed(1e-12));
}

#[test]
fn knot_insertion_and_splitting_preserve_the_curve() {
    let c = wavy();
    let k = c.insert_knot(0.4, 2);
    assert_eq!(k.control_points().len(), c.control_points().len() + 2);
    for t in Interval::new(0.0, 1.0).samples(40) {
        assert!((k.point_at(t) - c.point_at(t)).norm() < 1e-12);
    }
    // Inserting beyond the degree is capped.
    let full = c.insert_knot(0.5, 10);
    assert_eq!(full.knots().multiplicity(0.5), 3);
    let (l, r) = c.split(0.6).unwrap();
    assert_eq!(l.domain(), Interval::new(0.0, 0.6));
    assert_eq!(r.domain(), Interval::new(0.6, 1.0));
    for t in Interval::new(0.0, 0.6).samples(20) {
        assert!((l.point_at(t) - c.point_at(t)).norm() < 1e-12);
    }
    for t in Interval::new(0.6, 1.0).samples(20) {
        assert!((r.point_at(t) - c.point_at(t)).norm() < 1e-12);
    }
    let sub = c.subcurve(Interval::new(0.2, 0.9)).unwrap();
    for t in Interval::new(0.2, 0.9).samples(20) {
        assert!((sub.point_at(t) - c.point_at(t)).norm() < 1e-12);
    }
    assert!(c.split(0.0).is_err());
}

#[test]
fn reversal_and_reparameterisation() {
    let c = wavy();
    let r = c.reversed();
    for t in Interval::new(0.0, 1.0).samples(20) {
        assert!((r.point_at(1.0 - t) - c.point_at(t)).norm() < 1e-12);
    }
    let s = c.reparameterized(2.0, 6.0).unwrap();
    assert!((s.point_at(4.0) - c.point_at(0.5)).norm() < 1e-12);
}

#[test]
fn bounding_box_contains_the_curve() {
    let c = wavy();
    for range in [Interval::new(0.0, 1.0), Interval::new(0.3, 0.45)] {
        let b = c.bounding_box(range).expanded(1e-12);
        for t in range.samples(200) {
            assert!(b.contains(&c.point_at(t)));
        }
    }
    // Sub-range boxes are tighter than the whole hull.
    let whole = c.bounding_box(Interval::new(0.0, 1.0));
    let part = c.bounding_box(Interval::new(0.3, 0.45));
    assert!(part.diagonal() < whole.diagonal());
}

#[test]
fn projection_finds_the_nearest_point() {
    let c = wavy();
    for t in [0.1, 0.42, 0.77] {
        let p = c.point_at(t);
        let n = c.eval(t).d1.cross(&Vector3::new(0.1, 0.2, 1.0)).normalize();
        let q = p + n * 0.01;
        let proj = c.project(&q);
        assert!((proj.t - t).abs() < 1e-6, "{t} vs {}", proj.t);
        assert!(c.parameter_of(&p, &Default::default()).is_some());
    }
}

#[test]
fn interpolation_passes_through_points() {
    let pts: Vec<SVector<f64, 3>> = (0..12)
        .map(|i| {
            let a = i as f64 * 0.5;
            Vector3::new(a.cos() * 3.0, a.sin() * 2.0, a * 0.3)
        })
        .collect();
    let c = NurbsCurve3::interpolate(&pts, 3, None).unwrap();
    assert!(!c.is_rational());
    // Parameters are not exposed, so check by projection.
    for p in &pts {
        assert!(c.project(&Point3::from(*p)).distance < 1e-9);
    }
    assert!((c.point_at(0.0).coords - pts[0]).norm() < 1e-12);
    assert!((c.point_at(1.0).coords - pts[11]).norm() < 1e-12);
    // Explicit parameters are honoured, so fits can share an edge's parameterisation.
    let ts: Vec<f64> = (0..12).map(|i| 2.0 + i as f64 * 0.5).collect();
    let c2 = NurbsCurve3::interpolate(&pts, 3, Some(&ts)).unwrap();
    for (p, t) in pts.iter().zip(&ts) {
        assert!((c2.point_at(*t).coords - p).norm() < 1e-9);
    }
    // Two points give a line, whatever the degree asked for.
    let line = NurbsCurve2::interpolate(
        &[SVector::from([0.0, 0.0]), SVector::from([2.0, 1.0])],
        3,
        None,
    )
    .unwrap();
    assert_eq!(line.degree(), 1);
    assert!((line.point_at(0.5) - Point2::new(1.0, 0.5)).norm() < 1e-12);
    check_curve2_derivatives(&line, 0.3);
    assert!(NurbsCurve3::interpolate(&pts[..1], 3, None).is_err());
}

#[test]
fn similarity_transform_commutes_with_evaluation() {
    let c = wavy();
    let xf = Similarity3::new(
        Vector3::new(1.0, 2.0, 3.0),
        Vector3::new(0.4, -0.2, 0.9),
        1.7,
    );
    let m = c.transformed(&xf);
    for t in Interval::new(0.0, 1.0).samples(10) {
        let a = xf.transform_point(&c.point_at(t));
        assert!((m.point_at(t) - a).norm() < 1e-10);
    }
}

fn patch() -> NurbsSurface {
    let ku = KnotVector::new(2, vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0]).unwrap();
    let kv = KnotVector::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
    let mut pts = Vec::new();
    let mut ws = Vec::new();
    for i in 0..4 {
        for j in 0..4 {
            let (x, y) = (i as f64, j as f64);
            pts.push(Point3::new(x, y, (x * 0.7).sin() + (y * 0.9).cos()));
            ws.push(1.0 + 0.3 * ((i + 2 * j) % 3) as f64);
        }
    }
    NurbsSurface::new(ku, kv, pts, ws).unwrap()
}

#[test]
fn surface_derivatives_match_finite_differences() {
    let s = patch();
    let h = 1e-5;
    for (u, v) in [(0.2, 0.3), (0.7, 0.6), (0.45, 0.9)] {
        let e = s.eval(u, v);
        let p = |u: f64, v: f64| s.point_at(u, v).coords;
        assert_close3(
            &e.du,
            &((p(u + h, v) - p(u - h, v)) / (2.0 * h)),
            1e-6,
            "du",
        );
        assert_close3(
            &e.dv,
            &((p(u, v + h) - p(u, v - h)) / (2.0 * h)),
            1e-6,
            "dv",
        );
        let su = |u: f64, v: f64| s.eval(u, v).du;
        let sv = |u: f64, v: f64| s.eval(u, v).dv;
        assert_close3(
            &e.duu,
            &((su(u + h, v) - su(u - h, v)) / (2.0 * h)),
            1e-5,
            "duu",
        );
        assert_close3(
            &e.duv,
            &((su(u, v + h) - su(u, v - h)) / (2.0 * h)),
            1e-5,
            "duv",
        );
        assert_close3(
            &e.dvv,
            &((sv(u, v + h) - sv(u, v - h)) / (2.0 * h)),
            1e-5,
            "dvv",
        );
    }
}

#[test]
fn surface_eval_agrees_with_the_general_derivatives() {
    let s = patch();
    for (u, v) in [(0.0, 0.0), (0.2, 0.3), (0.5, 0.6), (1.0, 0.45), (0.45, 1.0)] {
        let e = s.eval(u, v);
        let d = s.derivatives(u, v, 2);
        for (got, want) in [
            (e.point.coords, d[0][0]),
            (e.du, d[1][0]),
            (e.dv, d[0][1]),
            (e.duu, d[2][0]),
            (e.duv, d[1][1]),
            (e.dvv, d[0][2]),
        ] {
            assert_close3(&got, &want, 1e-9, "eval vs derivatives");
        }
    }
}

#[test]
fn surface_knot_insertion_split_and_iso_curves() {
    let s = patch();
    let a = s.insert_knot_u(0.3, 1).insert_knot_v(0.6, 2);
    let (l, r) = s.split_u(0.4).unwrap();
    let (b, t) = s.split_v(0.55).unwrap();
    let iso = s.iso_u(0.35);
    let iso_v = s.iso_v(0.8);
    for i in 0..=10 {
        for j in 0..=10 {
            let (u, v) = (i as f64 / 10.0, j as f64 / 10.0);
            let p = s.point_at(u, v);
            assert!((a.point_at(u, v) - p).norm() < 1e-12);
            let half = if u <= 0.4 { &l } else { &r };
            assert!((half.point_at(u, v) - p).norm() < 1e-12);
            let half = if v <= 0.55 { &b } else { &t };
            assert!((half.point_at(u, v) - p).norm() < 1e-12);
        }
        let x = i as f64 / 10.0;
        assert!((iso.point_at(x) - s.point_at(0.35, x)).norm() < 1e-12);
        assert!((iso_v.point_at(x) - s.point_at(x, 0.8)).norm() < 1e-12);
    }
    let sub = s
        .subsurface(SurfaceDomain::new(
            Interval::new(0.2, 0.6),
            Interval::new(0.1, 0.5),
        ))
        .unwrap();
    assert!((sub.point_at(0.3, 0.2) - s.point_at(0.3, 0.2)).norm() < 1e-12);
    let bb = s.bounding_box(SurfaceDomain::new(
        Interval::new(0.2, 0.6),
        Interval::new(0.1, 0.5),
    ));
    for i in 0..=8 {
        for j in 0..=8 {
            let p = s.point_at(0.2 + 0.05 * i as f64, 0.1 + 0.05 * j as f64);
            assert!(bb.expanded(1e-12).contains(&p));
        }
    }
}

#[test]
fn revolution_builds_exact_spheres_and_tori() {
    // A semicircle profile in the xz plane revolved about z gives a sphere.
    let meridian = Circle3 {
        frame: Frame3::new(Point3::origin(), -Vector3::y(), Vector3::x()).unwrap(),
        radius: 2.0,
    };
    let profile =
        NurbsCurve3::circular_arc(&meridian, Interval::new(-FRAC_PI_2, FRAC_PI_2)).unwrap();
    let sphere = NurbsSurface::revolution(&profile, Point3::origin(), Vector3::z(), TAU).unwrap();
    let d = sphere.domain();
    for i in 0..=12 {
        for j in 0..=12 {
            let p = sphere.point_at(d.u.lerp(i as f64 / 12.0), d.v.lerp(j as f64 / 12.0));
            assert!((p.coords.norm() - 2.0).abs() < 1e-12);
        }
    }
    // Normals are defined at the poles too.
    assert!(sphere.normal_at(d.u.min, 0.3).is_some());

    let tube = Circle3 {
        frame: Frame3::new(Point3::new(3.0, 0.0, 0.0), -Vector3::y(), Vector3::x()).unwrap(),
        radius: 1.0,
    };
    let profile = NurbsCurve3::circular_arc(&tube, Interval::new(0.0, TAU)).unwrap();
    let torus = NurbsSurface::revolution(&profile, Point3::origin(), Vector3::z(), PI).unwrap();
    let d = torus.domain();
    for i in 0..=10 {
        for j in 0..=10 {
            let p = torus.point_at(d.u.lerp(i as f64 / 10.0), d.v.lerp(j as f64 / 10.0));
            let rho = p.x.hypot(p.y);
            assert!(((rho - 3.0).powi(2) + p.z * p.z - 1.0).abs() < 1e-12);
            assert!(p.y >= -1e-12, "half revolution stays on +y");
        }
    }
}

#[test]
fn extrusion_ruled_and_bilinear_surfaces() {
    let c = wavy();
    let e = NurbsSurface::extrusion(&c, Vector3::new(0.0, 0.0, 2.0));
    assert!((e.point_at(0.3, 0.5) - (c.point_at(0.3) + Vector3::z())).norm() < 1e-12);
    let moved = c.transformed(&Similarity3::new(
        Vector3::new(0.0, 5.0, 0.0),
        Vector3::zeros(),
        1.0,
    ));
    let r = NurbsSurface::ruled(&c, &moved).unwrap();
    let mid = (c.point_at(0.6).coords + moved.point_at(0.6).coords) / 2.0;
    assert!((r.point_at(0.6, 0.5).coords - mid).norm() < 1e-12);
    assert!(NurbsSurface::ruled(&c, &c.insert_knot(0.3, 1)).is_err());
    let b = NurbsSurface::bilinear(
        Point3::origin(),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(1.0, 1.0, 1.0),
    );
    assert!((b.point_at(0.5, 0.5) - Point3::new(0.5, 0.5, 0.25)).norm() < 1e-12);
    let proj = b.project(&Point3::new(0.5, 0.5, 2.0));
    assert!(proj.distance < 2.0);
}

#[test]
fn invalid_input_is_rejected() {
    let kv = KnotVector::uniform(2, 4).unwrap();
    assert!(NurbsCurve3::from_points(kv.clone(), &[Point3::origin(); 3], vec![1.0; 3]).is_err());
    assert!(
        NurbsCurve3::from_points(kv.clone(), &[Point3::origin(); 4], vec![1.0, 0.0, 1.0, 1.0])
            .is_err()
    );
    assert!(NurbsSurface::new(kv.clone(), kv, vec![Point3::origin(); 15], vec![1.0; 15]).is_err());
    assert!(KnotVector::uniform(3, 3).is_err());
}
