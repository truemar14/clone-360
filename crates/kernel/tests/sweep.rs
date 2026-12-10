//! Extrude and revolve.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use c360_core_math::{Frame3, Point2, Point3, Tolerance, UnitVector3, Vector2, Vector3};
use c360_geometry::Circle2;
use c360_kernel::{
    Axis, Extent, ModelingKernel, OpOutput, Origin, Profile, ProfileCurve, ProfileSegment, Region,
    RustKernel, SourceTag, TessellationParams,
};
use c360_topology::{EntityRef, EulerCounts};

const TOL: Tolerance = Tolerance::DEFAULT;

fn tilted() -> Frame3 {
    Frame3::new(
        Point3::new(3.0, 1.0, -2.0),
        Vector3::new(0.2, -0.4, 1.0),
        Vector3::new(1.0, 0.3, 0.0),
    )
    .unwrap()
}

fn normal(plane: &Frame3, distance: f64) -> Extent {
    Extent::Distance {
        dir: plane.z,
        distance,
    }
}

fn counts(o: &OpOutput) -> (usize, usize, usize) {
    let c = EulerCounts::of(&o.solid);
    (c.vertices, c.edges, c.faces)
}

/// Valid, watertight, and the volume matches.
fn assert_solid(o: &OpOutput, volume: f64) {
    assert_eq!(RustKernel.check(&o.solid), vec![]);
    for params in [
        TessellationParams::default(),
        TessellationParams {
            chord_tolerance: 0.3,
            angle_tolerance: 0.8,
        },
    ] {
        let mesh = RustKernel.tessellate(&o.solid, &params).unwrap();
        assert!(mesh.is_watertight(), "not watertight with {params:?}");
    }
    let m = RustKernel.mass_properties(&o.solid, TOL).unwrap();
    assert!(
        (m.volume - volume).abs() <= 1e-4 * volume,
        "volume {} != {volume}",
        m.volume
    );
}

fn square(plane: Frame3, size: f64) -> Profile {
    Profile::rectangle(plane, Point2::new(0.0, 0.0), Point2::new(size, size))
}

#[test]
fn extruded_square_is_a_box() {
    let plane = tilted();
    let out = RustKernel
        .extrude(&square(plane, 2.0), &normal(&plane, 3.0), TOL)
        .unwrap();
    assert_eq!(counts(&out), (8, 12, 6));
    assert_solid(&out, 12.0);
    // History: one side face per profile curve, two caps.
    for k in 0..4 {
        let faces: Vec<_> = out
            .history
            .generated_from(Origin::Profile {
                source: SourceTag(k),
            })
            .collect();
        assert_eq!(faces.len(), 1);
        assert!(matches!(faces[0], EntityRef::Face(_)));
    }
    assert_eq!(
        out.history
            .generated_from(Origin::Cap { start: true })
            .count(),
        1
    );
    assert_eq!(
        out.history
            .generated_from(Origin::Cap { start: false })
            .count(),
        1
    );
}

#[test]
fn extrude_extents_and_orientation() {
    let plane = tilted();
    let cw = Profile::polygon(
        plane,
        &[
            Point2::new(0.0, 0.0),
            Point2::new(0.0, 2.0),
            Point2::new(2.0, 2.0),
            Point2::new(2.0, 0.0),
        ],
    );
    for (profile, extent, volume) in [
        (square(plane, 2.0), normal(&plane, -3.0), 12.0),
        (cw.clone(), normal(&plane, 3.0), 12.0),
        (
            cw,
            Extent::Symmetric {
                dir: plane.z,
                distance: 4.0,
            },
            16.0,
        ),
        (
            square(plane, 2.0),
            Extent::TwoSided {
                dir: -plane.z,
                forward: 1.0,
                backward: 0.5,
            },
            6.0,
        ),
        (
            // Oblique: volume is base area times the height along the normal.
            square(plane, 2.0),
            Extent::Distance {
                dir: UnitVector3::new_normalize(plane.z.into_inner() + plane.x.into_inner() * 0.75),
                distance: 5.0,
            },
            4.0 * 5.0 * 0.8,
        ),
    ] {
        let out = RustKernel.extrude(&profile, &extent, TOL).unwrap();
        assert_eq!(counts(&out), (8, 12, 6));
        assert_solid(&out, volume);
    }
}

