//! Fillet, chamfer, shell and draft.

use std::f64::consts::{FRAC_PI_4, PI, TAU};

use c360_core_math::{Frame3, Point2, Point3, Tolerance, UnitVector3, Vector2, Vector3};
use c360_geometry::Circle2;
use c360_kernel::{
    BooleanOp, ChamferSpec, DraftSpec, Extent, FilletRadius, ModelingKernel, OpOutput, Origin,
    Primitive, Profile, ProfileCurve, ProfileSegment, Region, RustKernel, SourceTag,
    TessellationParams,
};
use c360_topology::geom::FaceSurface;
use c360_topology::{EdgeId, EntityRef, EulerCounts, FaceId, Solid};

const TOL: Tolerance = Tolerance::DEFAULT;

fn cube(size: f64) -> Solid {
    RustKernel
        .primitive(
            &Primitive::Box {
                frame: Frame3::world(),
                size: Vector3::new(size, size, size),
            },
            TOL,
        )
        .unwrap()
        .solid
}

fn cylinder(radius: f64, height: f64) -> Solid {
    RustKernel
        .primitive(
            &Primitive::Cylinder {
                frame: Frame3::world(),
                radius,
                height,
            },
            TOL,
        )
        .unwrap()
        .solid
}

fn extrude(profile: &Profile, h: f64) -> Solid {
    RustKernel
        .extrude(
            profile,
            &Extent::Distance {
                dir: UnitVector3::new_normalize(Vector3::z()),
                distance: h,
            },
            TOL,
        )
        .unwrap()
        .solid
}

/// The edge passing nearest `p` (by its midpoint).
fn edge_at(s: &Solid, p: [f64; 3]) -> EdgeId {
    let p = Point3::from(p);
    s.edges()
        .min_by(|(_, a), (_, b)| {
            let d = |e: &c360_topology::Edge| {
                e.curve
                    .curve()
                    .closest_point(&p, c360_core_math::Interval::new(e.t_start, e.t_end))
                    .distance
            };
            d(a).total_cmp(&d(b))
        })
        .unwrap()
        .0
}

/// The face whose surface passes through `p` with outward normal along `n`.
fn face_at(s: &Solid, p: [f64; 3], n: [f64; 3]) -> FaceId {
    let (p, n) = (Point3::from(p), Vector3::from(n));
    s.faces()
        .find(|(f, _)| {
            let surf = s.face_surface(*f).unwrap();
            surf.implicit(&p).abs() < 1e-6 && s.face_normal_near(*f, &p).unwrap().dot(&n) > 0.99
        })
        .unwrap()
        .0
}

/// Valid, watertight, and the volume matches.
fn assert_solid(s: &Solid, volume: f64) {
    assert_eq!(RustKernel.check(s), vec![]);
    assert!(EulerCounts::of(s).is_consistent());
    for params in [
        TessellationParams::default(),
        TessellationParams {
            chord_tolerance: 0.3,
            angle_tolerance: 0.8,
        },
    ] {
        let mesh = RustKernel.tessellate(s, &params).unwrap();
        assert!(mesh.is_watertight(), "not watertight with {params:?}");
    }
    let v = RustKernel.mass_properties(s, TOL).unwrap().volume;
    assert!(
        (v - volume).abs() <= 2e-4 * volume,
        "volume {v} != {volume}"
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
            FaceSurface::Torus(_) => "torus",
            FaceSurface::Nurbs(_) => "nurbs",
        })
        .collect();
    v.sort_unstable();
    v
}

fn fillet(s: &Solid, edges: &[EdgeId], r: f64) -> OpOutput {
    RustKernel
        .fillet(s, edges, &FilletRadius::Constant(r), TOL)
        .unwrap_or_else(|e| panic!("fillet: {e}"))
}

fn chamfer(s: &Solid, edges: &[EdgeId], d: f64) -> OpOutput {
    RustKernel
        .chamfer(s, edges, &ChamferSpec::EqualDistance(d), TOL)
        .unwrap_or_else(|e| panic!("chamfer: {e}"))
}

/// Cross-section area of a fillet of radius `r` on a right-angled edge.
fn sliver(r: f64) -> f64 {
    r * r * (1.0 - PI / 4.0)
}

