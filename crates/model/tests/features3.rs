//! Sweep, loft, hole, pattern, mirror and thread features through the real kernel.

use std::f64::consts::PI;

use c360_core_math::Tolerance;
use c360_kernel::{ModelingKernel, RustKernel};
use c360_model::feature::{
    BodyOperation, CircularPatternFeature, ExtentTarget, ExtrudeExtent, ExtrudeFeature,
    ExtrudeStart, HoleExtent, HoleFeature, HoleKind, LoftFeature, MirrorFeature, PatternDirection,
    PatternTarget, PlaneDefinition, RectangularPatternFeature, SketchCurveRef, SweepFeature,
    SweepOrientation, ThreadFeature, ThreadSpec, ThreadStandard,
};
use c360_model::naming::{AxisRef, OriginAxis, OriginPlane, PointRef};
use c360_model::sketch::{ProfileRef, SketchData};
use c360_model::{
    Document, Feature, FeatureId, FeatureKind, FeatureStatus, PlaneRef, Regeneration, regenerate,
};

fn plane(doc: &Document, plane: OriginPlane) -> PlaneRef {
    PlaneRef::Origin {
        component: doc.root_component(),
        plane,
    }
}

fn axis(doc: &Document, axis: OriginAxis) -> AxisRef {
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

fn regen(doc: &Document) -> Regeneration {
    regenerate(doc, &RustKernel)
}

fn all_profiles(doc: &Document, sketch: FeatureId) -> Vec<ProfileRef> {
    regen(doc).sketches[&sketch]
        .regions
        .iter()
        .map(|r| r.reference.clone())
        .collect()
}

fn volume(regen: &Regeneration) -> f64 {
    regen
        .bodies
        .iter()
        .map(|b| {
            RustKernel
                .mass_properties(&b.solid, Tolerance::DEFAULT)
                .unwrap()
                .volume
        })
        .sum()
}

fn assert_ok(r: &Regeneration, id: FeatureId) {
    assert_eq!(r.status(id), &FeatureStatus::Ok, "{:?}", r.status(id));
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1.0)
}

/// A 40 × 40 × 10 block on the XY plane, growing along +Z.
fn block(doc: &mut Document) -> FeatureId {
    let mut data = SketchData::new(plane(doc, OriginPlane::XY));
    data.add_rectangle([0.0, 0.0], [40.0, 40.0]);
    let sketch = add(doc, FeatureKind::Sketch(data));
    let profiles = all_profiles(doc, sketch);
    let distance = doc.length("10").unwrap();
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
    )
}

/// An offset construction plane parallel to XY.
fn offset_plane(doc: &mut Document, z: &str) -> FeatureId {
    let distance = doc.length(z).unwrap();
    let base = plane(doc, OriginPlane::XY);
    add(
        doc,
        FeatureKind::ConstructionPlane(PlaneDefinition::Offset {
            plane: base,
            distance,
        }),
    )
}

#[test]
fn sweep_follows_a_line_and_an_arc_given_in_any_order() {
    let mut doc = Document::new();
    let mut profile = SketchData::new(plane(&doc, OriginPlane::XY));
    profile.add_circle([0.0, 0.0], 2.0);
    let profile = add(&mut doc, FeatureKind::Sketch(profile));
    // On the ground plane sketch y runs along −Z: the line goes up +Z from the
    // profile, then the arc turns towards +X.
    let mut path = SketchData::new(plane(&doc, OriginPlane::XZ));
    let line = path.add_line([0.0, 0.0], [0.0, -20.0]);
    let arc = path.add_arc([10.0, -20.0], [0.0, -20.0], [10.0, -30.0]);
    let path_sketch = add(&mut doc, FeatureKind::Sketch(path));
    let profiles = all_profiles(&doc, profile);
    let sweep = add(
        &mut doc,
        FeatureKind::Sweep(SweepFeature {
            profiles,
            path: vec![
                SketchCurveRef {
                    sketch: path_sketch,
                    curve: arc,
                },
                SketchCurveRef {
                    sketch: path_sketch,
                    curve: line,
                },
            ],
            orientation: SweepOrientation::Perpendicular,
            operation: BodyOperation::NewBody,
            targets: Vec::new(),
        }),
    );
    let r = regen(&doc);
    assert_ok(&r, sweep);
    assert_eq!(r.bodies.len(), 1);
    let exact = PI * 4.0 * (20.0 + 5.0 * PI);
    let v = volume(&r);
    assert!(close(v, exact, 1e-3), "{v} vs {exact}");
    let b = r.bodies[0].solid.bounding_box();
    assert!(
        close(b.max.x, 10.0, 1e-6) && close(b.max.z, 32.0, 1e-6),
        "{b:?}"
    );
}

