//! STL, binary and ASCII.
//!
//! [`StlReader`] streams triangles one at a time, so callers can process files larger
//! than memory; the [`Stl`] importer collects them into one [`Mesh`] per `solid`.
//! [`BinaryStlWriter`] and [`AsciiStlWriter`] stream the other way.
//!
//! STL has no unit; [`ImportOptions::unit`] and [`ExportOptions::unit`] say what the
//! numbers mean. Vertex order defines orientation; stored facet normals are only checked
//! against it (see [`MeshBuilder`]), and on export normals are recomputed from the winding.

use std::io::{BufRead, Read, SeekFrom, Write};

use c360_core_math::{Point3, Vector3};

use crate::mesh::{MeshBuilder, triangle_normal};
use crate::{
    ExchangeDocument, ExportOptions, Exporter, ImportOptions, Importer, IoError, Mesh, Sink, Source,
};

const FORMAT: &str = "STL";
/// Bytes of the binary header before the triangle count.
const HEADER_LEN: usize = 80;
/// Bytes per binary triangle record.
const RECORD_LEN: usize = 50;
/// How far ahead [`StlReader::new`] looks to tell ASCII from binary.
const SNIFF_LEN: usize = 512;

/// One triangle as stored in an STL file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StlTriangle {
    /// Index of the `solid` block (ASCII) this triangle belongs to; always 0 for binary.
    pub solid: usize,
    /// Stored facet normal (may be zero or wrong in real files).
    pub normal: Vector3,
    /// Corners in file order.
    pub vertices: [Point3; 3],
    /// Binary "attribute byte count" field (sometimes used for colour); 0 for ASCII.
    pub attribute: u16,
}

/// Which STL encoding a file uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StlEncoding {
    /// Text (`solid` ... `endsolid`).
    Ascii,
    /// 80-byte header, `u32` count, 50-byte records.
    Binary,
}

/// Streaming STL reader. Iterate it to get triangles.
#[derive(Debug)]
pub struct StlReader<R> {
    inner: Inner<Prefixed<R>>,
    encoding: StlEncoding,
    solid_names: Vec<String>,
    header: Vec<u8>,
}

#[derive(Debug)]
enum Inner<R> {
    Binary {
        reader: R,
        /// Triangles still expected per the header; `None` means "until end of file"
        /// (the header count was 0, as written by streaming exporters that cannot seek).
        remaining: Option<u32>,
        read: u32,
    },
    Ascii(AsciiState<R>),
    Done,
}

#[derive(Debug)]
struct AsciiState<R> {
    reader: R,
    raw: Vec<u8>,
    line: String,
    line_no: usize,
    in_solid: bool,
    pending: Vec<StlTriangle>,
}

impl<R: BufRead> StlReader<R> {
    /// Start reading, detecting the encoding from the first bytes.
    pub fn new(reader: R) -> Result<Self, IoError> {
        Self::with_length(reader, None)
    }

    /// Start reading; `total_len` (the file size, if known) makes binary detection exact.
    pub fn with_length(mut reader: R, total_len: Option<u64>) -> Result<Self, IoError> {
        // Read ahead, then replay those bytes so the parsers see the whole file.
        let mut head = vec![0u8; SNIFF_LEN];
        let n = read_fully(&mut reader, &mut head)?;
        head.truncate(n);
        let encoding = detect_encoding(&head, total_len);
        Self::start_with(Prefixed::new(head, reader), encoding)
    }

    fn start_with(mut reader: Prefixed<R>, encoding: StlEncoding) -> Result<Self, IoError> {
        match encoding {
            StlEncoding::Binary => {
                let mut header = [0u8; HEADER_LEN + 4];
                read_exact_or(&mut reader, &mut header, || {
                    "file is shorter than the 84-byte binary header".into()
                })?;
                let count = u32::from_le_bytes([header[80], header[81], header[82], header[83]]);
                Ok(Self {
                    inner: Inner::Binary {
                        reader,
                        remaining: (count != 0).then_some(count),
                        read: 0,
                    },
                    encoding,
                    solid_names: vec![String::new()],
                    header: header[..HEADER_LEN].to_vec(),
                })
            }
            StlEncoding::Ascii => Ok(Self {
                inner: Inner::Ascii(AsciiState {
                    reader,
                    raw: Vec::new(),
                    line: String::new(),
                    line_no: 0,
                    in_solid: false,
                    pending: Vec::new(),
                }),
                encoding,
                solid_names: Vec::new(),
                header: Vec::new(),
            }),
        }
    }

