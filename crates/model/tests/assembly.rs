//! Components and occurrences: where bodies end up, and what the document records.

use c360_core_math::{Rigid3, Vector3};
use c360_kernel::RustKernel;
use c360_model::feature::{BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart};
use c360_model::naming::OriginPlane;
use c360_model::sketch::SketchData;
use c360_model::{
    ComponentId, Document, Feature, FeatureId, FeatureKind, Placement, PlaneRef, Regeneration,
    regenerate,
};

fn regen(doc: &Document) -> Regeneration {
    regenerate(doc, &RustKernel)
}

/// A 10 × 10 × `height` block on the ground plane, in `component`.
fn block(doc: &mut Document, component: ComponentId, x: f64, height: &str) -> FeatureId {
    let mut data = SketchData::new(PlaneRef::Origin {
        component,
        plane: OriginPlane::XZ,
    });
    data.add_rectangle([x, 0.0], [x + 10.0, 10.0]);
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
        let distance = doc.length(height)?;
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

fn center_x(regen: &Regeneration, feature: FeatureId) -> f64 {
    let b = regen
        .bodies
        .iter()
        .find(|b| b.id.feature == feature)
        .expect("body exists")
        .solid
        .bounding_box();
    (b.min.x + b.max.x) / 2.0
}

#[test]
fn bodies_follow_their_component_occurrence() {
    let mut doc = Document::new();
    let root = doc.root_component();
    let (part, occ) = doc.add_component(root, "Part").unwrap();
    doc.set_active_component(part).unwrap();
    assert_eq!(doc.active_component(), part);
    let active = doc.active_component();
    let feature = block(&mut doc, active, 0.0, "10 mm");

    let r = regen(&doc);
    assert_eq!(r.instances.len(), 2);
    assert!(r.instances[0].path.is_empty() && r.instances[0].grounded);
    assert_eq!(r.instances[1].occurrence(), Some(occ));
    assert!((center_x(&r, feature) - 5.0).abs() < 1e-9);

    // Moving the occurrence moves the body; the feature itself is untouched.
    let moved = Placement::from_isometry(&Rigid3::translation(100.0, 0.0, 0.0));
    doc.set_occurrence_placement(occ, moved).unwrap();
    let r = regen(&doc);
    assert!((center_x(&r, feature) - 105.0).abs() < 1e-9);
    let body = &r.bodies[0];
    assert_eq!(body.component, part);
    assert!((body.placement.translation.vector - Vector3::new(100.0, 0.0, 0.0)).norm() < 1e-12);

    // A second occurrence is a second instance, offset from the first.
    let second = Placement::from_isometry(&Rigid3::translation(0.0, 50.0, 0.0));
    let occ2 = doc.add_occurrence(root, part, second).unwrap();
    let r = regen(&doc);
    let instances: Vec<usize> = r.instances_of(part).map(|(i, _)| i).collect();
    assert_eq!(instances.len(), 2);
    assert_eq!(r.occurrence_instance(occ2), Some(instances[1]));
    let offset = r.instance_offset(part, instances[1]);
    assert!((offset.translation.vector - Vector3::new(-100.0, 50.0, 0.0)).norm() < 1e-9);
    assert_eq!(
        r.bodies.len(),
        1,
        "a body is stored once, however often placed"
    );

    // Grounding and hiding are occurrence flags.
    doc.set_occurrence_grounded(occ, true).unwrap();
    doc.set_occurrence_visible(occ2, false).unwrap();
    let r = regen(&doc);
    assert!(r.instances[r.occurrence_instance(occ).unwrap()].grounded);
    assert!(!r.instances[r.occurrence_instance(occ2).unwrap()].visible);

    // Activation is not an undoable edit; undo takes back the rest one by one.
    let undo_steps = doc.history().undo_len();
    doc.set_active_component(root).unwrap();
    assert_eq!(doc.history().undo_len(), undo_steps);
}

#[test]
fn new_component_from_bodies_moves_them_without_moving_them_on_screen() {
    let mut doc = Document::new();
    let root = doc.root_component();
    let a = block(&mut doc, root, 0.0, "10 mm");
    let b = block(&mut doc, root, 20.0, "5 mm");
    let r = regen(&doc);
    let body_b = r.bodies.iter().find(|x| x.id.feature == b).unwrap().id;
    let (part, _) = doc
        .new_component_from_bodies(root, "Lid", &[body_b], Placement::IDENTITY)
        .unwrap();
    assert_eq!(doc.body_component(body_b), Some(part));
    let r = regen(&doc);
    assert_eq!(r.body(body_b).unwrap().component, part);
    assert!((center_x(&r, b) - 25.0).abs() < 1e-9);
    assert_eq!(
        r.bodies
            .iter()
            .find(|x| x.id.feature == a)
            .unwrap()
            .component,
        root
    );
    // One undo step takes the whole thing back.
    doc.undo().unwrap();
    assert_eq!(doc.body_component(body_b), Some(root));
    assert!(doc.components().get(part).is_none());
}

#[test]
fn sketch_on_a_face_of_a_moved_component_lands_on_that_face() {
    let mut doc = Document::new();
    let root = doc.root_component();
    let (part, occ) = doc.add_component(root, "Part").unwrap();
    let feature = block(&mut doc, part, 0.0, "10 mm");
    let moved = Placement::from_isometry(&Rigid3::translation(0.0, 30.0, 0.0));
    doc.set_occurrence_placement(occ, moved).unwrap();
    let r = regen(&doc);
    // The top face of the block, now at y = 40.
    let body = r.bodies.iter().find(|b| b.id.feature == feature).unwrap();
    let (top, _) = body
        .solid
        .faces()
        .find(|(f, _)| match body.solid.face_surface(*f) {
            Some(c360_topology::geom::FaceSurface::Plane(p)) => {
                let n = if body.solid.face(*f).same_sense {
                    p.frame.z.into_inner()
                } else {
                    -p.frame.z.into_inner()
                };
                n.y > 0.9
            }
            _ => false,
        })
        .unwrap();
    let face_ref = r.face_ref(body.id, top).expect("named face");
    // A sketch in the root on that face sits at y = 40 in the world.
    let sketch = doc
        .add_feature(Feature {
            name: String::new(),
            component: root,
            kind: FeatureKind::Sketch(SketchData::new(PlaneRef::Face(face_ref))),
        })
        .unwrap();
    let r = regen(&doc);
    let frame = r.sketches[&sketch].frame;
    assert!((frame.origin.y - 40.0).abs() < 1e-9, "{:?}", frame.origin);
}

#[test]
fn move_and_copy_bodies() {
    use c360_model::feature::{MoveFeature, MoveTransform};
    let mut doc = Document::new();
    let root = doc.root_component();
    let a = block(&mut doc, root, 0.0, "10 mm");
    let body = regen(&doc).bodies[0].id;
    let mv = doc
        .transaction("Move", |doc| {
            let x = doc.length("20 mm")?;
            let y = doc.length("0 mm")?;
            let z = doc.length("0 mm")?;
            doc.add_feature(Feature {
                name: String::new(),
                component: root,
                kind: FeatureKind::Move(MoveFeature {
                    bodies: vec![body],
                    transform: MoveTransform::Translate { x, y, z },
                    copy: true,
                }),
            })
        })
        .unwrap();
    let r = regen(&doc);
    assert_eq!(r.status(mv), &c360_model::FeatureStatus::Ok);
    assert_eq!(r.bodies.len(), 2);
    assert!((center_x(&r, a) - 5.0).abs() < 1e-9);
    assert!((center_x(&r, mv) - 25.0).abs() < 1e-9);
    // Without Create Copy the body itself moves.
    let FeatureKind::Move(mut m) = doc.feature(mv).unwrap().feature.kind.clone() else {
        unreachable!()
    };
    m.copy = false;
    let mut f = doc.feature(mv).unwrap().feature.clone();
    f.kind = FeatureKind::Move(m);
    doc.update_feature(mv, f).unwrap();
    let r = regen(&doc);
    assert_eq!(r.bodies.len(), 1);
    assert!((center_x(&r, a) - 25.0).abs() < 1e-9);
}
