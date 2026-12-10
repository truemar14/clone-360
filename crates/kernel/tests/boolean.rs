//! Booleans of solids bounded by planes.

use c360_core_math::{Frame3, Point2, Point3, Tolerance, Vector3};
use c360_kernel::{
    BooleanOp, EntityRef, Extent, InputRef, KernelError, KernelWarning, ModelingKernel, OpOutput,
    Primitive, Profile, RustKernel, Solid, TessellationParams,
};
use c360_topology::EulerCounts;

const TOL: Tolerance = Tolerance::DEFAULT;

fn cuboid(min: [f64; 3], max: [f64; 3]) -> Solid {
    boxed(
        Frame3 {
            origin: Point3::from(min),
            ..Frame3::world()
        },
        Vector3::from(max) - Vector3::from(min),
    )
}

fn boxed(frame: Frame3, size: Vector3) -> Solid {
    RustKernel
        .primitive(&Primitive::Box { frame, size }, TOL)
        .unwrap()
        .solid
}

fn run(op: BooleanOp, a: &Solid, tools: &[Solid]) -> OpOutput {
    RustKernel
        .boolean(op, a, tools, TOL)
        .unwrap_or_else(|e| panic!("{op:?}: {e}"))
}

fn volume(s: &Solid) -> f64 {
    RustKernel.mass_properties(s, TOL).unwrap().volume
}

/// Valid, watertight and with the expected volume.
fn assert_solid(s: &Solid, want: f64) {
    assert_eq!(RustKernel.check(s), vec![]);
    let mesh = RustKernel
        .tessellate(s, &TessellationParams::default())
        .unwrap();
    assert!(mesh.is_watertight());
    let v = volume(s);
    assert!(
        (v - want).abs() < 1e-9 * want.max(1.0),
        "volume {v}, want {want}"
    );
}

fn counts(s: &Solid) -> (usize, usize, usize) {
    (s.vertex_count(), s.edge_count(), s.face_count())
}

#[test]
fn union_of_overlapping_boxes() {
    let a = cuboid([0.0; 3], [2.0; 3]);
    let b = cuboid([1.0; 3], [3.0; 3]);
    let out = run(BooleanOp::Union, &a, &[b]);
    assert_solid(&out.solid, 15.0);
    let e = EulerCounts::of(&out.solid);
    assert!(e.is_consistent());
    assert_eq!(e.genus(), 0);
    // Each cube loses a corner: 3 faces become L-shapes, 3 faces stay square.
    assert_eq!(counts(&out.solid), (20, 30, 12));
}

#[test]
fn subtract_and_intersect_overlapping_boxes() {
    let a = cuboid([0.0; 3], [2.0; 3]);
    let b = cuboid([1.0; 3], [3.0; 3]);
    let cut = run(BooleanOp::Subtract, &a, std::slice::from_ref(&b));
    assert_solid(&cut.solid, 7.0);
    assert_eq!(counts(&cut.solid), (14, 21, 9));
    let common = run(BooleanOp::Intersect, &a, &[b]);
    assert_solid(&common.solid, 1.0);
    assert_eq!(counts(&common.solid), (8, 12, 6));
}

#[test]
fn coplanar_faces_merge() {
    // B shares A's front, back, top and bottom planes.
    let a = cuboid([0.0; 3], [2.0; 3]);
    let b = cuboid([1.0, 0.0, 0.0], [3.0, 2.0, 2.0]);
    let union = run(BooleanOp::Union, &a, std::slice::from_ref(&b));
    assert_solid(&union.solid, 12.0);
    assert_eq!(counts(&union.solid), (8, 12, 6));
    let cut = run(BooleanOp::Subtract, &a, std::slice::from_ref(&b));
    assert_solid(&cut.solid, 4.0);
    assert_eq!(counts(&cut.solid), (8, 12, 6));
    let common = run(BooleanOp::Intersect, &a, &[b]);
    assert_solid(&common.solid, 4.0);
    assert_eq!(counts(&common.solid), (8, 12, 6));
}