#[test]
fn fillet_one_box_edge() {
    let b = cube(10.0);
    let e = edge_at(&b, [5.0, 0.0, 10.0]);
    let out = fillet(&b, &[e], 2.0);
    assert_solid(&out.solid, 1000.0 - 10.0 * sliver(2.0));
    assert_eq!(
        kinds(&out.solid),
        [
            "cylinder", "plane", "plane", "plane", "plane", "plane", "plane"
        ]
    );
    // The round is generated from the edge.
    let round = out
        .solid
        .faces()
        .find(|(f, _)| matches!(out.solid.face_surface(*f), Some(FaceSurface::Cylinder(_))))
        .unwrap()
        .0;
    let from = |e: EdgeId| {
        Origin::Input(c360_kernel::InputRef {
            operand: 0,
            entity: EntityRef::Edge(e),
        })
    };
    assert!(
        out.history
            .generated
            .contains(&(from(e), EntityRef::Face(round)))
    );
}

#[test]
fn chamfer_one_box_edge() {
    let b = cube(10.0);
    let e = edge_at(&b, [5.0, 0.0, 10.0]);
    let out = chamfer(&b, &[e], 2.0);
    assert_solid(&out.solid, 1000.0 - 10.0 * 2.0);
    assert_eq!(out.solid.face_count(), 7);
    let two = RustKernel
        .chamfer(&b, &[e], &ChamferSpec::TwoDistances(1.0, 3.0), TOL)
        .unwrap();
    assert_solid(&two.solid, 1000.0 - 10.0 * 1.5);
}

#[test]
fn fillet_three_edges_at_a_corner_ends_on_a_ball() {
    let b = cube(10.0);
    let es = [
        edge_at(&b, [5.0, 0.0, 10.0]),
        edge_at(&b, [0.0, 5.0, 10.0]),
        edge_at(&b, [0.0, 0.0, 5.0]),
    ];
    let r = 2.0;
    let out = fillet(&b, &es, r);
    let removed = 3.0 * (10.0 - r) * sliver(r) + (r * r * r - PI * r * r * r / 6.0);
    assert_solid(&out.solid, 1000.0 - removed);
    assert!(kinds(&out.solid).contains(&"sphere"));
}

#[test]
fn fillet_every_box_edge() {
    let l = 10.0;
    let r = 1.5;
    let b = cube(l);
    let all: Vec<EdgeId> = b.edges().map(|(e, _)| e).collect();
    let out = fillet(&b, &all, r);
    let a = l - 2.0 * r;
    let v = a * a * a + 6.0 * a * a * r + 3.0 * PI * r * r * a + 4.0 / 3.0 * PI * r * r * r;
    assert_solid(&out.solid, v);
    assert_eq!(out.solid.face_count(), 6 + 12 + 8);
}

#[test]
fn fillet_two_edges_at_a_corner_miters() {
    let b = cube(10.0);
    let es = [edge_at(&b, [5.0, 0.0, 0.0]), edge_at(&b, [0.0, 5.0, 0.0])];
    let out = fillet(&b, &es, 2.0);
    assert_eq!(RustKernel.check(&out.solid), vec![]);
    let v = RustKernel.mass_properties(&out.solid, TOL).unwrap().volume;
    // Each round alone removes 10·sliver; together they overlap a little at the corner.
    assert!(
        v > 1000.0 - 20.0 * sliver(2.0) && v < 1000.0 - 18.0 * sliver(2.0),
        "{v}"
    );
}

#[test]
fn chamfer_every_box_edge() {
    let b = cube(10.0);
    let all: Vec<EdgeId> = b.edges().map(|(e, _)| e).collect();
    let out = chamfer(&b, &all, 1.0);
    assert_eq!(RustKernel.check(&out.solid), vec![]);
    assert_eq!(out.solid.face_count(), 6 + 12);
    // 12 wedges of d²/2 along each edge, less the corner overlaps (each corner's three
    // wedges overlap by d³/3 in pairs... measured against a mesh-independent bound).
    let v = RustKernel.mass_properties(&out.solid, TOL).unwrap().volume;
    assert!(
        v < 1000.0 - 12.0 * 8.0 * 0.5 && v > 1000.0 - 12.0 * 10.0 * 0.5,
        "{v}"
    );
}

