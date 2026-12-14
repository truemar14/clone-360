//! Joints between real bodies: origins taken from faces and edges, the assembly solved
//! during regeneration, driving, limits, rigid groups and motion links.

use std::f64::consts::FRAC_PI_2;

use c360_core_math::{Point3, Rigid3, Vector3};
use c360_kernel::RustKernel;
use c360_model::assembly::{self, Drive, Request};
use c360_model::feature::{BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart};
use c360_model::joint::{
    DofLimits, JointDof, JointFeature, JointGeometry, JointSide, JointType, MotionLinkFeature,
    RigidGroupFeature, Snap,
};
use c360_model::naming::OriginPlane;
use c360_model::sketch::SketchData;
use c360_model::{
    ComponentId, Document, Feature, FeatureId, FeatureKind, FeatureStatus, OccurrenceId, Placement,
    PlaneRef, Regeneration, TopoRef, regenerate,
};
use c360_topology::geom::FaceSurface;

fn regen(doc: &Document) -> Regeneration {
    regenerate(doc, &RustKernel)
}

/// A `w` × `w` × `h` block standing on the ground plane, corner at the origin, in
/// `component`.
fn block(doc: &mut Document, component: ComponentId, w: f64, h: f64) -> FeatureId {
    let mut data = SketchData::new(PlaneRef::Origin {
        component,
        plane: OriginPlane::XZ,
    });
    data.add_rectangle([0.0, 0.0], [w, w]);
    let sketch = doc
        .add_feature(Feature {
            name: String::new(),
            component,
            kind: FeatureKind::Sketch(data),
        })
        .unwrap();
    let profiles = regen(doc).sketches[&sketch]
        .regions
        .iter()
        .map(|r| r.reference.clone())
        .collect();
    doc.transaction("Extrude", |doc| {
        let distance = doc.length(&format!("{h} mm"))?;
        doc.add_feature(Feature {
            name: String::new(),
            component,
            kind: FeatureKind::Extrude(ExtrudeFeature {
                profiles,
                start: ExtrudeStart::Profile,
                extent: ExtrudeExtent::Distance { distance },
                flip: false,
                taper: None,
                operation: BodyOperation::NewBody,
                targets: Vec::new(),
            }),
        })
    })
    .unwrap()
}

/// The planar face of `feature`'s body whose outward normal is `normal`, as a reference.
fn face(r: &Regeneration, feature: FeatureId, normal: Vector3) -> TopoRef {
    let body = r.bodies.iter().find(|b| b.id.feature == feature).unwrap();
    let f = body
        .solid
        .faces()
        .map(|(f, _)| f)
        .find(|&f| match body.solid.face_surface(f) {
            Some(FaceSurface::Plane(p)) => {
                let n = if body.solid.face(f).same_sense {
                    p.frame.z.into_inner()
                } else {
                    -p.frame.z.into_inner()
                };
                (n - normal).norm() < 1e-9
            }
            _ => false,
        })
        .unwrap();
    r.face_ref(body.id, f).unwrap()
}

fn bounds(r: &Regeneration, feature: FeatureId) -> (Point3, Point3) {
    let b = r
        .bodies
        .iter()
        .find(|b| b.id.feature == feature)
        .unwrap()
        .solid
        .bounding_box();
    (b.min, b.max)
}

fn near(a: Point3, b: [f64; 3]) -> bool {
    (a - Point3::from(b)).norm() < 1e-6
}

struct Setup {
    doc: Document,
    base: FeatureId,
    top: FeatureId,
    base_occ: OccurrenceId,
    top_occ: OccurrenceId,
}

/// A grounded 40 × 40 × 10 base and a 10 × 10 × 20 post lying off to the side.
fn setup() -> Setup {
    let mut doc = Document::new();
    let root = doc.root_component();
    let (base_c, base_occ) = doc.add_component(root, "Base").unwrap();
    let (top_c, top_occ) = doc.add_component(root, "Post").unwrap();
    let base = block(&mut doc, base_c, 40.0, 10.0);
    let top = block(&mut doc, top_c, 10.0, 20.0);
    doc.set_occurrence_grounded(base_occ, true).unwrap();
    doc.set_occurrence_placement(
        top_occ,
        Placement::from_isometry(&Rigid3::translation(100.0, 3.0, 7.0)),
    )
    .unwrap();
    Setup {
        doc,
        base,
        top,
        base_occ,
        top_occ,
    }
}