#[test]
fn touching_boxes_glue_together() {
    let a = cuboid([0.0; 3], [1.0; 3]);
    let b = cuboid([1.0, 0.0, 0.0], [2.0, 1.0, 1.0]);
    let union = run(BooleanOp::Union, &a, std::slice::from_ref(&b));
    assert_solid(&union.solid, 2.0);
    assert_eq!(counts(&union.solid), (8, 12, 6));
    // Removing a box that only touches leaves A as it was.
    let cut = run(BooleanOp::Subtract, &a, &[b]);
    assert_solid(&cut.solid, 1.0);
    assert_eq!(counts(&cut.solid), (8, 12, 6));
}

#[test]
fn through_hole_has_genus_one() {
    let plate = cuboid([0.0, 0.0, 0.0], [4.0, 4.0, 1.0]);
    let punch = cuboid([1.0, 1.0, -1.0], [3.0, 3.0, 2.0]);
    let out = run(BooleanOp::Subtract, &plate, &[punch]);
    assert_solid(&out.solid, 12.0);
    assert_eq!(EulerCounts::of(&out.solid).genus(), 1);
    assert_eq!(counts(&out.solid), (16, 24, 10));
}

#[test]
fn blind_pocket_and_inner_void() {
    let block = cuboid([0.0; 3], [4.0; 3]);
    let pocket = cuboid([1.0, 1.0, 2.0], [3.0, 3.0, 5.0]);
    let out = run(BooleanOp::Subtract, &block, &[pocket]);
    assert_solid(&out.solid, 64.0 - 8.0);
    assert_eq!(EulerCounts::of(&out.solid).genus(), 0);

    let cavity = cuboid([1.0; 3], [3.0; 3]);
    let out = run(BooleanOp::Subtract, &block, &[cavity]);
    assert_solid(&out.solid, 64.0 - 8.0);
    assert_eq!(out.solid.shell_count(), 2);
    assert_eq!(out.solid.lumps().count(), 1);
}

#[test]
fn disjoint_operands() {
    let a = cuboid([0.0; 3], [1.0; 3]);
    let b = cuboid([2.0; 3], [3.0; 3]);
    let union = run(BooleanOp::Union, &a, std::slice::from_ref(&b));
    assert_solid(&union.solid, 2.0);
    assert_eq!(union.solid.lumps().count(), 2);
    let cut = run(BooleanOp::Subtract, &a, std::slice::from_ref(&b));
    assert_solid(&cut.solid, 1.0);
    let common = run(BooleanOp::Intersect, &a, &[b]);
    assert_eq!(common.solid.face_count(), 0);
    assert!(matches!(common.warnings[..], [KernelWarning::Note(_)]));
}

#[test]
fn tilted_tool_obeys_inclusion_exclusion() {
    let a = cuboid([0.0; 3], [3.0; 3]);
    let frame = Frame3::new(
        Point3::new(1.5, -0.5, 1.0),
        Vector3::new(0.3, 0.2, 1.0),
        Vector3::new(1.0, 0.5, 0.1),
    )
    .unwrap();
    let b = boxed(frame, Vector3::new(2.0, 2.5, 1.5));
    let (va, vb) = (27.0, 2.0 * 2.5 * 1.5);
    let union = run(BooleanOp::Union, &a, std::slice::from_ref(&b)).solid;
    let cut = run(BooleanOp::Subtract, &a, std::slice::from_ref(&b)).solid;
    let common = run(BooleanOp::Intersect, &a, &[b]).solid;
    for s in [&union, &cut, &common] {
        assert_eq!(RustKernel.check(s), vec![]);
        assert!(
            RustKernel
                .tessellate(s, &TessellationParams::default())
                .unwrap()
                .is_watertight()
        );
    }
    let (vu, vc, vi) = (volume(&union), volume(&cut), volume(&common));
    assert!(vi > 0.1 && vi < vb, "intersection volume {vi}");
    assert!((vc + vi - va).abs() < 1e-9, "{vc} + {vi} != {va}");
    assert!(
        (vu + vi - va - vb).abs() < 1e-9,
        "{vu} + {vi} != {va} + {vb}"
    );
}

