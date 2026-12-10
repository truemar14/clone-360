//! Timeline editing, parameters and undo/redo through the public `Document` API.

use c360_model::feature::{BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart};
use c360_model::naming::OriginPlane;
use c360_model::sketch::{ProfileRef, SketchData};
use c360_model::{Document, Feature, FeatureId, FeatureKind, ModelError, PlaneRef, Unit};

fn sketch(doc: &mut Document) -> FeatureId {
    let mut data = SketchData::new(PlaneRef::Origin {
        component: doc.root_component(),
        plane: OriginPlane::XY,
    });
    data.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    doc.add_feature(Feature {
        name: String::new(),
        component: doc.root_component(),
        kind: FeatureKind::Sketch(data),
    })
    .unwrap()
}

fn extrude(doc: &mut Document, sketch: FeatureId, distance: &str) -> FeatureId {
    let curves = match &doc.feature(sketch).unwrap().feature.kind {
        FeatureKind::Sketch(s) => s
            .entities
            .iter()
            .filter(|(_, e)| matches!(e, c360_model::sketch::SketchEntity::Curve { .. }))
            .map(|(id, _)| *id)
            .collect(),
        _ => unreachable!(),
    };
    doc.transaction("Extrude", |doc| {
        let distance = doc.length(distance)?;
        doc.add_feature(Feature {
            name: String::new(),
            component: doc.root_component(),
            kind: FeatureKind::Extrude(ExtrudeFeature {
                profiles: vec![ProfileRef::new(sketch, curves, None)],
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

fn names(doc: &Document) -> Vec<String> {
    doc.timeline()
        .iter()
        .map(|id| doc.feature(*id).unwrap().feature.name.clone())
        .collect()
}

#[test]
fn features_get_default_names_and_own_their_parameters() {
    let mut doc = Document::new();
    let s = sketch(&mut doc);
    let e = extrude(&mut doc, s, "10 mm");
    assert_eq!(names(&doc), ["Sketch1", "Extrude1"]);
    assert_eq!(doc.marker(), 2);

    let d1 = doc.parameters().by_name("d1").unwrap().id;
    assert_eq!(doc.parameter_value(d1), Ok(10.0));
    assert_eq!(
        doc.parameters().get(d1).unwrap().kind,
        c360_model::params::ParamKind::Model { owner: Some(e) }
    );

    doc.delete_feature(e).unwrap();
    assert!(doc.parameters().by_name("d1").is_none());
    assert_eq!(names(&doc), ["Sketch1"]);
}

#[test]
fn user_parameters_drive_model_parameters() {
    let mut doc = Document::new();
    let width = doc
        .add_user_parameter("width", "40 mm", Unit::Millimeter, "overall width")
        .unwrap();
    let s = sketch(&mut doc);
    extrude(&mut doc, s, "width / 4");
    let d1 = doc.parameters().by_name("d1").unwrap().id;
    assert_eq!(doc.parameter_value(d1), Ok(10.0));

    doc.set_parameter_expression(width, "2 in").unwrap();
    assert!((doc.parameter_value(d1).unwrap() - 12.7).abs() < 1e-12);

    // A cycle through a model parameter is rejected and changes nothing.
    let err = doc.set_parameter_expression(width, "d1 * 4").unwrap_err();
    assert!(matches!(
        err,
        ModelError::Param(c360_model::params::ParamError::Cycle(_))
    ));
    assert_eq!(doc.parameters().get(width).unwrap().expression, "2 in");

    // Renames rewrite references; deletion is refused while referenced.
    doc.rename_parameter(width, "w").unwrap();
    assert_eq!(doc.parameters().get(d1).unwrap().expression, "w / 4");
    assert!(doc.delete_parameter(width).is_err());
}

#[test]
fn wrong_dimension_and_forward_references_are_rejected() {
    let mut doc = Document::new();
    let s = sketch(&mut doc);
    let angle = doc.angle("30").unwrap();
    let err = doc
        .add_feature(Feature {
            name: String::new(),
            component: doc.root_component(),
            kind: FeatureKind::Extrude(ExtrudeFeature {
                profiles: vec![ProfileRef {
                    sketch: s,
                    curves: vec![],
                    seed: None,
                }],
                start: ExtrudeStart::Profile,
                extent: ExtrudeExtent::Distance { distance: angle },
                flip: false,
                taper: None,
                operation: BodyOperation::NewBody,
                targets: Vec::new(),
            }),
        })
        .unwrap_err();
    assert!(matches!(err, ModelError::WrongDimension { .. }));

    // Inserting a feature before the sketch it uses is refused.
    let distance = doc.length("5").unwrap();
    let err = doc
        .insert_feature(
            0,
            Feature {
                name: String::new(),
                component: doc.root_component(),
                kind: FeatureKind::Extrude(ExtrudeFeature {
                    profiles: vec![ProfileRef {
                        sketch: s,
                        curves: vec![],
                        seed: None,
                    }],
                    start: ExtrudeStart::Profile,
                    extent: ExtrudeExtent::Distance { distance },
                    flip: false,
                    taper: None,
                    operation: BodyOperation::NewBody,
                    targets: Vec::new(),
                }),
            },
        )
        .unwrap_err();
    assert!(matches!(err, ModelError::BadDependency { .. }));
}

#[test]
fn reorder_respects_dependencies() {
    let mut doc = Document::new();
    let s1 = sketch(&mut doc);
    let e1 = extrude(&mut doc, s1, "10");
    let s2 = sketch(&mut doc);
    assert_eq!(names(&doc), ["Sketch1", "Extrude1", "Sketch2"]);

    // Sketch2 does not depend on Extrude1, so it may move before it, or to the front.
    doc.move_feature(s2, 1).unwrap();
    assert_eq!(names(&doc), ["Sketch1", "Sketch2", "Extrude1"]);
    doc.move_feature(s2, 0).unwrap();
    assert_eq!(names(&doc), ["Sketch2", "Sketch1", "Extrude1"]);

    // Extrude1 uses Sketch1, so it cannot go before it, nor Sketch1 after it.
    assert!(matches!(
        doc.move_feature(e1, 1),
        Err(ModelError::Reorder { .. })
    ));
    assert!(matches!(
        doc.move_feature(s1, 2),
        Err(ModelError::Reorder { .. })
    ));
    assert_eq!(doc.dependents(s1), [e1]);
}

#[test]
fn marker_rollback_and_insert_at_marker() {
    let mut doc = Document::new();
    let s1 = sketch(&mut doc);
    let e1 = extrude(&mut doc, s1, "10");
    doc.roll_back_to(e1).unwrap();
    assert_eq!(doc.marker(), 1);

    // New features go in at the marker, before the rolled-back extrude.
    let s2 = sketch(&mut doc);
    assert_eq!(doc.timeline(), [s1, s2, e1]);
    assert_eq!(doc.marker(), 2);
    doc.roll_to_end().unwrap();
    assert_eq!(doc.marker(), 3);
    assert!(doc.set_marker(4).is_err());
}

#[test]
fn undo_redo_round_trip_with_groups() {
    let mut doc = Document::new();
    let s = sketch(&mut doc);
    let e = extrude(&mut doc, s, "10 mm");
    doc.set_suppressed(e, true).unwrap();
    let snapshot = doc.data().clone();
    assert_eq!(doc.history().undo_len(), 3);
    assert_eq!(doc.history().undo_label(), Some("Suppress Extrude1"));

    // Undo the suppression, then the whole extrude transaction (parameter + feature).
    assert!(doc.undo().unwrap());
    assert!(!doc.feature(e).unwrap().suppressed);
    assert!(doc.undo().unwrap());
    assert_eq!(doc.timeline(), [s]);
    assert!(doc.parameters().is_empty());
    assert!(doc.undo().unwrap());
    assert!(doc.timeline().is_empty());
    assert!(!doc.undo().unwrap());

    // Redo everything and arrive at exactly the same data.
    while doc.redo().unwrap() {}
    assert_eq!(doc.data(), &snapshot);
    assert_eq!(doc.history().redo_len(), 0);

    // A new edit clears the redo stack.
    doc.undo().unwrap();
    doc.rename_feature(s, "Base").unwrap();
    assert!(!doc.redo().unwrap());
}

#[test]
fn manual_groups_nest_and_failed_transactions_roll_back() {
    let mut doc = Document::new();
    doc.begin_group("Setup");
    doc.add_user_parameter("a", "1", Unit::Millimeter, "")
        .unwrap();
    doc.begin_group("Inner");
    doc.add_user_parameter("b", "a * 2", Unit::Millimeter, "")
        .unwrap();
    assert!(matches!(doc.undo(), Err(ModelError::GroupOpen)));
    doc.end_group();
    doc.end_group();
    assert_eq!(doc.history().undo_len(), 1);
    doc.undo().unwrap();
    assert!(doc.parameters().is_empty());
    doc.redo().unwrap();
    assert_eq!(doc.parameters().len(), 2);

    let result: Result<(), ModelError> = doc.transaction("Broken", |doc| {
        doc.add_user_parameter("c", "3", Unit::Millimeter, "")?;
        doc.add_user_parameter("c", "4", Unit::Millimeter, "")?; // duplicate name
        Ok(())
    });
    assert!(result.is_err());
    assert!(doc.parameters().by_name("c").is_none());
    assert_eq!(doc.history().undo_len(), 1);
}

#[test]
fn components_nest_and_undo() {
    let mut doc = Document::new();
    let root = doc.root_component();
    let (wheel, occ) = doc.add_component(root, "Wheel").unwrap();
    doc.rename_component(wheel, "Front wheel").unwrap();
    assert_eq!(doc.components().get(wheel).unwrap().name, "Front wheel");
    assert_eq!(doc.components().get(root).unwrap().occurrences.len(), 1);
    doc.delete_occurrence(occ).unwrap();
    assert!(doc.components().get(wheel).is_none());
    doc.undo().unwrap();
    doc.undo().unwrap();
    doc.undo().unwrap();
    assert_eq!(doc.components().iter().count(), 1);
}

#[test]
fn moves_may_not_cross_the_marker() {
    let mut doc = Document::new();
    let a = sketch(&mut doc);
    let _b = sketch(&mut doc);
    let c = sketch(&mut doc);
    doc.set_marker(2).unwrap();
    assert!(matches!(
        doc.move_feature(a, 2),
        Err(ModelError::Reorder { .. })
    ));
    assert!(matches!(
        doc.move_feature(c, 0),
        Err(ModelError::Reorder { .. })
    ));
    doc.move_feature(a, 1).unwrap();
    assert_eq!(names(&doc), ["Sketch2", "Sketch1", "Sketch3"]);
}

#[test]
fn deleting_a_feature_keeps_parameters_others_still_use() {
    let mut doc = Document::new();
    let s = sketch(&mut doc);
    let e1 = extrude(&mut doc, s, "10");
    let d1 = doc.parameters().by_name("d1").unwrap().id;
    // A second extrude reuses d1, and a user parameter references it.
    let mut second = doc.feature(e1).unwrap().feature.clone();
    second.name = String::new();
    let e2 = doc.add_feature(second).unwrap();
    doc.add_user_parameter("twice", "d1 * 2", Unit::Millimeter, "")
        .unwrap();

    doc.delete_feature(e1).unwrap();
    assert_eq!(
        doc.parameters().get(d1).unwrap().kind,
        c360_model::params::ParamKind::Model { owner: Some(e2) }
    );
    doc.delete_feature(e2).unwrap();
    assert_eq!(
        doc.parameters().get(d1).unwrap().kind,
        c360_model::params::ParamKind::User
    );
}

#[test]
fn features_cannot_be_renamed_to_empty_or_taken_names() {
    let mut doc = Document::new();
    let a = sketch(&mut doc);
    sketch(&mut doc);
    assert!(doc.rename_feature(a, "").is_err());
    assert!(matches!(
        doc.rename_feature(a, "Sketch2"),
        Err(ModelError::NameTaken(_))
    ));
}

#[test]
fn aborting_a_group_reverts_it_without_a_history_step() {
    let mut doc = Document::new();
    let before = doc.history().undo_len();
    doc.begin_group("Extrude");
    let s = sketch(&mut doc);
    extrude(&mut doc, s, "10");
    assert_eq!(doc.timeline().len(), 2);
    assert!(doc.abort_group());
    assert!(doc.timeline().is_empty());
    assert_eq!(doc.parameters().len(), 0);
    assert_eq!(doc.history().undo_len(), before);
    assert!(!doc.abort_group(), "nothing left open");
}