fn joint(s: &mut Setup, kind: JointType) -> FeatureId {
    let r = regen(&s.doc);
    let j = JointFeature {
        kind,
        one: JointSide {
            occurrence: vec![s.top_occ],
            geometry: JointGeometry::Face {
                face: face(&r, s.top, -Vector3::y()),
                snap: Snap::Center,
            },
        },
        two: JointSide {
            occurrence: vec![s.base_occ],
            geometry: JointGeometry::Face {
                face: face(&r, s.base, Vector3::y()),
                snap: Snap::Center,
            },
        },
        flip: false,
        angle: None,
        offset: None,
        limits: Vec::new(),
        locked: false,
        as_built: false,
    };
    let root = s.doc.root_component();
    s.doc
        .add_feature(Feature {
            name: String::new(),
            component: root,
            kind: FeatureKind::Joint(j),
        })
        .unwrap()
}

#[test]
fn a_rigid_joint_seats_the_post_on_the_base() {
    let mut s = setup();
    let id = joint(&mut s, JointType::Rigid);
    let r = regen(&s.doc);
    assert_eq!(r.status(id), &FeatureStatus::Ok);
    // Bottom face centre (5, 0, -5) lands on the base's top face centre (20, 10, -20).
    let (min, max) = bounds(&r, s.top);
    assert!(near(min, [15.0, 10.0, -25.0]), "{min:?}");
    assert!(near(max, [25.0, 30.0, -15.0]), "{max:?}");
    // The base did not move, and the solved placement can be written back.
    let (bmin, _) = bounds(&r, s.base);
    assert!(near(bmin, [0.0, 0.0, -40.0]), "{bmin:?}");
    assert_eq!(r.solved.keys().copied().collect::<Vec<_>>(), [s.top_occ]);
    s.doc.set_occurrence_placements("Joint", &r.solved).unwrap();
    let again = regen(&s.doc);
    assert!(again.solved.is_empty());
    assert_eq!(bounds(&again, s.top), bounds(&r, s.top));
}

#[test]
fn a_revolute_joint_drives_and_stops_at_its_limits() {
    let mut s = setup();
    let id = joint(&mut s, JointType::Revolute);
    let r = regen(&s.doc);
    s.doc.set_occurrence_placements("Joint", &r.solved).unwrap();
    let r = regen(&s.doc);

    // Drive a quarter turn: the post turns about the vertical axis through the centre.
    let asm = r.assembly(&s.doc);
    let sol = assembly::solve(
        &asm,
        &Request {
            drives: vec![Drive {
                joint: id,
                dof: 0,
                delta: FRAC_PI_2,
            }],
            ..Request::default()
        },
    );
    assert!(sol.failed.is_empty(), "{:?}", sol.failed);
    let moved = sol.moved(&asm, 1e-9);
    assert_eq!(moved, [s.top_occ]);
    // The post turned a quarter turn about the vertical axis through the base's centre.
    let p = sol.placements[&s.top_occ];
    let was = asm.placements[&s.top_occ];
    let turn = p.rotation * was.rotation.inverse();
    let axis = turn.axis().unwrap();
    assert!((turn.angle() - FRAC_PI_2).abs() < 1e-6);
    assert!((axis.y.abs() - 1.0).abs() < 1e-6, "{axis:?}");
    let centre = p * Point3::new(5.0, 0.0, -5.0);
    assert!(near(centre, [20.0, 10.0, -20.0]), "{centre:?}");
    let before = r.joint_values[&id][0];
    assert!((sol.values[&id][0] - before - FRAC_PI_2).abs() < 1e-6);

    // A limit of 30° stops it there.
    let FeatureKind::Joint(mut j) = s.doc.feature(id).unwrap().feature.kind.clone() else {
        unreachable!()
    };
    j.limits = vec![DofLimits {
        min: Some(before - 0.1),
        max: Some(before + 30f64.to_radians()),
        rest: None,
    }];
    let mut f = s.doc.feature(id).unwrap().feature.clone();
    f.kind = FeatureKind::Joint(j);
    s.doc.update_feature(id, f).unwrap();
    let r = regen(&s.doc);
    let sol = assembly::solve(
        &r.assembly(&s.doc),
        &Request {
            drives: vec![Drive {
                joint: id,
                dof: 0,
                delta: FRAC_PI_2,
            }],
            ..Request::default()
        },
    );
    assert!((sol.values[&id][0] - before - 30f64.to_radians()).abs() < 1e-6);
    assert!(sol.at_limit.contains(&(id, 0)));
}