#[test]
fn sweep_along_a_spline_and_errors_for_a_broken_path() {
    let mut doc = Document::new();
    let mut profile = SketchData::new(plane(&doc, OriginPlane::XY));
    profile.add_circle([0.0, 0.0], 1.0);
    let profile = add(&mut doc, FeatureKind::Sketch(profile));
    let mut path = SketchData::new(plane(&doc, OriginPlane::XZ));
    let spline = path.add_spline(&[[0.0, 0.0], [0.0, -10.0], [5.0, -20.0], [15.0, -25.0]], 3);
    let stray = path.add_line([30.0, 0.0], [40.0, 0.0]);
    let path_sketch = add(&mut doc, FeatureKind::Sketch(path));
    let profiles = all_profiles(&doc, profile);
    let sweep = |curves: Vec<_>| {
        FeatureKind::Sweep(SweepFeature {
            profiles: profiles.clone(),
            path: curves
                .into_iter()
                .map(|curve| SketchCurveRef {
                    sketch: path_sketch,
                    curve,
                })
                .collect(),
            orientation: SweepOrientation::Perpendicular,
            operation: BodyOperation::NewBody,
            targets: Vec::new(),
        })
    };
    let good = add(&mut doc, sweep(vec![spline]));
    let broken = add(&mut doc, sweep(vec![spline, stray]));
    let r = regen(&doc);
    assert_ok(&r, good);
    assert!(
        volume(&r) > PI * 25.0,
        "a tube at least as long as the chord"
    );
    assert!(r.status(broken).is_error(), "{:?}", r.status(broken));
}

#[test]
fn loft_between_two_squares_is_a_frustum() {
    let mut doc = Document::new();
    let mut bottom = SketchData::new(plane(&doc, OriginPlane::XY));
    bottom.add_rectangle([-5.0, -5.0], [5.0, 5.0]);
    let bottom = add(&mut doc, FeatureKind::Sketch(bottom));
    let top_plane = offset_plane(&mut doc, "20");
    let mut top = SketchData::new(PlaneRef::Construction(top_plane));
    top.add_rectangle([-2.0, -2.0], [2.0, 2.0]);
    let top = add(&mut doc, FeatureKind::Sketch(top));
    let mut sections = all_profiles(&doc, bottom);
    sections.extend(all_profiles(&doc, top));
    let loft = add(
        &mut doc,
        FeatureKind::Loft(LoftFeature {
            sections: sections.clone(),
            operation: BodyOperation::NewBody,
            targets: Vec::new(),
        }),
    );
    let lone = add(
        &mut doc,
        FeatureKind::Loft(LoftFeature {
            sections: sections[..1].to_vec(),
            operation: BodyOperation::NewBody,
            targets: Vec::new(),
        }),
    );
    let r = regen(&doc);
    assert_ok(&r, loft);
    assert!(r.status(lone).is_error());
    let exact = 20.0 / 3.0 * (100.0 + 16.0 + 40.0);
    assert!(close(volume(&r), exact, 1e-6), "{}", volume(&r));
}

fn hole(
    doc: &mut Document,
    face: PlaneRef,
    positions: Vec<PointRef>,
    kind: HoleKind,
    extent: HoleExtent,
) -> FeatureId {
    let diameter = doc.length("6").unwrap();
    let tip_angle = doc.angle("118").unwrap();
    add(
        doc,
        FeatureKind::Hole(HoleFeature {
            face,
            positions,
            kind,
            diameter,
            extent,
            tip_angle,
            targets: Vec::new(),
            tap: None,
            flip: false,
        }),
    )
}