    /// The encoding being read.
    pub fn encoding(&self) -> StlEncoding {
        self.encoding
    }

    /// Names of the solids seen so far, indexed by [`StlTriangle::solid`]. Binary files
    /// have exactly one, named from the header if it looks like text.
    pub fn solid_names(&self) -> &[String] {
        &self.solid_names
    }

    /// The raw 80-byte binary header (empty for ASCII).
    pub fn header(&self) -> &[u8] {
        &self.header
    }

    fn next_binary(&mut self) -> Option<Result<StlTriangle, IoError>> {
        let Inner::Binary {
            reader,
            remaining,
            read,
        } = &mut self.inner
        else {
            return None;
        };
        if *remaining == Some(0) {
            self.inner = Inner::Done;
            return None;
        }
        let mut record = [0u8; RECORD_LEN];
        let got = match read_fully(reader, &mut record) {
            Ok(n) => n,
            Err(e) => return Some(Err(e.into())),
        };
        if got == 0 && remaining.is_none() {
            self.inner = Inner::Done;
            return None;
        }
        if got < RECORD_LEN {
            let msg = match remaining {
                Some(r) => format!(
                    "truncated: header promises {} triangles, file ends after {}",
                    *read + *r,
                    *read
                ),
                None => format!("trailing {got} bytes after {} triangles", *read),
            };
            self.inner = Inner::Done;
            return Some(Err(IoError::malformed(FORMAT, msg)));
        }
        if let Some(r) = remaining {
            *r -= 1;
        }
        *read += 1;
        let f = |i: usize| {
            let o = 4 * i;
            f32::from_le_bytes([record[o], record[o + 1], record[o + 2], record[o + 3]]) as f64
        };
        let v = |k: usize| Point3::new(f(3 + 3 * k), f(4 + 3 * k), f(5 + 3 * k));
        Some(Ok(StlTriangle {
            solid: 0,
            normal: Vector3::new(f(0), f(1), f(2)),
            vertices: [v(0), v(1), v(2)],
            attribute: u16::from_le_bytes([record[48], record[49]]),
        }))
    }

    fn next_ascii(&mut self) -> Option<Result<StlTriangle, IoError>> {
        let Inner::Ascii(state) = &mut self.inner else {
            return None;
        };
        if let Some(t) = state.pending.pop() {
            return Some(Ok(t));
        }
        match state.next_facet(&mut self.solid_names) {
            Ok(Some(t)) => Some(Ok(t)),
            Ok(None) => {
                self.inner = Inner::Done;
                None
            }
            Err(e) => {
                self.inner = Inner::Done;
                Some(Err(e))
            }
        }
    }
}

impl<R: BufRead> Iterator for StlReader<R> {
    type Item = Result<StlTriangle, IoError>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.inner {
            Inner::Binary { .. } => self.next_binary(),
            Inner::Ascii(_) => self.next_ascii(),
            Inner::Done => None,
        }
    }
}

impl<R: BufRead> AsciiState<R> {
    /// Read the next non-empty line into `self.line`; returns `false` at end of file.
    fn next_line(&mut self) -> Result<bool, IoError> {
        loop {
            self.raw.clear();
            if self.reader.read_until(b'\n', &mut self.raw)? == 0 {
                return Ok(false);
            }
            self.line_no += 1;
            // Names may be in any 8-bit encoding; keywords and numbers are ASCII.
            self.line.clear();
            self.line.push_str(&String::from_utf8_lossy(&self.raw));
            if self.line_no == 1 {
                self.line = self.line.trim_start_matches('\u{feff}').to_string();
            }
            if !self.line.trim().is_empty() {
                return Ok(true);
            }
        }
    }