#[test]
fn extruded_circle_is_a_cylinder() {
    let plane = tilted();
    let p = Profile::circle(plane, Point2::new(1.0, -1.0), 2.0);
    for d in [3.0, -3.0] {
        let out = RustKernel.extrude(&p, &normal(&plane, d), TOL).unwrap();
        assert_eq!(counts(&out), (2, 3, 3));
        assert_solid(&out, PI * 4.0 * 3.0);
    }
}

#[test]
fn extruded_profiles_with_holes_have_genus() {
    let plane = tilted();
    let square_hole = square(plane, 4.0).with_polygon_hole(&[
        Point2::new(1.0, 1.0),
        Point2::new(3.0, 1.0),
        Point2::new(3.0, 3.0),
        Point2::new(1.0, 3.0),
    ]);
    let out = RustKernel
        .extrude(&square_hole, &normal(&plane, 2.0), TOL)
        .unwrap();
    assert_eq!(counts(&out), (16, 24, 10));
    assert_eq!(EulerCounts::of(&out.solid).genus(), 1);
    assert_solid(&out, 12.0 * 2.0);

    let round_hole = square(plane, 4.0).with_circle_hole(Point2::new(2.0, 2.0), 1.0);
    let out = RustKernel
        .extrude(&round_hole, &normal(&plane, 2.0), TOL)
        .unwrap();
    assert_eq!(EulerCounts::of(&out.solid).genus(), 1);
    assert_solid(&out, (16.0 - PI) * 2.0);
}

/// A stadium (slot): two lines and two half circles, with mixed arc directions when
/// given clockwise. The arcs measure angles from +Y to exercise `Circle2::x_axis`.
fn slot(plane: Frame3, clockwise: bool) -> Profile {
    let arc = |cx: f64, start: f64| ProfileSegment::Arc {
        circle: Circle2::with_axis(Point2::new(cx, 0.0), 1.0, Vector2::y()).unwrap(),
        start_angle: start - FRAC_PI_2,
        sweep: PI,
    };
    let mut segs = vec![
        ProfileSegment::Line {
            start: Point2::new(0.0, -1.0),
            end: Point2::new(3.0, -1.0),
        },
        arc(3.0, -FRAC_PI_2),
        ProfileSegment::Line {
            start: Point2::new(3.0, 1.0),
            end: Point2::new(0.0, 1.0),
        },
        arc(0.0, FRAC_PI_2),
    ];
    if clockwise {
        segs = segs.iter().rev().map(|s| s.reversed()).collect();
    }
    Profile {
        plane,
        regions: vec![Region {
            outer: segs
                .into_iter()
                .enumerate()
                .map(|(i, segment)| ProfileCurve {
                    segment,
                    source: SourceTag(i as u64),
                })
                .collect(),
            holes: vec![],
        }],
    }
}

#[test]
fn extruded_slot_mixes_planes_and_cylinders() {
    let plane = tilted();
    let volume = (6.0 + PI) * 1.5;
    for cw in [false, true] {
        for d in [1.5, -1.5] {
            let out = RustKernel
                .extrude(&slot(plane, cw), &normal(&plane, d), TOL)
                .unwrap();
            assert_eq!(counts(&out), (8, 12, 6));
            assert_solid(&out, volume);
        }
    }
    // A slot-shaped hole curves the other way.
    let mut with_hole = square(plane, 10.0);
    let hole = slot(
        Frame3 {
            origin: plane.to_world(&Point3::new(3.0, 5.0, 0.0)),
            ..plane
        },
        false,
    );
    with_hole.regions[0].holes.push(
        hole.regions[0]
            .outer
            .iter()
            .map(|c| {
                let shift = |p: Point2| Point2::new(p.x + 3.0, p.y + 5.0);
                let segment = match c.segment {
                    ProfileSegment::Line { start, end } => ProfileSegment::Line {
                        start: shift(start),
                        end: shift(end),
                    },
                    ProfileSegment::Arc {
                        circle,
                        start_angle,
                        sweep,
                    } => ProfileSegment::Arc {
                        circle: Circle2 {
                            center: shift(circle.center),
                            ..circle
                        },
                        start_angle,
                        sweep,
                    },
                };
                ProfileCurve {
                    segment,
                    source: SourceTag(10 + c.source.0),
                }
            })
            .collect(),
    );
    let out = RustKernel
        .extrude(&with_hole, &normal(&plane, 1.0), TOL)
        .unwrap();
    assert_solid(&out, 100.0 - (6.0 + PI));
}

