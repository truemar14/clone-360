//! Primitive solids: topology, validity, tessellation and mass properties.

use std::f64::consts::PI;

use c360_core_math::{Frame3, Point3, Similarity3, Tolerance, Vector3};
use c360_kernel::{ModelingKernel, Primitive, RustKernel, ShapeHistory, Solid, TessellationParams};
use c360_topology::EulerCounts;

fn tilted() -> Frame3 {
    Frame3::new(
        Point3::new(10.0, -5.0, 3.0),
        Vector3::new(0.3, -0.2, 1.0),
        Vector3::new(1.0, 0.4, 0.0),
    )
    .unwrap()
}

fn build(p: Primitive) -> (Solid, ShapeHistory) {
    let out = RustKernel
        .primitive(&p, Tolerance::DEFAULT)
        .unwrap_or_else(|e| panic!("{p:?}: {e}"));
    (out.solid, out.history)
}

fn assert_valid(s: &Solid) {
    assert_eq!(RustKernel.check(s), vec![]);
}

fn assert_watertight(s: &Solid) {
    for params in [
        TessellationParams::default(),
        TessellationParams::for_solid(s),
        TessellationParams {
            chord_tolerance: 0.5,
            angle_tolerance: 1.0,
        },
    ] {
        let mesh = RustKernel.tessellate(s, &params).unwrap();
        assert!(mesh.triangle_count() > 0);
        assert!(mesh.is_watertight(), "mesh not watertight with {params:?}");
        assert_eq!(mesh.faces.len(), s.face_count());
        assert_eq!(mesh.edges.len(), s.edge_count());
        for f in &mesh.faces {
            assert_eq!(f.positions.len(), f.normals.len());
            for n in &f.normals {
                assert!((n.norm() - 1.0).abs() < 1e-9);
            }
        }
    }
}

fn rel_close(got: f64, want: f64, rel: f64) {
    assert!(
        (got - want).abs() <= rel * want.abs(),
        "got {got}, want {want} (rel {rel})"
    );
}

#[test]
fn box_has_cube_topology_and_exact_mass() {
    let (s, history) = build(Primitive::Box {
        frame: tilted(),
        size: Vector3::new(2.0, 3.0, 4.0),
    });
    let c = EulerCounts::of(&s);
    assert_eq!((c.vertices, c.edges, c.faces), (8, 12, 6));
    assert_eq!(c.genus(), 0);
    assert_valid(&s);
    assert_watertight(&s);
    let m = RustKernel.mass_properties(&s, Tolerance::DEFAULT).unwrap();
    rel_close(m.volume, 24.0, 1e-12);
    rel_close(m.area, 2.0 * (6.0 + 8.0 + 12.0), 1e-12);
    let f = tilted();
    let center = f.to_world(&Point3::new(1.0, 1.5, 2.0));
    assert!((m.centroid - center).norm() < 1e-9);
    // Principal moments of a 2×3×4 box: m(b²+c²)/12 etc.
    let pm = m.principal_moments();
    let want = [
        24.0 * (9.0 + 16.0) / 12.0,
        24.0 * (4.0 + 16.0) / 12.0,
        24.0 * (4.0 + 9.0) / 12.0,
    ];
    let mut want = want.to_vec();
    want.sort_by(f64::total_cmp);
    for k in 0..3 {
        rel_close(pm[k], want[k], 1e-9);
    }
    let roles: Vec<_> = history.generated.iter().map(|(o, _)| *o).collect();
    assert_eq!(roles.len(), 6);
}

#[test]
fn cylinder() {
    let (s, _) = build(Primitive::Cylinder {
        frame: tilted(),
        radius: 2.0,
        height: 5.0,
    });
    let c = EulerCounts::of(&s);
    assert_eq!((c.vertices, c.edges, c.faces), (2, 3, 3));
    assert_valid(&s);
    assert_watertight(&s);
    let m = RustKernel.mass_properties(&s, Tolerance::DEFAULT).unwrap();
    rel_close(m.volume, PI * 4.0 * 5.0, 1e-4);
    rel_close(m.area, 2.0 * PI * 4.0 + 2.0 * PI * 2.0 * 5.0, 1e-4);
    let center = tilted().to_world(&Point3::new(0.0, 0.0, 2.5));
    assert!((m.centroid - center).norm() < 1e-6);
}