#[test]
fn several_tools_and_non_convex_faces() {
    // An L-shaped prism minus two boxes, then joined with a third.
    let plane = Frame3::world();
    let l_shape = Profile::polygon(
        plane,
        &[
            Point2::new(0.0, 0.0),
            Point2::new(4.0, 0.0),
            Point2::new(4.0, 1.0),
            Point2::new(1.0, 1.0),
            Point2::new(1.0, 4.0),
            Point2::new(0.0, 4.0),
        ],
    );
    let extent = Extent::Distance {
        dir: plane.z,
        distance: 2.0,
    };
    let l = RustKernel.extrude(&l_shape, &extent, TOL).unwrap().solid;
    let notch1 = cuboid([3.0, -1.0, 1.0], [5.0, 2.0, 3.0]);
    let notch2 = cuboid([-1.0, 3.0, -1.0], [2.0, 5.0, 1.0]);
    let cut = run(BooleanOp::Subtract, &l, &[notch1, notch2]);
    assert_solid(&cut.solid, 7.0 * 2.0 - 1.0 - 1.0);
    let joined = run(
        BooleanOp::Union,
        &cut.solid,
        &[cuboid([0.5, 0.5, 0.0], [3.0, 3.0, 0.5])],
    );
    // The new box overlaps the L in [0.5,1]×[0.5,3] ∪ [1,3]×[0.5,1] at height 0.5.
    let overlap = (0.5 * 2.5 + 2.0 * 0.5) * 0.5;
    assert_solid(&joined.solid, 12.0 + 2.5 * 2.5 * 0.5 - overlap);
}

#[test]
fn history_tracks_faces_and_new_edges() {
    let a = cuboid([0.0; 3], [2.0; 3]);
    let b = cuboid([1.0; 3], [3.0; 3]);
    let out = run(BooleanOp::Union, &a, std::slice::from_ref(&b));
    let h = &out.history;
    // Every result face comes from exactly one input face here.
    for (f, _) in out.solid.faces() {
        let n = h
            .modified
            .iter()
            .filter(|(_, e)| *e == EntityRef::Face(f))
            .count();
        assert_eq!(n, 1, "{f:?}");
    }
    // The 6 edges where the cubes cross are new, each from one face of each cube.
    let generated: std::collections::HashSet<_> = h
        .generated
        .iter()
        .filter(|(_, e)| matches!(e, EntityRef::Edge(_)))
        .map(|(_, e)| *e)
        .collect();
    assert_eq!(generated.len(), 6);
    // A's corner vertex inside B is gone.
    let corner = a
        .vertices()
        .find(|(_, v)| v.point == Point3::new(2.0, 2.0, 2.0))
        .unwrap()
        .0;
    assert!(h.deleted.contains(&InputRef {
        operand: 0,
        entity: EntityRef::Vertex(corner),
    }));
}

#[test]
fn curved_operands_are_unsupported() {
    let a = cuboid([0.0; 3], [2.0; 3]);
    let c = RustKernel
        .primitive(
            &Primitive::Cylinder {
                frame: Frame3::world(),
                radius: 1.0,
                height: 3.0,
            },
            TOL,
        )
        .unwrap()
        .solid;
    assert!(matches!(
        RustKernel.boolean(BooleanOp::Union, &a, &[c], TOL),
        Err(KernelError::Unsupported(_))
    ));
    assert!(matches!(
        RustKernel.boolean(BooleanOp::Union, &a, &[], TOL),
        Err(KernelError::InvalidInput(_))
    ));
}

/// A small deterministic generator, so failures reproduce.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn grid(&mut self, n: f64) -> f64 {
        (self.next() * n).floor()
    }
}