#[test]
fn invalid_extrudes_are_rejected() {
    let plane = tilted();
    let open = Profile {
        plane,
        regions: vec![Region {
            outer: vec![ProfileCurve {
                segment: ProfileSegment::Line {
                    start: Point2::new(0.0, 0.0),
                    end: Point2::new(1.0, 0.0),
                },
                source: SourceTag(0),
            }],
            holes: vec![],
        }],
    };
    let bowtie = Profile::polygon(
        plane,
        &[
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 1.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
        ],
    );
    let outside_hole = square(plane, 1.0).with_circle_hole(Point2::new(5.0, 5.0), 0.5);
    let mut nested = square(plane, 2.0);
    nested
        .regions
        .extend(Profile::rectangle(plane, Point2::new(0.5, 0.5), Point2::new(1.0, 1.0)).regions);
    let nested_holes = square(plane, 4.0)
        .with_circle_hole(Point2::new(2.0, 2.0), 1.5)
        .with_circle_hole(Point2::new(2.0, 2.0), 0.5);
    for p in [open, bowtie, outside_hole, nested, nested_holes] {
        assert!(RustKernel.extrude(&p, &normal(&plane, 1.0), TOL).is_err());
    }
    let sq = square(plane, 1.0);
    assert!(RustKernel.extrude(&sq, &normal(&plane, 0.0), TOL).is_err());
    let sideways = Extent::Distance {
        dir: plane.x,
        distance: 1.0,
    };
    assert!(RustKernel.extrude(&sq, &sideways, TOL).is_err());
}

/// The axis along the profile plane's y direction through its origin.
fn y_axis(plane: &Frame3) -> Axis {
    Axis {
        origin: plane.origin,
        direction: plane.y,
    }
}

#[test]
fn revolved_rectangles() {
    let plane = tilted();
    let axis = y_axis(&plane);
    // Touching the axis: a cylinder.
    let rect = Profile::rectangle(plane, Point2::new(0.0, 0.0), Point2::new(2.0, 3.0));
    let out = RustKernel.revolve(&rect, &axis, TAU, TOL).unwrap();
    assert_eq!(counts(&out), (2, 3, 3));
    assert_solid(&out, PI * 4.0 * 3.0);
    // Off the axis: a tube (genus 1).
    let ring = Profile::rectangle(plane, Point2::new(1.0, 0.0), Point2::new(2.0, 3.0));
    let out = RustKernel.revolve(&ring, &axis, TAU, TOL).unwrap();
    assert_eq!(EulerCounts::of(&out.solid).genus(), 1);
    assert_solid(&out, PI * 3.0 * 3.0);
    // Other side of the axis, negative angle.
    let left = Profile::rectangle(plane, Point2::new(-2.0, 0.0), Point2::new(-1.0, 3.0));
    let out = RustKernel.revolve(&left, &axis, -TAU, TOL).unwrap();
    assert_solid(&out, PI * 3.0 * 3.0);
}