#[test]
fn a_slider_moves_along_an_edge_and_a_rigid_group_follows() {
    let mut s = setup();
    let root = s.doc.root_component();
    // A third part, grouped with the post.
    let (cap_c, cap_occ) = s.doc.add_component(root, "Cap").unwrap();
    let cap = block(&mut s.doc, cap_c, 4.0, 4.0);
    let r = regen(&s.doc);
    // Slide the post along the base's front edge direction: one = post bottom face
    // centre, two = the base's top face centre; slider axis must lie in the face, so use
    // an edge on the base instead (a straight edge's direction is the axis).
    let base_body = r.bodies.iter().find(|b| b.id.feature == s.base).unwrap();
    let edge = base_body
        .solid
        .edges()
        .map(|(e, _)| e)
        .find(|&e| {
            let ed = base_body.solid.edge(e);
            let a = base_body.solid.vertex(ed.start).point;
            let b = base_body.solid.vertex(ed.end).point;
            (a.y - 10.0).abs() < 1e-9 && (b.y - 10.0).abs() < 1e-9 && (a.z - b.z).abs() < 1e-9
        })
        .unwrap();
    let edge_ref = r.edge_ref(base_body.id, edge).unwrap();
    let post_edge = {
        let b = r.bodies.iter().find(|b| b.id.feature == s.top).unwrap();
        let e = b
            .solid
            .edges()
            .map(|(e, _)| e)
            .find(|&e| {
                let ed = b.solid.edge(e);
                let p = b.solid.vertex(ed.start).point;
                let q = b.solid.vertex(ed.end).point;
                (p.y - 3.0).abs() < 1e-9 && (q.y - 3.0).abs() < 1e-9 && (p.z - q.z).abs() < 1e-9
            })
            .unwrap();
        r.edge_ref(b.id, e).unwrap()
    };
    let slider = s
        .doc
        .add_feature(Feature {
            name: String::new(),
            component: root,
            kind: FeatureKind::Joint(JointFeature {
                kind: JointType::Slider,
                one: JointSide {
                    occurrence: vec![s.top_occ],
                    geometry: JointGeometry::Edge {
                        edge: post_edge,
                        snap: Snap::Center,
                    },
                },
                two: JointSide {
                    occurrence: vec![s.base_occ],
                    geometry: JointGeometry::Edge {
                        edge: edge_ref,
                        snap: Snap::Center,
                    },
                },
                flip: true,
                angle: None,
                offset: None,
                limits: Vec::new(),
                locked: false,
                as_built: false,
            }),
        })
        .unwrap();
    let group = s
        .doc
        .add_feature(Feature {
            name: String::new(),
            component: root,
            kind: FeatureKind::RigidGroup(RigidGroupFeature {
                occurrences: vec![vec![s.top_occ], vec![cap_occ]],
            }),
        })
        .unwrap();
    let r = regen(&s.doc);
    assert_eq!(r.status(slider), &FeatureStatus::Ok);
    assert_eq!(r.status(group), &FeatureStatus::Ok);
    s.doc.set_occurrence_placements("Joint", &r.solved).unwrap();
    let r = regen(&s.doc);
    let (cap0, _) = bounds(&r, cap);
    let (post0, _) = bounds(&r, s.top);

    let asm = r.assembly(&s.doc);
    let sol = assembly::solve(
        &asm,
        &Request {
            drives: vec![Drive {
                joint: slider,
                dof: 0,
                delta: 12.0,
            }],
            ..Request::default()
        },
    );
    assert!(sol.failed.is_empty(), "{:?}", sol.failed);
    s.doc
        .set_occurrence_placements("Drive", &sol.placements)
        .unwrap();
    let r = regen(&s.doc);
    let (cap1, _) = bounds(&r, cap);
    let (post1, _) = bounds(&r, s.top);
    // Both moved by the same 12 mm along the edge (the X axis).
    let d_post = post1 - post0;
    let d_cap = cap1 - cap0;
    assert!((d_post.norm() - 12.0).abs() < 1e-6, "{d_post:?}");
    assert!((d_post - d_cap).norm() < 1e-6);
    assert!(d_post.y.abs() < 1e-6 && d_post.z.abs() < 1e-6);
}