#[test]
fn fillet_cylinder_rim_is_a_torus() {
    let (rad, h, r) = (5.0, 8.0, 1.0);
    let c = cylinder(rad, h);
    let rim = edge_at(&c, [0.0, rad, h]);
    let out = fillet(&c, &[rim], r);
    // Pappus: the removed sliver revolves about the axis.
    let a = sliver(r);
    let centroid =
        (r * r * (rad - r / 2.0) - PI * r * r / 4.0 * (rad - r + 4.0 * r / (3.0 * PI))) / a;
    assert_solid(&out.solid, PI * rad * rad * h - TAU * centroid * a);
    assert!(kinds(&out.solid).contains(&"torus"));
}

#[test]
fn chamfer_cylinder_rim_is_a_cone() {
    let (rad, h, d) = (5.0, 8.0, 1.0);
    let c = cylinder(rad, h);
    let rim = edge_at(&c, [0.0, rad, h]);
    let out = chamfer(&c, &[rim], d);
    assert_solid(
        &out.solid,
        PI * rad * rad * h - TAU * (rad - d / 3.0) * d * d / 2.0,
    );
    assert!(kinds(&out.solid).contains(&"cone"));
}

#[test]
fn fillet_hole_rim() {
    let plane = Frame3::world();
    let p = Profile::rectangle(plane, Point2::new(-5.0, -5.0), Point2::new(5.0, 5.0))
        .with_circle_hole(Point2::new(0.0, 0.0), 2.0);
    let s = extrude(&p, 4.0);
    let rim = edge_at(&s, [0.0, 2.0, 4.0]);
    let r = 0.5;
    let out = fillet(&s, &[rim], r);
    let a = sliver(r);
    let centroid =
        (r * r * (2.0 + r / 2.0) - PI * r * r / 4.0 * (2.0 + r - 4.0 * r / (3.0 * PI))) / a;
    assert_solid(&out.solid, (100.0 - 4.0 * PI) * 4.0 - TAU * centroid * a);
}

#[test]
fn fillet_concave_edge_adds_material() {
    // An L-shaped bar.
    let p = Profile::polygon(
        Frame3::world(),
        &[
            Point2::new(0.0, 0.0),
            Point2::new(6.0, 0.0),
            Point2::new(6.0, 2.0),
            Point2::new(2.0, 2.0),
            Point2::new(2.0, 6.0),
            Point2::new(0.0, 6.0),
        ],
    );
    let s = extrude(&p, 5.0);
    let inner = edge_at(&s, [2.0, 2.0, 2.5]);
    let out = fillet(&s, &[inner], 1.0);
    assert_solid(&out.solid, 20.0 * 5.0 + 5.0 * sliver(1.0));
}

fn slot() -> Profile {
    let line = |a: (f64, f64), b: (f64, f64), t| ProfileCurve {
        segment: ProfileSegment::Line {
            start: Point2::new(a.0, a.1),
            end: Point2::new(b.0, b.1),
        },
        source: SourceTag(t),
    };
    let arc = |cx: f64, start: f64, t| ProfileCurve {
        segment: ProfileSegment::Arc {
            circle: Circle2 {
                center: Point2::new(cx, 0.0),
                radius: 2.0,
                x_axis: c360_core_math::UnitVector2::new_unchecked(Vector2::x()),
            },
            start_angle: start,
            sweep: PI,
        },
        source: SourceTag(t),
    };
    Profile {
        plane: Frame3::world(),
        regions: vec![Region {
            outer: vec![
                line((0.0, -2.0), (6.0, -2.0), 0),
                arc(6.0, -PI / 2.0, 1),
                line((6.0, 2.0), (0.0, 2.0), 2),
                arc(0.0, PI / 2.0, 3),
            ],
            holes: Vec::new(),
        }],
    }
}

