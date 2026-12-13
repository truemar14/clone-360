//! Fillet, chamfer, shell and draft in the timeline, with references that survive edits.

use std::f64::consts::PI;

use c360_core_math::{Point3, Tolerance};
use c360_kernel::{ModelingKernel, RustKernel};
use c360_model::feature::{
    BodyOperation, ChamferFeature, ChamferKind, DraftFeature, ExtrudeExtent, ExtrudeFeature,
    ExtrudeStart, FilletFeature, ShellFeature,
};
use c360_model::naming::OriginPlane;
use c360_model::sketch::SketchData;
use c360_model::{
    Document, Feature, FeatureId, FeatureKind, FeatureStatus, ParamId, PlaneRef, Regeneration,
    TopoRef, regenerate,
};

fn regen(doc: &Document) -> Regeneration {
    regenerate(doc, &RustKernel)
}

fn volume(r: &Regeneration) -> f64 {
    r.bodies
        .iter()
        .map(|b| {
            RustKernel
                .mass_properties(&b.solid, Tolerance::DEFAULT)
                .unwrap()
                .volume
        })
        .sum()
}

fn xy(doc: &Document) -> PlaneRef {
    PlaneRef::Origin {
        component: doc.root_component(),
        plane: OriginPlane::XY,
    }
}

