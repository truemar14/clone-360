//! `.c360` round trips of documents with a real timeline, through the public API.

use std::io::Cursor;

use c360_io::native::{self, NativeFile};
use c360_model::feature::{BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart};
use c360_model::naming::OriginPlane;
use c360_model::sketch::{ProfileRef, SketchData, SketchEntity};
use c360_model::{Document, Feature, FeatureKind, PlaneRef, Unit};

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
                    profiles: vec![ProfileRef { sketch, curves }],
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