#[test]
fn holes_drill_from_sketch_points_with_tips_counterbores_and_through_all() {
    let mut doc = Document::new();
    block(&mut doc);
    let top = offset_plane(&mut doc, "10");
    let mut points = SketchData::new(PlaneRef::Construction(top));
    let a = points.add_point(10.0, 10.0);
    let b = points.add_point(30.0, 10.0);
    let c = points.add_point(20.0, 30.0);
    let points = add(&mut doc, FeatureKind::Sketch(points));
    let at = |p| PointRef::SketchPoint {
        sketch: points,
        point: p,
    };
    let depth = doc.length("5").unwrap();
    let drilled = hole(
        &mut doc,
        PlaneRef::Construction(top),
        vec![at(a), at(b)],
        HoleKind::Simple,
        HoleExtent::Distance { depth },
    );
    let r = regen(&doc);
    assert_ok(&r, drilled);
    let tip = 3.0 / (59.0f64).to_radians().tan();
    let one = PI * 9.0 * 5.0 + PI * 9.0 * tip / 3.0;
    let v = volume(&r);
    assert!(close(v, 16000.0 - 2.0 * one, 1e-3), "{v}");

    // A counterbored hole through everything.
    let (cb_d, cb_depth) = (doc.length("10").unwrap(), doc.length("2").unwrap());
    let through = hole(
        &mut doc,
        PlaneRef::Construction(top),
        vec![at(c)],
        HoleKind::Counterbore {
            diameter: cb_d,
            depth: cb_depth,
        },
        HoleExtent::ThroughAll,
    );
    let r = regen(&doc);
    assert_ok(&r, through);
    let v2 = volume(&r);
    let removed = PI * 25.0 * 2.0 + PI * 9.0 * 8.0;
    assert!(close(v - v2, removed, 1e-3), "{} vs {removed}", v - v2);

    // A countersink must be wider than the hole.
    let (cs_d, cs_angle) = (doc.length("4").unwrap(), doc.angle("90").unwrap());
    let bad = hole(
        &mut doc,
        PlaneRef::Construction(top),
        vec![at(c)],
        HoleKind::Countersink {
            diameter: cs_d,
            angle: cs_angle,
        },
        HoleExtent::ThroughAll,
    );
    assert!(regen(&doc).status(bad).is_error());
}

#[test]
fn patterns_copy_features_with_their_operation_and_bodies_as_new_bodies() {
    let mut doc = Document::new();
    block(&mut doc);
    let top = offset_plane(&mut doc, "10");
    let mut points = SketchData::new(PlaneRef::Construction(top));
    let a = points.add_point(5.0, 5.0);
    let points = add(&mut doc, FeatureKind::Sketch(points));
    let through = hole(
        &mut doc,
        PlaneRef::Construction(top),
        vec![PointRef::SketchPoint {
            sketch: points,
            point: a,
        }],
        HoleKind::Simple,
        HoleExtent::ThroughAll,
    );
    let (count, spacing) = (doc.count("3").unwrap(), doc.length("10").unwrap());
    let (count2, spacing2) = (doc.count("2").unwrap(), doc.length("15").unwrap());
    let (x_axis, y_axis) = (axis(&doc, OriginAxis::X), axis(&doc, OriginAxis::Y));
    let grid = add(
        &mut doc,
        FeatureKind::RectangularPattern(RectangularPatternFeature {
            target: PatternTarget::Features(vec![through]),
            first: PatternDirection {
                axis: x_axis,
                count,
                spacing,
                symmetric: false,
            },
            second: Some(PatternDirection {
                axis: y_axis.clone(),
                count: count2,
                spacing: spacing2,
                symmetric: false,
            }),
        }),
    );
    let r = regen(&doc);
    assert_ok(&r, grid);
    assert_eq!(r.bodies.len(), 1);
    let one = PI * 9.0 * 10.0;
    assert!(
        close(volume(&r), 16000.0 - 6.0 * one, 1e-3),
        "{}",
        volume(&r)
    );

    // Four copies of the block around the Y axis are four new bodies.
    let block_body = r.bodies[0].id;
    let (n, full) = (doc.count("4").unwrap(), doc.angle("360").unwrap());
    let ring = add(
        &mut doc,
        FeatureKind::CircularPattern(CircularPatternFeature {
            target: PatternTarget::Bodies(vec![block_body]),
            axis: y_axis.clone(),
            count: n,
            angle: full,
            symmetric: false,
        }),
    );
    let r = regen(&doc);
    assert_ok(&r, ring);
    assert_eq!(r.bodies.len(), 4);
    let ids: std::collections::BTreeSet<_> = r.bodies.iter().map(|b| b.id).collect();
    assert_eq!(ids.len(), 4, "body ids are distinct");
    let b = r.bodies[2].solid.bounding_box();
    // Turned 180° about Y: x and z flip sign.
    assert!(
        close(b.min.x, -40.0, 1e-9) && close(b.min.z, -10.0, 1e-9),
        "{b:?}"
    );
}

