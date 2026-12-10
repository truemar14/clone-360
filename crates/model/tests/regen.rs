//! Regeneration through the real sketch solver and kernel.

use std::f64::consts::PI;

use c360_core_math::Tolerance;
use c360_kernel::{ModelingKernel, RustKernel};
use c360_model::feature::{
    BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart, RevolveExtent, RevolveFeature,
};
use c360_model::naming::{AxisRef, OriginAxis, OriginPlane};
use c360_model::sketch::{DimensionKind, SketchConstraint, SketchData, SketchDimension};
use c360_model::{
    Document, Feature, FeatureId, FeatureKind, FeatureStatus, PlaneRef, Regeneration, regenerate,
};

fn plane(doc: &Document, plane: OriginPlane) -> PlaneRef {
    PlaneRef::Origin {
        component: doc.root_component(),
        plane,
    }
}

fn add_sketch(doc: &mut Document, data: SketchData) -> FeatureId {
    doc.add_feature(Feature {
        name: String::new(),
        component: doc.root_component(),
        kind: FeatureKind::Sketch(data),
    })
    .unwrap()
}

fn regen(doc: &Document) -> Regeneration {
    regenerate(doc, &RustKernel)
}

/// Every region of a sketch, from a fresh regeneration.
fn all_profiles(doc: &Document, sketch: FeatureId) -> Vec<c360_model::sketch::ProfileRef> {
    regen(doc).sketches[&sketch]
        .regions
        .iter()
        .map(|r| r.reference.clone())
        .collect()
}

fn extrude(
    doc: &mut Document,
    profiles: Vec<c360_model::sketch::ProfileRef>,
    distance: &str,
    operation: BodyOperation,
    extent_all: bool,
) -> FeatureId {
    doc.transaction("Extrude", |doc| {
        let extent = if extent_all {
            ExtrudeExtent::All
        } else {
            ExtrudeExtent::Distance {
                distance: doc.length(distance)?,
            }
        };
        doc.add_feature(Feature {
            name: String::new(),
            component: doc.root_component(),
            kind: FeatureKind::Extrude(ExtrudeFeature {
                profiles,
                start: ExtrudeStart::Profile,
                extent,
                flip: false,
                taper: None,
                operation,
                targets: Vec::new(),
            }),
        })
    })
    .unwrap()
}

fn volume(regen: &Regeneration) -> f64 {
    let kernel = RustKernel;
    regen
        .bodies
        .iter()
        .map(|b| {
            kernel
                .mass_properties(&b.solid, Tolerance::DEFAULT)
                .unwrap()
                .volume
        })
        .sum()
}

#[test]
fn rectangle_on_the_ground_extrudes_upward() {
    let mut doc = Document::new();
    let mut data = SketchData::new(plane(&doc, OriginPlane::XZ));
    data.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    let sketch = add_sketch(&mut doc, data);
    let profiles = all_profiles(&doc, sketch);
    assert_eq!(profiles.len(), 1);
    let ext = extrude(&mut doc, profiles, "10", BodyOperation::NewBody, false);

    let r = regen(&doc);
    assert_eq!(r.status(sketch), &FeatureStatus::Ok);
    assert_eq!(r.status(ext), &FeatureStatus::Ok);
    assert_eq!(r.bodies.len(), 1);
    assert!((volume(&r) - 8000.0).abs() < 1e-6);
    let b = r.bodies[0].solid.bounding_box();
    assert!(
        b.min.y.abs() < 1e-9 && (b.max.y - 10.0).abs() < 1e-9,
        "{b:?}"
    );
    // Sketch y on the ground plane runs along −Z.
    assert!(
        (b.min.z + 20.0).abs() < 1e-9 && b.max.z.abs() < 1e-9,
        "{b:?}"
    );
}

#[test]
fn dimensions_drive_the_body_and_parameters_update_it() {
    let mut doc = Document::new();
    doc.add_user_parameter("width", "30 mm", c360_model::Unit::Millimeter, "")
        .unwrap();
    let mut data = SketchData::new(plane(&doc, OriginPlane::XY));
    let lines = data.add_rectangle([0.0, 0.0], [10.0, 10.0]);
    data.constraints.extend([
        SketchConstraint::Horizontal(lines[0]),
        SketchConstraint::Horizontal(lines[2]),
        SketchConstraint::Vertical(lines[1]),
        SketchConstraint::Vertical(lines[3]),
    ]);
    let w = doc.length("width").unwrap();
    let h = doc.length("width / 2").unwrap();
    data.dimensions.push(SketchDimension {
        kind: DimensionKind::Length(lines[0]),
        param: w,
    });
    data.dimensions.push(SketchDimension {
        kind: DimensionKind::Length(lines[1]),
        param: h,
    });
    let sketch = add_sketch(&mut doc, data);
    let ext = {
        let p = all_profiles(&doc, sketch);
        extrude(&mut doc, p, "5", BodyOperation::NewBody, false)
    };
    let r = regen(&doc);
    assert_eq!(r.status(ext), &FeatureStatus::Ok);
    assert!((volume(&r) - 30.0 * 15.0 * 5.0).abs() < 1e-6);
    let g = &r.sketches[&sketch];
    assert_eq!(g.report.dof, Some(2), "free to translate");

    let width = doc.parameters().by_name("width").unwrap().id;
    doc.set_parameter_expression(width, "50").unwrap();
    let r = regen(&doc);
    assert!((volume(&r) - 50.0 * 25.0 * 5.0).abs() < 1e-6);
}