#[test]
fn random_boxes_obey_inclusion_exclusion() {
    let mut rng = Lcg(7);
    for case in 0..200 {
        // Half the cases sit on an integer grid, so faces are often coplanar; the rest are
        // rotated arbitrarily.
        let a = cuboid(
            [rng.grid(2.0), rng.grid(2.0), rng.grid(2.0)],
            [
                3.0 + rng.grid(2.0),
                3.0 + rng.grid(2.0),
                3.0 + rng.grid(2.0),
            ],
        );
        let va = volume(&a);
        let (b, vb) = if case % 2 == 0 {
            let lo = [rng.grid(4.0), rng.grid(4.0), rng.grid(4.0)];
            let size = [
                1.0 + rng.grid(3.0),
                1.0 + rng.grid(3.0),
                1.0 + rng.grid(3.0),
            ];
            let hi = [lo[0] + size[0], lo[1] + size[1], lo[2] + size[2]];
            (cuboid(lo, hi), size.iter().product::<f64>())
        } else {
            let frame = Frame3::new(
                Point3::new(4.0 * rng.next(), 4.0 * rng.next(), 4.0 * rng.next()),
                Vector3::new(rng.next() - 0.5, rng.next() - 0.5, rng.next() - 0.5),
                Vector3::new(rng.next() - 0.5, rng.next() - 0.5, rng.next() - 0.5),
            )
            .unwrap();
            let size = Vector3::new(
                0.5 + 2.0 * rng.next(),
                0.5 + 2.0 * rng.next(),
                0.5 + 2.0 * rng.next(),
            );
            (boxed(frame, size), size.x * size.y * size.z)
        };
        let mut v = [f64::NAN; 3];
        for (k, op) in [BooleanOp::Union, BooleanOp::Subtract, BooleanOp::Intersect]
            .into_iter()
            .enumerate()
        {
            let out = match RustKernel.boolean(op, &a, std::slice::from_ref(&b), TOL) {
                Ok(out) => out,
                // Boxes touching along an edge have no manifold union; that union is the
                // only result allowed to fail.
                Err(KernelError::Failed { reason, .. })
                    if op == BooleanOp::Union && reason.contains("non-manifold") =>
                {
                    continue;
                }
                Err(e) => panic!("case {case} {op:?}: {e}"),
            };
            assert!(
                out.solid.face_count() == 0
                    || RustKernel
                        .tessellate(&out.solid, &TessellationParams::default())
                        .unwrap()
                        .is_watertight(),
                "case {case} {op:?}"
            );
            v[k] = volume(&out.solid);
        }
        let [vu, vc, vi] = v;
        assert!(
            (vc + vi - va).abs() < 1e-9,
            "case {case}: {vc} + {vi} != {va}"
        );
        if vu.is_nan() {
            assert!(
                vi.abs() < 1e-12,
                "case {case}: union failed but the boxes overlap"
            );
        } else {
            assert!(
                (vu + vi - va - vb).abs() < 1e-9,
                "case {case}: {vu} + {vi} != {va} + {vb}"
            );
        }
    }
}

#[test]
fn chained_random_cuts_conserve_volume() {
    let mut rng = Lcg(42);
    for chain in 0..12 {
        let mut x = cuboid([0.0; 3], [4.0; 3]);
        for step in 0..6 {
            let frame = Frame3::new(
                Point3::new(4.0 * rng.next(), 4.0 * rng.next(), 4.0 * rng.next()),
                Vector3::new(rng.next() - 0.5, rng.next() - 0.5, rng.next() - 0.5),
                Vector3::new(rng.next() - 0.5, rng.next() - 0.5, rng.next() - 0.5),
            )
            .unwrap();
            let size = Vector3::new(
                0.5 + 2.0 * rng.next(),
                0.5 + 2.0 * rng.next(),
                0.5 + 2.0 * rng.next(),
            );
            let tool = boxed(frame, size);
            let vx = volume(&x);
            let ctx = |op| format!("chain {chain} step {step} {op:?}");
            let cut = RustKernel
                .boolean(BooleanOp::Subtract, &x, std::slice::from_ref(&tool), TOL)
                .unwrap_or_else(|e| panic!("{}: {e}", ctx(BooleanOp::Subtract)));
            let common = RustKernel
                .boolean(BooleanOp::Intersect, &x, &[tool], TOL)
                .unwrap_or_else(|e| panic!("{}: {e}", ctx(BooleanOp::Intersect)));
            let (vc, vi) = (volume(&cut.solid), volume(&common.solid));
            assert!(
                (vc + vi - vx).abs() < 1e-8,
                "{}: {vc} + {vi} != {vx}",
                ctx(BooleanOp::Subtract)
            );
            x = cut.solid;
        }
    }
}
