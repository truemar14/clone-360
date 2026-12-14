//! `.c360` round trips of documents with a real timeline, through the public API.

use std::io::Cursor;

use c360_io::native::{self, NativeFile};
use c360_model::feature::{BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart};
use c360_model::naming::OriginPlane;
use c360_model::sketch::{ProfileRef, SketchData, SketchEntity};
use c360_model::{BodyId, Document, Feature, FeatureKind, PlaneRef, Unit};

fn design() -> Document {
    let mut doc = Document::new();
    doc.add_user_parameter("depth", "12 mm", Unit::Millimeter, "")
        .unwrap();
    let mut data = SketchData::new(PlaneRef::Origin {
        component: doc.root_component(),
        plane: OriginPlane::XY,
    });
    data.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    let curves = data
        .entities
        .iter()
        .filter(|(_, e)| matches!(e, SketchEntity::Curve { .. }))
        .map(|(id, _)| *id)
        .collect();
    let sketch = doc
        .add_feature(Feature {
            name: String::new(),
            component: doc.root_component(),
            kind: FeatureKind::Sketch(data),
        })
        .unwrap();
    let extrude = doc
        .transaction("Extrude", |doc| {
            let distance = doc.length("depth * 2")?;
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
        .unwrap();
    doc.rename_feature(extrude, "Base plate").unwrap();
    doc.rename_body(
        BodyId {
            feature: extrude,
            index: 0,
        },
        Some("Plate"),
    )
    .unwrap();
    doc.add_component(doc.root_component(), "Bracket").unwrap();
    doc.set_suppressed(extrude, true).unwrap();
    doc.roll_back_to(extrude).unwrap();
    doc
}

#[test]
fn timeline_with_sketch_and_extrude_round_trips() {
    let doc = design();
    let mut bytes = Cursor::new(Vec::new());
    native::write(&NativeFile::new(&doc), &mut bytes).unwrap();
    bytes.set_position(0);
    let back = native::read(bytes).unwrap();
    assert!(back.warnings.is_empty(), "{:?}", back.warnings);
    let reopened = back.into_document();
    assert_eq!(reopened.data(), doc.data());
    assert_eq!(reopened.marker(), 1);
    let extrude = reopened.feature_by_name("Base plate").unwrap();
    assert!(reopened.feature(extrude).unwrap().suppressed);
    let d1 = reopened.parameters().by_name("d1").unwrap().id;
    assert_eq!(reopened.parameter_value(d1), Ok(24.0));
}

#[test]
fn reopened_documents_keep_allocating_fresh_ids() {
    let doc = design();
    let mut bytes = Cursor::new(Vec::new());
    native::write(&NativeFile::new(&doc), &mut bytes).unwrap();
    bytes.set_position(0);
    let mut reopened = native::read(bytes).unwrap().into_document();
    let before: Vec<_> = reopened.timeline().to_vec();
    reopened.roll_to_end().unwrap();
    let new = reopened
        .add_user_parameter("gap", "1 mm", Unit::Millimeter, "")
        .unwrap();
    assert!(reopened.parameters().iter().filter(|p| p.id == new).count() == 1);
    assert_eq!(reopened.timeline(), before);
}

fn round_trip(doc: &Document) -> Result<Document, c360_io::IoError> {
    let mut bytes = Cursor::new(Vec::new());
    native::write(&NativeFile::new(doc), &mut bytes)?;
    bytes.set_position(0);
    Ok(native::read(bytes)?.into_document())
}

fn sketch_with_corner(corner: [f64; 2]) -> Document {
    let mut doc = Document::new();
    let mut data = SketchData::new(PlaneRef::Origin {
        component: doc.root_component(),
        plane: OriginPlane::XZ,
    });
    data.add_rectangle(corner, [1.0, 1.0]);
    doc.add_feature(Feature {
        name: String::new(),
        component: doc.root_component(),
        kind: FeatureKind::Sketch(data),
    })
    .unwrap();
    doc
}

#[test]
fn body_names_round_trip() {
    let doc = design();
    let back = round_trip(&doc).unwrap();
    assert_eq!(back.data().body_names.len(), 1);
    assert_eq!(back.data().body_names, doc.data().body_names);
}

#[test]
fn coordinates_survive_save_and_open_bit_for_bit() {
    let awkward = [
        0.1 + 0.2,
        -1.0 / 3.0,
        1e-300,
        123_456.789_012_345_68,
        f64::MIN_POSITIVE,
    ];
    for x in awkward {
        let doc = sketch_with_corner([x, -x]);
        let once = round_trip(&doc).unwrap();
        let twice = round_trip(&once).unwrap();
        assert_eq!(once.data(), doc.data(), "{x:e}");
        assert_eq!(twice.data(), doc.data(), "{x:e}");
    }
}

#[test]
fn designs_that_cannot_be_reopened_are_not_saved() {
    for bad in [f64::NAN, f64::INFINITY] {
        let doc = sketch_with_corner([bad, 0.0]);
        let err = round_trip(&doc).unwrap_err().to_string();
        assert!(err.contains("cannot be saved"), "{err}");
    }
}

#[test]
fn components_round_trip() {
    use c360_model::Placement;
    let mut doc = design();
    let root = doc.root_component();
    let body = BodyId {
        feature: doc.timeline()[1],
        index: 0,
    };
    let (part, occ) = doc
        .new_component_from_bodies(root, "Part", &[body], Placement::IDENTITY)
        .unwrap();
    doc.set_occurrence_placement(
        occ,
        Placement {
            translation: [10.0, 20.0, 30.0],
            ..Placement::IDENTITY
        },
    )
    .unwrap();
    doc.set_occurrence_grounded(occ, true).unwrap();
    doc.add_occurrence(root, part, Placement::IDENTITY).unwrap();
    doc.set_active_component(part).unwrap();
    let back = round_trip(&doc).unwrap();
    assert_eq!(back.data().components, doc.data().components);
    assert_eq!(back.data().body_components, doc.data().body_components);
    assert_eq!(back.active_component(), part);
    assert_eq!(back.body_component(body), Some(part));
}
