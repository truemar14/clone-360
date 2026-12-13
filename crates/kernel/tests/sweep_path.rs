//! Sweeps along paths.

use std::f64::consts::{FRAC_PI_2, PI};
use std::sync::Arc;

use c360_core_math::nalgebra::SVector;
use c360_core_math::{Frame3, Point2, Point3, Tolerance, Vector3};
use c360_geometry::{Circle3, Curve3, NurbsCurve3};
use c360_kernel::{
    BooleanOp, ModelingKernel, PathSegment, Primitive, Profile, RustKernel, Solid,
    SweepOrientation, SweepPath, TessellationParams,
};
use c360_topology::geom::FaceSurface;

const TOL: Tolerance = Tolerance::DEFAULT;

fn volume(s: &Solid) -> f64 {
    RustKernel.mass_properties(s, TOL).unwrap().volume
}

fn close(got: f64, want: f64, rel: f64) {
    assert!(
        (got - want).abs() <= rel * want.abs(),
        "got {got}, want {want}"
    );
}

/// A plane at `origin` facing `normal`.
fn facing(origin: Point3, normal: Vector3) -> Frame3 {
    Frame3::from_normal(origin, normal).unwrap()
}

fn line(a: [f64; 3], b: [f64; 3]) -> PathSegment {
    PathSegment::Line {
        start: Point3::from(a),
        end: Point3::from(b),
    }
}

/// A quarter turn from `start` heading `+x` to heading `+y`, radius `r`, in z = 0.
fn left_turn(start: [f64; 3], r: f64) -> PathSegment {
    let c = Point3::new(start[0], start[1] + r, start[2]);
    PathSegment::Arc {
        circle: Circle3 {
            frame: Frame3 {
                origin: c,
                ..Frame3::world()
            },
            radius: r,
        },
        start_angle: -FRAC_PI_2,
        sweep: FRAC_PI_2,
    }
}

fn swept(profile: &Profile, path: &SweepPath, orientation: SweepOrientation) -> Solid {
    let out = RustKernel
        .sweep(profile, path, orientation, TOL)
        .unwrap()
        .solid;
    assert!(
        RustKernel.check(&out).is_empty(),
        "{:?}",
        RustKernel.check(&out)
    );
    RustKernel
        .tessellate(&out, &TessellationParams::default())
        .unwrap();
    out
}

fn elbow() -> SweepPath {
    SweepPath {
        segments: vec![
            line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
            left_turn([10.0, 0.0, 0.0], 5.0),
            line([15.0, 5.0, 0.0], [15.0, 15.0, 0.0]),
        ],
    }
}

#[test]
fn a_pipe_elbow_is_exact() {
    let profile = Profile::circle(
        facing(Point3::origin(), Vector3::x()),
        Point2::origin(),
        1.0,
    );
    let s = swept(&profile, &elbow(), SweepOrientation::Perpendicular);
    close(volume(&s), PI * (20.0 + 5.0 * FRAC_PI_2), 1e-3);
    assert_eq!(s.lumps().count(), 1);
    assert!(
        s.faces()
            .all(|(f, _)| !matches!(s.face_surface(f), Some(FaceSurface::Nurbs(_)))),
        "lines and arcs sweep to analytic faces"
    );
    // Two cylinders, a torus and two caps.
    assert_eq!(s.faces().count(), 5);
}

#[test]
fn a_square_bar_bends_round_an_elbow() {
    let profile = Profile::rectangle(
        facing(Point3::origin(), Vector3::x()),
        Point2::new(-1.0, -1.0),
        Point2::new(1.0, 1.0),
    );
    let s = swept(&profile, &elbow(), SweepOrientation::Perpendicular);
    close(volume(&s), 4.0 * (20.0 + 5.0 * FRAC_PI_2), 1e-3);
}

#[test]
fn a_closed_path_makes_a_ring() {
    let r = 4.0;
    let w = 10.0;
    // A rounded square: four sides and four quarter turns, counter-clockwise.
    let turn = |c: [f64; 2], a0: f64| PathSegment::Arc {
        circle: Circle3 {
            frame: Frame3 {
                origin: Point3::new(c[0], c[1], 0.0),
                ..Frame3::world()
            },
            radius: r,
        },
        start_angle: a0,
        sweep: FRAC_PI_2,
    };
    let path = SweepPath {
        segments: vec![
            line([0.0, -r, 0.0], [w, -r, 0.0]),
            turn([w, 0.0], -FRAC_PI_2),
            line([w + r, 0.0, 0.0], [w + r, w, 0.0]),
            turn([w, w], 0.0),
            line([w, w + r, 0.0], [0.0, w + r, 0.0]),
            turn([0.0, w], FRAC_PI_2),
            line([-r, w, 0.0], [-r, 0.0, 0.0]),
            turn([0.0, 0.0], PI),
        ],
    };
    let profile = Profile::circle(
        facing(Point3::new(0.0, -r, 0.0), Vector3::x()),
        Point2::origin(),
        1.0,
    );
    let s = swept(&profile, &path, SweepOrientation::Perpendicular);
    close(volume(&s), PI * (4.0 * w + 2.0 * PI * r), 1e-3);
    // No caps.
    assert_eq!(s.faces().count(), 8);
}