#[test]
fn partial_revolves_have_caps() {
    let plane = tilted();
    let axis = y_axis(&plane);
    for (min_x, full_volume) in [(0.0, PI * 4.0 * 3.0), (1.0, PI * 3.0 * 3.0)] {
        let rect = Profile::rectangle(plane, Point2::new(min_x, 0.0), Point2::new(2.0, 3.0));
        for angle in [FRAC_PI_2, -FRAC_PI_2, 4.0] {
            let out = RustKernel.revolve(&rect, &axis, angle, TOL).unwrap();
            assert_eq!(
                out.history
                    .generated_from(Origin::Cap { start: true })
                    .count(),
                1
            );
            assert_solid(&out, full_volume * angle.abs() / TAU);
        }
    }
}

#[test]
fn revolved_arcs_make_spheres_and_tori() {
    let plane = tilted();
    let axis = y_axis(&plane);
    // Half disc against the axis: a sphere.
    let half_disc = Profile {
        plane,
        regions: vec![Region {
            outer: vec![
                ProfileCurve {
                    segment: ProfileSegment::Arc {
                        circle: Circle2::new(Point2::new(0.0, 1.0), 2.0).unwrap(),
                        start_angle: -FRAC_PI_2,
                        sweep: PI,
                    },
                    source: SourceTag(0),
                },
                ProfileCurve {
                    segment: ProfileSegment::Line {
                        start: Point2::new(0.0, 3.0),
                        end: Point2::new(0.0, -1.0),
                    },
                    source: SourceTag(1),
                },
            ],
            holes: vec![],
        }],
    };
    let out = RustKernel.revolve(&half_disc, &axis, TAU, TOL).unwrap();
    assert_eq!(counts(&out), (2, 1, 1));
    assert_solid(&out, 4.0 / 3.0 * PI * 8.0);
    let out = RustKernel.revolve(&half_disc, &axis, PI, TOL).unwrap();
    assert_solid(&out, 2.0 / 3.0 * PI * 8.0);
    // The same arc with its angles measured from +y.
    let mut rotated = half_disc.clone();
    rotated.regions[0].outer[0].segment = ProfileSegment::Arc {
        circle: Circle2::with_axis(Point2::new(0.0, 1.0), 2.0, Vector2::y()).unwrap(),
        start_angle: -PI,
        sweep: PI,
    };
    let out = RustKernel.revolve(&rotated, &axis, TAU, TOL).unwrap();
    assert_solid(&out, 4.0 / 3.0 * PI * 8.0);

    // An arc centred across the axis but lying wholly beside it sweeps the inner part
    // of a self-intersecting torus. Volume by Pappus: segment area × 2π × centroid radius.
    let (r, half) = (10.0_f64, PI / 6.0);
    let (c, s) = (-5.0 + r * half.cos(), r * half.sin());
    let lemon = Profile {
        plane,
        regions: vec![Region {
            outer: vec![
                ProfileCurve {
                    segment: ProfileSegment::Arc {
                        circle: Circle2::new(Point2::new(-5.0, 0.0), r).unwrap(),
                        start_angle: -half,
                        sweep: 2.0 * half,
                    },
                    source: SourceTag(0),
                },
                ProfileCurve {
                    segment: ProfileSegment::Line {
                        start: Point2::new(c, s),
                        end: Point2::new(c, -s),
                    },
                    source: SourceTag(1),
                },
            ],
            holes: vec![],
        }],
    };
    let theta = 2.0 * half;
    let area = r * r / 2.0 * (theta - theta.sin());
    let centroid = -5.0 + 4.0 * r * half.sin().powi(3) / (3.0 * (theta - theta.sin()));
    let out = RustKernel.revolve(&lemon, &axis, TAU, TOL).unwrap();
    assert_solid(&out, area * TAU * centroid);

    // Full disc off the axis: a torus; with a hole: a torus with a toroidal void.
    let disc = Profile::circle(plane, Point2::new(4.0, 0.0), 1.5);
    let out = RustKernel.revolve(&disc, &axis, TAU, TOL).unwrap();
    assert_eq!(counts(&out), (1, 2, 1));
    let torus = 2.0 * PI * PI * 4.0 * 1.5 * 1.5;
    assert_solid(&out, torus);
    let out = RustKernel.revolve(&disc, &axis, FRAC_PI_2, TOL).unwrap();
    assert_solid(&out, torus / 4.0);

    let ring = Profile::circle(plane, Point2::new(4.0, 0.0), 1.5)
        .with_circle_hole(Point2::new(4.0, 0.0), 0.5);
    let out = RustKernel.revolve(&ring, &axis, TAU, TOL).unwrap();
    assert_eq!(out.solid.shell_count(), 2);
    assert_solid(&out, torus - 2.0 * PI * PI * 4.0 * 0.25);
}

