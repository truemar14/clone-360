//! DXF reader/writer integration tests.

use std::collections::HashSet;
use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};
use std::io::Cursor;
use std::path::PathBuf;

use c360_core_math::Point2;
use c360_io::drawing::{Curve2d, Entity2d, PolyVertex, Spline2d};
use c360_io::dxf::{Dxf, read_dxf, write_dxf};
use c360_io::{
    Drawing2d, ExchangeDocument, ExportOptions, Exporter, Format, ImportOptions, IoError,
    LengthUnit,
};

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

fn pt(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn entity(layer: &str, curve: Curve2d) -> Entity2d {
    Entity2d {
        layer: layer.into(),
        curve,
    }
}

/// One of everything the writer supports.
fn sample() -> Drawing2d {
    let v = |x, y, bulge| PolyVertex {
        point: pt(x, y),
        bulge,
    };
    Drawing2d {
        name: "sample".into(),
        entities: vec![
            entity(
                "0",
                Curve2d::Line {
                    start: pt(0.0, 0.0),
                    end: pt(100.0, 0.1 + 0.2),
                },
            ),
            entity(
                "Holes",
                Curve2d::Circle {
                    center: pt(10.0, 10.0),
                    radius: 2.5,
                },
            ),
            entity(
                "Outline",
                Curve2d::Arc {
                    center: pt(50.0, 0.0),
                    radius: 10.0,
                    start_angle: 1.5 * PI,
                    end_angle: 2.5 * PI,
                },
            ),
            entity(
                "Curves",
                Curve2d::Ellipse {
                    center: pt(-5.0, 3.0),
                    major_axis: pt(3.0, 4.0),
                    ratio: 0.25,
                    start_param: 0.5,
                    end_param: 4.0,
                },
            ),
            entity(
                "Curves",
                Curve2d::Ellipse {
                    center: pt(0.0, 0.0),
                    major_axis: pt(0.0, 7.0),
                    ratio: 1.0,
                    start_param: 0.0,
                    end_param: TAU,
                },
            ),
            entity(
                "Outline",
                Curve2d::Polyline {
                    vertices: vec![v(0.0, 0.0, 0.0), v(20.0, 0.0, 0.5), v(20.0, 20.0, -1.0)],
                    closed: true,
                },
            ),
            entity(
                "Wände",
                Curve2d::Spline(Spline2d {
                    degree: 3,
                    control_points: vec![pt(0.0, 0.0), pt(1.0, 2.0), pt(3.0, 2.0), pt(4.0, 0.0)],
                    weights: vec![],
                    knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                    fit_points: vec![],
                    closed: false,
                }),
            ),
            entity(
                "Curves",
                Curve2d::Spline(Spline2d {
                    degree: 2,
                    control_points: vec![pt(0.0, 0.0), pt(1.0, 1.0), pt(2.0, 0.0)],
                    weights: vec![1.0, FRAC_1_SQRT_2, 1.0],
                    knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    fit_points: vec![pt(0.0, 0.0), pt(2.0, 0.0)],
                    closed: false,
                }),
            ),
            entity(
                "Curves",
                Curve2d::Spline(Spline2d {
                    degree: 3,
                    fit_points: vec![pt(0.0, 5.0), pt(1.0, 6.0), pt(2.0, 5.0), pt(0.0, 5.0)],
                    closed: true,
                    ..Spline2d::default()
                }),
            ),
        ],
    }
}

fn document(drawing: Drawing2d) -> ExchangeDocument {
    ExchangeDocument {
        drawings: vec![drawing],
        ..ExchangeDocument::default()
    }
}

fn write(drawing: &Drawing2d, unit: LengthUnit) -> String {
    let mut out = Vec::new();
    write_dxf(std::slice::from_ref(drawing), &mut out, unit).unwrap();
    String::from_utf8(out).expect("the writer emits ASCII")
}

fn read(text: &str) -> Result<ExchangeDocument, IoError> {
    read_dxf(Cursor::new(text.as_bytes()), &ImportOptions::default())
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * (1.0 + a.abs().max(b.abs()))
}

fn points_close(a: &Point2, b: &Point2, tol: f64) -> bool {
    close(a.x, b.x, tol) && close(a.y, b.y, tol)
}

fn angles_close(a: f64, b: f64, tol: f64) -> bool {
    let d = (a - b).rem_euclid(TAU);
    d < tol || TAU - d < tol
}

fn curves_close(a: &Curve2d, b: &Curve2d, tol: f64) -> bool {
    use Curve2d as C;
    match (a, b) {
        (C::Line { start: s1, end: e1 }, C::Line { start: s2, end: e2 }) => {
            points_close(s1, s2, tol) && points_close(e1, e2, tol)
        }
        (
            C::Circle {
                center: c1,
                radius: r1,
            },
            C::Circle {
                center: c2,
                radius: r2,
            },
        ) => points_close(c1, c2, tol) && close(*r1, *r2, tol),
        (
            C::Arc {
                center: c1,
                radius: r1,
                start_angle: s1,
                end_angle: e1,
            },
            C::Arc {
                center: c2,
                radius: r2,
                start_angle: s2,
                end_angle: e2,
            },
        ) => {
            points_close(c1, c2, tol)
                && close(*r1, *r2, tol)
                && angles_close(*s1, *s2, tol)
                && angles_close(*e1, *e2, tol)
        }
        (
            C::Ellipse {
                center: c1,
                major_axis: m1,
                ratio: r1,
                start_param: s1,
                end_param: e1,
            },
            C::Ellipse {
                center: c2,
                major_axis: m2,
                ratio: r2,
                start_param: s2,
                end_param: e2,
            },
        ) => {
            points_close(c1, c2, tol)
                && points_close(m1, m2, tol)
                && close(*r1, *r2, tol)
                && angles_close(*s1, *s2, tol)
                && angles_close(*e1, *e2, tol)
                && close(e1 - s1, e2 - s2, tol)
        }
        (
            C::Polyline {
                vertices: v1,
                closed: c1,
            },
            C::Polyline {
                vertices: v2,
                closed: c2,
            },
        ) => {
            c1 == c2
                && v1.len() == v2.len()
                && v1.iter().zip(v2).all(|(a, b)| {
                    points_close(&a.point, &b.point, tol) && close(a.bulge, b.bulge, tol)
                })
        }
        (C::Spline(a), C::Spline(b)) => {
            let pts = |x: &[Point2], y: &[Point2]| {
                x.len() == y.len() && x.iter().zip(y).all(|(p, q)| points_close(p, q, tol))
            };
            // A fit-point-only spline is written with the control points of the
            // interpolating B-spline, so it reads back with them.
            let control_matches = if b.control_points.is_empty() {
                a.control_points.len() == b.fit_points.len()
                    && a.knots.len() == a.control_points.len() + a.degree as usize + 1
            } else {
                pts(&a.control_points, &b.control_points)
                    && a.knots == b.knots
                    && a.weights == b.weights
            };
            a.degree == b.degree
                && a.closed == b.closed
                && control_matches
                && pts(&a.fit_points, &b.fit_points)
        }
        _ => false,
    }
}

fn assert_drawings_close(got: &Drawing2d, want: &Drawing2d, tol: f64) {
    assert_eq!(got.entities.len(), want.entities.len(), "{got:#?}");
    for (g, w) in got.entities.iter().zip(&want.entities) {
        assert_eq!(g.layer, w.layer);
        assert!(
            curves_close(&g.curve, &w.curve, tol),
            "\n got {:?}\nwant {:?}",
            g.curve,
            w.curve
        );
    }
}

#[test]
fn round_trip_every_entity_type() {
    let drawing = sample();
    let text = write(&drawing, LengthUnit::Millimeter);
    assert_eq!(Format::sniff(text.as_bytes(), None), Some(Format::Dxf));
    let doc = read(&text).unwrap();
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    assert_eq!(doc.source_unit, Some(LengthUnit::Millimeter));
    assert_drawings_close(&doc.drawings[0], &drawing, 1e-12);
    assert_eq!(
        doc.drawings[0].layers(),
        vec!["0", "Holes", "Outline", "Curves", "Wände"]
    );
}

#[test]
fn round_trip_converts_units() {
    let drawing = sample();
    let text = write(&drawing, LengthUnit::Inch);
    assert!(text.contains("$INSUNITS\n 70\n1\n"));
    assert!(text.contains("$MEASUREMENT\n 70\n0\n"));
    // 100 mm is 3.937... in.
    assert!(text.contains(" 11\n3.937007874015748\n"), "{text}");
    let doc = read(&text).unwrap();
    assert_eq!(doc.source_unit, Some(LengthUnit::Inch));
    assert_drawings_close(&doc.drawings[0], &drawing, 1e-12);

    let text = write(&drawing, LengthUnit::Meter);
    let doc = read(&text).unwrap();
    assert_eq!(doc.source_unit, Some(LengthUnit::Meter));
    assert_drawings_close(&doc.drawings[0], &drawing, 1e-12);
}

/// Every handle is unique, every owner exists, and `$HANDSEED` is above them all: what
/// AutoCAD checks first when it opens an R2000 file.
#[test]
fn written_file_is_structurally_valid() {
    let text = write(&sample(), LengthUnit::Millimeter);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len() % 2, 0);
    let pairs: Vec<(i32, &str)> = lines
        .chunks(2)
        .map(|p| (p[0].trim().parse().unwrap(), p[1]))
        .collect();
    let hex = |s: &str| u64::from_str_radix(s, 16).unwrap();
    let mut handles = HashSet::new();
    let header_end = pairs.iter().position(|p| *p == (0, "ENDSEC")).unwrap();
    for (code, value) in &pairs[header_end..] {
        if *code == 5 || *code == 105 {
            assert!(handles.insert(hex(value)), "duplicate handle {value}");
        }
    }
    let seed = pairs
        .iter()
        .position(|p| *p == (9, "$HANDSEED"))
        .map(|i| hex(pairs[i + 1].1))
        .unwrap();
    assert!(handles.iter().all(|h| *h < seed));
    for (code, value) in &pairs {
        if [330, 340, 350, 390].contains(code) {
            let h = hex(value);
            assert!(
                h == 0 || handles.contains(&h),
                "dangling pointer {code} {value}"
            );
        }
    }
    // Each layer used has a table entry, non-ASCII names escaped.
    for layer in ["Holes", "Outline", "Curves", "W\\U+00E4nde"] {
        assert!(text.contains(&format!("  2\n{layer}\n")), "{layer}");
    }
    assert!(text.contains("AC1015") && text.ends_with("  0\nEOF\n"));
}

