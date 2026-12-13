//! Booleans of solids with cylindrical, conical, spherical and toroidal faces.

use std::f64::consts::PI;

use c360_core_math::{Frame3, Point3, Tolerance, UnitVector3, Vector3};
use c360_kernel::{
    BooleanOp, EntityRef, ModelingKernel, OpOutput, Primitive, RustKernel, Solid,
    TessellationParams,
};
use c360_topology::EulerCounts;
use c360_topology::geom::FaceSurface;

const TOL: Tolerance = Tolerance::DEFAULT;

fn at(x: f64, y: f64, z: f64) -> Frame3 {
    Frame3 {
        origin: Point3::new(x, y, z),
        ..Frame3::world()
    }
}

/// A frame at `origin` whose `z` axis is world `x`.
fn along_x(origin: Point3) -> Frame3 {
    Frame3 {
        origin,
        x: UnitVector3::new_normalize(Vector3::y()),
        y: UnitVector3::new_normalize(Vector3::z()),
        z: UnitVector3::new_normalize(Vector3::x()),
    }
}

fn make(p: Primitive) -> Solid {
    RustKernel.primitive(&p, TOL).unwrap().solid
}

fn cuboid(min: [f64; 3], max: [f64; 3]) -> Solid {
    make(Primitive::Box {
        frame: at(min[0], min[1], min[2]),
        size: Vector3::from(max) - Vector3::from(min),
    })
}

fn cylinder(frame: Frame3, radius: f64, height: f64) -> Solid {
    make(Primitive::Cylinder {
        frame,
        radius,
        height,
    })
}

fn sphere(center: Point3, radius: f64) -> Solid {
    make(Primitive::Sphere {
        frame: Frame3 {
            origin: center,
            ..Frame3::world()
        },
        radius,
    })
}

fn run(op: BooleanOp, a: &Solid, tools: &[Solid]) -> OpOutput {
    RustKernel
        .boolean(op, a, tools, TOL)
        .unwrap_or_else(|e| panic!("{op:?}: {e}"))
}

/// Valid, watertight and with the expected volume (to the accuracy of the mass
/// properties' tessellation).
fn assert_solid(s: &Solid, want: f64) {
    assert_eq!(RustKernel.check(s), vec![]);
    let e = EulerCounts::of(s);
    assert!(e.is_consistent(), "{e:?}");
    let mesh = RustKernel
        .tessellate(s, &TessellationParams::default())
        .unwrap();
    assert!(mesh.is_watertight());
    let v = RustKernel.mass_properties(s, TOL).unwrap().volume;
    assert!(
        (v - want).abs() < 2e-4 * want.max(1.0),
        "volume {v}, want {want}"
    );
}

fn kinds(s: &Solid) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = s
        .faces()
        .map(|(f, _)| match s.face_surface(f).unwrap() {
            FaceSurface::Plane(_) => "plane",
            FaceSurface::Cylinder(_) => "cylinder",
            FaceSurface::Cone(_) => "cone",
            FaceSurface::Sphere(_) => "sphere",
            FaceSurface::Nurbs(_) => "nurbs",
            FaceSurface::Torus(_) => "torus",
        })
        .collect();
    v.sort_unstable();
    v
}

#[test]
fn box_minus_cylinder_is_a_through_hole() {
    let a = cuboid([-2.0, -2.0, 0.0], [2.0, 2.0, 2.0]);
    let c = cylinder(at(0.0, 0.0, -1.0), 1.0, 4.0);
    let out = run(BooleanOp::Subtract, &a, &[c]);
    assert_solid(&out.solid, 32.0 - 2.0 * PI);
    assert_eq!(EulerCounts::of(&out.solid).genus(), 1);
    assert_eq!(
        kinds(&out.solid),
        [
            "cylinder", "plane", "plane", "plane", "plane", "plane", "plane"
        ]
    );
    // The hole's wall comes from the tool's side face.
    let side = out
        .solid
        .faces()
        .find(|(f, _)| matches!(out.solid.face_surface(*f), Some(FaceSurface::Cylinder(_))))
        .unwrap()
        .0;
    assert!(
        out.history
            .modified
            .iter()
            .any(|(i, o)| i.operand == 1 && *o == EntityRef::Face(side))
    );
}

#[test]
fn box_intersect_cylinder_is_the_cylinder_slice() {
    let a = cuboid([-2.0, -2.0, 0.0], [2.0, 2.0, 2.0]);
    let c = cylinder(at(0.0, 0.0, -1.0), 1.0, 4.0);
    let out = run(BooleanOp::Intersect, &a, &[c]);
    assert_solid(&out.solid, 2.0 * PI);
    assert_eq!(kinds(&out.solid), ["cylinder", "plane", "plane"]);
}

#[test]
fn cylinder_union_box_with_coplanar_caps() {
    let c = cylinder(at(0.0, 0.0, 0.0), 1.0, 2.0);
    let b = cuboid([0.0, -0.5, 0.0], [3.0, 0.5, 2.0]);
    let out = run(BooleanOp::Union, &c, &[b]);
    // Overlap: {x ≥ 0, |y| ≤ ½} inside the unit disc, times the height.
    let lens = 0.5 * 0.75f64.sqrt() + (0.5f64).asin();
    assert_solid(&out.solid, 2.0 * PI + 6.0 - 2.0 * lens);
    // Top and bottom each merge into one planar face.
    assert_eq!(
        kinds(&out.solid),
        ["cylinder", "plane", "plane", "plane", "plane", "plane"]
    );
}

