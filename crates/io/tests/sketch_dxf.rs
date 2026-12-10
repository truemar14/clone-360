//! Sketch ↔ DXF: Fusion's Insert DXF and Save As DXF (M1 acceptance).

use std::f64::consts::PI;
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::PathBuf;

use c360_core_math::{Point2, Vector2};
use c360_io::drawing::{Curve2d, Entity2d, PolyVertex};
use c360_io::sketch::{
    DrawingOptions, InsertOptions, insert_drawing, insert_dxf, sketch_to_drawing, write_sketch_dxf,
};
use c360_io::{Drawing2d, ImportOptions, LengthUnit};
use c360_sketch::{EntityKind, Sketch};

fn plate_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/models/plate.dxf")
}

fn insert_plate(options: &InsertOptions) -> (Sketch, c360_io::sketch::InsertReport) {
    let mut s = Sketch::default();
    let file = BufReader::new(File::open(plate_path()).unwrap());
    let report = insert_dxf(&mut s, file, &ImportOptions::default(), options).unwrap();
    (s, report)
}

fn sorted_areas(s: &Sketch) -> Vec<f64> {
    let mut a: Vec<f64> = s.profiles().iter().map(|p| p.area()).collect();
    a.sort_by(f64::total_cmp);
    a
}

const OUTER: f64 = 6000.0 - (100.0 - 25.0 * PI);
const HOLE: f64 = 9.0 * PI;
const SLOT: f64 = 300.0 + 25.0 * PI;
const WINDOW: f64 = 32.0 * PI;

#[test]
fn insert_plate_gives_connected_profiles() {
    let (s, report) = insert_plate(&InsertOptions::default());
    assert_eq!(report.approximated, 1, "{report:?}"); // the non-uniform spline
    let areas = sorted_areas(&s);
    // Four holes, the window, the slot, and the plate with six holes cut out.
    assert_eq!(areas.len(), 7, "{areas:?}");
    for a in &areas[..4] {
        assert!((a - HOLE).abs() < 0.02, "{areas:?}");
    }
    assert!((areas[4] - WINDOW).abs() < 0.05, "{areas:?}");
    assert!((areas[5] - SLOT).abs() < 0.05, "{areas:?}");
    let plate = OUTER - 4.0 * HOLE - SLOT - WINDOW;
    assert!((areas[6] - plate).abs() < 0.2, "{areas:?}");
    // The outline's eight pieces share their eight corners.
    let points = s.entities().filter(|(_, e)| e.kind.is_point()).count();
    let lines_and_arcs = s
        .entities()
        .filter(|(_, e)| matches!(e.kind, EntityKind::Line { .. } | EntityKind::Arc { .. }))
        .count();
    assert_eq!(lines_and_arcs, 8 + 4);
    // Outline: 8 ends + 4 arc centres; slot: 4 ends + 2 centres; 4 hole centres; window
    // centre; spline control points.
    let spline_ctrl = s
        .entities()
        .find_map(|(_, e)| match &e.kind {
            EntityKind::Spline { control_points, .. } => Some(control_points.len()),
            _ => None,
        })
        .unwrap();
    assert_eq!(points, 12 + 6 + 4 + 1 + spline_ctrl);
}

#[test]
fn insert_selected_layers_with_offset_and_scale() {
    let (s, report) = insert_plate(&InsertOptions {
        layers: vec!["outline".into(), "HOLES".into()],
        offset: Vector2::new(10.0, -5.0),
        scale: 2.0,
        ..InsertOptions::default()
    });
    assert_eq!(report.approximated, 0);
    let areas = sorted_areas(&s);
    assert_eq!(areas.len(), 5);
    assert!((areas[0] - 4.0 * HOLE).abs() < 0.05);
    assert!((areas[4] - 4.0 * (OUTER - 4.0 * HOLE)).abs() < 0.5);
    let corner = s
        .entities()
        .filter_map(|(id, _)| s.point(id))
        .any(|p| (p - Point2::new(20.0, -5.0)).norm() < 1e-9);
    assert!(corner, "(5, 0) maps to (20, -5)");
}

#[test]
fn plate_round_trips_through_exported_dxf() {
    let (s, _) = insert_plate(&InsertOptions::default());
    let mut out = Vec::new();
    write_sketch_dxf(
        &s,
        &mut out,
        LengthUnit::Millimeter,
        &DrawingOptions::default(),
    )
    .unwrap();
    let mut back = Sketch::default();
    let report = insert_dxf(
        &mut back,
        Cursor::new(out),
        &ImportOptions::default(),
        &InsertOptions::default(),
    )
    .unwrap();
    // The fitted spline is now clamped uniform, so it comes back exactly.
    assert_eq!(report.approximated, 0, "{report:?}");
    let (a, b) = (sorted_areas(&s), sorted_areas(&back));
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        assert!((x - y).abs() < 1e-6, "{a:?} vs {b:?}");
    }
}