#[test]
fn mirror_bodies_and_features() {
    let mut doc = Document::new();
    let pad = block(&mut doc);
    // A 10 × 10 × 5 boss joined on top of the block, at x 30..40.
    let top = offset_plane(&mut doc, "10");
    let mut boss = SketchData::new(PlaneRef::Construction(top));
    boss.add_rectangle([30.0, 0.0], [40.0, 10.0]);
    let boss_sketch = add(&mut doc, FeatureKind::Sketch(boss));
    let profiles = all_profiles(&doc, boss_sketch);
    let distance = doc.length("5").unwrap();
    let boss = add(
        &mut doc,
        FeatureKind::Extrude(ExtrudeFeature {
            profiles,
            start: ExtrudeStart::Profile,
            extent: ExtrudeExtent::Distance { distance },
            flip: false,
            taper: None,
            operation: BodyOperation::Join,
            targets: Vec::new(),
        }),
    );
    // Mirror the boss about the block's middle (x = 20).
    let mid = {
        let d = doc.length("20").unwrap();
        let base = plane(&doc, OriginPlane::YZ);
        add(
            &mut doc,
            FeatureKind::ConstructionPlane(PlaneDefinition::Offset {
                plane: base,
                distance: d,
            }),
        )
    };
    let mirrored = add(
        &mut doc,
        FeatureKind::Mirror(MirrorFeature {
            target: PatternTarget::Features(vec![boss]),
            plane: PlaneRef::Construction(mid),
        }),
    );
    let r = regen(&doc);
    assert_ok(&r, mirrored);
    assert_eq!(r.bodies.len(), 1);
    assert!(close(volume(&r), 16000.0 + 1000.0, 1e-6), "{}", volume(&r));

    // Mirroring the whole body about YZ makes a second body on the −X side.
    let body = r.bodies[0].id;
    assert_eq!(body.feature, pad);
    let yz = plane(&doc, OriginPlane::YZ);
    let copy = add(
        &mut doc,
        FeatureKind::Mirror(MirrorFeature {
            target: PatternTarget::Bodies(vec![body]),
            plane: yz,
        }),
    );
    let r = regen(&doc);
    assert_ok(&r, copy);
    assert_eq!(r.bodies.len(), 2);
    let b = r.bodies[1].solid.bounding_box();
    assert!(
        close(b.min.x, -40.0, 1e-9) && close(b.max.x, 0.0, 1e-9),
        "{b:?}"
    );
    assert!(close(volume(&r), 2.0 * 17000.0, 1e-6));
}

