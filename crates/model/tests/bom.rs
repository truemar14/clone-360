//! Bill of materials: quantities from placed copies, materials from components and
//! bodies, masses from volume and density, and the CSV export.

use c360_core_math::Rigid3;
use c360_kernel::RustKernel;
use c360_model::bom::{self, MIXED};
use c360_model::feature::{BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart};
use c360_model::naming::OriginPlane;
use c360_model::sketch::SketchData;
use c360_model::{
    BodyId, ComponentId, Document, Feature, FeatureKind, Placement, PlaneRef, Regeneration,
    material, regenerate,
};

fn regen(doc: &Document) -> Regeneration {
    regenerate(doc, &RustKernel)
}

/// A `w` × `w` × `h` mm block in `component`; returns its body.
fn block(doc: &mut Document, component: ComponentId, x: f64, w: f64, h: f64) -> BodyId {
    let mut data = SketchData::new(PlaneRef::Origin {
        component,
        plane: OriginPlane::XZ,
    });
    data.add_rectangle([x, 0.0], [x + w, w]);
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
    let distance = doc.length(&format!("{h} mm")).unwrap();
    let extrude = doc
        .add_feature(Feature {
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
        .unwrap();
    regen(doc)
        .bodies
        .iter()
        .find(|b| b.id.feature == extrude)
        .unwrap()
        .id
}

#[test]
fn rows_count_copies_and_weigh_bodies_by_material() {
    let mut doc = Document::new();
    let root = doc.root_component();
    let (plate, _) = doc.add_component(root, "Plate").unwrap();
    let (pin, _) = doc.add_component(root, "Pin").unwrap();
    let (_empty, _) = doc.add_component(root, "Subassembly").unwrap();
    block(&mut doc, plate, 0.0, 10.0, 10.0); // 1000 mm³
    let a = block(&mut doc, pin, 0.0, 2.0, 5.0); // 20 mm³
    let b = block(&mut doc, pin, 10.0, 2.0, 5.0); // 20 mm³
    for x in [20.0, 40.0] {
        doc.add_occurrence(
            root,
            pin,
            Placement::from_isometry(&Rigid3::translation(x, 0.0, 0.0)),
        )
        .unwrap();
    }
    doc.set_component_material(plate, Some("Aluminum 6061"))
        .unwrap();
    doc.set_part_number(pin, "P-6").unwrap();

    let r = regen(&doc);
    let rows = bom::bill_of_materials(&doc, &r, &RustKernel);
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Plate", "Pin", "Subassembly"], "root has no bodies");
    let (p, q, s) = (&rows[0], &rows[1], &rows[2]);
    assert_eq!((p.quantity, q.quantity, s.quantity), (1, 3, 1));
    assert_eq!(p.material, "Aluminum 6061");
    assert!((p.volume - 1000.0).abs() < 1e-6, "{}", p.volume);
    assert!((p.mass - 2.70).abs() < 1e-9, "{}", p.mass);
    assert_eq!(q.material, material::DEFAULT.name);
    assert!((q.mass - 40.0 * 7.85 / 1000.0).abs() < 1e-9, "{}", q.mass);
    assert!((q.total_mass() - 3.0 * q.mass).abs() < 1e-12);
    assert_eq!(q.part_number, "P-6");
    assert_eq!((s.material.as_str(), s.mass), ("", 0.0));

    // One pin body in brass: the pin is mixed, and heavier.
    doc.set_body_material(a, Some("Brass")).unwrap();
    let rows = bom::bill_of_materials(&doc, &regen(&doc), &RustKernel);
    assert_eq!(rows[1].material, MIXED);
    assert!((rows[1].mass - 20.0 * (7.85 + 8.50) / 1000.0).abs() < 1e-9);
    // Both: brass again.
    doc.set_body_material(b, Some("Brass")).unwrap();
    let rows = bom::bill_of_materials(&doc, &regen(&doc), &RustKernel);
    assert_eq!(rows[1].material, "Brass");

    // Undo restores the earlier assignments, and they survive a save.
    doc.undo().unwrap();
    assert_eq!(material::of_body(&doc, b, pin).name, "Steel");
    let json = serde_json::to_string(doc.data()).unwrap();
    let back: c360_model::DocumentData = serde_json::from_str(&json).unwrap();
    assert_eq!(
        back.body_materials.get(&a).map(String::as_str),
        Some("Brass")
    );
    assert_eq!(
        back.components.get(plate).unwrap().material.as_deref(),
        Some("Aluminum 6061")
    );

    let csv = bom::to_csv(&rows);
    assert!(csv.starts_with("Item,Part Number,Name,Quantity"));
    assert!(csv.contains("\r\n2,P-6,Pin,3,Brass,"), "{csv}");
}