#[test]
fn cone_and_frustum() {
    for (r1, r2) in [(3.0, 0.0), (0.0, 2.0), (3.0, 1.0), (1.0, 3.0)] {
        let (s, _) = build(Primitive::Cone {
            frame: tilted(),
            bottom_radius: r1,
            top_radius: r2,
            height: 4.0,
        });
        let caps = [r1, r2].iter().filter(|r| **r > 0.0).count();
        let c = EulerCounts::of(&s);
        assert_eq!((c.vertices, c.edges, c.faces), (2, 1 + caps, 1 + caps));
        assert_valid(&s);
        assert_watertight(&s);
        let m = RustKernel.mass_properties(&s, Tolerance::DEFAULT).unwrap();
        rel_close(
            m.volume,
            PI * 4.0 / 3.0 * (r1 * r1 + r1 * r2 + r2 * r2),
            1e-4,
        );
    }
}

#[test]
fn sphere() {
    let (s, _) = build(Primitive::Sphere {
        frame: tilted(),
        radius: 3.0,
    });
    let c = EulerCounts::of(&s);
    assert_eq!((c.vertices, c.edges, c.faces), (2, 1, 1));
    assert_valid(&s);
    assert_watertight(&s);
    let m = RustKernel.mass_properties(&s, Tolerance::DEFAULT).unwrap();
    rel_close(m.volume, 4.0 / 3.0 * PI * 27.0, 1e-4);
    rel_close(m.area, 4.0 * PI * 9.0, 1e-4);
    let off = (m.centroid - tilted().origin).norm();
    assert!(off < 1e-4, "centroid off by {off}");
    let i = 0.4 * m.volume * 9.0;
    for k in 0..3 {
        rel_close(m.principal_moments()[k], i, 1e-3);
    }
}

#[test]
fn torus_has_genus_one() {
    let (s, _) = build(Primitive::Torus {
        frame: tilted(),
        major_radius: 5.0,
        minor_radius: 1.5,
    });
    let c = EulerCounts::of(&s);
    assert_eq!((c.vertices, c.edges, c.faces), (1, 2, 1));
    assert_eq!(c.genus(), 1);
    assert_valid(&s);
    assert_watertight(&s);
    let m = RustKernel.mass_properties(&s, Tolerance::DEFAULT).unwrap();
    rel_close(m.volume, 2.0 * PI * PI * 5.0 * 1.5 * 1.5, 1e-4);
    rel_close(m.area, 4.0 * PI * PI * 5.0 * 1.5, 1e-4);
}

#[test]
fn invalid_primitives_are_rejected() {
    let f = Frame3::world();
    for p in [
        Primitive::Box {
            frame: f,
            size: Vector3::new(1.0, 0.0, 1.0),
        },
        Primitive::Cylinder {
            frame: f,
            radius: -1.0,
            height: 1.0,
        },
        Primitive::Cone {
            frame: f,
            bottom_radius: 0.0,
            top_radius: 0.0,
            height: 1.0,
        },
        Primitive::Sphere {
            frame: f,
            radius: f64::NAN,
        },
        Primitive::Torus {
            frame: f,
            major_radius: 1.0,
            minor_radius: 2.0,
        },
    ] {
        assert!(
            RustKernel.primitive(&p, Tolerance::DEFAULT).is_err(),
            "{p:?}"
        );
    }
}