#[test]
fn tapped_holes_and_threads_check_their_size() {
    let mut doc = Document::new();
    block(&mut doc);
    let top = offset_plane(&mut doc, "10");
    let mut points = SketchData::new(PlaneRef::Construction(top));
    let a = points.add_point(10.0, 10.0);
    let points = add(&mut doc, FeatureKind::Sketch(points));
    let tapped = |doc: &mut Document, designation: &str, modeled: bool| {
        let (depth, diameter, tip_angle) = (
            doc.length("8").unwrap(),
            doc.length("5").unwrap(),
            doc.angle("118").unwrap(),
        );
        add(
            doc,
            FeatureKind::Hole(HoleFeature {
                face: PlaneRef::Construction(top),
                positions: vec![PointRef::SketchPoint {
                    sketch: points,
                    point: a,
                }],
                kind: HoleKind::Simple,
                diameter,
                extent: HoleExtent::Distance { depth },
                tip_angle,
                targets: Vec::new(),
                tap: Some(ThreadSpec {
                    standard: ThreadStandard::IsoMetric,
                    designation: designation.into(),
                    class: "6H".into(),
                    modeled,
                }),
                flip: false,
            }),
        )
    };
    let ok = tapped(&mut doc, "M6x1", false);
    let modeled = tapped(&mut doc, "M6x1", true);
    let unknown = tapped(&mut doc, "M7x3", false);
    let unified = tapped(&mut doc, "1/4-20 UNC", false);
    let bare = add(
        &mut doc,
        FeatureKind::Thread(ThreadFeature {
            faces: Vec::new(),
            spec: ThreadSpec {
                standard: ThreadStandard::IsoMetric,
                designation: "M6x1".into(),
                class: "6g".into(),
                modeled: false,
            },
            full_length: true,
            length: None,
        }),
    );
    let r = regen(&doc);
    assert_ok(&r, ok);
    assert!(matches!(r.status(modeled), FeatureStatus::Warning(_)));
    assert!(r.status(unknown).is_error());
    assert!(r.status(unified).is_error(), "wrong family");
    assert!(r.status(bare).is_error(), "no face");
}

#[test]
fn closed_sweep_starts_where_the_profile_sits() {
    let mut doc = Document::new();
    // A rounded 40 × 40 square path on the XY plane, corner radius 10.
    let mut path = SketchData::new(plane(&doc, OriginPlane::XY));
    let curves = vec![
        path.add_line([10.0, 0.0], [30.0, 0.0]),
        path.add_arc([30.0, 10.0], [30.0, 0.0], [40.0, 10.0]),
        path.add_line([40.0, 10.0], [40.0, 30.0]),
        path.add_arc([30.0, 30.0], [40.0, 30.0], [30.0, 40.0]),
        path.add_line([30.0, 40.0], [10.0, 40.0]),
        path.add_arc([10.0, 30.0], [10.0, 40.0], [0.0, 30.0]),
        path.add_line([0.0, 30.0], [0.0, 10.0]),
        path.add_arc([10.0, 10.0], [0.0, 10.0], [10.0, 0.0]),
    ];
    let path = add(&mut doc, FeatureKind::Sketch(path));
    // A unit circle across the middle of the bottom side, at x = 20.
    let distance = doc.length("20").unwrap();
    let base = plane(&doc, OriginPlane::YZ);
    let cut = add(
        &mut doc,
        FeatureKind::ConstructionPlane(PlaneDefinition::Offset {
            plane: base,
            distance,
        }),
    );
    let mut profile = SketchData::new(PlaneRef::Construction(cut));
    profile.add_circle([0.0, 0.0], 1.0);
    let profile = add(&mut doc, FeatureKind::Sketch(profile));
    let profiles = all_profiles(&doc, profile);
    let ring = add(
        &mut doc,
        FeatureKind::Sweep(SweepFeature {
            profiles,
            path: curves
                .into_iter()
                .map(|curve| SketchCurveRef {
                    sketch: path,
                    curve,
                })
                .collect(),
            orientation: SweepOrientation::Perpendicular,
            operation: BodyOperation::NewBody,
            targets: Vec::new(),
        }),
    );
    let r = regen(&doc);
    assert_ok(&r, ring);
    let exact = PI * (80.0 + 20.0 * PI);
    assert!(close(volume(&r), exact, 1e-3), "{} vs {exact}", volume(&r));
    // Every face has its own name.
    let names: std::collections::BTreeSet<_> = r.bodies[0].faces.values().collect();
    assert_eq!(names.len(), r.bodies[0].faces.len());
}

