//! The M4 reference mechanisms, `tests/models/four_bar.c360` and
//! `tests/models/gearbox.c360`: built here, checked against the files in the repository,
//! loaded from those files, and driven.
//!
//! Run with `C360_UPDATE_MODELS=1` to rewrite the files after changing a model.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::path::PathBuf;

use c360_core_math::nalgebra::{Translation3, UnitQuaternion};
use c360_core_math::{Point3, Rigid3, Vector3};
use c360_io::native::{self, NativeFile};
use c360_kernel::RustKernel;
use c360_model::assembly::{self, Drive, Request};
use c360_model::feature::{BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart};
use c360_model::joint::{
    JointDof, JointFeature, JointGeometry, JointSide, JointType, MotionLinkFeature,
};
use c360_model::naming::OriginPlane;
use c360_model::sketch::SketchData;
use c360_model::{
    ComponentId, Document, Feature, FeatureId, FeatureKind, OccurrenceId, Placement, PlaneRef,
    regenerate,
};

fn model_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../tests/models/{name}.c360"))
}

/// Compare `doc` with the checked-in file (rewriting it on request), and return the
/// document as loaded from the file.
fn checked_in(name: &str, doc: &Document) -> Document {
    let path = model_path(name);
    if std::env::var_os("C360_UPDATE_MODELS").is_some() || !path.exists() {
        native::save(&path, &NativeFile::new(doc)).unwrap();
    }
    let loaded = native::load(&path).unwrap();
    assert_eq!(
        native::design_records(&loaded.data).unwrap(),
        native::design_records(doc.data()).unwrap(),
        "{name}.c360 is out of date: run with C360_UPDATE_MODELS=1"
    );
    loaded.into_document()
}

fn rz(angle: f64) -> UnitQuaternion<f64> {
    UnitQuaternion::from_axis_angle(&Vector3::z_axis(), angle)
}

fn at(x: f64, y: f64, z: f64, angle: f64) -> Placement {
    Placement::from_isometry(&Rigid3::from_parts(Translation3::new(x, y, z), rz(angle)))
}

/// A new component with one body extruded `thickness` mm up from its XY plane.
fn part(
    doc: &mut Document,
    name: &str,
    thickness: f64,
    sketch: impl FnOnce(&mut SketchData),
) -> (ComponentId, OccurrenceId) {
    let root = doc.root_component();
    let (component, occ) = doc.add_component(root, name).unwrap();
    let mut data = SketchData::new(PlaneRef::Origin {
        component,
        plane: OriginPlane::XY,
    });
    sketch(&mut data);
    let id = doc
        .add_feature(Feature {
            name: String::new(),
            component,
            kind: FeatureKind::Sketch(data),
        })
        .unwrap();
    let profiles = regenerate(doc, &RustKernel).sketches[&id]
        .regions
        .iter()
        .map(|r| r.reference.clone())
        .collect();
    let distance = doc.length(&format!("{thickness} mm")).unwrap();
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
    .unwrap();
    (component, occ)
}

/// A revolute joint about Z: `one`'s frame at `p1` meets `two`'s at `p2` (component
/// space), axes aligned.
fn revolute(
    doc: &mut Document,
    one: OccurrenceId,
    p1: [f64; 3],
    two: OccurrenceId,
    p2: [f64; 3],
) -> FeatureId {
    let frame = |p: [f64; 3]| JointGeometry::Frame(at(p[0], p[1], p[2], 0.0));
    let root = doc.root_component();
    doc.add_feature(Feature {
        name: String::new(),
        component: root,
        kind: FeatureKind::Joint(JointFeature {
            kind: JointType::Revolute,
            one: JointSide {
                occurrence: vec![one],
                geometry: frame(p1),
            },
            two: JointSide {
                occurrence: vec![two],
                geometry: frame(p2),
            },
            flip: true,
            angle: None,
            offset: None,
            limits: Vec::new(),
            locked: false,
            as_built: false,
        }),
    })
    .unwrap()
}

