//! Lofts through planar sections.

use std::f64::consts::PI;

use c360_core_math::{Frame3, Point2, Point3, Tolerance, Vector3};
use c360_kernel::{
    BooleanOp, ModelingKernel, Primitive, Profile, RustKernel, Solid, TessellationParams,
};

const TOL: Tolerance = Tolerance::DEFAULT;

/// The XY plane lifted to height `z`.
fn at(z: f64) -> Frame3 {
    Frame3 {
        origin: Point3::new(0.0, 0.0, z),
        ..Frame3::world()
    }
}

fn square(z: f64, half: f64) -> Profile {
    Profile::rectangle(at(z), Point2::new(-half, -half), Point2::new(half, half))
}

fn circle(z: f64, r: f64) -> Profile {
    Profile::circle(at(z), Point2::origin(), r)
}

fn volume(s: &Solid) -> f64 {
    RustKernel.mass_properties(s, TOL).unwrap().volume
}

fn close(got: f64, want: f64, rel: f64) {
    assert!(
        (got - want).abs() <= rel * want.abs(),
        "got {got}, want {want}"
    );
}

fn loft(sections: &[Profile]) -> Solid {
    let out = RustKernel.loft(sections, TOL).unwrap();
    assert!(RustKernel.check(&out.solid).is_empty());
    RustKernel
        .tessellate(&out.solid, &TessellationParams::default())
        .unwrap();
    out.solid
}

#[test]
fn two_equal_squares_make_a_prism_of_planes() {
    let s = loft(&[square(0.0, 5.0), square(10.0, 5.0)]);
    close(volume(&s), 1000.0, 1e-9);
    assert_eq!(s.faces().count(), 6);
    assert!(
        s.faces()
            .all(|(f, _)| s.face_surface(f).unwrap().is_planar())
    );
}

#[test]
fn squares_of_different_size_make_a_frustum() {
    let s = loft(&[square(0.0, 5.0), square(6.0, 2.0)]);
    // Square frustum: h/3 (A1 + A2 + sqrt(A1 A2)).
    close(volume(&s), 6.0 / 3.0 * (100.0 + 16.0 + 40.0), 1e-9);
}

#[test]
fn circles_make_a_cone_frustum() {
    let s = loft(&[circle(0.0, 4.0), circle(5.0, 2.0)]);
    close(volume(&s), PI * 5.0 / 3.0 * (16.0 + 8.0 + 4.0), 2e-3);
}

#[test]
fn a_square_lofts_to_a_circle() {
    let s = loft(&[square(0.0, 5.0), circle(8.0, 3.0)]);
    assert_eq!(s.faces().count(), 6, "four sides and two caps");
    let v = volume(&s);
    // Between the prism of the circle and of the square.
    assert!(v > PI * 9.0 * 8.0 && v < 800.0, "{v}");
}

#[test]
fn three_sections_make_a_smooth_bulge() {
    let s = loft(&[circle(0.0, 2.0), circle(5.0, 4.0), circle(10.0, 2.0)]);
    let v = volume(&s);
    assert!(v > PI * 4.0 * 10.0 && v < PI * 16.0 * 10.0, "{v}");
    // The middle section is interpolated, not just approached.
    let mesh = RustKernel
        .tessellate(&s, &TessellationParams::default())
        .unwrap();
    let widest = mesh
        .faces
        .iter()
        .flat_map(|f| f.positions.iter())
        .filter(|p| (p.z - 5.0).abs() < 0.3)
        .map(|p| p.x.hypot(p.y))
        .fold(0.0, f64::max);
    assert!((widest - 4.0).abs() < 0.05, "{widest}");
}

#[test]
fn sections_on_tilted_planes() {
    let tilted = Frame3::new(
        Point3::new(0.0, 0.0, 10.0),
        Vector3::new(0.0, 0.3, 1.0),
        Vector3::x(),
    )
    .unwrap();
    let s = loft(&[
        square(0.0, 3.0),
        Profile::rectangle(tilted, Point2::new(-3.0, -3.0), Point2::new(3.0, 3.0)),
    ]);
    assert!(volume(&s) > 300.0);
}

#[test]
fn a_lofted_solid_can_be_cut() {
    let s = loft(&[circle(0.0, 4.0), square(8.0, 3.0)]);
    let tool = RustKernel
        .primitive(
            &Primitive::Box {
                frame: Frame3 {
                    origin: Point3::new(-10.0, -10.0, 4.0),
                    ..Frame3::world()
                },
                size: Vector3::new(20.0, 20.0, 10.0),
            },
            TOL,
        )
        .unwrap()
        .solid;
    let whole = volume(&s);
    let out = RustKernel
        .boolean(BooleanOp::Subtract, &s, &[tool], TOL)
        .unwrap()
        .solid;
    let v = volume(&out);
    assert!(v > 0.4 * whole && v < 0.75 * whole, "{v} of {whole}");
}

#[test]
fn bad_inputs_are_rejected() {
    assert!(RustKernel.loft(&[square(0.0, 1.0)], TOL).is_err());
    assert!(
        RustKernel
            .loft(&[square(0.0, 1.0), square(0.0, 2.0)], TOL)
            .is_err()
    );
    let holed = square(5.0, 3.0).with_circle_hole(Point2::origin(), 1.0);
    assert!(RustKernel.loft(&[square(0.0, 3.0), holed], TOL).is_err());
}
