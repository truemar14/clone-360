//! Solids bounded by NURBS faces: tessellation, mass properties, transforms and booleans.

use std::collections::HashMap;
use std::f64::consts::PI;

use c360_core_math::{Frame3, Point3, Similarity3, Tolerance, Vector3};
use c360_geometry::{KnotVector, NurbsSurface};
use c360_kernel::{BooleanOp, ModelingKernel, Primitive, RustKernel, Solid, TessellationParams};
use c360_topology::geom::FaceSurface;
use c360_topology::{CoedgeSpec, EdgeId, VertexId};

const TOL: Tolerance = Tolerance::DEFAULT;

/// The hexahedron `0 ≤ x, y ≤ 1`, `0 ≤ z ≤ 1 + lift·x·y`, every face a bilinear NURBS
/// patch (the top one twisted when `lift ≠ 0`), with no p-curves (they come from
/// projection).
fn warped_box(lift: f64) -> Solid {
    warped_box_with(lift, |p| p)
}

/// [`warped_box`] with each face's patch passed through `patch` first.
fn warped_box_with(lift: f64, patch: impl Fn(NurbsSurface) -> NurbsSurface) -> Solid {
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
        let surface = patch(NurbsSurface::bilinear(a, b, d, c));
        s.add_face(shell, FaceSurface::nurbs(surface), true, &[lp])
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

/// The same bilinear patch with its parameters running over `[0, 10]` (no knot is
/// near a multiple of 2π, so wrapping `u` would be caught).
fn wide(s: NurbsSurface) -> NurbsSurface {
    let k = KnotVector::new(1, vec![0.0, 0.0, 10.0, 10.0]).unwrap();
    NurbsSurface::new(
        k.clone(),
        k,
        s.control_points().to_vec(),
        s.weights().to_vec(),
    )
    .unwrap()
}

#[test]
fn nurbs_parameters_are_not_wrapped_like_angles() {
    let s = warped_box_with(0.5, wide);
    let tool = RustKernel
        .primitive(
            &Primitive::Cylinder {
                frame: Frame3 {
                    origin: Point3::new(0.7, 0.6, -1.0),
                    ..Frame3::world()
                },
                radius: 0.2,
                height: 4.0,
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
    // Mean height over the disc: 1 + 0.5·(0.7·0.6).
    close(volume(&out), 1.125 - PI * 0.04 * (1.0 + 0.5 * 0.42), 5e-3);
}

#[test]
fn flat_nurbs_faces_coincide_with_planes() {
    // Boxes overlapping the flat NURBS box, sharing its side planes or its bottom.
    // (Stacking one exactly on another, so every side pair only touches along an edge,
    // still fails to split; see the PR notes.)
    let cases = [
        ([0.0, 0.0, -1.0], [1.0, 1.0, 1.5], 2.0),
        ([0.25, 0.25, -1.0], [0.5, 0.5, 1.0], 1.25),
        ([-0.5, -0.5, -1.0], [2.0, 2.0, 1.5], 6.5),
    ];
    for (origin, size, want) in cases {
        let tool = RustKernel
            .primitive(
                &Primitive::Box {
                    frame: Frame3 {
                        origin: Point3::from(origin),
                        ..Frame3::world()
                    },
                    size: Vector3::from(size),
                },
                TOL,
            )
            .unwrap()
            .solid;
        let out = RustKernel
            .boolean(BooleanOp::Union, &warped_box(0.0), &[tool], TOL)
            .unwrap()
            .solid;
        assert!(
            RustKernel.check(&out).is_empty(),
            "{:?}",
            RustKernel.check(&out)
        );
        close(volume(&out), want, 1e-3);
    }
}

#[test]
fn a_dome_without_p_curves_is_inside_the_bounding_box() {
    // Top face: a biquadratic patch over the unit square at z = 1 with its middle
    // control point raised to z = 2, so it peaks at z = 1.25 inside straight edges.
    let dome = |s: NurbsSurface| {
        let p = s.control_points();
        if p.iter().any(|q| q.z < 0.5) || p.iter().map(|q| q.x).sum::<f64>() == 0.0 {
            return s;
        }
        let k = KnotVector::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let mut pts = Vec::new();
        for i in 0..3 {
            for j in 0..3 {
                let (x, y) = (i as f64 / 2.0, j as f64 / 2.0);
                let z = if i == 1 && j == 1 { 2.0 } else { 1.0 };
                pts.push(Point3::new(x, y, z));
            }
        }
        NurbsSurface::bspline(k.clone(), k, pts).unwrap()
    };
    let s = warped_box_with(0.0, dome);
    assert!(
        RustKernel.check(&s).is_empty(),
        "{:?}",
        RustKernel.check(&s)
    );
    assert!(
        s.bounding_box().max.z >= 1.25 - 1e-9,
        "{:?}",
        s.bounding_box()
    );
    close(volume(&s), 1.0 + 1.0 / 9.0, 2e-3);
}