#[test]
fn stacked_coaxial_cylinders_merge_their_sides() {
    let a = cylinder(at(0.0, 0.0, 0.0), 1.0, 2.0);
    let b = cylinder(at(0.0, 0.0, 1.0), 1.0, 2.0);
    let out = run(BooleanOp::Union, &a, &[b]);
    assert_solid(&out.solid, 3.0 * PI);
    assert_eq!(kinds(&out.solid), ["cylinder", "plane", "plane"]);
}

#[test]
fn box_minus_inner_sphere_leaves_a_void() {
    let a = cuboid([-1.0; 3], [1.0; 3]);
    let s = sphere(Point3::origin(), 0.5);
    let out = run(BooleanOp::Subtract, &a, &[s]);
    assert_solid(&out.solid, 8.0 - 4.0 / 3.0 * PI * 0.125);
    assert_eq!(out.solid.lump_count(), 1);
    assert_eq!(out.solid.shell_count(), 2);
}

#[test]
fn hemispherical_dent_in_a_box() {
    let a = cuboid([0.0; 3], [2.0; 3]);
    let s = sphere(Point3::new(1.0, 1.0, 2.0), 0.5);
    let out = run(BooleanOp::Subtract, &a, &[s]);
    assert_solid(&out.solid, 8.0 - 2.0 / 3.0 * PI * 0.125);
    let added = run(
        BooleanOp::Union,
        &a,
        &[sphere(Point3::new(1.0, 1.0, 2.0), 0.5)],
    );
    assert_solid(&added.solid, 8.0 + 2.0 / 3.0 * PI * 0.125);
}

#[test]
fn sphere_cut_off_center() {
    // A sphere poking out of a box corner region, its poles and seam crossing faces.
    let a = cuboid([0.0; 3], [2.0; 3]);
    let s = sphere(Point3::new(0.3, 1.0, 1.0), 0.5);
    let common = run(BooleanOp::Intersect, &a, std::slice::from_ref(&s));
    // Cap of height h = 0.8 of a sphere of radius 0.5: πh²(3r − h)/3.
    let h: f64 = 0.8;
    let cap = PI * h * h * (1.5 - h) / 3.0;
    assert_solid(&common.solid, cap);
    let cut = run(BooleanOp::Subtract, &a, &[s]);
    assert_solid(&cut.solid, 8.0 - cap);
}

#[test]
fn box_minus_cone_frustum() {
    let a = cuboid([-2.0, -2.0, 0.0], [2.0, 2.0, 2.0]);
    let c = make(Primitive::Cone {
        frame: at(0.0, 0.0, -1.0),
        bottom_radius: 1.0,
        top_radius: 0.5,
        height: 4.0,
    });
    let out = run(BooleanOp::Subtract, &a, &[c]);
    let (r1, r2) = (0.875, 0.625);
    let frustum = PI * 2.0 / 3.0 * (r1 * r1 + r1 * r2 + r2 * r2);
    assert_solid(&out.solid, 32.0 - frustum);
    assert_eq!(
        kinds(&out.solid).iter().filter(|k| **k == "cone").count(),
        1
    );
}

#[test]
fn cone_apex_inside_a_box() {
    let a = cuboid([-2.0, -2.0, 0.0], [2.0, 2.0, 2.0]);
    let c = make(Primitive::Cone {
        frame: at(0.0, 0.0, -1.0),
        bottom_radius: 1.0,
        top_radius: 0.0,
        height: 2.0,
    });
    let out = run(BooleanOp::Subtract, &a, &[c]);
    // The part of the cone above z = 0 is a cone of radius ½ and height 1.
    assert_solid(&out.solid, 32.0 - PI * 0.25 / 3.0);
}

#[test]
fn torus_cut_by_a_slab() {
    let (big, small, c) = (2.0, 0.5, 0.2);
    let t = make(Primitive::Torus {
        frame: Frame3::world(),
        major_radius: big,
        minor_radius: small,
    });
    let slab = cuboid([-3.0, -3.0, c], [3.0, 3.0, 1.0]);
    // Volume of the torus above z = c: ∫ 4πR√(r² − z²) dz.
    let seg = (small * small / 2.0) * (PI / 2.0 - (c / small).asin())
        - c / 2.0 * (small * small - c * c).sqrt();
    let above = 4.0 * PI * big * seg;
    let torus = 2.0 * PI * PI * big * small * small;
    let union = run(BooleanOp::Union, &slab, std::slice::from_ref(&t));
    assert_solid(&union.solid, 36.0 * 0.8 + torus - above);
    let cut = run(BooleanOp::Subtract, &t, &[slab]);
    assert_solid(&cut.solid, torus - above);
}

#[test]
fn crossing_cylinders_of_different_radii() {
    let (a, b) = (1.0, 0.8);
    let z = cylinder(at(0.0, 0.0, -2.0), a, 4.0);
    let x = cylinder(along_x(Point3::new(-2.0, 0.0, 0.0)), b, 4.0);
    // Common volume 8∫₀ᵇ √(b² − t²)√(a² − t²) dt by Simpson's rule.
    let n = 2000;
    let f = |t: f64| ((b * b - t * t).max(0.0) * (a * a - t * t)).sqrt();
    let hstep = b / n as f64;
    let mut s = f(0.0) + f(b);
    for i in 1..n {
        s += f(i as f64 * hstep) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    let common = 8.0 * s * hstep / 3.0;
    let out = run(BooleanOp::Union, &z, std::slice::from_ref(&x));
    assert_solid(&out.solid, PI * a * a * 4.0 + PI * b * b * 4.0 - common);
    let both = run(BooleanOp::Intersect, &z, &[x]);
    assert_solid(&both.solid, common);
}