#[test]
fn exporter_rejects_empty_and_invalid_drawings() {
    let mut sink = Cursor::new(Vec::new());
    let err = Dxf
        .export(
            &ExchangeDocument::default(),
            &mut sink,
            &ExportOptions::default(),
        )
        .unwrap_err();
    assert!(matches!(err, IoError::NothingToWrite(_)));
    assert!(Format::Dxf.info().can_import && Format::Dxf.info().can_export);

    let bad = [
        Curve2d::Circle {
            center: pt(0.0, 0.0),
            radius: 0.0,
        },
        Curve2d::Line {
            start: pt(0.0, f64::NAN),
            end: pt(1.0, 1.0),
        },
        Curve2d::Spline(Spline2d {
            degree: 3,
            control_points: vec![pt(0.0, 0.0), pt(1.0, 1.0)],
            ..Spline2d::default()
        }),
        Curve2d::Spline(Spline2d {
            degree: 1,
            control_points: vec![pt(0.0, 0.0), pt(1.0, 1.0)],
            knots: vec![0.0, 1.0],
            ..Spline2d::default()
        }),
    ];
    for curve in bad {
        let doc = document(Drawing2d {
            name: String::new(),
            entities: vec![entity("0", curve.clone())],
        });
        let err = Dxf.export(&doc, &mut sink, &ExportOptions::default());
        assert!(matches!(err, Err(IoError::Malformed { .. })), "{curve:?}");
    }
}

