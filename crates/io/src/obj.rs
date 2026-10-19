//! Wavefront OBJ: vertices, normals and faces.
//!
//! The reader streams line by line. Each `o` statement starts a new [`Mesh`]; `g`, `s`,
//! materials (`mtllib`, `usemtl`), texture coordinates, lines, points and free-form
//! geometry are skipped. Polygons are triangulated as fans, which is exact for the convex
//! polygons exporters write in practice.
//!
//! OBJ has no unit; [`ImportOptions::unit`] / [`ExportOptions::unit`] say what the
//! numbers mean.

use std::collections::HashMap;
use std::io::{BufRead, Write};

use c360_core_math::{Point3, Vector3};

use crate::{
    ExchangeDocument, ExportOptions, Exporter, ImportOptions, Importer, IoError, Mesh, Sink, Source,
};

const FORMAT: &str = "OBJ";

/// The OBJ format.
#[derive(Debug, Clone, Copy, Default)]
pub struct Obj;

/// One corner of a face: position index and optional normal index, both 0-based into the
/// file-global arrays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Corner {
    position: u32,
    normal: Option<u32>,
}

/// Builds one mesh, mapping file-global (position, normal) pairs to local vertices.
#[derive(Debug, Default)]
struct ObjectBuilder {
    mesh: Mesh,
    vertex_of: HashMap<Corner, u32>,
    /// Per local vertex normal, `None` where the face corner had no normal.
    normals: Vec<Option<Vector3>>,
}

impl ObjectBuilder {
    fn named(name: &str) -> Self {
        Self {
            mesh: Mesh::named(name),
            ..Self::default()
        }
    }

    fn corner(&mut self, c: Corner, positions: &[Point3], normals: &[Vector3]) -> u32 {
        *self.vertex_of.entry(c).or_insert_with(|| {
            self.mesh.positions.push(positions[c.position as usize]);
            self.normals.push(c.normal.map(|n| normals[n as usize]));
            (self.mesh.positions.len() - 1) as u32
        })
    }

    fn finish(mut self, scale: f64) -> Mesh {
        // Keep normals only if every vertex has one; mixed data cannot be represented.
        if !self.normals.is_empty() && self.normals.iter().all(Option::is_some) {
            self.mesh.normals = self.normals.into_iter().flatten().collect();
        }
        self.mesh.scale(scale);
        self.mesh
    }
}

#[derive(Debug, Default)]
struct ObjParser {
    positions: Vec<Point3>,
    normals: Vec<Vector3>,
    tex_coords: usize,
    objects: Vec<ObjectBuilder>,
    current: Option<ObjectBuilder>,
    skipped: HashMap<String, usize>,
    face: Vec<Corner>,
}

impl ObjParser {
    fn line(&mut self, line: &str) -> Result<(), String> {
        let line = strip_comment(line).trim();
        let mut tokens = line.split_whitespace();
        let Some(keyword) = tokens.next() else {
            return Ok(());
        };
        match keyword {
            "v" => {
                let [x, y, z] = floats::<3>(&mut tokens, "v")?;
                // Optional w or vertex colour (r g b) follow; ignore them.
                self.positions.push(Point3::new(x, y, z));
            }
            "vn" => {
                let [x, y, z] = floats::<3>(&mut tokens, "vn")?;
                let n = Vector3::new(x, y, z);
                self.normals.push(n.try_normalize(0.0).unwrap_or(n));
            }
            "vt" => self.tex_coords += 1,
            "f" | "fo" => {
                self.face.clear();
                for token in tokens {
                    let corner = self.parse_corner(token)?;
                    self.face.push(corner);
                }
                if self.face.len() < 3 {
                    return Err(format!("face has {} vertices", self.face.len()));
                }
                let face = std::mem::take(&mut self.face);
                let (positions, normals) = (&self.positions, &self.normals);
                let object = self.current.get_or_insert_with(ObjectBuilder::default);
                let first = object.corner(face[0], positions, normals);
                for pair in face[1..].windows(2) {
                    let b = object.corner(pair[0], positions, normals);
                    let c = object.corner(pair[1], positions, normals);
                    object.mesh.triangles.push([first, b, c]);
                }
                self.face = face;
            }
            "o" => {
                let name = line[1..].trim();
                if let Some(done) = self.current.take()
                    && !done.mesh.triangles.is_empty()
                {
                    self.objects.push(done);
                }
                self.current = Some(ObjectBuilder::named(name));
            }
            "g" | "s" | "mtllib" | "usemtl" | "l" | "p" => {}
            other => *self.skipped.entry(other.to_string()).or_default() += 1,
        }
        Ok(())
    }