/// A 40 × 20 block on the XY plane, `height` tall (+Z). Returns the extrude and its
/// distance parameter.
fn block(doc: &mut Document, height: &str) -> (FeatureId, ParamId) {
    let mut data = SketchData::new(xy(doc));
    data.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    let sketch = doc
        .add_feature(Feature {
            name: String::new(),
            component: doc.root_component(),
            kind: FeatureKind::Sketch(data),
        })
        .unwrap();
    let profiles = regen(doc).sketches[&sketch]
        .regions
        .iter()
        .map(|r| r.reference.clone())
        .collect();
    let distance = doc.length(height).unwrap();
    let id = doc
        .add_feature(Feature {
            name: String::new(),
            component: doc.root_component(),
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
    (id, distance)
}

/// A reference to the edge of the first body passing through `p`.
fn edge(r: &Regeneration, p: [f64; 3]) -> TopoRef {
    let b = &r.bodies[0];
    let p = Point3::from(p);
    let (e, _) = b
        .solid
        .edges()
        .find(|(_, e)| {
            e.curve
                .curve()
                .closest_point(&p, c360_core_math::Interval::new(e.t_start, e.t_end))
                .distance
                < 1e-9
        })
        .unwrap();
    r.edge_ref(b.id, e).unwrap()
}

/// A reference to the face of the first body through `p` facing `n`.
fn face(r: &Regeneration, p: [f64; 3], n: [f64; 3]) -> TopoRef {
    let b = &r.bodies[0];
    let (p, n) = (Point3::from(p), c360_core_math::Vector3::from(n));
    let (f, _) = b
        .solid
        .faces()
        .find(|(f, _)| {
            b.solid.face_surface(*f).unwrap().implicit(&p).abs() < 1e-9
                && b.solid.face_normal_near(*f, &p).unwrap().dot(&n) > 0.99
        })
        .unwrap();
    r.face_ref(b.id, f).unwrap()
}

fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
    doc.add_feature(Feature {
        name: String::new(),
        component: doc.root_component(),
        kind,
    })
    .unwrap()
}

fn sliver(r: f64) -> f64 {
    r * r * (1.0 - PI / 4.0)
}

#[test]
fn fillet_follows_its_edge_when_the_block_grows() {
    let mut doc = Document::new();
    let (_, height) = block(&mut doc, "10");
    let r0 = regen(&doc);
    let top_front = edge(&r0, [20.0, 0.0, 10.0]);
    let radius = doc.length("2").unwrap();
    let fillet = add(
        &mut doc,
        FeatureKind::Fillet(FilletFeature {
            edges: vec![top_front],
            radius,
            tangent_chain: true,
        }),
    );
    let r = regen(&doc);
    assert_eq!(r.status(fillet), &FeatureStatus::Ok);
    assert!(
        (volume(&r) - (8000.0 - 40.0 * sliver(2.0))).abs() < 0.05,
        "{}",
        volume(&r)
    );

    // Taller block: the same edge, now higher up, is still the one rounded.
    doc.set_parameter_expression(height, "15").unwrap();
    let r = regen(&doc);
    assert_eq!(r.status(fillet), &FeatureStatus::Ok);
    assert!(
        (volume(&r) - (12000.0 - 40.0 * sliver(2.0))).abs() < 0.05,
        "{}",
        volume(&r)
    );
    // The round's faces are named after the edge, so later features can pick them.
    let b = &r.bodies[0];
    let round = b
        .solid
        .faces()
        .find(|(f, _)| {
            matches!(
                b.solid.face_surface(*f),
                Some(c360_topology::geom::FaceSurface::Cylinder(_))
            )
        })
        .unwrap()
        .0;
    let key = r.face_ref(b.id, round).unwrap();
    assert_eq!(r.resolve_face(&key).map(|x| x.1), Some(round));
}

#[test]
fn chamfer_two_distances_and_angle() {
    let mut doc = Document::new();
    block(&mut doc, "10");
    let r0 = regen(&doc);
    let e = edge(&r0, [40.0, 10.0, 10.0]);
    let (a, b) = (doc.length("1").unwrap(), doc.length("3").unwrap());
    let c = add(
        &mut doc,
        FeatureKind::Chamfer(ChamferFeature {
            edges: vec![e.clone()],
            kind: ChamferKind::TwoDistances {
                first: a,
                second: b,
            },
            tangent_chain: true,
        }),
    );
    let r = regen(&doc);
    assert_eq!(r.status(c), &FeatureStatus::Ok);
    assert!(
        (volume(&r) - (8000.0 - 20.0 * 1.5)).abs() < 1e-6,
        "{}",
        volume(&r)
    );

    // 2 mm at 45° is the same as two 2 mm setbacks on a square edge.
    let mut doc = Document::new();
    block(&mut doc, "10");
    let (d, angle) = (doc.length("2").unwrap(), doc.angle("45 deg").unwrap());
    let c = add(
        &mut doc,
        FeatureKind::Chamfer(ChamferFeature {
            edges: vec![e],
            kind: ChamferKind::DistanceAngle { distance: d, angle },
            tangent_chain: true,
        }),
    );
    let r = regen(&doc);
    assert_eq!(r.status(c), &FeatureStatus::Ok);
    assert!(
        (volume(&r) - (8000.0 - 20.0 * 2.0)).abs() < 1e-6,
        "{}",
        volume(&r)
    );
}

#[test]
fn shell_opens_the_top() {
    let mut doc = Document::new();
    block(&mut doc, "10");
    let r0 = regen(&doc);
    let top = face(&r0, [20.0, 10.0, 10.0], [0.0, 0.0, 1.0]);
    let t = doc.length("1").unwrap();
    let s = add(
        &mut doc,
        FeatureKind::Shell(ShellFeature {
            faces: vec![top],
            bodies: Vec::new(),
            inside_thickness: t,
            outside_thickness: None,
        }),
    );
    let r = regen(&doc);
    assert_eq!(r.status(s), &FeatureStatus::Ok);
    assert!(
        (volume(&r) - (8000.0 - 38.0 * 18.0 * 9.0)).abs() < 1e-6,
        "{}",
        volume(&r)
    );
}

#[test]
fn draft_the_long_sides() {
    let mut doc = Document::new();
    block(&mut doc, "10");
    let r0 = regen(&doc);
    let front = face(&r0, [20.0, 0.0, 5.0], [0.0, -1.0, 0.0]);
    let back = face(&r0, [20.0, 20.0, 5.0], [0.0, 1.0, 0.0]);
    let angle = doc.angle("5 deg").unwrap();
    let plane = xy(&doc);
    let d = add(
        &mut doc,
        FeatureKind::Draft(DraftFeature {
            faces: vec![front, back],
            plane,
            angle,
            flip: false,
        }),
    );
    let r = regen(&doc);
    assert_eq!(r.status(d), &FeatureStatus::Ok);
    // A trapezoid prism: 20 wide at the bottom, narrower at the top.
    let top = 20.0 - 2.0 * 10.0 * 5f64.to_radians().tan();
    assert!(
        (volume(&r) - 40.0 * 10.0 * (20.0 + top) / 2.0).abs() < 1e-6,
        "{}",
        volume(&r)
    );
}

#[test]
fn fillet_of_a_lost_edge_reports_an_error() {
    let mut doc = Document::new();
    block(&mut doc, "10");
    let r0 = regen(&doc);
    let mut e = edge(&r0, [20.0, 0.0, 10.0]);
    // Point the reference at faces that were never made, far away.
    if let c360_model::naming::EntityKey::Edge(k) = &mut e.key {
        for (i, f) in k.faces.iter_mut().enumerate() {
            f.role = c360_model::naming::FaceRole::Generated(
                c360_model::naming::GeneratedRole::Other(900 + i as u32),
            );
        }
    }
    e.fingerprint.centroid = [1000.0, 0.0, 0.0];
    let radius = doc.length("2").unwrap();
    let f = add(
        &mut doc,
        FeatureKind::Fillet(FilletFeature {
            edges: vec![e],
            radius,
            tangent_chain: true,
        }),
    );
    assert!(regen(&doc).status(f).is_error());
}
