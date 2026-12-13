//! Mirroring solids in a plane.

use std::f64::consts::PI;

use c360_core_math::{Frame3, Point2, Point3, Tolerance, Vector3};
use c360_kernel::{
    Axis, BooleanOp, ModelingKernel, Primitive, Profile, RustKernel, Solid, TessellationParams,
};

const TOL: Tolerance = Tolerance::DEFAULT;

fn make(p: Primitive) -> Solid {
    RustKernel.primitive(&p, TOL).unwrap().solid
}

fn at(x: f64, y: f64, z: f64) -> Frame3 {
    Frame3 {
        origin: Point3::new(x, y, z),
        ..Frame3::world()
    }
}

fn volume(s: &Solid) -> f64 {
    RustKernel.mass_properties(s, TOL).unwrap().volume
}

fn centroid(s: &Solid) -> Point3 {
    RustKernel.mass_properties(s, TOL).unwrap().centroid
}

/// Mirror in the plane x = 0 and check the copy is valid, the same size and mirrored.
fn mirrored(s: &Solid) -> Solid {
    let plane = Frame3::new(Point3::origin(), Vector3::x(), Vector3::y()).unwrap();
    let out = RustKernel.mirror(s, &plane, TOL).unwrap().solid;
    assert!(
        RustKernel.check(&out).is_empty(),
        "{:?}",
        RustKernel.check(&out)
    );
    RustKernel
        .tessellate(&out, &TessellationParams::default())
        .unwrap();
    let (a, b) = (volume(s), volume(&out));
    assert!((a - b).abs() <= 1e-6 * a, "{a} vs {b}");
    let (c, d) = (centroid(s), centroid(&out));
    assert!(
        (Point3::new(-c.x, c.y, c.z) - d).norm() < 1e-6,
        "{c:?} vs {d:?}"
    );
    out
}

#[test]
fn every_primitive_mirrors() {
    let tilted = Frame3::new(
        Point3::new(5.0, 1.0, 2.0),
        Vector3::new(0.3, 0.2, 1.0),
        Vector3::x(),
    )
    .unwrap();
    for p in [
        Primitive::Box {
            frame: tilted,
            size: Vector3::new(1.0, 2.0, 3.0),
        },
        Primitive::Cylinder {
            frame: tilted,
            radius: 1.0,
            height: 2.0,
        },
        Primitive::Cone {
            frame: tilted,
            bottom_radius: 2.0,
            top_radius: 0.5,
            height: 2.0,
        },
        Primitive::Sphere {
            frame: tilted,
            radius: 1.5,
        },
        Primitive::Torus {
            frame: tilted,
            major_radius: 3.0,
            minor_radius: 1.0,
        },
    ] {
        mirrored(&make(p));
    }
}

#[test]
fn revolved_and_lofted_solids_mirror() {
    let profile = Profile::rectangle(
        Frame3::new(Point3::new(3.0, 0.0, 0.0), Vector3::y(), Vector3::x()).unwrap(),
        Point2::new(0.0, 0.0),
        Point2::new(1.0, 2.0),
    );
    let axis = Axis {
        origin: Point3::new(3.0, 0.0, 0.0),
        direction: c360_core_math::UnitVector3::new_normalize(Vector3::z()),
    };
    let rev = RustKernel.revolve(&profile, &axis, 1.5, TOL).unwrap().solid;
    mirrored(&rev);
    let loft = RustKernel
        .loft(
            &[
                Profile::circle(at(4.0, 0.0, 0.0), Point2::origin(), 2.0),
                Profile::rectangle(
                    at(4.0, 0.0, 5.0),
                    Point2::new(-1.0, -1.0),
                    Point2::new(1.0, 1.0),
                ),
            ],
            TOL,
        )
        .unwrap()
        .solid;
    mirrored(&loft);
}

#[test]
fn a_mirrored_half_joins_into_a_whole() {
    // A half-cylinder lying against x = 0, joined with its mirror image.
    let half = RustKernel
        .boolean(
            BooleanOp::Intersect,
            &make(Primitive::Cylinder {
                frame: at(0.0, 0.0, 0.0),
                radius: 2.0,
                height: 3.0,
            }),
            &[make(Primitive::Box {
                frame: at(0.0, -5.0, -1.0),
                size: Vector3::new(5.0, 10.0, 5.0),
            })],
            TOL,
        )
        .unwrap()
        .solid;
    let other = mirrored(&half);
    let whole = RustKernel
        .boolean(BooleanOp::Union, &half, &[other], TOL)
        .unwrap()
        .solid;
    assert_eq!(whole.lumps().count(), 1);
    let v = volume(&whole);
    assert!((v - PI * 4.0 * 3.0).abs() < 1e-3 * v, "{v}");
}