#[test]
fn revolved_triangle_is_a_cone() {
    let plane = tilted();
    let tri = Profile::polygon(
        plane,
        &[
            Point2::new(0.0, 0.0),
            Point2::new(2.0, 0.0),
            Point2::new(0.0, 3.0),
        ],
    );
    let out = RustKernel.revolve(&tri, &y_axis(&plane), TAU, TOL).unwrap();
    assert_eq!(counts(&out), (2, 2, 2));
    assert_solid(&out, PI * 4.0 * 3.0 / 3.0);
    // A trapezoid gives a frustum with a cone face whose radius shrinks.
    let trap = Profile::polygon(
        plane,
        &[
            Point2::new(1.0, 0.0),
            Point2::new(3.0, 0.0),
            Point2::new(2.0, 2.0),
            Point2::new(1.0, 2.0),
        ],
    );
    let out = RustKernel
        .revolve(&trap, &y_axis(&plane), TAU, TOL)
        .unwrap();
    let outer = PI * 2.0 / 3.0 * (9.0 + 6.0 + 4.0);
    assert_solid(&out, outer - PI * 2.0);
}

#[test]
fn invalid_revolves_are_rejected() {
    let plane = tilted();
    let axis = y_axis(&plane);
    let crossing = Profile::rectangle(plane, Point2::new(-1.0, 0.0), Point2::new(1.0, 1.0));
    assert!(RustKernel.revolve(&crossing, &axis, TAU, TOL).is_err());
    let rect = Profile::rectangle(plane, Point2::new(1.0, 0.0), Point2::new(2.0, 1.0));
    let skew = Axis {
        origin: plane.origin,
        direction: UnitVector3::new_normalize(plane.y.into_inner() + plane.z.into_inner()),
    };
    assert!(RustKernel.revolve(&rect, &skew, TAU, TOL).is_err());
    assert!(RustKernel.revolve(&rect, &axis, 0.0, TOL).is_err());
    assert!(RustKernel.revolve(&rect, &axis, 7.0, TOL).is_err());
}

fn up_to(profile: &Profile, body: &c360_kernel::Solid, face: c360_topology::FaceId) -> OpOutput {
    RustKernel
        .extrude(
            profile,
            &Extent::UpToFace {
                dir: UnitVector3::new_normalize(Vector3::z()),
                body: Box::new(body.clone()),
                face,
            },
            TOL,
        )
        .unwrap_or_else(|e| panic!("up to face: {e}"))
}

fn face_where(
    body: &c360_kernel::Solid,
    pred: impl Fn(&c360_topology::geom::FaceSurface) -> bool,
) -> c360_topology::FaceId {
    body.faces()
        .find(|(f, _)| pred(&body.face_surface(*f).unwrap()))
        .unwrap()
        .0
}

#[test]
fn extrude_up_to_a_plane() {
    use c360_topology::geom::FaceSurface;
    let body = RustKernel
        .primitive(
            &c360_kernel::Primitive::Box {
                frame: Frame3 {
                    origin: Point3::new(-5.0, -5.0, 3.0),
                    ..Frame3::world()
                },
                size: Vector3::new(10.0, 10.0, 1.0),
            },
            TOL,
        )
        .unwrap()
        .solid;
    let bottom = face_where(
        &body,
        |s| matches!(s, FaceSurface::Plane(p) if (p.frame.origin.z - 3.0).abs() < 1e-9 && p.frame.z.z < -0.5),
    );
    let out = up_to(&square(Frame3::world(), 1.0), &body, bottom);
    assert_solid(&out, 3.0);
    assert_eq!(counts(&out), (8, 12, 6));
    // The far face is the end cap.
    let ends: Vec<EntityRef> = out
        .history
        .generated_from(Origin::Cap { start: false })
        .collect();
    assert_eq!(ends.len(), 1);
    assert!(matches!(ends[0], EntityRef::Face(_)));
}