/// A bar `length` mm between pivot centres on the X axis, 8 mm wide.
fn bar(length: f64) -> impl FnOnce(&mut SketchData) {
    move |s| {
        s.add_rectangle([-4.0, -4.0], [length + 4.0, 4.0]);
    }
}

// Four-bar linkage: ground 100, crank 30, coupler 90, rocker 70 (Grashof crank-rocker:
// the crank turns all the way round).
const GROUND: f64 = 100.0;
const CRANK: f64 = 30.0;
const COUPLER: f64 = 90.0;
const ROCKER: f64 = 70.0;
const START: f64 = FRAC_PI_2 / 1.5; // 60°

/// Where the coupler meets the rocker for crank angle `theta`, in the open
/// configuration (left of the line from the crank pin to the rocker pivot).
fn coupler_point(theta: f64) -> Point3 {
    let b = Point3::new(CRANK * theta.cos(), CRANK * theta.sin(), 0.0);
    let d = Point3::new(GROUND, 0.0, 0.0);
    let bd = d - b;
    let l = bd.norm();
    let along = (COUPLER * COUPLER - ROCKER * ROCKER + l * l) / (2.0 * l);
    let h = (COUPLER * COUPLER - along * along).sqrt();
    let u = bd / l;
    let left = Vector3::new(-u.y, u.x, 0.0);
    b + u * along + left * h
}

struct FourBar {
    doc: Document,
    crank_joint: FeatureId,
    crank: OccurrenceId,
    rocker: OccurrenceId,
}

fn four_bar() -> FourBar {
    let mut doc = Document::new();
    let (_, ground) = part(&mut doc, "Ground", 4.0, bar(GROUND));
    let (_, crank) = part(&mut doc, "Crank", 4.0, bar(CRANK));
    let (_, coupler) = part(&mut doc, "Coupler", 4.0, bar(COUPLER));
    let (_, rocker) = part(&mut doc, "Rocker", 4.0, bar(ROCKER));
    doc.set_occurrence_grounded(ground, true).unwrap();
    // Assembled at a crank angle of 60°: crank on the ground, coupler on the crank,
    // rocker on the ground.
    let b = Point3::new(CRANK * START.cos(), CRANK * START.sin(), 0.0);
    let c = coupler_point(START);
    let phi = (c.y - b.y).atan2(c.x - b.x);
    let psi = c.y.atan2(c.x - GROUND);
    doc.set_occurrence_placement(crank, at(0.0, 0.0, 4.0, START))
        .unwrap();
    doc.set_occurrence_placement(coupler, at(b.x, b.y, 8.0, phi))
        .unwrap();
    doc.set_occurrence_placement(rocker, at(GROUND, 0.0, 4.0, psi))
        .unwrap();
    let crank_joint = revolute(&mut doc, crank, [0.0; 3], ground, [0.0, 0.0, 4.0]);
    revolute(&mut doc, coupler, [0.0; 3], crank, [CRANK, 0.0, 4.0]);
    revolute(&mut doc, rocker, [0.0; 3], ground, [GROUND, 0.0, 4.0]);
    revolute(
        &mut doc,
        coupler,
        [COUPLER, 0.0, 0.0],
        rocker,
        [ROCKER, 0.0, 4.0],
    );
    FourBar {
        doc,
        crank_joint,
        crank,
        rocker,
    }
}

fn angle_of(p: &Rigid3) -> f64 {
    let x = p.rotation * Vector3::x();
    x.y.atan2(x.x)
}

fn wrap(a: f64) -> f64 {
    let r = a.rem_euclid(TAU);
    if r > PI { r - TAU } else { r }
}