    /// Parse `v`, `v/vt`, `v//vn` or `v/vt/vn` (1-based, negative = relative to the end).
    fn parse_corner(&self, token: &str) -> Result<Corner, String> {
        let mut parts = token.split('/');
        let resolve = |s: &str, len: usize, what: &str| -> Result<u32, String> {
            let i: i64 = s
                .parse()
                .map_err(|_| format!("bad {what} index `{s}` in `{token}`"))?;
            let resolved = match i {
                0 => None,
                i if i > 0 => Some(i - 1),
                i => Some(len as i64 + i),
            };
            match resolved {
                Some(r) if r >= 0 && (r as usize) < len => Ok(r as u32),
                _ => Err(format!(
                    "{what} index {i} out of range ({len} defined) in `{token}`"
                )),
            }
        };
        let position = resolve(
            parts.next().unwrap_or_default(),
            self.positions.len(),
            "vertex",
        )?;
        let tex = parts.next();
        if let Some(t) = tex.filter(|t| !t.is_empty()) {
            resolve(t, self.tex_coords, "texture")?;
        }
        let normal = match parts.next() {
            Some(n) if !n.is_empty() => Some(resolve(n, self.normals.len(), "normal")?),
            _ => None,
        };
        Ok(Corner { position, normal })
    }

    fn finish(mut self, scale: f64) -> (Vec<Mesh>, Vec<String>) {
        if let Some(last) = self.current.take() {
            self.objects.push(last);
        }
        let meshes = self
            .objects
            .into_iter()
            .filter(|o| !o.mesh.triangles.is_empty())
            .map(|o| o.finish(scale))
            .collect();
        let mut skipped: Vec<_> = self.skipped.into_iter().collect();
        skipped.sort();
        let warnings = skipped
            .into_iter()
            .map(|(k, n)| format!("skipped {n} unsupported `{k}` statements"))
            .collect();
        (meshes, warnings)
    }
}

/// Remove a `#` comment: one at the start of the line or after whitespace. A `#` inside a
/// token (`o Bracket#2`) is part of it.
fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    match (0..bytes.len())
        .find(|&i| bytes[i] == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()))
    {
        Some(i) => &line[..i],
        None => line,
    }
}

fn floats<'a, const N: usize>(
    tokens: &mut impl Iterator<Item = &'a str>,
    what: &str,
) -> Result<[f64; N], String> {
    let mut out = [0.0f64; N];
    for slot in &mut out {
        let tok = tokens
            .next()
            .ok_or_else(|| format!("`{what}` needs {N} numbers"))?;
        *slot = tok
            .parse()
            .map_err(|_| format!("`{tok}` is not a number"))?;
        if !slot.is_finite() {
            return Err(format!("`{tok}` is not finite"));
        }
    }
    Ok(out)
}

/// Read an OBJ stream into meshes, one per object. Returns the meshes and warnings.
pub fn read_meshes(
    reader: &mut dyn BufRead,
    options: &ImportOptions,
) -> Result<(Vec<Mesh>, Vec<String>), IoError> {
    let mut parser = ObjParser::default();
    let mut line = String::new();
    let mut logical = String::new();
    let mut line_no = 0usize;
    let mut start_line = 1usize;
    loop {
        line.clear();
        let n = reader.read_line(&mut line).map_err(|e| {
            if e.kind() == std::io::ErrorKind::InvalidData {
                IoError::malformed(FORMAT, format!("line {}: not UTF-8 text", line_no + 1))
            } else {
                e.into()
            }
        })?;
        if n == 0 {
            break;
        }
        line_no += 1;
        if logical.is_empty() {
            start_line = line_no;
        }
        let trimmed = line.trim_end_matches(['\n', '\r']);
        // A trailing backslash continues the statement on the next line.
        if let Some(cont) = trimmed.strip_suffix('\\') {
            logical.push_str(cont);
            logical.push(' ');
            continue;
        }
        logical.push_str(trimmed);
        parser
            .line(&logical)
            .map_err(|m| IoError::malformed(FORMAT, format!("line {start_line}: {m}")))?;
        logical.clear();
    }
    if !logical.is_empty() {
        parser
            .line(&logical)
            .map_err(|m| IoError::malformed(FORMAT, format!("line {start_line}: {m}")))?;
    }
    let (mut meshes, mut warnings) = parser.finish(options.unit.to_mm());
    if options.cleanup_meshes {
        for m in &mut meshes {
            let r = m.cleanup(options.weld_tolerance);
            if r.removed_degenerate > 0 {
                warnings.push(format!(
                    "removed {} degenerate triangles from `{}`",
                    r.removed_degenerate, m.name
                ));
            }
        }
    }
    Ok((meshes, warnings))
}

/// Write meshes as OBJ. Positions are divided by `unit_mm`. Normals are written when a
/// mesh has them.
pub fn write_meshes(meshes: &[Mesh], writer: &mut dyn Write, unit_mm: f64) -> Result<(), IoError> {
    writeln!(writer, "# Clone 360 OBJ export")?;
    let scale = 1.0 / unit_mm;
    let (mut v_base, mut n_base) = (1usize, 1usize);
    for (i, m) in meshes.iter().enumerate() {
        m.validate().map_err(|e| IoError::malformed(FORMAT, e))?;
        let name = if m.name.trim().is_empty() {
            format!("object{}", i + 1)
        } else {
            m.name.split_whitespace().collect::<Vec<_>>().join("_")
        };
        writeln!(writer, "o {name}")?;
        for p in &m.positions {
            // `{}` prints the shortest string that parses back to the same f64.
            writeln!(writer, "v {} {} {}", p.x * scale, p.y * scale, p.z * scale)?;
        }
        let has_normals = !m.normals.is_empty();
        for n in &m.normals {
            writeln!(writer, "vn {} {} {}", n.x, n.y, n.z)?;
        }
        for t in &m.triangles {
            let [a, b, c] = t.map(|v| v as usize);
            if has_normals {
                writeln!(
                    writer,
                    "f {}//{} {}//{} {}//{}",
                    a + v_base,
                    a + n_base,
                    b + v_base,
                    b + n_base,
                    c + v_base,
                    c + n_base
                )?;
            } else {
                writeln!(writer, "f {} {} {}", a + v_base, b + v_base, c + v_base)?;
            }
        }
        v_base += m.positions.len();
        n_base += m.normals.len();
    }
    Ok(())
}