#[test]
fn transform_moves_and_scales_with_stable_ids() {
    let (s, _) = build(Primitive::Cylinder {
        frame: Frame3::world(),
        radius: 1.0,
        height: 2.0,
    });
    let xf = Similarity3::new(
        Vector3::new(3.0, 0.0, -1.0),
        Vector3::new(0.0, 0.5, 0.0),
        2.0,
    );
    let out = RustKernel.transform(&s, &xf).unwrap();
    assert_valid(&out.solid);
    assert_watertight(&out.solid);
    let ids_before: Vec<_> = s.faces().map(|(id, _)| id).collect();
    let ids_after: Vec<_> = out.solid.faces().map(|(id, _)| id).collect();
    assert_eq!(ids_before, ids_after);
    assert_eq!(out.history.modified.len(), 3 + 3 + 2);
    let v0 = RustKernel
        .mass_properties(&s, Tolerance::DEFAULT)
        .unwrap()
        .volume;
    let v1 = RustKernel
        .mass_properties(&out.solid, Tolerance::DEFAULT)
        .unwrap()
        .volume;
    rel_close(v1, 8.0 * v0, 1e-9);
}

#[test]
fn bounding_boxes_cover_curved_faces() {
    let f = tilted();
    let (sphere, _) = build(Primitive::Sphere {
        frame: f,
        radius: 2.0,
    });
    let b = sphere.bounding_box();
    assert!(
        (b.min - (f.origin - Vector3::repeat(2.0))).norm() < 1e-9,
        "{b:?}"
    );
    assert!(
        (b.max - (f.origin + Vector3::repeat(2.0))).norm() < 1e-9,
        "{b:?}"
    );

    let (torus, _) = build(Primitive::Torus {
        frame: Frame3::world(),
        major_radius: 3.0,
        minor_radius: 1.0,
    });
    let b = torus.bounding_box();
    assert!(
        (b.min - Point3::new(-4.0, -4.0, -1.0)).norm() < 1e-9,
        "{b:?}"
    );
    assert!((b.max - Point3::new(4.0, 4.0, 1.0)).norm() < 1e-9, "{b:?}");

    // For any primitive, a fine mesh lies inside the box and nearly fills it.
    for p in [
        Primitive::Cylinder {
            frame: f,
            radius: 1.5,
            height: 2.0,
        },
        Primitive::Cone {
            frame: f,
            bottom_radius: 2.0,
            top_radius: 0.5,
            height: 3.0,
        },
        Primitive::Torus {
            frame: f,
            major_radius: 3.0,
            minor_radius: 1.0,
        },
    ] {
        let (s, _) = build(p);
        let b = s.bounding_box();
        let mesh = RustKernel
            .tessellate(
                &s,
                &TessellationParams {
                    chord_tolerance: 1e-4,
                    angle_tolerance: 0.05,
                },
            )
            .unwrap();
        let (points, _) = mesh.welded();
        let dense = c360_core_math::Aabb3::from_points(&points);
        assert!(b.expanded(1e-9).contains(&dense.min) && b.expanded(1e-9).contains(&dense.max));
        assert!(
            (b.min - dense.min).norm() < 1e-3,
            "{p:?}: {b:?} vs {dense:?}"
        );
        assert!(
            (b.max - dense.max).norm() < 1e-3,
            "{p:?}: {b:?} vs {dense:?}"
        );
    }
}

#[test]
fn scaling_scales_tolerances() {
    let (mut s, _) = build(Primitive::Sphere {
        frame: Frame3::world(),
        radius: 1.0,
    });
    let (v, _) = s.vertices().next().unwrap();
    let (e, _) = s.edges().next().unwrap();
    let (f, _) = s.faces().next().unwrap();
    s.vertex_mut(v).tolerance = 0.01;
    s.edge_mut(e).tolerance = 0.02;
    s.face_mut(f).tolerance = 0.03;
    let out = RustKernel
        .transform(
            &s,
            &Similarity3::new(Vector3::zeros(), Vector3::zeros(), 1000.0),
        )
        .unwrap();
    assert_valid(&out.solid);
    rel_close(out.solid.vertex(v).tolerance, 10.0, 1e-12);
    rel_close(out.solid.edge(e).tolerance, 20.0, 1e-12);
    rel_close(out.solid.face(f).tolerance, 30.0, 1e-12);
}