#[test]
fn four_bar_turns_its_crank_and_the_rocker_follows() {
    let built = four_bar();
    let doc = checked_in("four_bar", &built.doc);
    let regen = regenerate(&doc, &RustKernel);
    assert!(
        regen.solved.is_empty(),
        "the file is assembled: {:?}",
        regen.solved
    );
    assert_eq!(regen.joints.len(), 4);
    let mut asm = regen.assembly(&doc);
    // A full turn of the crank in 30° steps.
    for step in 1..=12 {
        let s = assembly::solve(
            &asm,
            &Request {
                drives: vec![Drive {
                    joint: built.crank_joint,
                    dof: 0,
                    delta: 30f64.to_radians(),
                }],
                ..Request::default()
            },
        );
        assert!(s.failed.is_empty(), "step {step}: {:?}", s.failed);
        asm.placements = s.placements;
        let theta = START + f64::from(step) * 30f64.to_radians();
        let crank = asm.placements[&built.crank];
        assert!(wrap(angle_of(&crank) - theta).abs() < 1e-6, "step {step}");
        // The rocker's free end is where the closed linkage puts it.
        let rocker = asm.placements[&built.rocker];
        let c = rocker * Point3::new(ROCKER, 0.0, 0.0);
        let expected = coupler_point(theta);
        assert!(
            (c.xy() - expected.xy()).norm() < 1e-5,
            "step {step}: {c:?} vs {expected:?}"
        );
        assert!((rocker.translation.vector - Vector3::new(GROUND, 0.0, 4.0)).norm() < 1e-6);
    }
}

// Gearbox: two stages of spur gears (pitch circles as discs) on a housing plate.
// Stage 1: 20 → 60 mm (3:1), stage 2: 60 → 30 mm (1:2); overall 3:2, same direction.
struct Gearbox {
    doc: Document,
    joints: [FeatureId; 3],
}

fn gearbox() -> Gearbox {
    let mut doc = Document::new();
    let (_, housing) = part(&mut doc, "Housing", 4.0, |s| {
        s.add_rectangle([-20.0, -20.0], [80.0, 80.0]);
    });
    doc.set_occurrence_grounded(housing, true).unwrap();
    let centres = [(0.0, 0.0, 10.0), (40.0, 0.0, 30.0), (40.0, 45.0, 15.0)];
    let mut joints = Vec::new();
    for (i, (x, y, r)) in centres.into_iter().enumerate() {
        let (_, gear) = part(&mut doc, &format!("Gear {}", i + 1), 6.0, |s| {
            s.add_circle([0.0, 0.0], r);
        });
        doc.set_occurrence_placement(gear, at(x, y, 4.0, 0.0))
            .unwrap();
        joints.push(revolute(&mut doc, gear, [0.0; 3], housing, [x, y, 4.0]));
    }
    let root = doc.root_component();
    for (first, second, ratio) in [(0, 1, 20.0 / 60.0), (1, 2, 60.0 / 30.0)] {
        doc.add_feature(Feature {
            name: String::new(),
            component: root,
            kind: FeatureKind::MotionLink(MotionLinkFeature {
                first: JointDof {
                    joint: joints[first],
                    dof: 0,
                },
                second: JointDof {
                    joint: joints[second],
                    dof: 0,
                },
                first_value: TAU,
                second_value: TAU * ratio,
                reverse: true,
            }),
        })
        .unwrap();
    }
    Gearbox {
        doc,
        joints: [joints[0], joints[1], joints[2]],
    }
}

#[test]
fn gearbox_stages_turn_at_their_ratios() {
    let built = gearbox();
    let doc = checked_in("gearbox", &built.doc);
    let regen = regenerate(&doc, &RustKernel);
    assert!(
        regen.solved.is_empty(),
        "the file is assembled: {:?}",
        regen.solved
    );
    assert_eq!(regen.links.len(), 2);
    let asm = regen.assembly(&doc);
    let s = assembly::solve(
        &asm,
        &Request {
            drives: vec![Drive {
                joint: built.joints[0],
                dof: 0,
                delta: FRAC_PI_2,
            }],
            ..Request::default()
        },
    );
    assert!(s.failed.is_empty(), "{:?}", s.failed);
    let value = |j: FeatureId| s.values[&j][0];
    let [input, middle, output] = built.joints;
    assert!((value(input) - FRAC_PI_2).abs() < 1e-6, "{}", value(input));
    assert!(
        (value(middle) + FRAC_PI_2 / 3.0).abs() < 1e-6,
        "{}",
        value(middle)
    );
    assert!(
        (value(output) - FRAC_PI_2 * 2.0 / 3.0).abs() < 1e-6,
        "{}",
        value(output)
    );
}
