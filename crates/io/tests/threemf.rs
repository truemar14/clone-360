//! 3MF reader/writer integration tests.

use std::io::{Cursor, Write};
use std::path::PathBuf;

use c360_core_math::Point3;
use c360_io::threemf::{ThreeMf, read_3mf, write_3mf};
use c360_io::{
    ExchangeDocument, ExportOptions, Exporter, Format, ImportOptions, Importer, IoError,
    LengthUnit, Mesh,
};
use zip::write::SimpleFileOptions;

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

/// A unit cube with outward-facing counter-clockwise triangles.
fn cube(size: f64) -> Mesh {
    let s = size;
    let positions = [
        (0., 0., 0.),
        (s, 0., 0.),
        (s, s, 0.),
        (0., s, 0.),
        (0., 0., s),
        (s, 0., s),
        (s, s, s),
        (0., s, s),
    ]
    .map(|(x, y, z)| Point3::new(x, y, z))
    .to_vec();
    let triangles = vec![
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    Mesh {
        name: "Cube".into(),
        positions,
        normals: vec![],
        triangles,
    }
}

fn no_cleanup() -> ImportOptions {
    ImportOptions {
        cleanup_meshes: false,
        ..ImportOptions::default()
    }
}

fn write(meshes: &[Mesh], unit: LengthUnit) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    write_3mf(meshes, "Test", &mut out, unit).unwrap();
    out.into_inner()
}

fn read(bytes: &[u8], options: &ImportOptions) -> Result<ExchangeDocument, IoError> {
    read_3mf(&mut Cursor::new(bytes), options)
}