#[test]
fn spline_without_knots_gets_clamped_uniform_knots() {
    let mut drawing = sample();
    drawing.entities = vec![entity(
        "0",
        Curve2d::Spline(Spline2d {
            degree: 2,
            control_points: vec![pt(0.0, 0.0), pt(1.0, 1.0), pt(2.0, 0.0), pt(3.0, 1.0)],
            ..Spline2d::default()
        }),
    )];
    let doc = read(&write(&drawing, LengthUnit::Millimeter)).unwrap();
    let Curve2d::Spline(s) = &doc.drawings[0].entities[0].curve else {
        panic!()
    };
    assert_eq!(s.knots, vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0]);
}

#[test]
fn layers_differing_only_in_case_are_one_layer() {
    let line = |layer: &str, y: f64| {
        entity(
            layer,
            Curve2d::Line {
                start: pt(0.0, y),
                end: pt(1.0, y),
            },
        )
    };
    let drawing = Drawing2d {
        name: String::new(),
        entities: vec![
            line("Cut", 0.0),
            line("CUT", 1.0),
            line("cut", 2.0),
            line("Fold", 3.0),
        ],
    };
    let text = write(&drawing, LengthUnit::Millimeter);
    let layer_records = text.matches("\nAcDbLayerTableRecord\n").count();
    assert_eq!(layer_records, 3, "0, Cut and Fold");
    assert!(!text.contains("\nCUT\n") && !text.contains("\ncut\n"));
    let doc = read(&text).unwrap();
    assert_eq!(doc.drawings[0].layers(), vec!["Cut", "Fold"]);
}