#[test]
fn export_every_curve_kind_and_construction_layer() {
    let mut s = Sketch::default();
    let lines = s.add_rectangle(Point2::origin(), Point2::new(40.0, 20.0));
    s.add_arc(
        Point2::new(20.0, 10.0),
        Point2::new(25.0, 10.0),
        Point2::new(15.0, 10.0),
    );
    s.add_circle(Point2::new(5.0, 5.0), 2.0);
    s.add_ellipse(Point2::new(30.0, 10.0), 2.0, 4.0, 0.3);
    s.add_spline(
        &[
            Point2::new(2.0, 15.0),
            Point2::new(6.0, 18.0),
            Point2::new(10.0, 12.0),
            Point2::new(14.0, 16.0),
        ],
        3,
    )
    .unwrap();
    s.set_construction(lines[0], true).unwrap();
    let d = sketch_to_drawing(&s, "s", &DrawingOptions::default());
    assert_eq!(d.entities.len(), 3 + 4);
    let d = sketch_to_drawing(
        &s,
        "s",
        &DrawingOptions {
            construction_layer: Some("Construction".into()),
        },
    );
    assert_eq!(d.entities.len(), 4 + 4);
    assert_eq!(d.layers(), ["Construction", "0"]);

    // Every kind comes back as itself, at the same place.
    let mut back = Sketch::default();
    let r = insert_drawing(&mut back, &d, &InsertOptions::default());
    assert_eq!(r.approximated, 0);
    assert!(r.skipped.is_empty(), "{r:?}");
    let count =
        |sk: &Sketch, name: &str| sk.entities().filter(|(_, e)| e.kind.name() == name).count();
    for kind in ["line", "arc", "circle", "ellipse", "spline"] {
        let expected = count(&s, kind);
        assert_eq!(count(&back, kind), expected, "{kind}");
    }
    let curve_of = |sk: &Sketch, kind: &str| {
        let id = sk
            .entities()
            .find(|(_, e)| e.kind.name() == kind)
            .unwrap()
            .0;
        sk.curve(id).unwrap()
    };
    use c360_geometry::Curve2;
    for kind in ["arc", "ellipse", "spline"] {
        let (a, b) = (curve_of(&s, kind), curve_of(&back, kind));
        for i in 0..=8 {
            let t = i as f64 / 8.0;
            let (da, db) = (a.domain(), b.domain());
            let p = a.point_at(da.min + t * da.length());
            let q = b.point_at(db.min + t * db.length());
            assert!((p - q).norm() < 1e-9, "{kind} at {t}: {p:?} vs {q:?}");
        }
    }
}

#[test]
fn negative_bulge_is_a_clockwise_arc() {
    // A D shape: straight down the left, then a clockwise half circle back to the top.
    let d = Drawing2d {
        name: "d".into(),
        entities: vec![Entity2d {
            layer: "0".into(),
            curve: Curve2d::Polyline {
                vertices: vec![
                    PolyVertex {
                        point: Point2::new(0.0, 10.0),
                        bulge: 0.0,
                    },
                    PolyVertex {
                        point: Point2::new(0.0, 0.0),
                        bulge: -1.0,
                    },
                ],
                closed: true,
            },
        }],
    };
    let mut s = Sketch::default();
    insert_drawing(&mut s, &d, &InsertOptions::default());
    let areas = sorted_areas(&s);
    assert_eq!(areas.len(), 1);
    assert!((areas[0] - PI * 25.0 / 2.0).abs() < 0.01);
    // The half circle bulges to the left (x < 0), since the bulge is clockwise going up.
    let arc = s
        .entities()
        .find(|(_, e)| matches!(e.kind, EntityKind::Arc { .. }))
        .unwrap()
        .0;
    let c = s.curve(arc).unwrap();
    use c360_geometry::Curve2;
    let mid = c.point_at(c.domain().mid());
    assert!((mid - Point2::new(-5.0, 5.0)).norm() < 1e-9, "{mid:?}");
}

/// Writes the inserted-and-exported plate for the optional ezdxf audit in
/// `tests/oracle/dxf_check.py`: `cargo test -p c360-io --test sketch_dxf -- --ignored`.
#[test]
#[ignore = "writes oracle samples into target/tmp"]
fn write_oracle_plate() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("c360-io-oracle");
    std::fs::create_dir_all(&dir).unwrap();
    let (s, _) = insert_plate(&InsertOptions::default());
    let mut f = File::create(dir.join("sketch_plate.dxf")).unwrap();
    write_sketch_dxf(
        &s,
        &mut f,
        LengthUnit::Millimeter,
        &DrawingOptions::default(),
    )
    .unwrap();
}