#[test]
fn a_motion_link_couples_two_revolute_joints() {
    let mut doc = Document::new();
    let root = doc.root_component();
    let (a_c, a) = doc.add_component(root, "GearA").unwrap();
    let (b_c, b) = doc.add_component(root, "GearB").unwrap();
    block(&mut doc, a_c, 10.0, 2.0);
    block(&mut doc, b_c, 10.0, 2.0);
    doc.set_occurrence_placement(
        b,
        Placement::from_isometry(&Rigid3::translation(30.0, 0.0, 0.0)),
    )
    .unwrap();
    // Each gear turns about its own origin's Z axis, jointed to the root's origin frame
    // at its current position (as-built style: a fixed frame on the root).
    let add = |doc: &mut Document, occ, at: f64| {
        doc.add_feature(Feature {
            name: String::new(),
            component: root,
            kind: FeatureKind::Joint(JointFeature {
                kind: JointType::Revolute,
                one: JointSide {
                    occurrence: vec![occ],
                    geometry: JointGeometry::Origin,
                },
                two: JointSide {
                    occurrence: Vec::new(),
                    geometry: JointGeometry::Frame(Placement::from_isometry(&Rigid3::translation(
                        at, 0.0, 0.0,
                    ))),
                },
                flip: true,
                angle: None,
                offset: None,
                limits: Vec::new(),
                locked: false,
                as_built: true,
            }),
        })
        .unwrap()
    };
    let ja = add(&mut doc, a, 0.0);
    let jb = add(&mut doc, b, 30.0);
    let link = doc
        .add_feature(Feature {
            name: String::new(),
            component: root,
            kind: FeatureKind::MotionLink(MotionLinkFeature {
                first: JointDof { joint: ja, dof: 0 },
                second: JointDof { joint: jb, dof: 0 },
                first_value: 1.0,
                second_value: 3.0,
                reverse: true,
            }),
        })
        .unwrap();
    let r = regen(&doc);
    assert!(r.solved.is_empty(), "already in place: {:?}", r.solved);
    assert_eq!(r.status(link), &FeatureStatus::Ok);
    let sol = assembly::solve(
        &r.assembly(&doc),
        &Request {
            drives: vec![Drive {
                joint: ja,
                dof: 0,
                delta: 0.5,
            }],
            ..Request::default()
        },
    );
    assert!(sol.failed.is_empty(), "{:?}", sol.failed);
    assert!((sol.values[&ja][0] - 0.5).abs() < 1e-6);
    assert!((sol.values[&jb][0] + 1.5).abs() < 1e-6);
    // The second gear turned in place.
    assert!((sol.placements[&b].translation.vector - Vector3::new(30.0, 0.0, 0.0)).norm() < 1e-6);

    // Joints, links and their settings survive saving.
    let text = serde_json::to_string(doc.data()).unwrap();
    let back = Document::from_data(serde_json::from_str(&text).unwrap());
    assert_eq!(back.data().features, doc.data().features);
    assert_eq!(regen(&back).joints, r.joints);

    // Deleting a gear's occurrence makes its joint fail with a reason.
    doc.delete_occurrence(b).unwrap();
    let r = regen(&doc);
    assert!(matches!(r.status(jb), FeatureStatus::Error(_)));
    assert!(matches!(r.status(link), FeatureStatus::Error(_)));
    let _ = b_c;
}