#[test]
fn closed_fit_point_spline_is_written_closed() {
    let fit = vec![pt(0.0, 0.0), pt(2.0, 1.0), pt(4.0, 0.0), pt(2.0, -2.0)];
    let drawing = Drawing2d {
        name: String::new(),
        entities: vec![entity(
            "0",
            Curve2d::Spline(Spline2d {
                degree: 3,
                fit_points: fit.clone(),
                closed: true,
                ..Spline2d::default()
            }),
        )],
    };
    let doc = read(&write(&drawing, LengthUnit::Millimeter)).unwrap();
    let Curve2d::Spline(s) = &doc.drawings[0].entities[0].curve else {
        panic!()
    };
    assert!(s.closed);
    // The fit points are closed by repeating the first; the clamped control polygon then
    // starts and ends there too, so the curve really is closed.
    assert_eq!(s.fit_points.len(), 5);
    assert_eq!(s.fit_points[4], fit[0]);
    assert_eq!(s.control_points.len(), 5);
    assert!(points_close(&s.control_points[0], &fit[0], 1e-12));
    assert!(points_close(&s.control_points[4], &fit[0], 1e-12));
}

#[test]
fn full_turn_arc_is_written_as_circle() {
    let drawing = Drawing2d {
        name: String::new(),
        entities: vec![entity(
            "0",
            Curve2d::Arc {
                center: pt(1.0, 2.0),
                radius: 3.0,
                start_angle: 1.0,
                end_angle: 1.0 + TAU,
            },
        )],
    };
    let text = write(&drawing, LengthUnit::Millimeter);
    assert!(text.contains("\nCIRCLE\n") && !text.contains("\nARC\n"));
    let doc = read(&text).unwrap();
    assert_eq!(
        doc.drawings[0].entities[0].curve,
        Curve2d::Circle {
            center: pt(1.0, 2.0),
            radius: 3.0
        }
    );
}

/// Written by ezdxf (`tests/oracle/make_dxf_samples.py`), an independent producer: R2018,
/// inches, every supported entity, a mirrored OCS, block inserts, text and a 3DFACE.
#[test]
fn ezdxf_r2018_sample() {
    let doc = c360_io::import(data("sketch.dxf")).unwrap();
    assert_eq!(doc.name, "sketch");
    assert_eq!(doc.source_unit, Some(LengthUnit::Inch));
    assert_eq!(
        doc.warnings,
        vec!["skipped 2 entities a 2D drawing cannot hold: 1 3DFACE, 1 TEXT"]
    );
    let d = &doc.drawings[0];
    assert_eq!(d.entities.len(), 14);
    assert_eq!(d.layers(), vec!["Outline", "Holes", "Curves"]);
    let inch = |x: f64, y: f64| pt(x * 25.4, y * 25.4);
    let tol = 1e-12;
    let expect = |i: usize, layer: &str, curve: Curve2d| {
        let e = &d.entities[i];
        assert_eq!(e.layer, layer, "entity {i}");
        assert!(
            curves_close(&e.curve, &curve, tol),
            "entity {i}\n got {:?}\nwant {curve:?}",
            e.curve
        );
    };
    expect(
        0,
        "Outline",
        Curve2d::Line {
            start: inch(0.0, 0.0),
            end: inch(4.0, 0.0),
        },
    );
    expect(
        1,
        "Outline",
        Curve2d::Arc {
            center: inch(4.0, 1.0),
            radius: 25.4,
            start_angle: 1.5 * PI,
            end_angle: 2.5 * PI,
        },
    );
    let Curve2d::Polyline { vertices, closed } = &d.entities[2].curve else {
        panic!()
    };
    assert!(!closed && vertices.len() == 3 && vertices[1].bulge == 1.0);
    expect(
        4,
        "Curves",
        Curve2d::Ellipse {
            center: inch(2.0, 1.0),
            major_axis: inch(0.5, 0.0),
            ratio: 0.5,
            start_param: 0.0,
            end_param: PI,
        },
    );
    let Curve2d::Spline(s) = &d.entities[6].curve else {
        panic!()
    };
    assert_eq!((s.degree, s.weights.as_slice()), (2, &[1.0, 0.5, 1.0][..]));
    let Curve2d::Spline(s) = &d.entities[7].curve else {
        panic!()
    };
    assert_eq!((s.control_points.len(), s.fit_points.len()), (0, 4));
    // Old-style 2D POLYLINE.
    assert!(
        matches!(&d.entities[8].curve, Curve2d::Polyline { closed: true, vertices } if vertices.len() == 3)
    );
    // Circle with extrusion (0, 0, -1): OCS (1, 1) is WCS (-1, 1).
    expect(
        9,
        "Holes",
        Curve2d::Circle {
            center: inch(-1.0, 1.0),
            radius: 12.7,
        },
    );
    // INSERT rotated 90°: the block's layer-0 circle takes the insert's layer.
    expect(
        10,
        "Holes",
        Curve2d::Circle {
            center: inch(3.0, 1.0),
            radius: 0.125 * 25.4,
        },
    );
    expect(
        11,
        "Outline",
        Curve2d::Line {
            start: inch(3.0, 1.0),
            end: inch(3.0, 1.5),
        },
    );
    // INSERT scaled 2 × 1: the circle becomes an ellipse.
    expect(
        12,
        "Holes",
        Curve2d::Ellipse {
            center: inch(3.0, 2.0),
            major_axis: inch(0.25, 0.0),
            ratio: 0.5,
            start_param: 0.0,
            end_param: TAU,
        },
    );
}