#[test]
fn cut_through_all_and_feature_flags() {
    let mut doc = Document::new();
    let mut base = SketchData::new(plane(&doc, OriginPlane::XY));
    base.add_rectangle([0.0, 0.0], [40.0, 40.0]);
    let base = add_sketch(&mut doc, base);
    let pad = {
        let p = all_profiles(&doc, base);
        extrude(&mut doc, p, "10", BodyOperation::NewBody, false)
    };
    let mut hole = SketchData::new(plane(&doc, OriginPlane::XY));
    hole.add_rectangle([10.0, 10.0], [20.0, 20.0]);
    let hole = add_sketch(&mut doc, hole);
    let cut = {
        let p = all_profiles(&doc, hole);
        extrude(&mut doc, p, "", BodyOperation::Cut, true)
    };
    let r = regen(&doc);
    assert_eq!(r.status(cut), &FeatureStatus::Ok, "{:?}", r.status(cut));
    assert!((volume(&r) - (1600.0 - 100.0) * 10.0).abs() < 1e-6);

    // Suppressing the cut restores the full block.
    doc.set_suppressed(cut, true).unwrap();
    let r = regen(&doc);
    assert_eq!(r.status(cut), &FeatureStatus::Suppressed);
    assert!((volume(&r) - 16000.0).abs() < 1e-6);
    doc.set_suppressed(cut, false).unwrap();

    // Rolling back before the pad leaves nothing to cut: the cut is rolled back too.
    doc.roll_back_to(pad).unwrap();
    let r = regen(&doc);
    assert!(r.bodies.is_empty());
    assert_eq!(r.status(pad), &FeatureStatus::RolledBack);
    doc.roll_to_end().unwrap();

    // Deleting the pad makes the cut fail with a message, without stopping the timeline.
    doc.delete_feature(pad).unwrap();
    let r = regen(&doc);
    assert!(r.status(cut).is_error(), "{:?}", r.status(cut));
    assert_eq!(r.status(hole), &FeatureStatus::Ok);
}

#[test]
fn full_revolve_about_the_y_axis() {
    let mut doc = Document::new();
    let mut data = SketchData::new(plane(&doc, OriginPlane::XY));
    data.add_rectangle([10.0, 0.0], [20.0, 10.0]);
    let sketch = add_sketch(&mut doc, data);
    let profiles = all_profiles(&doc, sketch);
    let rev = doc
        .add_feature(Feature {
            name: String::new(),
            component: doc.root_component(),
            kind: FeatureKind::Revolve(RevolveFeature {
                profiles,
                axis: AxisRef::Origin {
                    component: doc.root_component(),
                    axis: OriginAxis::Y,
                },
                extent: RevolveExtent::Full,
                operation: BodyOperation::NewBody,
                targets: Vec::new(),
            }),
        })
        .unwrap();
    let r = regen(&doc);
    assert_eq!(r.status(rev), &FeatureStatus::Ok, "{:?}", r.status(rev));
    let v = volume(&r);
    let exact = PI * (400.0 - 100.0) * 10.0;
    assert!((v - exact).abs() / exact < 0.02, "{v} vs {exact}");
}

#[test]
fn overlapping_circles_give_three_distinct_regions() {
    let mut doc = Document::new();
    let mut data = SketchData::new(plane(&doc, OriginPlane::XY));
    data.add_circle([0.0, 0.0], 10.0);
    data.add_circle([12.0, 0.0], 10.0);
    let sketch = add_sketch(&mut doc, data);
    let r = regen(&doc);
    let g = &r.sketches[&sketch];
    assert_eq!(g.regions.len(), 3);
    // All three are bounded by both circles; the seed point tells them apart.
    for region in &g.regions {
        let found = g.find_region(&region.reference).unwrap();
        assert_eq!(found.reference, region.reference);
    }
}

#[test]
fn intersect_with_two_separate_profiles_keeps_both_overlaps() {
    let mut doc = Document::new();
    let mut base = SketchData::new(plane(&doc, OriginPlane::XY));
    base.add_rectangle([0.0, 0.0], [60.0, 20.0]);
    let base = add_sketch(&mut doc, base);
    let p = all_profiles(&doc, base);
    extrude(&mut doc, p, "10", BodyOperation::NewBody, false);

    // Two disjoint 10×10 squares over the 60×20 block, taller than it.
    let mut tools = SketchData::new(plane(&doc, OriginPlane::XY));
    tools.add_rectangle([5.0, 5.0], [15.0, 15.0]);
    tools.add_rectangle([40.0, 5.0], [50.0, 15.0]);
    let tools = add_sketch(&mut doc, tools);
    let p = all_profiles(&doc, tools);
    assert_eq!(p.len(), 2);
    let cut = extrude(&mut doc, p, "30", BodyOperation::Intersect, false);

    let r = regen(&doc);
    assert!(!r.status(cut).is_error(), "{:?}", r.status(cut));
    // Two 10×10×10 pieces survive, not the empty t1 ∩ t2.
    assert!((volume(&r) - 2000.0).abs() < 1e-6, "{}", volume(&r));
}