#[test]
fn fillet_grows_along_a_tangent_chain() {
    let s = extrude(&slot(), 3.0);
    let one = edge_at(&s, [3.0, -2.0, 3.0]);
    let r = 0.5;
    let out = fillet(&s, &[one], r);
    let a = sliver(r);
    let centroid =
        (r * r * (2.0 - r / 2.0) - PI * r * r / 4.0 * (2.0 - r + 4.0 * r / (3.0 * PI))) / a;
    let full = (12.0 * 2.0 * 2.0 + PI * 4.0) * 3.0 * 0.0 + (24.0 + 4.0 * PI) * 3.0;
    assert_solid(&out.solid, full - 12.0 * a - TAU * centroid * a);
    let k = kinds(&out.solid);
    assert_eq!(k.iter().filter(|x| **x == "torus").count(), 2);
}

#[test]
fn chamfer_grows_along_a_tangent_chain() {
    let s = extrude(&slot(), 3.0);
    let one = edge_at(&s, [3.0, 2.0, 0.0]);
    let d = 0.5;
    let out = chamfer(&s, &[one], d);
    let full = (24.0 + 4.0 * PI) * 3.0;
    assert_solid(
        &out.solid,
        full - 12.0 * d * d / 2.0 - TAU * (2.0 - d / 3.0) * d * d / 2.0,
    );
}

#[test]
fn filleted_body_feeds_later_booleans() {
    let b = cube(10.0);
    let e = edge_at(&b, [5.0, 0.0, 10.0]);
    let rounded = fillet(&b, &[e], 3.0).solid;
    // A hole straight down through the round and the box.
    let pin = RustKernel
        .primitive(
            &Primitive::Cylinder {
                frame: Frame3 {
                    origin: Point3::new(5.0, 1.5, -1.0),
                    ..Frame3::world()
                },
                radius: 1.0,
                height: 12.0,
            },
            TOL,
        )
        .unwrap()
        .solid;
    let out = RustKernel
        .boolean(BooleanOp::Subtract, &rounded, &[pin], TOL)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(RustKernel.check(&out.solid), vec![]);
    // And a box joined across the round.
    let other = RustKernel
        .primitive(
            &Primitive::Box {
                frame: Frame3 {
                    origin: Point3::new(3.0, -2.0, 5.0),
                    ..Frame3::world()
                },
                size: Vector3::new(2.0, 4.0, 8.0),
            },
            TOL,
        )
        .unwrap()
        .solid;
    let out = RustKernel
        .boolean(BooleanOp::Union, &out.solid, &[other], TOL)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(RustKernel.check(&out.solid), vec![]);
}

#[test]
fn fillet_rejects_too_large_radius() {
    let b = cube(10.0);
    let e = edge_at(&b, [5.0, 0.0, 10.0]);
    assert!(
        RustKernel
            .fillet(&b, &[e], &FilletRadius::Constant(12.0), TOL)
            .is_err()
    );
}

#[test]
fn shell_box_open_top() {
    let b = cube(10.0);
    let top = face_at(&b, [5.0, 5.0, 10.0], [0.0, 0.0, 1.0]);
    let out = RustKernel
        .shell(&b, &[top], 1.0, TOL)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_solid(&out.solid, 1000.0 - 8.0 * 8.0 * 9.0);
    assert_eq!(out.solid.face_count(), 11);
}

#[test]
fn shell_closed_box_leaves_a_void() {
    let b = cube(10.0);
    let out = RustKernel
        .shell(&b, &[], 1.0, TOL)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_solid(&out.solid, 1000.0 - 512.0);
    assert_eq!(out.solid.shell_count(), 2);
}

#[test]
fn shell_outward() {
    let b = cube(10.0);
    let top = face_at(&b, [5.0, 5.0, 10.0], [0.0, 0.0, 1.0]);
    let out = RustKernel
        .shell(&b, &[top], -1.0, TOL)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_solid(&out.solid, 12.0 * 12.0 * 11.0 - 1000.0);
}

#[test]
fn shell_cylinder_cup() {
    let (rad, h, t) = (4.0, 6.0, 0.5);
    let c = cylinder(rad, h);
    let top = face_at(&c, [0.0, 0.0, h], [0.0, 0.0, 1.0]);
    let out = RustKernel
        .shell(&c, &[top], t, TOL)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_solid(
        &out.solid,
        PI * rad * rad * h - PI * (rad - t) * (rad - t) * (h - t),
    );
}