impl Importer for Obj {
    fn import(
        &self,
        source: &mut dyn Source,
        options: &ImportOptions,
    ) -> Result<ExchangeDocument, IoError> {
        let (meshes, warnings) = read_meshes(source, options)?;
        Ok(ExchangeDocument {
            meshes,
            warnings,
            ..Default::default()
        })
    }
}

impl Exporter for Obj {
    fn export(
        &self,
        document: &ExchangeDocument,
        sink: &mut dyn Sink,
        options: &ExportOptions,
    ) -> Result<(), IoError> {
        if document.meshes.iter().all(Mesh::is_empty) {
            return Err(IoError::NothingToWrite(
                "OBJ stores triangle meshes; tessellate B-rep bodies first".into(),
            ));
        }
        write_meshes(&document.meshes, sink, options.unit.to_mm())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::LengthUnit;

    const CUBE_FACE: &str = "# two objects\nmtllib x.mtl\n\
        o first\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvn 0 0 1\n\
        usemtl red\ns off\nf 1/1/1 2/1/1 3/1/1 4/1/1\n\
        o second\nv 0 0 1\nv 1 0 1\nv 0 1 \\\n 1\nf -3 -2 -1\n";

    #[test]
    fn reads_objects_quads_and_negative_indices() {
        let (meshes, warnings) =
            read_meshes(&mut Cursor::new(CUBE_FACE), &ImportOptions::default()).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(meshes.len(), 2);
        assert_eq!(meshes[0].name, "first");
        assert_eq!(meshes[0].triangles, vec![[0, 1, 2], [0, 2, 3]]);
        assert_eq!(meshes[0].normals.len(), 4);
        assert_eq!(meshes[1].triangles.len(), 1);
        assert_eq!(meshes[1].positions[2], Point3::new(0.0, 1.0, 1.0));
        assert!(meshes[1].normals.is_empty());
    }

    #[test]
    fn errors_name_the_line() {
        let err = read_meshes(
            &mut Cursor::new("v 0 0 0\nf 1 2 3\n"),
            &ImportOptions::default(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("line 2"), "{err}");
        let err =
            read_meshes(&mut Cursor::new("v 0 zero 0\n"), &ImportOptions::default()).unwrap_err();
        assert!(err.to_string().contains("line 1"), "{err}");
        assert!(
            read_meshes(
                &mut Cursor::new("v 0 0 0\nf 1 1\n"),
                &ImportOptions::default()
            )
            .is_err()
        );
    }

    #[test]
    fn round_trip_with_units_and_normals() {
        let (meshes, _) =
            read_meshes(&mut Cursor::new(CUBE_FACE), &ImportOptions::default()).unwrap();
        let doc = ExchangeDocument {
            meshes,
            ..Default::default()
        };
        let mut out = Cursor::new(Vec::new());
        let cm = ExportOptions {
            unit: LengthUnit::Centimeter,
            ..Default::default()
        };
        Obj.export(&doc, &mut out, &cm).unwrap();
        let text = String::from_utf8(out.into_inner()).unwrap();
        assert!(text.contains("v 0.1 0.1 0\n"), "{text}");
        assert!(text.contains("f 1//1 2//2 3//3\n"), "{text}");

        let back = Obj
            .import(
                &mut Cursor::new(text),
                &ImportOptions {
                    unit: LengthUnit::Centimeter,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(back.meshes.len(), 2);
        for (a, b) in back.meshes.iter().zip(&doc.meshes) {
            assert_eq!(a.triangles, b.triangles);
            assert_eq!(a.normals, b.normals);
            for (p, q) in a.positions.iter().zip(&b.positions) {
                assert!((p - q).norm() < 1e-12);
            }
        }
    }

    #[test]
    fn hash_inside_names_is_not_a_comment() {
        let src = "o Bracket#2 # trailing comment\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3 #c\n";
        let (meshes, _) = read_meshes(&mut Cursor::new(src), &ImportOptions::default()).unwrap();
        assert_eq!(meshes[0].name, "Bracket#2");
    }

    #[test]
    fn unknown_statements_warn() {
        let (_, warnings) = read_meshes(
            &mut Cursor::new("v 0 0 0\nv 1 0 0\nv 0 1 0\ncurv 0 1 1 2\nf 1 2 3\n"),
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(
            warnings,
            vec!["skipped 1 unsupported `curv` statements".to_string()]
        );
    }
}