    fn error(&self, message: impl std::fmt::Display) -> IoError {
        IoError::malformed(FORMAT, format!("line {}: {message}", self.line_no))
    }

    /// Parse up to the next complete facet. Polygonal facets (more than three vertices,
    /// which some tools write) are fanned into triangles; extras go into `pending`.
    fn next_facet(&mut self, solids: &mut Vec<String>) -> Result<Option<StlTriangle>, IoError> {
        loop {
            if !self.next_line()? {
                if self.in_solid {
                    // Missing `endsolid` is common enough to accept silently.
                    self.in_solid = false;
                }
                return Ok(None);
            }
            let line = self.line.trim();
            let (keyword, rest) = split_keyword(line);
            match keyword.to_ascii_lowercase().as_str() {
                "solid" => {
                    solids.push(rest.trim().to_string());
                    self.in_solid = true;
                }
                "endsolid" => self.in_solid = false,
                "facet" => {
                    if !self.in_solid {
                        // Tolerate a missing `solid` line.
                        solids.push(String::new());
                        self.in_solid = true;
                    }
                    let normal = parse_normal(rest).map_err(|m| self.error(m))?;
                    return self.read_facet_body(normal, solids.len() - 1).map(Some);
                }
                _ => {
                    return Err(
                        self.error(format!("expected `facet` or `endsolid`, found `{line}`"))
                    );
                }
            }
        }
    }

    fn read_facet_body(&mut self, normal: Vector3, solid: usize) -> Result<StlTriangle, IoError> {
        let mut vertices: Vec<Point3> = Vec::with_capacity(3);
        loop {
            if !self.next_line()? {
                return Err(self.error("file ends inside a facet"));
            }
            let (keyword, rest) = split_keyword(self.line.trim());
            match keyword.to_ascii_lowercase().as_str() {
                "outer" | "endloop" => {}
                "vertex" => {
                    let p = parse_floats::<3>(rest).map_err(|m| self.error(m))?;
                    vertices.push(Point3::new(p[0], p[1], p[2]));
                }
                "endfacet" => break,
                _ => return Err(self.error(format!("unexpected `{}` in facet", self.line.trim()))),
            }
        }
        if vertices.len() < 3 {
            return Err(self.error(format!("facet has {} vertices", vertices.len())));
        }
        let tri = |k: usize| StlTriangle {
            solid,
            normal,
            vertices: [vertices[0], vertices[k], vertices[k + 1]],
            attribute: 0,
        };
        // Extra fan triangles are popped from the back, so push them in reverse.
        for k in (2..vertices.len() - 1).rev() {
            self.pending.push(tri(k));
        }
        Ok(tri(1))
    }
}

fn split_keyword(line: &str) -> (&str, &str) {
    match line.find(char::is_whitespace) {
        Some(i) => (&line[..i], &line[i..]),
        None => (line, ""),
    }
}

fn parse_normal(rest: &str) -> Result<Vector3, String> {
    let rest = rest.trim();
    let (kw, nums) = split_keyword(rest);
    if rest.is_empty() {
        return Ok(Vector3::zeros());
    }
    if !kw.eq_ignore_ascii_case("normal") {
        return Err(format!("expected `normal`, found `{kw}`"));
    }
    let n = parse_floats::<3>(nums)?;
    Ok(Vector3::new(n[0], n[1], n[2]))
}

fn parse_floats<const N: usize>(s: &str) -> Result<[f64; N], String> {
    let mut out = [0.0; N];
    let mut it = s.split_whitespace();
    for slot in &mut out {
        let tok = it
            .next()
            .ok_or_else(|| format!("expected {N} numbers in `{}`", s.trim()))?;
        *slot = tok
            .parse()
            .map_err(|_| format!("`{tok}` is not a number"))?;
    }
    if let Some(extra) = it.next() {
        return Err(format!("unexpected `{extra}` after {N} numbers"));
    }
    Ok(out)
}

