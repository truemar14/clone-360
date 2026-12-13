//! Construction planes, axes and points through regeneration.

use c360_core_math::{Point3, Vector3};
use c360_kernel::RustKernel;
use c360_model::feature::{AxisDefinition, PlaneDefinition, PointDefinition};
use c360_model::naming::{AxisRef, OriginAxis, OriginPlane, PointRef};
use c360_model::sketch::SketchData;
use c360_model::{Document, Feature, FeatureId, FeatureKind, FeatureStatus, PlaneRef, regenerate};

fn origin_plane(doc: &Document, plane: OriginPlane) -> PlaneRef {
    PlaneRef::Origin {
        component: doc.root_component(),
        plane,
    }
}

fn origin_axis(doc: &Document, axis: OriginAxis) -> AxisRef {
    AxisRef::Origin {
        component: doc.root_component(),
        axis,
    }
}

fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
    doc.add_feature(Feature {
        name: String::new(),
        component: doc.root_component(),
        kind,
    })
    .unwrap()
}

fn close(a: Point3, b: Point3) -> bool {
    (a - b).norm() < 1e-9
}

fn parallel(a: Vector3, b: Vector3) -> bool {
    a.normalize().cross(&b.normalize()).norm() < 1e-9
}

#[test]
fn planes_of_every_kind() {
    let mut doc = Document::new();
    let ground = origin_plane(&doc, OriginPlane::XZ);
    let front = origin_plane(&doc, OriginPlane::XY);
    let x_axis = origin_axis(&doc, OriginAxis::X);
    let root = PointRef::Origin(doc.root_component());
    let d = doc.length("10 mm").unwrap();
    let offset = add(
        &mut doc,
        FeatureKind::ConstructionPlane(PlaneDefinition::Offset {
            plane: ground.clone(),
            distance: d,
        }),
    );
    let mid = add(
        &mut doc,
        FeatureKind::ConstructionPlane(PlaneDefinition::Midplane {
            a: ground.clone(),
            b: PlaneRef::Construction(offset),
        }),
    );
    let bisector = add(
        &mut doc,
        FeatureKind::ConstructionPlane(PlaneDefinition::Midplane {
            a: ground.clone(),
            b: front.clone(),
        }),
    );
    let angle = doc.angle("90 deg").unwrap();
    let tilted = add(
        &mut doc,
        FeatureKind::ConstructionPlane(PlaneDefinition::AtAngle {
            plane: ground.clone(),
            axis: x_axis.clone(),
            angle,
        }),
    );
    let mut sketch = SketchData::new(ground.clone());
    let p1 = sketch.add_point(10.0, 0.0);
    let p2 = sketch.add_point(0.0, 10.0);
    let s = add(&mut doc, FeatureKind::Sketch(sketch));
    let three = add(
        &mut doc,
        FeatureKind::ConstructionPlane(PlaneDefinition::ThreePoints {
            a: root,
            b: PointRef::SketchPoint {
                sketch: s,
                point: p1,
            },
            c: PointRef::SketchPoint {
                sketch: s,
                point: p2,
            },
        }),
    );
    let normal = add(
        &mut doc,
        FeatureKind::ConstructionPlane(PlaneDefinition::NormalToAxis {
            axis: x_axis.clone(),
            point: PointRef::SketchPoint {
                sketch: s,
                point: p1,
            },
        }),
    );

    let ten = doc.angle("10 deg").unwrap();
    let leaning = add(
        &mut doc,
        FeatureKind::ConstructionPlane(PlaneDefinition::AtAngle {
            plane: ground.clone(),
            axis: x_axis.clone(),
            angle: ten,
        }),
    );
    let half_way = add(
        &mut doc,
        FeatureKind::ConstructionPlane(PlaneDefinition::Midplane {
            a: ground.clone(),
            b: PlaneRef::Construction(leaning),
        }),
    );

    let r = regenerate(&doc, &RustKernel);
    // Between ground and a plane leaning 10° the midplane leans 5°.
    let tilt = r.planes[&half_way]
        .z
        .dot(&Vector3::y())
        .abs()
        .acos()
        .to_degrees();
    assert!((tilt - 5.0).abs() < 1e-9, "{tilt}");
    for f in [offset, mid, bisector, tilted, s, three, normal] {
        assert_eq!(r.status(f), &FeatureStatus::Ok, "{f:?}");
    }
    let y = Vector3::y();
    assert!(close(r.planes[&offset].origin, Point3::new(0.0, 10.0, 0.0)));
    assert!((r.planes[&mid].origin.y - 5.0).abs() < 1e-9);
    assert!(parallel(r.planes[&mid].z.into_inner(), y));
    // Ground (normal +Y) and front (normal +Z) meet along X; the bisector leans 45°.
    let b = r.planes[&bisector];
    assert!(b.z.dot(&Vector3::x()).abs() < 1e-9);
    assert!((b.z.dot(&y).abs() - 0.5f64.sqrt()).abs() < 1e-9);
    assert!(b.origin.y.abs() < 1e-9 && b.origin.z.abs() < 1e-9);
    // Ground turned 90° about X stands upright, facing ±Z.
    assert!(parallel(r.planes[&tilted].z.into_inner(), Vector3::z()));
    // The three points lie on the ground, so the plane is the ground.
    assert!(parallel(r.planes[&three].z.into_inner(), y));
    let n = r.planes[&normal];
    assert!(parallel(n.z.into_inner(), Vector3::x()));
    assert!((n.origin.x - 10.0).abs() < 1e-9);
}