#[test]
fn copies_of_a_pattern_keep_every_operation_and_failed_features_are_not_copied() {
    let mut doc = Document::new();
    block(&mut doc);
    let top = offset_plane(&mut doc, "10");
    // A hole and a boss, patterned together; then the pattern mirrored.
    let mut points = SketchData::new(PlaneRef::Construction(top));
    let a = points.add_point(5.0, 5.0);
    let points = add(&mut doc, FeatureKind::Sketch(points));
    let through = hole(
        &mut doc,
        PlaneRef::Construction(top),
        vec![PointRef::SketchPoint {
            sketch: points,
            point: a,
        }],
        HoleKind::Simple,
        HoleExtent::ThroughAll,
    );
    let mut boss = SketchData::new(PlaneRef::Construction(top));
    boss.add_rectangle([0.0, 30.0], [4.0, 34.0]);
    let boss_sketch = add(&mut doc, FeatureKind::Sketch(boss));
    let profiles = all_profiles(&doc, boss_sketch);
    let distance = doc.length("4").unwrap();
    let boss = add(
        &mut doc,
        FeatureKind::Extrude(ExtrudeFeature {
            profiles,
            start: ExtrudeStart::Profile,
            extent: ExtrudeExtent::Distance { distance },
            flip: false,
            taper: None,
            operation: BodyOperation::Join,
            targets: Vec::new(),
        }),
    );
    let (count, spacing) = (doc.count("2").unwrap(), doc.length("10").unwrap());
    let x = axis(&doc, OriginAxis::X);
    let pattern = add(
        &mut doc,
        FeatureKind::RectangularPattern(RectangularPatternFeature {
            target: PatternTarget::Features(vec![through, boss]),
            first: PatternDirection {
                axis: x,
                count,
                spacing,
                symmetric: false,
            },
            second: None,
        }),
    );
    let mid = {
        let d = doc.length("20").unwrap();
        let base = plane(&doc, OriginPlane::YZ);
        add(
            &mut doc,
            FeatureKind::ConstructionPlane(PlaneDefinition::Offset {
                plane: base,
                distance: d,
            }),
        )
    };
    let mirrored = add(
        &mut doc,
        FeatureKind::Mirror(MirrorFeature {
            target: PatternTarget::Features(vec![pattern]),
            plane: PlaneRef::Construction(mid),
        }),
    );
    let r = regen(&doc);
    assert_ok(&r, pattern);
    assert_ok(&r, mirrored);
    // The originals, the pattern's copies and the mirror of those copies: three holes
    // cut and three bosses joined.
    let hole_v = PI * 9.0 * 10.0;
    let boss_v = 16.0 * 4.0;
    let exact = 16000.0 + 3.0 * (boss_v - hole_v);
    assert!(close(volume(&r), exact, 1e-3), "{} vs {exact}", volume(&r));

    // A cut that misses everything fails, and a pattern of it has nothing to copy.
    let mut far = SketchData::new(PlaneRef::Construction(top));
    far.add_rectangle([100.0, 100.0], [110.0, 110.0]);
    let far = add(&mut doc, FeatureKind::Sketch(far));
    let profiles = all_profiles(&doc, far);
    let distance = doc.length("5").unwrap();
    let miss = add(
        &mut doc,
        FeatureKind::Extrude(ExtrudeFeature {
            profiles,
            start: ExtrudeStart::Profile,
            extent: ExtrudeExtent::Distance { distance },
            flip: true,
            taper: None,
            operation: BodyOperation::Cut,
            targets: Vec::new(),
        }),
    );
    let (count, spacing) = (doc.count("2").unwrap(), doc.length("-100").unwrap());
    let x = axis(&doc, OriginAxis::X);
    let copy = add(
        &mut doc,
        FeatureKind::RectangularPattern(RectangularPatternFeature {
            target: PatternTarget::Features(vec![miss]),
            first: PatternDirection {
                axis: x,
                count,
                spacing,
                symmetric: false,
            },
            second: None,
        }),
    );
    let r = regen(&doc);
    assert!(r.status(miss).is_error());
    assert!(r.status(copy).is_error(), "{:?}", r.status(copy));
}