/// Decide the encoding from the first bytes (and the file length, when known).
pub fn detect_encoding(head: &[u8], total_len: Option<u64>) -> StlEncoding {
    if let (Some(len), Some(c)) = (total_len, head.get(HEADER_LEN..HEADER_LEN + 4)) {
        let count = u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as u64;
        if len == (HEADER_LEN + 4) as u64 + RECORD_LEN as u64 * count {
            return StlEncoding::Binary;
        }
    }
    let start = head
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(head.len());
    let text = &head[start..];
    let text = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(text);
    // Solid names and comments may be UTF-8 or Latin-1, so only NUL rules text out; binary
    // headers are padded with NULs and float data almost always contains one.
    let looks_ascii = text.len() >= 5
        && text[..5].eq_ignore_ascii_case(b"solid")
        && !head.contains(&0)
        && (head.len() < SNIFF_LEN
            || head.windows(5).any(|w| w.eq_ignore_ascii_case(b"facet"))
            || head.windows(8).any(|w| w.eq_ignore_ascii_case(b"endsolid")));
    if looks_ascii {
        StlEncoding::Ascii
    } else {
        StlEncoding::Binary
    }
}

/// Bytes already consumed while sniffing, replayed before the rest of the reader.
#[derive(Debug)]
struct Prefixed<R> {
    prefix: Vec<u8>,
    pos: usize,
    inner: R,
}

impl<R> Prefixed<R> {
    fn new(prefix: Vec<u8>, inner: R) -> Self {
        Self {
            prefix,
            pos: 0,
            inner,
        }
    }
}

impl<R: Read> Read for Prefixed<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos < self.prefix.len() {
            let n = buf.len().min(self.prefix.len() - self.pos);
            buf[..n].copy_from_slice(&self.prefix[self.pos..self.pos + n]);
            self.pos += n;
            return Ok(n);
        }
        self.inner.read(buf)
    }
}

impl<R: BufRead> BufRead for Prefixed<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.pos < self.prefix.len() {
            return Ok(&self.prefix[self.pos..]);
        }
        self.inner.fill_buf()
    }

    fn consume(&mut self, amt: usize) {
        if self.pos < self.prefix.len() {
            self.pos = (self.pos + amt).min(self.prefix.len());
        } else {
            self.inner.consume(amt);
        }
    }
}

fn read_fully(reader: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

fn read_exact_or(
    reader: &mut impl Read,
    buf: &mut [u8],
    msg: impl FnOnce() -> String,
) -> Result<(), IoError> {
    if read_fully(reader, buf)? < buf.len() {
        return Err(IoError::malformed(FORMAT, msg()));
    }
    Ok(())
}

/// Streams triangles into a binary STL. The triangle count goes in the header, so it must
/// be known up front; [`finish`](Self::finish) checks it was honoured.
#[derive(Debug)]
pub struct BinaryStlWriter<W: Write> {
    writer: W,
    scale: f64,
    expected: u32,
    written: u32,
}

impl<W: Write> BinaryStlWriter<W> {
    /// Write the header for `count` triangles. Positions given later in millimetres are
    /// divided by `unit_mm` (the size of the output unit in mm). `header_text` is truncated
    /// to 80 bytes; it must not start with `solid` or readers may mistake the file for
    /// ASCII, so such text is prefixed.
    pub fn new(
        mut writer: W,
        count: u32,
        unit_mm: f64,
        header_text: &str,
    ) -> Result<Self, IoError> {
        let mut header = [b' '; HEADER_LEN];
        let text = if header_text
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("solid")
        {
            format!("STL {header_text}")
        } else {
            header_text.to_string()
        };
        let n = text.len().min(HEADER_LEN);
        header[..n].copy_from_slice(&text.as_bytes()[..n]);
        writer.write_all(&header)?;
        writer.write_all(&count.to_le_bytes())?;
        Ok(Self {
            writer,
            scale: 1.0 / unit_mm,
            expected: count,
            written: 0,
        })
    }

    /// Write one triangle (positions in mm, counter-clockwise from outside).
    pub fn write_triangle(&mut self, corners: [Point3; 3]) -> Result<(), IoError> {
        if self.written == self.expected {
            return Err(IoError::Unsupported(format!(
                "writing more than the {} triangles declared in the STL header",
                self.expected
            )));
        }
        let [a, b, c] = corners;
        let n = triangle_normal(&a, &b, &c);
        let mut record = [0u8; RECORD_LEN];
        let mut put = |i: usize, v: f64| {
            record[4 * i..4 * i + 4].copy_from_slice(&(v as f32).to_le_bytes());
        };
        for (k, v) in [n.x, n.y, n.z].into_iter().enumerate() {
            put(k, v);
        }
        for (j, p) in corners.iter().enumerate() {
            for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                put(3 + 3 * j + k, v * self.scale);
            }
        }
        self.writer.write_all(&record)?;
        self.written += 1;
        Ok(())
    }

    /// Check the declared count was written and return the writer.
    pub fn finish(self) -> Result<W, IoError> {
        if self.written != self.expected {
            return Err(IoError::Unsupported(format!(
                "STL header declares {} triangles but {} were written",
                self.expected, self.written
            )));
        }
        Ok(self.writer)
    }
}

