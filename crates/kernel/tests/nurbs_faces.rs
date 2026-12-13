//! Solids bounded by NURBS faces: tessellation, mass properties, transforms and booleans.

use std::collections::HashMap;
use std::f64::consts::PI;

use c360_core_math::{Frame3, Point3, Similarity3, Tolerance, Vector3};
use c360_geometry::NurbsSurface;
use c360_kernel::{BooleanOp, ModelingKernel, Primitive, RustKernel, Solid, TessellationParams};
use c360_topology::geom::FaceSurface;
use c360_topology::{CoedgeSpec, EdgeId, VertexId};

const TOL: Tolerance = Tolerance::DEFAULT;

/// The hexahedron `0 ≤ x, y ≤ 1`, `0 ≤ z ≤ 1 + lift·x·y`, every face a bilinear NURBS
/// patch (the top one twisted when `lift ≠ 0`), with no p-curves (they come from
/// projection).
fn warped_box(lift: f64) -> Solid {
    let corners = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(0.0, 0.0, 1.0),
        Point3::new(1.0, 0.0, 1.0),
        Point3::new(1.0, 1.0, 1.0 + lift),
        Point3::new(0.0, 1.0, 1.0),
    ];
    // Counter-clockwise seen from outside.
    let faces = [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let mut s = Solid::new();
    let lump = s.add_lump();
    let shell = s.add_shell(lump);
    let v: Vec<VertexId> = corners.iter().map(|p| s.add_vertex(*p)).collect();
    let mut edges: HashMap<(usize, usize), EdgeId> = HashMap::new();
    for f in faces {
        let mut lp = Vec::new();
        for k in 0..4 {
            let (a, b) = (f[k], f[(k + 1) % 4]);
            let key = (a.min(b), a.max(b));
            let e = match edges.get(&key) {
                Some(e) => *e,
                None => {
                    let e = s.add_line_edge(v[key.0], v[key.1]).unwrap();
                    edges.insert(key, e);
                    e
                }
            };
            lp.push(CoedgeSpec::new(e, a < b));
        }
        let [a, b, c, d] = f.map(|i| corners[i]);
        let patch = NurbsSurface::bilinear(a, b, d, c);
        s.add_face(shell, FaceSurface::nurbs(patch), true, &[lp])
            .unwrap();
    }
    s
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

#[test]
fn a_nurbs_bounded_solid_is_valid_and_has_the_right_volume() {
    let s = warped_box(0.5);
    assert!(
        RustKernel.check(&s).is_empty(),
        "{:?}",
        RustKernel.check(&s)
    );
    close(volume(&s), 1.125, 1e-3);
    let mesh = RustKernel
        .tessellate(&s, &TessellationParams::default())
        .unwrap();
    assert_eq!(mesh.faces.len(), 6);
    // The twisted top needs interior points; the flat sides do not.
    assert!(mesh.faces.iter().all(|f| !f.triangles.is_empty()));
}

#[test]
fn nurbs_surface_queries_agree() {
    let top = NurbsSurface::bilinear(
        Point3::new(0.0, 0.0, 1.0),
        Point3::new(1.0, 0.0, 1.0),
        Point3::new(0.0, 1.0, 1.0),
        Point3::new(1.0, 1.0, 1.5),
    );
    let s = FaceSurface::nurbs(top);
    assert!(!s.is_planar() && !s.is_analytic());
    assert!(s.axis().is_none());
    let p = Point3::new(0.3, 0.6, 1.0 + 0.5 * 0.18);
    let uv = s.param_of(&p);
    assert!((s.point_at(uv) - p).norm() < 1e-9);
    // Above the surface is on the side of the natural normal (+z).
    let above = p + Vector3::z() * 0.1;
    assert!(s.implicit(&above) > 0.09 && s.implicit(&above) < 0.11);
    assert!(s.implicit(&(p - Vector3::z() * 0.1)) < 0.0);
    assert!(s.same_surface(&s.clone(), 1e-9));
    let moved = s.transformed(&Similarity3::new(Vector3::x(), Vector3::zeros(), 2.0));
    assert!(!moved.same_surface(&s, 1e-6));
    let q = moved.point_at(uv);
    assert!((q - (Point3::new(1.0, 0.0, 0.0) + p.coords * 2.0)).norm() < 1e-9);
}

#[test]
fn moving_a_nurbs_solid_keeps_it_valid() {
    let s = warped_box(0.5);
    let xf = Similarity3::new(
        Vector3::new(3.0, -1.0, 2.0),
        Vector3::new(0.3, 0.2, 0.1),
        2.0,
    );
    let moved = RustKernel.transform(&s, &xf).unwrap().solid;
    assert!(RustKernel.check(&moved).is_empty());
    close(volume(&moved), 1.125 * 8.0, 1e-3);
}

#[test]
fn boxes_cut_from_a_nurbs_solid() {
    let s = warped_box(0.5);
    // A box through the middle, below the twisted top.
    let tool = RustKernel
        .primitive(
            &Primitive::Box {
                frame: Frame3 {
                    origin: Point3::new(0.25, 0.25, -1.0),
                    ..Frame3::world()
                },
                size: Vector3::new(0.5, 0.5, 1.5),
            },
            TOL,
        )
        .unwrap()
        .solid;
    let out = RustKernel
        .boolean(BooleanOp::Subtract, &s, &[tool], TOL)
        .unwrap()
        .solid;
    assert!(
        RustKernel.check(&out).is_empty(),
        "{:?}",
        RustKernel.check(&out)
    );
    close(volume(&out), 1.125 - 0.25 * 0.5, 2e-3);
}

#[test]
fn a_cylinder_drilled_through_a_twisted_top() {
    let s = warped_box(0.5);
    let r = 0.2;
    let tool = RustKernel
        .primitive(
            &Primitive::Cylinder {
                frame: Frame3 {
                    origin: Point3::new(0.5, 0.5, -1.0),
                    ..Frame3::world()
                },
                radius: r,
                height: 4.0,
            },
            TOL,
        )
        .unwrap()
        .solid;
    let out = RustKernel
        .boolean(BooleanOp::Subtract, &s, std::slice::from_ref(&tool), TOL)
        .unwrap()
        .solid;
    assert!(
        RustKernel.check(&out).is_empty(),
        "{:?}",
        RustKernel.check(&out)
    );
    // The height over the disc averages 1 + 0.5·E[xy] = 1 + 0.5·0.25.
    let hole = PI * r * r * 1.125;
    close(volume(&out), 1.125 - hole, 5e-3);
    let plug = RustKernel
        .boolean(BooleanOp::Intersect, &s, &[tool], TOL)
        .unwrap()
        .solid;
    close(volume(&plug), hole, 5e-3);
}