#[test]
fn extrude_up_to_a_cylinder_and_a_sphere() {
    use c360_topology::geom::FaceSurface;
    let r = 0.5;
    let disc = Profile::circle(Frame3::world(), Point2::origin(), r);
    // A cylinder of radius 2 along x with its axis at z = 5: the extrusion stops on its
    // underside z = 5 − √(4 − y²).
    let cyl = RustKernel
        .primitive(
            &c360_kernel::Primitive::Cylinder {
                frame: Frame3::new(Point3::new(-5.0, 0.0, 5.0), Vector3::x(), Vector3::y())
                    .unwrap(),
                radius: 2.0,
                height: 10.0,
            },
            TOL,
        )
        .unwrap()
        .solid;
    let side = face_where(&cyl, |s| matches!(s, FaceSurface::Cylinder(_)));
    let out = up_to(&disc, &cyl, side);
    let n = 400;
    let h = 2.0 * r / n as f64;
    let mut vol = 0.0;
    for i in 0..n {
        let y = -r + (i as f64 + 0.5) * h;
        vol += 2.0 * (r * r - y * y).sqrt() * (5.0 - (4.0 - y * y).sqrt()) * h;
    }
    assert_solid(&out, vol);
    // A sphere of radius 2 at z = 5: the extrusion stops on its lower cap.
    let ball = RustKernel
        .primitive(
            &c360_kernel::Primitive::Sphere {
                frame: Frame3 {
                    origin: Point3::new(0.0, 0.0, 5.0),
                    ..Frame3::world()
                },
                radius: 2.0,
            },
            TOL,
        )
        .unwrap()
        .solid;
    let surface = face_where(&ball, |s| matches!(s, FaceSurface::Sphere(_)));
    let out = up_to(&disc, &ball, surface);
    let want = PI * r * r * 5.0 - 2.0 * PI / 3.0 * (8.0 - (4.0 - r * r).powf(1.5));
    assert_solid(&out, want);
    // A profile wider than the sphere is not fully stopped.
    let wide = square(
        Frame3 {
            origin: Point3::new(-5.0, -5.0, 0.0),
            ..Frame3::world()
        },
        10.0,
    );
    assert!(matches!(
        RustKernel.extrude(
            &wide,
            &Extent::UpToFace {
                dir: UnitVector3::new_normalize(Vector3::z()),
                body: Box::new(ball.clone()),
                face: surface,
            },
            TOL,
        ),
        Err(c360_kernel::KernelError::InvalidInput(_))
    ));
}

#[test]
fn extrude_up_to_a_cone() {
    use c360_topology::geom::FaceSurface;
    // A cone with its apex at z = 4 over a base of radius 2 at z = 2: inside it the
    // surface is z = 4 − ρ.
    let cone = RustKernel
        .primitive(
            &c360_kernel::Primitive::Cone {
                frame: Frame3 {
                    origin: Point3::new(0.0, 0.0, 2.0),
                    ..Frame3::world()
                },
                bottom_radius: 2.0,
                top_radius: 0.0,
                height: 2.0,
            },
            TOL,
        )
        .unwrap()
        .solid;
    let side = face_where(&cone, |s| matches!(s, FaceSurface::Cone(_)));
    let r: f64 = 0.3;
    let out = up_to(
        &Profile::circle(Frame3::world(), Point2::origin(), r),
        &cone,
        side,
    );
    assert_solid(&out, 2.0 * PI * (2.0 * r * r - r * r * r / 3.0));
}