/// Streams triangles into an ASCII STL, one `solid` block at a time.
#[derive(Debug)]
pub struct AsciiStlWriter<W: Write> {
    writer: W,
    scale: f64,
    open_solid: Option<String>,
}

impl<W: Write> AsciiStlWriter<W> {
    /// Start writing; positions are divided by `unit_mm`.
    pub fn new(writer: W, unit_mm: f64) -> Self {
        Self {
            writer,
            scale: 1.0 / unit_mm,
            open_solid: None,
        }
    }

    /// Close any open solid and start a new one.
    pub fn begin_solid(&mut self, name: &str) -> Result<(), IoError> {
        self.end_solid()?;
        // Names are free text up to the end of the line.
        let name: String = name
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        writeln!(self.writer, "solid {name}")?;
        self.open_solid = Some(name);
        Ok(())
    }

    /// Write one triangle into the current solid (opening an unnamed one if needed).
    pub fn write_triangle(&mut self, corners: [Point3; 3]) -> Result<(), IoError> {
        if self.open_solid.is_none() {
            self.begin_solid("")?;
        }
        let [a, b, c] = corners;
        let n = triangle_normal(&a, &b, &c);
        let w = &mut self.writer;
        writeln!(w, "  facet normal {:e} {:e} {:e}", n.x, n.y, n.z)?;
        writeln!(w, "    outer loop")?;
        for p in corners {
            let s = self.scale;
            writeln!(w, "      vertex {:e} {:e} {:e}", p.x * s, p.y * s, p.z * s)?;
        }
        writeln!(w, "    endloop")?;
        writeln!(w, "  endfacet")?;
        Ok(())
    }

    fn end_solid(&mut self) -> Result<(), IoError> {
        if let Some(name) = self.open_solid.take() {
            writeln!(self.writer, "endsolid {name}")?;
        }
        Ok(())
    }

    /// Close the open solid and return the writer.
    pub fn finish(mut self) -> Result<W, IoError> {
        if self.open_solid.is_none() {
            self.begin_solid("")?;
        }
        self.end_solid()?;
        Ok(self.writer)
    }
}

