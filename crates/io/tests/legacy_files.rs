//! Designs saved by earlier milestone builds still open and rebuild the same way.
//!
//! The files in `tests/models/legacy/` were written by the builds named in their file
//! names and are never rewritten; see `tests/models/README.md`. A change to the native
//! format or the document model that breaks one of these needs a migration in
//! `c360_io::native::MIGRATIONS`, not a new fixture.

use std::path::PathBuf;

use c360_core_math::Tolerance;
use c360_io::native;
use c360_kernel::{ModelingKernel, RustKernel};
use c360_model::{Document, FeatureStatus, Regeneration, regenerate};

fn open(name: &str) -> Document {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/models/legacy")
        .join(name);
    let file = native::load(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(file.warnings.is_empty(), "{name}: {:?}", file.warnings);
    file.into_document()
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

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * b.abs().max(1.0)
}

/// Every feature rebuilds, except those listed as failing when the file was written.
fn assert_rebuilds(name: &str, r: &Regeneration, failed_then: &[u64]) {
    for (id, status) in &r.status {
        if failed_then.contains(&id.0) {
            continue;
        }
        assert_eq!(status, &FeatureStatus::Ok, "{name}: feature {id:?}");
    }
}

/// M2 (a43c7db, PR #34): a sketch driven by a user parameter, an extrude and a full
/// revolve about Z.
#[test]
fn m2_plate_and_ring() {
    let doc = open("m2-plate-and-ring.c360");
    assert_eq!(
        doc.parameters()
            .user_parameters()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["depth"]
    );
    let r = regenerate(&doc, &RustKernel);
    assert_rebuilds("m2", &r, &[]);
    assert_eq!(r.bodies.len(), 2);
    let plate = 40.0 * 20.0 * 12.0;
    let ring = std::f64::consts::PI * (70.0f64.powi(2) - 60.0f64.powi(2)) * 10.0;
    let v = volume(&r);
    assert!((v - (plate + ring)).abs() / (plate + ring) < 0.02, "{v}");
}

/// M3 (70886fb, PR #44): a block drilled through and the hole patterned 3 × 2.
#[test]
fn m3_drilled_block() {
    let doc = open("m3-drilled-block.c360");
    let r = regenerate(&doc, &RustKernel);
    assert_rebuilds("m3 block", &r, &[]);
    assert_eq!(r.bodies.len(), 1);
    // The volume the M3 build computed.
    assert!(close(volume(&r), 14_303.540_391_950_271), "{}", volume(&r));
}

/// M3 (0dc20e3, PR #38): the tray from the fillet/shell/draft work. Feature 10 (a
/// fillet on an elliptical edge) already failed in the build that wrote it.
#[test]
fn m3_tray_with_fillets_and_shell() {
    let doc = open("m3-tray.c360");
    let r = regenerate(&doc, &RustKernel);
    assert_rebuilds("m3 tray", &r, &[10]);
    assert_eq!(r.bodies.len(), 1);
    assert!(close(volume(&r), 12_822.779_474_673_609), "{}", volume(&r));
}

/// M4 (c02c46e, PR #50): the four-bar linkage with components and joints.
#[test]
fn m4_four_bar() {
    let doc = open("m4-four-bar.c360");
    let r = regenerate(&doc, &RustKernel);
    assert_rebuilds("m4", &r, &[]);
    assert_eq!(r.bodies.len(), 4);
    let joints = doc
        .data()
        .features
        .values()
        .filter(|f| matches!(f.feature.kind, c360_model::FeatureKind::Joint(_)))
        .count();
    assert_eq!(joints, 4);
}
