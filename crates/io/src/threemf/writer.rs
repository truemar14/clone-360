//! Streaming 3MF package writer.

use std::io::{BufWriter, Write};

use zip::CompressionMethod;
use zip::ZipWriter;
use zip::result::ZipError;
use zip::write::SimpleFileOptions;

use super::{CORE_NAMESPACE, DEFAULT_MODEL_PATH, FORMAT, MODEL_RELATIONSHIP_TYPE};
use crate::{IoError, LengthUnit, Mesh, Sink};

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\
</Types>\n";

/// Uncompressed part size above which the model part is written with zip64 headers. The
/// zip limit is 4 GiB; the estimate below is rough, so leave a wide margin.
const ZIP64_THRESHOLD: u64 = 3 << 30;

/// Write `meshes` as a 3MF package to `sink`, positions converted from millimetres to
/// `unit`. Triangles that repeat a vertex index are invalid in 3MF and are left out (the
/// exporter has no warnings channel; [`Mesh::cleanup`] removes them beforehand). Meshes
/// with no valid triangle are skipped; `name` becomes the `Title` metadata when not empty.
pub fn write_3mf(
    meshes: &[Mesh],
    name: &str,
    sink: &mut dyn Sink,
    unit: LengthUnit,
) -> Result<(), IoError> {
    for m in meshes {
        m.validate().map_err(|e| IoError::malformed(FORMAT, e))?;
        if let Some(p) = m
            .positions
            .iter()
            .find(|p| !p.coords.iter().all(|c| c.is_finite()))
        {
            return Err(IoError::malformed(
                FORMAT,
                format!("mesh \"{}\" has a non-finite vertex {p}", m.name),
            ));
        }
    }
    let meshes: Vec<&Mesh> = meshes
        .iter()
        .filter(|m| m.triangles.iter().any(valid_triangle))
        .collect();
    if meshes.is_empty() {
        return Err(IoError::NothingToWrite("all meshes are empty".into()));
    }

    let mut zip = ZipWriter::new(sink);
    // Level 3: on a 2M-triangle mesh, 3.5× faster than the default (6) for a 2% larger
    // file; level 1 is faster still but nearly doubles the size.
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(3));
    zip.start_file("[Content_Types].xml", options)
        .map_err(zip_error)?;
    zip.write_all(CONTENT_TYPES.as_bytes())?;
    zip.start_file("_rels/.rels", options).map_err(zip_error)?;
    write!(
        zip,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
         <Relationship Target=\"/{DEFAULT_MODEL_PATH}\" Id=\"rel0\" Type=\"{MODEL_RELATIONSHIP_TYPE}\"/>\
         </Relationships>\n"
    )?;

    // A vertex line is ~60-80 bytes, a triangle line ~40-50.
    let estimate: u64 = meshes
        .iter()
        .map(|m| m.positions.len() as u64 * 80 + m.triangles.len() as u64 * 50)
        .sum();
    let model_options = options.large_file(estimate > ZIP64_THRESHOLD);
    zip.start_file(DEFAULT_MODEL_PATH, model_options)
        .map_err(zip_error)?;
    {
        let mut w = BufWriter::with_capacity(1 << 16, &mut zip);
        write_model(&mut w, &meshes, name, unit)?;
        w.flush()?;
    }
    zip.finish().map_err(zip_error)?;
    Ok(())
}

fn write_model(
    w: &mut dyn Write,
    meshes: &[&Mesh],
    name: &str,
    unit: LengthUnit,
) -> Result<(), IoError> {
    writeln!(w, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>")?;
    writeln!(
        w,
        "<model unit=\"{}\" xml:lang=\"en-US\" xmlns=\"{CORE_NAMESPACE}\">",
        unit.threemf_name()
    )?;
    writeln!(w, " <metadata name=\"Application\">Clone 360</metadata>")?;
    if !name.trim().is_empty() {
        writeln!(w, " <metadata name=\"Title\">{}</metadata>", Escaped(name))?;
    }
    writeln!(w, " <resources>")?;
    let unit_mm = unit.to_mm();
    for (i, m) in meshes.iter().enumerate() {
        let id = i + 1;
        let name = if m.name.trim().is_empty() {
            format!("Object {id}")
        } else {
            m.name.clone()
        };
        writeln!(
            w,
            "  <object id=\"{id}\" type=\"model\" name=\"{}\">",
            Escaped(&name)
        )?;
        writeln!(w, "   <mesh>")?;
        writeln!(w, "    <vertices>")?;
        for p in &m.positions {
            // `{}` prints the shortest decimal that parses back to the same f64.
            writeln!(
                w,
                "     <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>",
                p.x / unit_mm,
                p.y / unit_mm,
                p.z / unit_mm
            )?;
        }
        writeln!(w, "    </vertices>")?;
        writeln!(w, "    <triangles>")?;
        for [a, b, c] in m.triangles.iter().filter(|t| valid_triangle(t)) {
            writeln!(w, "     <triangle v1=\"{a}\" v2=\"{b}\" v3=\"{c}\"/>")?;
        }
        writeln!(w, "    </triangles>")?;
        writeln!(w, "   </mesh>")?;
        writeln!(w, "  </object>")?;
    }
    writeln!(w, " </resources>")?;
    writeln!(w, " <build>")?;
    for i in 0..meshes.len() {
        writeln!(w, "  <item objectid=\"{}\"/>", i + 1)?;
    }
    writeln!(w, " </build>")?;
    writeln!(w, "</model>")?;
    Ok(())
}

/// Whether a triangle uses three distinct vertices, as the 3MF core spec requires.
fn valid_triangle(t: &[u32; 3]) -> bool {
    t[0] != t[1] && t[1] != t[2] && t[0] != t[2]
}

/// XML-escapes text for attribute values and element content, dropping characters XML 1.0
/// cannot carry.
struct Escaped<'a>(&'a str);

impl std::fmt::Display for Escaped<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for c in self.0.chars() {
            match c {
                '&' => f.write_str("&amp;")?,
                '<' => f.write_str("&lt;")?,
                '>' => f.write_str("&gt;")?,
                '"' => f.write_str("&quot;")?,
                '\'' => f.write_str("&apos;")?,
                '\t' | '\n' | '\r' => write!(f, "&#{};", c as u32)?,
                c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
                c => write!(f, "{c}")?,
            }
        }
        Ok(())
    }
}

/// Converts a zip writer error into an [`IoError`].
fn zip_error(e: ZipError) -> IoError {
    match e {
        ZipError::Io(e) => IoError::Io(e),
        other => IoError::Io(std::io::Error::other(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_markup_and_drops_control_characters() {
        let s = Escaped("a<b & \"c\"\u{1}\n").to_string();
        assert_eq!(s, "a&lt;b &amp; &quot;c&quot;&#10;");
    }
}