/// Zip the given `(path, contents)` parts into a package.
fn package(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, text) in parts {
        zip.start_file(*path, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
</Relationships>"#;

/// Wrap `body` in a core-namespace model element.
fn model(unit: &str, body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="{unit}" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"
 xmlns:m="http://schemas.microsoft.com/3dmanufacturing/material/2015/02"
 xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06"
 xmlns:x="urn:example:vendor">{body}</model>"#
    )
}

const TRIANGLE_OBJECT: &str = r#"<object id="1" type="model" name="tri"><mesh>
<vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices>
<triangles><triangle v1="0" v2="1" v3="2" pid="5" p1="0"/></triangles></mesh></object>"#;

fn assert_close(a: &Point3, b: &Point3) {
    assert!((a - b).norm() < 1e-9, "{a} != {b}");
}

#[test]
fn round_trip_is_exact_in_millimetres() {
    let mut odd = cube(10.0);
    odd.positions[6] = Point3::new(0.1 + 0.2, 1.0 / 3.0, -1e-7);
    let bytes = write(&[odd.clone(), cube(2.5)], LengthUnit::Millimeter);
    assert_eq!(Format::sniff(&bytes, None), Some(Format::ThreeMf));

    let doc = read(&bytes, &no_cleanup()).unwrap();
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    assert_eq!(doc.source_unit, Some(LengthUnit::Millimeter));
    assert_eq!(doc.meshes.len(), 2);
    assert_eq!(doc.meshes[0].name, "Cube");
    // Shortest round-trip formatting: bit-identical positions.
    assert_eq!(doc.meshes[0].positions, odd.positions);
    assert_eq!(doc.meshes[0].triangles, odd.triangles);
    assert_eq!(doc.meshes[1].positions, cube(2.5).positions);
}

#[test]
fn round_trip_converts_units() {
    let bytes = write(&[cube(25.4)], LengthUnit::Inch);
    let text = model_part(&bytes);
    assert!(text.contains(r#"unit="inch""#));
    assert!(text.contains(r#"<vertex x="1" y="1" z="1"/>"#), "{text}");

    let doc = read(&bytes, &ImportOptions::default()).unwrap();
    assert_eq!(doc.source_unit, Some(LengthUnit::Inch));
    for (a, b) in doc.meshes[0].positions.iter().zip(&cube(25.4).positions) {
        assert_close(a, b);
    }
}

#[test]
fn exporter_rejects_documents_without_meshes() {
    let mut out = Cursor::new(Vec::new());
    let err = ThreeMf
        .export(
            &ExchangeDocument::default(),
            &mut out,
            &ExportOptions::default(),
        )
        .unwrap_err();
    assert!(matches!(err, IoError::NothingToWrite(_)), "{err}");
    assert!(Format::ThreeMf.info().can_import && Format::ThreeMf.info().can_export);
}

#[test]
fn writer_escapes_names_and_rejects_bad_meshes() {
    let mut m = cube(1.0);
    m.name = "a<b & \"c\"".into();
    let bytes = write(&[m], LengthUnit::Millimeter);
    assert!(model_part(&bytes).contains(r#"name="a&lt;b &amp; &quot;c&quot;""#));
    let doc = read(&bytes, &no_cleanup()).unwrap();
    assert_eq!(doc.meshes[0].name, "a<b & \"c\"");

    let mut bad = cube(1.0);
    bad.positions[0].x = f64::NAN;
    let err = write_3mf(
        &[bad],
        "",
        &mut Cursor::new(Vec::new()),
        LengthUnit::Millimeter,
    );
    assert!(matches!(err, Err(IoError::Malformed { .. })));
    let mut bad = cube(1.0);
    bad.triangles.push([0, 1, 99]);
    let err = write_3mf(
        &[bad],
        "",
        &mut Cursor::new(Vec::new()),
        LengthUnit::Millimeter,
    );
    assert!(matches!(err, Err(IoError::Malformed { .. })));
}

#[test]
fn components_and_build_transforms_are_applied() {
    let body = format!(
        r##"<metadata name="Title">t</metadata>
<resources>
<m:basematerials id="5"><m:base name="Red" displaycolor="#FF0000"/></m:basematerials>
{TRIANGLE_OBJECT}
<object id="2" type="model" name="pair"><components>
 <component objectid="1"/>
 <component objectid="1" transform="1 0 0 0 1 0 0 0 1 10 0 0"/>
</components></object>
<x:vendorthing a="b"><object id="77"/></x:vendorthing>
</resources>
<build>
 <item objectid="2" transform="0 1 0 -1 0 0 0 0 1 0 0 5" partnumber="P-1"/>
 <item objectid="1" transform="-1 0 0 0 1 0 0 0 1 0 0 0"/>
</build>"##
    );
    let bytes = package(&[
        ("_rels/.rels", RELS),
        ("3D/3dmodel.model", &model("centimeter", &body)),
    ]);
    let doc = read(&bytes, &no_cleanup()).unwrap();
    assert_eq!(doc.source_unit, Some(LengthUnit::Centimeter));
    assert_eq!(doc.meshes.len(), 2, "{doc:?}");

    let pair = &doc.meshes[0];
    assert_eq!(pair.name, "pair");
    assert_eq!(pair.triangles, vec![[0, 1, 2], [3, 4, 5]]);
    // Component (translate x by 10), then item (rotate 90° about Z, lift by 5), in cm.
    let expected = [
        (0., 0., 5.),
        (0., 1., 5.),
        (-1., 0., 5.),
        (0., 10., 5.),
        (0., 11., 5.),
        (-1., 10., 5.),
    ];
    for (p, (x, y, z)) in pair.positions.iter().zip(expected) {
        assert_close(p, &Point3::new(x * 10., y * 10., z * 10.));
    }
    // The mirrored instance keeps its outward orientation: winding flipped.
    let mirrored = &doc.meshes[1];
    assert_eq!(mirrored.triangles, vec![[0, 2, 1]]);
    assert_close(&mirrored.positions[1], &Point3::new(-10., 0., 0.));
    assert!(mirrored.face_normal(0).z > 0.0);
}

#[test]
fn production_extension_paths_are_followed() {
    let root = model(
        "millimeter",
        r#"<resources><object id="1" type="model"><components>
<component objectid="3" p:path="/3D/Objects/part.model" transform="1 0 0 0 1 0 0 0 1 0 0 7"/>
</components></object></resources><build><item objectid="1"/></build>"#,
    );
    let part = model(
        "millimeter",
        &format!(
            "<resources>{}</resources><build/>",
            TRIANGLE_OBJECT.replace(r#"id="1""#, r#"id="3""#)
        ),
    );
    let bytes = package(&[
        ("_rels/.rels", RELS),
        ("3D/3dmodel.model", &root),
        ("3D/Objects/part.model", &part),
    ]);
    let doc = read(&bytes, &no_cleanup()).unwrap();
    assert_eq!(doc.meshes.len(), 1);
    assert_close(&doc.meshes[0].positions[2], &Point3::new(0., 1., 7.));
}

#[test]
fn falls_back_to_conventional_model_path() {
    let bytes = package(&[(
        "3D/3dmodel.model",
        &model(
            "meter",
            &format!("<resources>{TRIANGLE_OBJECT}</resources>"),
        ),
    )]);
    let doc = read(&bytes, &no_cleanup()).unwrap();
    assert_eq!(doc.meshes.len(), 1);
    assert_close(&doc.meshes[0].positions[1], &Point3::new(1000., 0., 0.));
    // Missing rels and missing build items are reported, not fatal.
    assert_eq!(doc.warnings.len(), 2, "{:?}", doc.warnings);
}

#[test]
fn malformed_packages_are_errors() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("not a zip", b"definitely not a zip file".to_vec()),
        ("empty", Vec::new()),
        ("no model", package(&[("_rels/.rels", RELS)])),
        (
            "index out of range",
            package(&[(
                "3D/3dmodel.model",
                &model(
                    "millimeter",
                    &format!(
                        "<resources>{}</resources><build><item objectid=\"1\"/></build>",
                        TRIANGLE_OBJECT.replace(r#"v3="2""#, r#"v3="3""#)
                    ),
                ),
            )]),
        ),
        (
            "missing object",
            package(&[(
                "3D/3dmodel.model",
                &model(
                    "millimeter",
                    &format!(
                        "<resources>{TRIANGLE_OBJECT}</resources><build><item objectid=\"9\"/></build>"
                    ),
                ),
            )]),
        ),
        (
            "cycle",
            package(&[(
                "3D/3dmodel.model",
                &model(
                    "millimeter",
                    r#"<resources><object id="1"><components><component objectid="2"/></components></object>
<object id="2"><components><component objectid="1"/></components></object></resources>
<build><item objectid="1"/></build>"#,
                ),
            )]),
        ),
        (
            "bad number",
            package(&[(
                "3D/3dmodel.model",
                &model(
                    "millimeter",
                    &format!(
                        "<resources>{}</resources>",
                        TRIANGLE_OBJECT.replace(r#"x="1""#, r#"x="1,5""#)
                    ),
                ),
            )]),
        ),
        (
            "bad xml",
            package(&[("3D/3dmodel.model", "<model><resources></model>")]),
        ),
        ("wrong root", package(&[("3D/3dmodel.model", "<html/>")])),
    ];
    for (what, bytes) in cases {
        match read(&bytes, &ImportOptions::default()) {
            Err(IoError::Malformed { .. }) => {}
            other => panic!("{what}: expected Malformed, got {other:?}"),
        }
    }
}

/// Objects 2..=levels+1 each hold `width` components of the previous object; object 1 is
/// `leaf`.
fn fan_out(leaf: &str, width: usize, levels: u32) -> Vec<u8> {
    let mut body = format!("<resources>{leaf}");
    for id in 2..=levels + 1 {
        body.push_str(&format!("<object id=\"{id}\"><components>"));
        for _ in 0..width {
            body.push_str(&format!("<component objectid=\"{}\"/>", id - 1));
        }
        body.push_str("</components></object>");
    }
    body.push_str(&format!(
        "</resources><build><item objectid=\"{}\"/></build>",
        levels + 1
    ));
    package(&[("3D/3dmodel.model", &model("millimeter", &body))])
}

#[test]
fn wide_component_trees_of_empty_meshes_are_cheap() {
    // 1000^5 = 10^15 instances of an empty mesh: must not be walked one by one.
    let empty = r#"<object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/></vertices><triangles/></mesh></object>"#;
    let started = std::time::Instant::now();
    let doc = read(&fan_out(empty, 1000, 5), &no_cleanup()).unwrap();
    assert!(started.elapsed().as_secs() < 30);
    assert_eq!(doc.meshes.len(), 1);
    assert!(doc.meshes[0].is_empty());
}

#[test]
fn huge_expansions_are_refused_before_allocating() {
    // 1000^5 instances of a triangle: 10^15 triangles. Refused, not an allocation abort.
    let err = read(&fan_out(TRIANGLE_OBJECT, 1000, 5), &no_cleanup()).unwrap_err();
    assert!(matches!(err, IoError::Unsupported(_)), "{err}");
    // 10^9 triangles: over the limit, refused too.
    const { assert!(c360_io::threemf::MAX_TRIANGLES < 1_000_000_000) };
    let err = read(&fan_out(TRIANGLE_OBJECT, 1000, 3), &no_cleanup()).unwrap_err();
    assert!(matches!(err, IoError::Unsupported(_)), "{err}");
    // A moderate fan-out (10^4 triangles) is fine.
    let doc = read(&fan_out(TRIANGLE_OBJECT, 100, 2), &no_cleanup()).unwrap();
    assert_eq!(doc.meshes[0].triangles.len(), 10_000);
    assert_eq!(doc.meshes[0].positions.len(), 30_000);
}

#[test]
fn triangles_with_repeated_indices_are_not_written() {
    let mut m = cube(1.0);
    m.triangles.push([0, 0, 1]);
    m.triangles.push([2, 3, 2]);
    let bytes = write(&[m, cube(2.0)], LengthUnit::Millimeter);
    let doc = read(&bytes, &no_cleanup()).unwrap();
    assert_eq!(doc.meshes[0].triangles, cube(1.0).triangles);
    // A mesh with only invalid triangles is left out entirely.
    let only_bad = Mesh {
        triangles: vec![[0, 1, 1]],
        ..cube(1.0)
    };
    let doc = read(
        &write(&[only_bad, cube(2.0)], LengthUnit::Millimeter),
        &no_cleanup(),
    )
    .unwrap();
    assert_eq!(doc.meshes.len(), 1);
    let err = write_3mf(
        &[Mesh {
            triangles: vec![[0, 1, 1]],
            ..cube(1.0)
        }],
        "",
        &mut Cursor::new(Vec::new()),
        LengthUnit::Millimeter,
    );
    assert!(matches!(err, Err(IoError::NothingToWrite(_))));
}

#[test]
fn truncated_and_corrupted_packages_do_not_panic() {
    let bytes = write(&[cube(3.0)], LengthUnit::Millimeter);
    for len in (0..bytes.len()).step_by(7) {
        let _ = read(&bytes[..len], &ImportOptions::default());
    }
    for i in (0..bytes.len()).step_by(3) {
        let mut b = bytes.clone();
        b[i] ^= 0x5a;
        let _ = read(&b, &ImportOptions::default());
    }
}

#[test]
fn sample_files() {
    // Written by this crate's writer.
    let doc = c360_io::import(data("cube.3mf")).unwrap();
    assert_eq!(doc.name, "cube");
    assert_eq!(doc.meshes.len(), 1);
    assert_eq!(doc.meshes[0].triangles.len(), 12);
    assert_eq!(
        doc.meshes[0].bounds().unwrap().1,
        Point3::new(10., 10., 10.)
    );

    // Hand-written XML zipped by Python's zipfile: an object made of two components (one
    // rotated), placed twice by build items in inches.
    let doc = c360_io::import(data("components.3mf")).unwrap();
    assert_eq!(doc.source_unit, Some(LengthUnit::Inch));
    assert_eq!(doc.meshes.len(), 2);
    for m in &doc.meshes {
        assert_eq!(m.triangles.len(), 24);
    }
    let (lo, hi) = doc.meshes[1].bounds().unwrap();
    assert_close(&lo, &Point3::new(50.8, 0., 0.));
    assert_close(&hi, &Point3::new(50.8 + 2.0 * 25.4, 25.4, 25.4));

    let mut file = std::fs::File::open(data("cube.3mf")).unwrap();
    let mut source = std::io::BufReader::new(&mut file);
    assert!(
        ThreeMf
            .import(&mut source, &ImportOptions::default())
            .is_ok()
    );
}

/// Regenerates `tests/data/cube.3mf`: `cargo test -p c360-io --test threemf -- --ignored`.
#[test]
#[ignore = "writes into tests/data"]
fn regenerate_cube_sample() {
    let doc = ExchangeDocument {
        name: "cube".into(),
        meshes: vec![cube(10.0)],
        ..ExchangeDocument::default()
    };
    c360_io::export(data("cube.3mf"), &doc).unwrap();
}

/// The uncompressed model part of a package.
fn model_part(bytes: &[u8]) -> String {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut file = archive.by_name("3D/3dmodel.model").unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut file, &mut text).unwrap();
    text
}
