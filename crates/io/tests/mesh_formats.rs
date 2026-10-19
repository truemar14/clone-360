//! STL and OBJ against sample files from independent producers (gmsh/OCCT, Blender-style
//! OBJ), through the public `import`/`export` API.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use c360_io::{ExportOptions, Format, ImportOptions, LengthUnit, Mesh};

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

/// A file path in the temp directory, deleted when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let file = format!("c360-io-{}-{name}", std::process::id());
        Self(std::env::temp_dir().join(file))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Signed volume by the divergence theorem; positive for an outward-wound closed mesh.
fn volume(m: &Mesh) -> f64 {
    (0..m.triangles.len())
        .map(|i| {
            let [a, b, c] = m.triangle_points(i);
            a.coords.dot(&b.coords.cross(&c.coords)) / 6.0
        })
        .sum()
}

/// Number of edges not shared by exactly two triangles in opposite directions.
fn open_edges(m: &Mesh) -> usize {
    let mut uses: HashMap<(u32, u32), i32> = HashMap::new();
    for t in &m.triangles {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *uses.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    uses.values().filter(|&&v| v != 0).count()
}

#[test]
fn detects_sample_formats_by_content() {
    for (file, format) in [
        ("cube_ascii.stl", Format::Stl),
        ("sphere_binary.stl", Format::Stl),
        ("cube.obj", Format::Obj),
    ] {
        assert_eq!(c360_io::detect(&data(file)).unwrap(), format, "{file}");
    }
}

#[test]
fn ascii_stl_cube_is_closed() {
    let doc = c360_io::import(data("cube_ascii.stl")).unwrap();
    assert_eq!(doc.meshes.len(), 1);
    let m = &doc.meshes[0];
    assert_eq!(m.name, "Created by Gmsh");
    assert_eq!(m.triangles.len(), 24);
    assert_eq!(open_edges(m), 0);
    assert!((volume(m) - 1000.0).abs() < 1e-9, "{}", volume(m));
}

#[test]
fn binary_stl_sphere_is_closed_and_welded() {
    let doc = c360_io::import(data("sphere_binary.stl")).unwrap();
    let m = &doc.meshes[0];
    assert_eq!(m.triangles.len(), 386);
    // A closed triangulated sphere: V - E + F = 2 with E = 3F/2.
    assert_eq!(m.positions.len(), 386 / 2 + 2);
    assert_eq!(open_edges(m), 0);
    let exact = 4.0 / 3.0 * std::f64::consts::PI * 125.0;
    let v = volume(m);
    assert!(v < exact && v > 0.95 * exact, "{v}");
}

#[test]
fn obj_cube_reads_quads_and_normals() {
    let doc = c360_io::import(data("cube.obj")).unwrap();
    assert_eq!(doc.name, "cube");
    assert_eq!(doc.meshes.len(), 1);
    let m = &doc.meshes[0];
    assert_eq!(m.name, "Cube");
    assert_eq!(m.triangles.len(), 12);
    // Flat-shaded: each corner of each face has its own normal, so 6 faces * 4 vertices.
    assert_eq!(m.positions.len(), 24);
    assert_eq!(m.normals.len(), 24);
    assert!((volume(m) - 1000.0).abs() < 1e-9);
    for (i, _) in m.triangles.iter().enumerate() {
        let stored = m.normals[m.triangles[i][0] as usize];
        assert!((m.face_normal(i) - stored).norm() < 1e-9);
    }
}

#[test]
fn every_mesh_format_round_trips_through_files() {
    let source = c360_io::import(data("sphere_binary.stl")).unwrap();
    for (name, ascii) in [("rt.stl", false), ("rt_ascii.stl", true), ("rt.obj", false)] {
        let scratch = Scratch::new(name);
        let path = &scratch.0;
        let options = ExportOptions {
            ascii,
            ..Default::default()
        };
        c360_io::export_with(path, &source, &options).unwrap();
        let back = c360_io::import(path).unwrap();
        let (a, b) = (&source.meshes[0], &back.meshes[0]);
        assert_eq!(a.triangles.len(), b.triangles.len(), "{name}");
        assert_eq!(a.positions.len(), b.positions.len(), "{name}");
        // STL stores f32; OBJ and ASCII STL print f64 exactly.
        assert!((volume(a) - volume(b)).abs() < 1e-3, "{name}");
        assert_eq!(open_edges(b), 0, "{name}");
    }
}

#[test]
fn units_convert_on_both_sides() {
    let source = c360_io::import(data("cube.obj")).unwrap();
    let scratch = Scratch::new("inches.stl");
    let path = &scratch.0;
    let inches = ExportOptions {
        unit: LengthUnit::Inch,
        ..Default::default()
    };
    c360_io::export_with(path, &source, &inches).unwrap();
    // Read back as millimetres: the numbers are now 25.4 times smaller.
    let as_mm = c360_io::import(path).unwrap();
    let (lo, hi) = as_mm.meshes[0].bounds().unwrap();
    assert!(((hi - lo).x - 10.0 / 25.4).abs() < 1e-6);
    // Read back declaring inches: the original size returns.
    let as_in = c360_io::import_with(
        path,
        &ImportOptions {
            unit: LengthUnit::Inch,
            ..Default::default()
        },
    )
    .unwrap();
    let (lo, hi) = as_in.meshes[0].bounds().unwrap();
    assert!(((hi - lo).x - 10.0).abs() < 1e-5);
}

#[test]
fn garbage_never_panics() {
    let originals = [
        std::fs::read(data("cube_ascii.stl")).unwrap(),
        std::fs::read(data("sphere_binary.stl")).unwrap(),
        std::fs::read(data("cube.obj")).unwrap(),
    ];
    for original in &originals {
        for cut in (0..original.len()).step_by(37) {
            for format in [Format::Stl, Format::Obj] {
                let importer = format.importer().unwrap();
                let mut bytes = original[..cut].to_vec();
                // Flip a byte too, so content is wrong and not only short.
                if let Some(b) = bytes.get_mut(cut / 2) {
                    *b ^= 0x5a;
                }
                let _ =
                    importer.import(&mut std::io::Cursor::new(bytes), &ImportOptions::default());
            }
        }
    }
}

#[test]
fn failed_export_keeps_the_existing_file() {
    let scratch = Scratch::new("keep.stl");
    let path = &scratch.0;
    std::fs::copy(data("cube_ascii.stl"), path).unwrap();
    // Nothing to write: the export fails and the old file must survive untouched.
    let err = c360_io::export(path, &c360_io::ExchangeDocument::default());
    assert!(err.is_err());
    assert_eq!(
        std::fs::read(path).unwrap(),
        std::fs::read(data("cube_ascii.stl")).unwrap()
    );
    let partial = path.with_file_name(format!(
        ".{}.c360-partial",
        path.file_name().unwrap().to_string_lossy()
    ));
    assert!(!partial.exists());
}
