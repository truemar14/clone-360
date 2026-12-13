//! Project: body edges in a sketch follow the model.

use c360_core_math::Point3;
use c360_kernel::RustKernel;
use c360_model::feature::{BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart};
use c360_model::naming::OriginPlane;
use c360_model::regen::project_edge;
use c360_model::sketch::{SketchCurve, SketchData};
use c360_model::{
    Document, Feature, FeatureId, FeatureKind, FeatureStatus, ParamId, PlaneRef, Regeneration,
    regenerate,
};

fn regen(doc: &Document) -> Regeneration {
    regenerate(doc, &RustKernel)
}

fn origin(doc: &Document, plane: OriginPlane) -> PlaneRef {
    PlaneRef::Origin {
        component: doc.root_component(),
        plane,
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

/// A 40 × 20 block on the XY plane with a 10 mm hole at (30, 10), `height` tall (+Z).
fn block(doc: &mut Document, height: &str) -> ParamId {
    let mut data = SketchData::new(origin(doc, OriginPlane::XY));
    data.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    data.add_circle([30.0, 10.0], 5.0);
    let sketch = add(doc, FeatureKind::Sketch(data));
    let profiles = regen(doc).sketches[&sketch]
        .regions
        .iter()
        .filter(|r| r.profile.area().abs() > 100.0)
        .map(|r| r.reference.clone())
        .collect();
    let distance = doc.length(height).unwrap();
    add(
        doc,
        FeatureKind::Extrude(ExtrudeFeature {
            profiles,
            start: ExtrudeStart::Profile,
            extent: ExtrudeExtent::Distance { distance },
            flip: false,
            taper: None,
            operation: BodyOperation::NewBody,
            targets: Vec::new(),
        }),
    );
    distance
}

/// The first body's edge through `p`.
fn edge_at(r: &Regeneration, p: [f64; 3]) -> c360_topology::EdgeId {
    let b = &r.bodies[0];
    let p = Point3::from(p);
    b.solid
        .edges()
        .find(|(_, e)| {
            e.curve
                .curve()
                .closest_point(&p, c360_core_math::Interval::new(e.t_start, e.t_end))
                .distance
                < 1e-9
        })
        .unwrap()
        .0
}

fn close(a: Point3, b: [f64; 3]) -> bool {
    (a - Point3::from(b)).norm() < 1e-9
}

#[test]
fn projected_edges_follow_the_model() {
    let mut doc = Document::new();
    let height = block(&mut doc, "10 mm");
    let r = regen(&doc);
    let body = &r.bodies[0];

    // A sketch on the front plane (z = 0 is the block's base; the XZ plane is y = 0).
    let plane = origin(&doc, OriginPlane::XZ);
    let mut data = SketchData::new(plane);
    let frame = c360_model::regen::origin_plane_frame(OriginPlane::XZ);
    // The block's top front edge, along x at y = 0, z = 10.
    let top = edge_at(&r, [20.0, 0.0, 10.0]);
    let at = project_edge(&body.solid, top, &frame).unwrap();
    let line = data.add_projection(r.edge_ref(body.id, top).unwrap(), &at);
    // The edge along y at x = 0, z = 0 is square to the XZ plane: it projects to a point.
    let square = edge_at(&r, [0.0, 10.0, 0.0]);
    assert!(project_edge(&body.solid, square, &frame).is_err());
    // The hole's top circle is not parallel to the XZ plane.
    let rim = edge_at(&r, [30.0, 15.0, 10.0]);
    assert!(project_edge(&body.solid, rim, &frame).is_err());
    let sketch = add(&mut doc, FeatureKind::Sketch(data));

    // On a sketch on the top face, the hole's rim projects as a full circle.
    let r = regen(&doc);
    let body = &r.bodies[0];
    let top_face = r
        .face_ref(
            body.id,
            body.solid
                .faces()
                .find(|(f, _)| {
                    let p = Point3::new(5.0, 5.0, 10.0);
                    body.solid.face_surface(*f).unwrap().implicit(&p).abs() < 1e-9
                })
                .unwrap()
                .0,
        )
        .unwrap();
    let mut on_top = SketchData::new(PlaneRef::Face(top_face));
    let rim = edge_at(&r, [30.0, 15.0, 10.0]);
    // Add it empty first to learn the face's sketch frame.
    let on_top_id = add(&mut doc, FeatureKind::Sketch(on_top.clone()));
    let face_frame = regen(&doc).sketches[&on_top_id].frame;
    let at = project_edge(&body.solid, rim, &face_frame).unwrap();
    assert!(
        matches!(at, c360_model::sketch::ProjectedCurve::Circle { radius, .. } if (radius - 5.0).abs() < 1e-9),
        "{at:?}"
    );
    let circle = on_top.add_projection(r.edge_ref(body.id, rim).unwrap(), &at);
    doc.update_feature(
        on_top_id,
        Feature {
            name: doc.feature(on_top_id).unwrap().feature.name.clone(),
            component: doc.root_component(),
            kind: FeatureKind::Sketch(on_top),
        },
    )
    .unwrap();

    let check = |doc: &Document, h: f64| {
        let r = regen(doc);
        for id in [sketch, on_top_id] {
            assert!(
                matches!(r.status(id), FeatureStatus::Ok),
                "{:?}",
                r.status(id)
            );
        }
        let g = &r.sketches[&sketch];
        let Some(c360_model::FeatureKind::Sketch(d)) = doc.feature(sketch).map(|n| &n.feature.kind)
        else {
            panic!()
        };
        let Some(SketchCurve::Line { start, end }) = d.curve(line) else {
            panic!()
        };
        let (a, b) = (
            g.to_world(g.point(*start).unwrap()),
            g.to_world(g.point(*end).unwrap()),
        );
        assert!(
            close(a, [0.0, 0.0, h]) && close(b, [40.0, 0.0, h])
                || close(b, [0.0, 0.0, h]) && close(a, [40.0, 0.0, h]),
            "{a} {b}"
        );
        let g = &r.sketches[&on_top_id];
        let Some(c360_model::FeatureKind::Sketch(d)) =
            doc.feature(on_top_id).map(|n| &n.feature.kind)
        else {
            panic!()
        };
        let Some(SketchCurve::Circle { center, .. }) = d.curve(circle) else {
            panic!()
        };
        assert!(close(
            g.to_world(g.point(*center).unwrap()),
            [30.0, 10.0, h]
        ));
        let disc = 25.0 * std::f64::consts::PI;
        assert!(
            g.regions
                .iter()
                .any(|r| (r.profile.area().abs() - disc).abs() < 0.01 * disc),
            "the projected circle bounds a region"
        );
    };
    check(&doc, 10.0);

    // A taller block moves both.
    doc.set_parameter_expression(height, "25 mm").unwrap();
    check(&doc, 25.0);
}