/// Read every triangle from `reader` into meshes, one per solid.
pub fn read_meshes<R: BufRead>(
    reader: StlReader<R>,
    options: &ImportOptions,
    warnings: &mut Vec<String>,
) -> Result<Vec<Mesh>, IoError> {
    let mut reader = reader;
    let mut builders: Vec<MeshBuilder> = Vec::new();
    let mut non_finite = 0usize;
    for tri in reader.by_ref() {
        let tri = tri?;
        while builders.len() <= tri.solid {
            builders.push(MeshBuilder::new(""));
        }
        if tri
            .vertices
            .iter()
            .any(|p| !p.coords.iter().all(|c| c.is_finite()))
        {
            non_finite += 1;
            continue;
        }
        let normal = tri
            .normal
            .iter()
            .all(|c| c.is_finite())
            .then_some(tri.normal);
        builders[tri.solid].push_triangle(tri.vertices, normal);
    }
    let names: Vec<String> = match reader.encoding() {
        StlEncoding::Binary => vec![header_name(reader.header())],
        StlEncoding::Ascii => reader.solid_names().to_vec(),
    };
    if non_finite > 0 {
        warnings.push(format!(
            "skipped {non_finite} triangles with non-finite coordinates"
        ));
    }
    let scale = options.unit.to_mm();
    let mut meshes = Vec::with_capacity(builders.len());
    for (i, b) in builders.into_iter().enumerate() {
        if b.disagreeing_normals() > 0 {
            warnings.push(format!(
                "{} triangles have a stored normal that points against their winding; \
                 the winding was kept",
                b.disagreeing_normals()
            ));
        }
        let mut mesh = b.finish();
        mesh.name = names.get(i).cloned().unwrap_or_default();
        mesh.scale(scale);
        if options.cleanup_meshes {
            let r = mesh.cleanup(options.weld_tolerance);
            if r.removed_degenerate > 0 {
                warnings.push(format!(
                    "removed {} degenerate triangles",
                    r.removed_degenerate
                ));
            }
            if r.zero_area > 0 {
                warnings.push(format!("kept {} zero-area triangles", r.zero_area));
            }
        }
        meshes.push(mesh);
    }
    Ok(meshes)
}

/// Name from a binary header if it is printable text, e.g. `"Exported from Fusion"`.
fn header_name(header: &[u8]) -> String {
    let end = header.iter().position(|&b| b == 0).unwrap_or(header.len());
    let text = &header[..end];
    if text.iter().all(|&b| (0x20..0x7f).contains(&b)) {
        String::from_utf8_lossy(text).trim().to_string()
    } else {
        String::new()
    }
}

/// The STL format.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stl;

impl Importer for Stl {
    fn import(
        &self,
        source: &mut dyn Source,
        options: &ImportOptions,
    ) -> Result<ExchangeDocument, IoError> {
        let start = source.stream_position()?;
        let end = source.seek(SeekFrom::End(0))?;
        source.seek(SeekFrom::Start(start))?;
        let reader = StlReader::with_length(source, Some(end - start))?;
        let mut doc = ExchangeDocument::default();
        doc.meshes = read_meshes(reader, options, &mut doc.warnings)?;
        Ok(doc)
    }
}