#[test]
fn huge_patterns_are_refused_before_they_are_built() {
    let mut doc = Document::new();
    let pad = block(&mut doc);
    let body = regen(&doc).bodies[0].id;
    assert_eq!(body.feature, pad);
    let (count, spacing) = (doc.count("2000").unwrap(), doc.length("50").unwrap());
    let (x, y) = (axis(&doc, OriginAxis::X), axis(&doc, OriginAxis::Y));
    let grid = add(
        &mut doc,
        FeatureKind::RectangularPattern(RectangularPatternFeature {
            target: PatternTarget::Bodies(vec![body]),
            first: PatternDirection {
                axis: x,
                count,
                spacing,
                symmetric: true,
            },
            second: Some(PatternDirection {
                axis: y,
                count,
                spacing,
                symmetric: true,
            }),
        }),
    );
    assert!(regen(&doc).status(grid).is_error());
}

fn extrude_with(
    doc: &mut Document,
    profiles: Vec<ProfileRef>,
    extent: ExtrudeExtent,
    flip: bool,
    taper: Option<&str>,
    operation: BodyOperation,
) -> FeatureId {
    let taper = taper.map(|t| doc.angle(t).unwrap());
    add(
        doc,
        FeatureKind::Extrude(ExtrudeFeature {
            profiles,
            start: ExtrudeStart::Profile,
            extent,
            flip,
            taper,
            operation,
            targets: Vec::new(),
        }),
    )
}

#[test]
fn tapered_extrudes_are_frustums() {
    let mut doc = Document::new();
    let mut square = SketchData::new(plane(&doc, OriginPlane::XY));
    square.add_rectangle([0.0, 0.0], [10.0, 10.0]);
    let square = add(&mut doc, FeatureKind::Sketch(square));
    let profiles = all_profiles(&doc, square);
    let distance = doc.length("10").unwrap();
    let narrow = extrude_with(
        &mut doc,
        profiles,
        ExtrudeExtent::Distance { distance },
        false,
        Some("-atan(0.1)"),
        BodyOperation::NewBody,
    );
    let r = regen(&doc);
    assert_ok(&r, narrow);
    let exact = 10.0 / 3.0 * (100.0 + 64.0 + 80.0);
    assert!(close(volume(&r), exact, 1e-6), "{} vs {exact}", volume(&r));

    let mut circle = SketchData::new(plane(&doc, OriginPlane::XY));
    circle.add_circle([40.0, 0.0], 5.0);
    let circle = add(&mut doc, FeatureKind::Sketch(circle));
    let profiles = all_profiles(&doc, circle);
    let distance = doc.length("10").unwrap();
    let wide = extrude_with(
        &mut doc,
        profiles,
        ExtrudeExtent::Distance { distance },
        true,
        Some("atan(0.1)"),
        BodyOperation::NewBody,
    );
    let r = regen(&doc);
    assert_ok(&r, wide);
    let cone = PI * 10.0 / 3.0 * (25.0 + 36.0 + 30.0);
    assert!(
        close(volume(&r) - exact, cone, 2e-3),
        "{}",
        volume(&r) - exact
    );
    let b = r.bodies[1].solid.bounding_box();
    assert!(close(b.min.z, -10.0, 1e-9), "flipped: {b:?}");

    // A negative distance runs backwards with the taper still narrowing.
    let mut back = SketchData::new(plane(&doc, OriginPlane::XY));
    back.add_rectangle([-30.0, 0.0], [-20.0, 10.0]);
    let back = add(&mut doc, FeatureKind::Sketch(back));
    let profiles = all_profiles(&doc, back);
    let distance = doc.length("-10").unwrap();
    let backwards = extrude_with(
        &mut doc,
        profiles,
        ExtrudeExtent::Distance { distance },
        false,
        Some("-atan(0.1)"),
        BodyOperation::NewBody,
    );
    let r = regen(&doc);
    assert_ok(&r, backwards);
    let solid = &r.bodies[2].solid;
    assert!(close(solid.bounding_box().min.z, -10.0, 1e-9));
    let v = c360_kernel::RustKernel
        .mass_properties(solid, Tolerance::DEFAULT)
        .unwrap()
        .volume;
    assert!(close(v, exact, 1e-6), "{v} vs {exact}");

    // Too steep inwards: the sides would cross.
    let mut small = SketchData::new(plane(&doc, OriginPlane::XY));
    small.add_rectangle([60.0, 0.0], [64.0, 4.0]);
    let small = add(&mut doc, FeatureKind::Sketch(small));
    let profiles = all_profiles(&doc, small);
    let distance = doc.length("30").unwrap();
    let steep = extrude_with(
        &mut doc,
        profiles,
        ExtrudeExtent::Distance { distance },
        false,
        Some("-5 deg"),
        BodyOperation::NewBody,
    );
    let r = regen(&doc);
    assert!(
        matches!(r.status(steep), FeatureStatus::Error(m) if m.contains("closes the profile")),
        "{:?}",
        r.status(steep)
    );
}