#[test]
fn shell_filleted_box() {
    let b = cube(10.0);
    // Round the four upright edges, then open the top.
    let upright: Vec<EdgeId> = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]
        .iter()
        .map(|[x, y]| edge_at(&b, [*x, *y, 5.0]))
        .collect();
    let (r, t) = (2.0, 0.5);
    let rounded = fillet(&b, &upright, r).solid;
    let top = face_at(&rounded, [5.0, 5.0, 10.0], [0.0, 0.0, 1.0]);
    let out = RustKernel
        .shell(&rounded, &[top], t, TOL)
        .unwrap_or_else(|e| panic!("{e}"));
    let area = |l: f64, r: f64| l * l - 4.0 * sliver(r);
    assert_solid(
        &out.solid,
        area(10.0, r) * 10.0 - area(10.0 - 2.0 * t, r - t) * (10.0 - t),
    );
    // Every edge rounded and closed: the void is a smaller rounded box.
    let all: Vec<EdgeId> = b.edges().map(|(e, _)| e).collect();
    let rounded = fillet(&b, &all, r).solid;
    let out = RustKernel
        .shell(&rounded, &[], t, TOL)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(RustKernel.check(&out.solid), vec![]);
    // Opening a face with rounded edges around it is refused with a reason.
    let top = face_at(&rounded, [5.0, 5.0, 10.0], [0.0, 0.0, 1.0]);
    assert!(matches!(
        RustKernel.shell(&rounded, &[top], t, TOL),
        Err(c360_kernel::KernelError::InvalidInput(_))
    ));
}

#[test]
fn draft_box_sides_into_a_frustum() {
    let b = cube(10.0);
    let sides = [
        face_at(&b, [0.0, 5.0, 5.0], [-1.0, 0.0, 0.0]),
        face_at(&b, [10.0, 5.0, 5.0], [1.0, 0.0, 0.0]),
        face_at(&b, [5.0, 0.0, 5.0], [0.0, -1.0, 0.0]),
        face_at(&b, [5.0, 10.0, 5.0], [0.0, 1.0, 0.0]),
    ];
    let angle = 5f64.to_radians();
    let spec = DraftSpec {
        pull: UnitVector3::new_normalize(Vector3::z()),
        neutral: Point3::origin(),
        angle,
    };
    let out = RustKernel
        .draft(&b, &sides, &spec, TOL)
        .unwrap_or_else(|e| panic!("{e}"));
    let top = 10.0 - 2.0 * 10.0 * angle.tan();
    let (a1, a2) = (100.0, top * top);
    assert_solid(&out.solid, 10.0 / 3.0 * (a1 + a2 + (a1 * a2).sqrt()));
}

#[test]
fn draft_cylinder_into_a_cone() {
    let c = cylinder(4.0, 6.0);
    let side = c
        .faces()
        .find(|(f, _)| matches!(c.face_surface(*f), Some(FaceSurface::Cylinder(_))))
        .unwrap()
        .0;
    let angle = 3f64.to_radians();
    let spec = DraftSpec {
        pull: UnitVector3::new_normalize(Vector3::z()),
        neutral: Point3::origin(),
        angle,
    };
    let out = RustKernel
        .draft(&c, &[side], &spec, TOL)
        .unwrap_or_else(|e| panic!("{e}"));
    let r2 = 4.0 - 6.0 * angle.tan();
    assert_solid(&out.solid, PI * 6.0 / 3.0 * (16.0 + r2 * r2 + 4.0 * r2));
    assert!(kinds(&out.solid).contains(&"cone"));
}

#[test]
fn draft_slot_keeps_tangent_sides() {
    let s = extrude(&slot(), 3.0);
    let sides: Vec<FaceId> = s
        .faces()
        .filter(|(f, _)| {
            let n = s.face_normal_near(*f, &Point3::new(0.0, 0.0, 1.5)).unwrap();
            n.z.abs() < 1e-9
        })
        .map(|(f, _)| f)
        .collect();
    assert_eq!(sides.len(), 4);
    let spec = DraftSpec {
        pull: UnitVector3::new_normalize(Vector3::z()),
        neutral: Point3::origin(),
        angle: FRAC_PI_4 / 9.0,
    };
    let out = RustKernel
        .draft(&s, &sides, &spec, TOL)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(RustKernel.check(&out.solid), vec![]);
}