#[test]
fn axes_and_points() {
    let mut doc = Document::new();
    let ground = origin_plane(&doc, OriginPlane::XZ);
    let right = origin_plane(&doc, OriginPlane::YZ);
    let front = origin_plane(&doc, OriginPlane::XY);
    let d = doc.length("5 mm").unwrap();
    let lifted = add(
        &mut doc,
        FeatureKind::ConstructionPlane(PlaneDefinition::Offset {
            plane: ground.clone(),
            distance: d,
        }),
    );
    let mut sketch = SketchData::new(front.clone());
    let a = sketch.add_point(0.0, 0.0);
    let b = sketch.add_point(3.0, 4.0);
    let s = add(&mut doc, FeatureKind::Sketch(sketch));
    let two_points = add(
        &mut doc,
        FeatureKind::ConstructionAxis(AxisDefinition::TwoPoints {
            a: PointRef::SketchPoint {
                sketch: s,
                point: a,
            },
            b: PointRef::SketchPoint {
                sketch: s,
                point: b,
            },
        }),
    );
    let two_planes = add(
        &mut doc,
        FeatureKind::ConstructionAxis(AxisDefinition::TwoPlanes {
            a: PlaneRef::Construction(lifted),
            b: right.clone(),
        }),
    );
    let corner = add(
        &mut doc,
        FeatureKind::ConstructionPoint(PointDefinition::ThreePlanes {
            a: PlaneRef::Construction(lifted),
            b: right.clone(),
            c: front.clone(),
        }),
    );
    let pierce = add(
        &mut doc,
        FeatureKind::ConstructionPoint(PointDefinition::AxisPlane {
            axis: AxisRef::Construction(two_points),
            plane: PlaneRef::Construction(lifted),
        }),
    );
    let parallel_planes = add(
        &mut doc,
        FeatureKind::ConstructionAxis(AxisDefinition::TwoPlanes {
            a: ground.clone(),
            b: PlaneRef::Construction(lifted),
        }),
    );

    let r = regenerate(&doc, &RustKernel);
    for f in [two_points, two_planes, corner, pierce] {
        assert_eq!(r.status(f), &FeatureStatus::Ok, "{f:?}");
    }
    let axis = r.axes[&two_points];
    assert!(parallel(
        axis.direction.into_inner(),
        Vector3::new(3.0, 4.0, 0.0)
    ));
    // y = 5 meets x = 0 along Z.
    let line = r.axes[&two_planes];
    assert!(parallel(line.direction.into_inner(), Vector3::z()));
    assert!(line.origin.x.abs() < 1e-9 && (line.origin.y - 5.0).abs() < 1e-9);
    assert!(close(r.points[&corner], Point3::new(0.0, 5.0, 0.0)));
    // The line through (0,0,0) and (3,4,0) reaches y = 5 at x = 3.75.
    assert!(close(r.points[&pierce], Point3::new(3.75, 5.0, 0.0)));
    assert!(matches!(r.status(parallel_planes), FeatureStatus::Error(m) if m.contains("parallel")));
}