#[test]
fn extrude_to_a_plane_a_face_and_a_point() {
    let mut doc = Document::new();
    block(&mut doc);
    // Down from z = 30 to the block's top face.
    let high = offset_plane(&mut doc, "30");
    let mut post = SketchData::new(PlaneRef::Construction(high));
    post.add_rectangle([18.0, 18.0], [22.0, 22.0]);
    let post = add(&mut doc, FeatureKind::Sketch(post));
    let r = regen(&doc);
    let body = &r.bodies[0];
    let top = body
        .solid
        .faces()
        .find(|(f, _)| match body.solid.face_surface(*f) {
            Some(c360_topology::geom::FaceSurface::Plane(p)) => {
                p.frame.z.z.abs() > 0.99 && (p.frame.origin.z - 10.0).abs() < 1e-9
            }
            _ => false,
        })
        .map(|(f, _)| f)
        .unwrap();
    let face = r.face_ref(body.id, top).unwrap();
    let profiles = all_profiles(&doc, post);
    let to_face = extrude_with(
        &mut doc,
        profiles.clone(),
        ExtrudeExtent::ToObject {
            target: ExtentTarget::Plane(PlaneRef::Face(face)),
        },
        false,
        None,
        BodyOperation::Join,
    );
    let r = regen(&doc);
    assert_ok(&r, to_face);
    assert_eq!(r.bodies.len(), 1);
    assert!(
        close(volume(&r), 16000.0 + 16.0 * 20.0, 1e-6),
        "{}",
        volume(&r)
    );

    // Up from the same sketch to a plane at z = 45 and to a point at z = 40.
    let stop = offset_plane(&mut doc, "45");
    let to_plane = extrude_with(
        &mut doc,
        profiles.clone(),
        ExtrudeExtent::ToObject {
            target: ExtentTarget::Plane(PlaneRef::Construction(stop)),
        },
        false,
        None,
        BodyOperation::NewBody,
    );
    let mut marks = SketchData::new(plane(&doc, OriginPlane::YZ));
    let point = marks.add_point(-40.0, 0.0);
    let marks = add(&mut doc, FeatureKind::Sketch(marks));
    let to_point = extrude_with(
        &mut doc,
        profiles,
        ExtrudeExtent::ToObject {
            target: ExtentTarget::Point(PointRef::SketchPoint {
                sketch: marks,
                point,
            }),
        },
        false,
        None,
        BodyOperation::NewBody,
    );
    let r = regen(&doc);
    assert_ok(&r, to_plane);
    assert_ok(&r, to_point);
    let tops: Vec<f64> = r.bodies[1..]
        .iter()
        .map(|b| b.solid.bounding_box().max.z)
        .collect();
    assert!(
        close(tops[0], 45.0, 1e-9) && close(tops[1], 40.0, 1e-9),
        "{tops:?}"
    );
}