/// R12 from ezdxf: no handles, no `$INSUNITS` (so the caller's unit applies).
#[test]
fn ezdxf_r12_sample() {
    let options = ImportOptions {
        unit: LengthUnit::Centimeter,
        ..ImportOptions::default()
    };
    let doc = c360_io::import_with(data("sketch_r12.dxf"), &options).unwrap();
    assert_eq!(doc.source_unit, None);
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    let d = &doc.drawings[0];
    assert_eq!(d.entities.len(), 5);
    assert!(curves_close(
        &d.entities[1].curve,
        &Curve2d::Circle {
            center: pt(50.0, 50.0),
            radius: 20.0
        },
        1e-12
    ));
    // The block's square, inserted at (20, 0) scaled 3×.
    let Curve2d::Polyline { vertices, closed } = &d.entities[4].curve else {
        panic!()
    };
    assert!(closed);
    assert!(points_close(&vertices[2].point, &pt(230.0, 30.0), 1e-12));
}

#[test]
fn rewriting_a_foreign_file_round_trips() {
    let doc = c360_io::import(data("sketch.dxf")).unwrap();
    let text = write(&doc.drawings[0], LengthUnit::Inch);
    let again = read(&text).unwrap();
    assert_drawings_close(&again.drawings[0], &doc.drawings[0], 1e-12);
}

#[test]
fn truncated_and_garbled_input_never_panics() {
    let text = write(&sample(), LengthUnit::Millimeter);
    let bytes = text.as_bytes();
    for len in (0..bytes.len()).step_by(37) {
        let result = read_dxf(Cursor::new(&bytes[..len]), &ImportOptions::default());
        // Cut anywhere before the end of ENTITIES, the file is incomplete.
        if len < text.find("ENTITIES").unwrap() {
            assert!(result.is_err(), "{len}");
        }
    }
    let mut state = 0x2545_f491_4f6c_dd1du64;
    for _ in 0..300 {
        let mut b = bytes.to_vec();
        for _ in 0..8 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let i = (state % b.len() as u64) as usize;
            b[i] = (state >> 32) as u8;
        }
        let _ = read_dxf(Cursor::new(b), &ImportOptions::default());
    }
}

/// Writes files for `tests/oracle/dxf_check.py` (ezdxf's auditor):
/// `cargo test -p c360-io --test dxf -- --ignored`.
#[test]
#[ignore = "writes oracle samples into target/tmp"]
fn write_oracle_samples() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("c360-io-oracle");
    std::fs::create_dir_all(&dir).unwrap();
    let options = |unit| ExportOptions {
        unit,
        ..ExportOptions::default()
    };
    c360_io::export_with(
        dir.join("sample_mm.dxf"),
        &document(sample()),
        &options(LengthUnit::Millimeter),
    )
    .unwrap();
    let sketch = c360_io::import(data("sketch.dxf")).unwrap();
    c360_io::export_with(
        dir.join("sketch_rewritten_in.dxf"),
        &sketch,
        &options(LengthUnit::Inch),
    )
    .unwrap();
    println!("wrote {}", dir.display());
}