impl Exporter for Stl {
    fn export(
        &self,
        document: &ExchangeDocument,
        sink: &mut dyn Sink,
        options: &ExportOptions,
    ) -> Result<(), IoError> {
        if document.meshes.iter().all(Mesh::is_empty) {
            return Err(IoError::NothingToWrite(
                "STL stores triangle meshes; tessellate B-rep bodies first".into(),
            ));
        }
        for m in &document.meshes {
            m.validate().map_err(|e| IoError::malformed(FORMAT, e))?;
        }
        let unit_mm = options.unit.to_mm();
        let corners = |m: &Mesh, t: &[u32; 3]| t.map(|v| m.positions[v as usize]);
        if options.ascii {
            let mut w = AsciiStlWriter::new(sink, unit_mm);
            for m in &document.meshes {
                w.begin_solid(&m.name)?;
                for t in &m.triangles {
                    w.write_triangle(corners(m, t))?;
                }
            }
            w.finish()?;
        } else {
            let count: usize = document.meshes.iter().map(|m| m.triangles.len()).sum();
            let count = u32::try_from(count).map_err(|_| {
                IoError::Unsupported(format!("binary STL with {count} triangles (max 2^32-1)"))
            })?;
            let header = format!("Clone 360 STL, unit {}", options.unit.symbol());
            let mut w = BinaryStlWriter::new(sink, count, unit_mm, &header)?;
            for m in &document.meshes {
                for t in &m.triangles {
                    w.write_triangle(corners(m, t))?;
                }
            }
            w.finish()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::LengthUnit;

    const ASCII: &str = "solid tri\n\
        facet normal 0 0 1\n outer loop\n  vertex 0 0 0\n  vertex 1 0 0\n  vertex 0 1 0\n endloop\nendfacet\n\
        facet normal 0 0 1\n outer loop\n  vertex 1 0 0\n  vertex 1 1 0\n  vertex 0 1 0\n endloop\nendfacet\n\
        endsolid tri\n";

    #[test]
    fn reads_ascii() {
        let r = StlReader::new(Cursor::new(ASCII)).unwrap();
        assert_eq!(r.encoding(), StlEncoding::Ascii);
        let tris: Vec<_> = r.collect::<Result<_, _>>().unwrap();
        assert_eq!(tris.len(), 2);
        assert_eq!(tris[1].vertices[1], Point3::new(1.0, 1.0, 0.0));
    }

    #[test]
    fn ascii_errors_have_line_numbers() {
        let bad = "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 zero 0\n";
        let err = StlReader::new(Cursor::new(bad))
            .unwrap()
            .find_map(Result::err)
            .unwrap();
        assert!(err.to_string().contains("line 4"), "{err}");
        let truncated = "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\n";
        assert!(
            StlReader::new(Cursor::new(truncated))
                .unwrap()
                .any(|t| t.is_err())
        );
    }

    #[test]
    fn polygon_facets_are_fanned() {
        let quad = "solid q\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\n\
            vertex 1 1 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid q\n";
        let tris: Vec<_> = StlReader::new(Cursor::new(quad))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(tris.len(), 2);
        assert_eq!(tris[1].vertices[2], Point3::new(0.0, 1.0, 0.0));
    }

    fn mesh_doc() -> ExchangeDocument {
        let reader = StlReader::new(Cursor::new(ASCII)).unwrap();
        let mut warnings = vec![];
        let meshes = read_meshes(reader, &ImportOptions::default(), &mut warnings).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        ExchangeDocument {
            meshes,
            ..Default::default()
        }
    }

    #[test]
    fn binary_round_trip_with_units() {
        let doc = mesh_doc();
        assert_eq!(doc.meshes[0].positions.len(), 4);
        let mut out = Cursor::new(Vec::new());
        let opts = ExportOptions {
            unit: LengthUnit::Inch,
            ..Default::default()
        };
        Stl.export(&doc, &mut out, &opts).unwrap();
        let bytes = out.into_inner();
        assert_eq!(bytes.len(), 84 + 2 * 50);
        assert!(!bytes.starts_with(b"solid"));

        let back = Stl
            .import(
                &mut Cursor::new(&bytes),
                &ImportOptions {
                    unit: LengthUnit::Inch,
                    ..Default::default()
                },
            )
            .unwrap();
        let m = &back.meshes[0];
        assert_eq!(m.triangles.len(), 2);
        assert_eq!(m.positions.len(), 4);
        let (lo, hi) = m.bounds().unwrap();
        assert!((hi - lo - Vector3::new(1.0, 1.0, 0.0)).norm() < 1e-6);
    }

    #[test]
    fn ascii_round_trip_keeps_solids() {
        let mut doc = mesh_doc();
        let mut second = doc.meshes[0].clone();
        second.name = "second".into();
        doc.meshes.push(second);
        let mut out = Cursor::new(Vec::new());
        let opts = ExportOptions {
            ascii: true,
            ..Default::default()
        };
        Stl.export(&doc, &mut out, &opts).unwrap();
        let back = Stl
            .import(
                &mut Cursor::new(out.into_inner()),
                &ImportOptions::default(),
            )
            .unwrap();
        assert_eq!(back.meshes.len(), 2);
        assert_eq!(back.meshes[0].name, "tri");
        assert_eq!(back.meshes[1].name, "second");
        assert_eq!(back.meshes[1].positions, doc.meshes[1].positions);
    }

    #[test]
    fn binary_with_zero_count_reads_to_eof_and_truncation_errors() {
        let doc = mesh_doc();
        let mut out = Cursor::new(Vec::new());
        Stl.export(&doc, &mut out, &ExportOptions::default())
            .unwrap();
        let mut bytes = out.into_inner();
        bytes[80..84].copy_from_slice(&0u32.to_le_bytes());
        let tris: Vec<_> = StlReader::new(Cursor::new(&bytes))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(tris.len(), 2);

        bytes[80..84].copy_from_slice(&3u32.to_le_bytes());
        let err = StlReader::new(Cursor::new(&bytes))
            .unwrap()
            .find_map(Result::err)
            .unwrap();
        assert!(err.to_string().contains("truncated"), "{err}");
    }

    #[test]
    fn binary_header_starting_with_solid_is_detected_by_length() {
        let doc = mesh_doc();
        let mut out = Cursor::new(Vec::new());
        Stl.export(&doc, &mut out, &ExportOptions::default())
            .unwrap();
        let mut bytes = out.into_inner();
        bytes[..12].copy_from_slice(b"solid  facet");
        let back = Stl
            .import(&mut Cursor::new(&bytes), &ImportOptions::default())
            .unwrap();
        assert_eq!(back.meshes[0].triangles.len(), 2);
    }

    #[test]
    fn degenerate_and_nan_triangles_are_dropped() {
        let src = "solid d\n\
            facet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\n\
            facet normal 0 0 0\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 2 0 0\nendloop\nendfacet\n\
            facet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex nan 0 0\nvertex 0 1 0\nendloop\nendfacet\n\
            facet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 0 1 0\nvertex 0 0 0\nendloop\nendfacet\n\
            endsolid d\n";
        let doc = Stl
            .import(&mut Cursor::new(src), &ImportOptions::default())
            .unwrap();
        // The collinear triangle stays (removing it would open a closed mesh); the one with
        // a repeated vertex and the NaN one go.
        assert_eq!(doc.meshes[0].triangles.len(), 2);
        assert_eq!(doc.meshes[0].positions.len(), 4);
        assert_eq!(doc.warnings.len(), 3, "{:?}", doc.warnings);
    }

    #[test]
    fn ascii_with_bom_and_non_ascii_names_round_trips() {
        let mut doc = mesh_doc();
        doc.meshes[0].name = "Würfel".into();
        let mut out = Cursor::new(Vec::new());
        let opts = ExportOptions {
            ascii: true,
            ..Default::default()
        };
        Stl.export(&doc, &mut out, &opts).unwrap();
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend(out.into_inner());
        let back = Stl
            .import(&mut Cursor::new(&bytes), &ImportOptions::default())
            .unwrap();
        assert_eq!(back.meshes[0].name, "Würfel");
        assert_eq!(back.meshes[0].triangles.len(), 2);
        // Latin-1 bytes in a name do not stop the file from reading.
        let latin1 = ASCII
            .replacen("solid tri", "solid caf\u{e9}", 1)
            .replace('\u{e9}', "\u{FFFD}");
        let mut raw = latin1.into_bytes();
        let pos = raw
            .windows(3)
            .position(|w| w == "\u{FFFD}".as_bytes())
            .unwrap();
        raw.splice(pos..pos + 3, [0xE9]);
        assert_eq!(
            Stl.import(&mut Cursor::new(raw), &ImportOptions::default())
                .unwrap()
                .meshes[0]
                .triangles
                .len(),
            2
        );
    }

    #[test]
    fn empty_document_is_rejected() {
        let mut out = Cursor::new(Vec::new());
        let err = Stl.export(
            &ExchangeDocument::default(),
            &mut out,
            &ExportOptions::default(),
        );
        assert!(matches!(err, Err(IoError::NothingToWrite(_))));
    }

    #[test]
    fn short_reads_do_not_confuse_detection() {
        // A reader that hands out one byte at a time exercises the prefix path.
        struct Trickle<'a>(&'a [u8]);
        impl Read for Trickle<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let Some((&b, rest)) = self.0.split_first() else {
                    return Ok(0);
                };
                buf[0] = b;
                self.0 = rest;
                Ok(1)
            }
        }
        let reader = std::io::BufReader::with_capacity(1, Trickle(ASCII.as_bytes()));
        let tris: Vec<_> = StlReader::new(reader)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(tris.len(), 2);
    }
}