fn spline_path() -> SweepPath {
    let pts: Vec<SVector<f64, 3>> = [
        [0.0, 0.0, 0.0],
        [5.0, 2.0, 1.0],
        [10.0, 0.0, 3.0],
        [15.0, -3.0, 3.0],
        [20.0, 0.0, 0.0],
    ]
    .iter()
    .map(|p| SVector::from(*p))
    .collect();
    let c = NurbsCurve3::interpolate(&pts, 3, None).unwrap();
    SweepPath {
        segments: vec![PathSegment::Curve(Arc::new(c))],
    }
}

fn path_length(path: &SweepPath) -> f64 {
    let PathSegment::Curve(c) = &path.segments[0] else {
        unreachable!()
    };
    let r = c.param_range();
    let n = 4000;
    (0..n)
        .map(|i| {
            let a = c.point(r.lerp(i as f64 / n as f64));
            let b = c.point(r.lerp((i + 1) as f64 / n as f64));
            (b - a).norm()
        })
        .sum()
}

#[test]
fn a_tube_follows_a_spline() {
    let path = spline_path();
    let PathSegment::Curve(c) = &path.segments[0] else {
        unreachable!()
    };
    let t0 = c.eval(c.param_range().min).d1;
    let profile = Profile::circle(facing(Point3::origin(), t0), Point2::origin(), 0.5);
    let s = swept(&profile, &path, SweepOrientation::Perpendicular);
    // Pappus: area × length of the path through the centroid.
    close(volume(&s), PI * 0.25 * path_length(&path), 1e-2);
    let cut = RustKernel
        .primitive(
            &Primitive::Box {
                frame: Frame3 {
                    origin: Point3::new(-5.0, -10.0, -10.0),
                    ..Frame3::world()
                },
                size: Vector3::new(15.0, 20.0, 20.0),
            },
            TOL,
        )
        .unwrap()
        .solid;
    let half = RustKernel
        .boolean(BooleanOp::Subtract, &s, &[cut], TOL)
        .unwrap()
        .solid;
    let v = volume(&half);
    assert!(v > 0.3 * volume(&s) && v < 0.7 * volume(&s), "{v}");
}

#[test]
fn parallel_orientation_keeps_the_profile_upright() {
    // A line, then an eighth of a turn to the left.
    let r = 5.0;
    let path = SweepPath {
        segments: vec![
            line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
            PathSegment::Arc {
                circle: Circle3 {
                    frame: Frame3 {
                        origin: Point3::new(10.0, r, 0.0),
                        ..Frame3::world()
                    },
                    radius: r,
                },
                start_angle: -FRAC_PI_2,
                sweep: PI / 4.0,
            },
        ],
    };
    let profile = Profile::rectangle(
        facing(Point3::origin(), Vector3::x()),
        Point2::new(-1.0, -1.0),
        Point2::new(1.0, 1.0),
    );
    let s = swept(&profile, &path, SweepOrientation::Parallel);
    // The end section is the start section moved, still facing +x.
    let caps: Vec<_> = s
        .faces()
        .filter_map(|(f, face)| match s.face_surface(f) {
            Some(FaceSurface::Plane(p)) if face.loops.len() == 1 => Some(p.frame.z.into_inner()),
            _ => None,
        })
        .filter(|z| z.x.abs() > 0.999)
        .collect();
    assert_eq!(caps.len(), 2, "both caps face ±x");
}

#[test]
fn bad_paths_are_rejected() {
    let profile = Profile::circle(
        facing(Point3::origin(), Vector3::x()),
        Point2::origin(),
        1.0,
    );
    let corner = SweepPath {
        segments: vec![
            line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
            line([10.0, 0.0, 0.0], [10.0, 10.0, 0.0]),
        ],
    };
    assert!(
        RustKernel
            .sweep(&profile, &corner, SweepOrientation::Perpendicular, TOL)
            .is_err()
    );
    let gap = SweepPath {
        segments: vec![
            line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
            line([11.0, 0.0, 0.0], [20.0, 0.0, 0.0]),
        ],
    };
    assert!(
        RustKernel
            .sweep(&profile, &gap, SweepOrientation::Perpendicular, TOL)
            .is_err()
    );
    assert!(
        RustKernel
            .sweep(
                &profile,
                &SweepPath::default(),
                SweepOrientation::Perpendicular,
                TOL
            )
            .is_err()
    );
}
