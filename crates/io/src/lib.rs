//! I/O: reading and writing designs, meshes and drawings.
//!
//! Every exchange format converts to and from one neutral in-memory form,
//! [`ExchangeDocument`], which holds whatever the file can carry:
//!
//! - triangle meshes ([`Mesh`]) from STL, OBJ and 3MF,
//! - exact B-rep solids with products and assembly structure ([`BrepExchange`]) from STEP,
//! - 2D drawings ([`Drawing2d`]) from DXF.
//!
//! The [`Format`] registry lists the formats, sniffs them from file contents and
//! extensions, and hands out an [`Importer`] / [`Exporter`] per format so the UI can list
//! them generically. [`import`] and [`export`] are the one-call entry points.
//!
//! # Conventions
//!
//! - All lengths in the neutral types are millimetres. Formats that declare a unit are
//!   converted on import and written in [`ExportOptions::unit`]; unitless formats (STL,
//!   OBJ) are interpreted in [`ImportOptions::unit`].
//! - Malformed input is an [`IoError`], never a panic.
//! - Readers stream where the format allows (STL, OBJ, STEP read line by line or token by
//!   token, not by loading the whole file and then copying it).
//! - STEP's translator and the exact B-rep exchange model ([`brep`]) live in `c360-step`
//!   so `model` can store imported bodies; [`step`] adapts them here.
//!
//! # Native files
//!
//! [`native`] reads and writes the application's own `.c360` design files, which store a
//! `c360_model` document rather than an [`ExchangeDocument`].
//!
//! # Bodies
//!
//! [`step::document_from_bodies`] and [`step::bodies_from_document`] convert between kernel
//! bodies and exact-geometry documents. Sketches convert to and from [`Drawing2d`] (DXF
//! insert and export) in [`sketch`].

pub mod drawing;
pub mod dxf;
pub mod mesh;
pub mod native;
pub mod obj;
pub mod sketch;
pub mod step;
pub mod stl;
pub mod threemf;
pub mod units;

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, Write};
use std::path::Path;

pub use brep::BrepExchange;
pub use c360_step::brep;
pub use drawing::Drawing2d;
pub use mesh::Mesh;
pub use units::LengthUnit;

/// Errors from reading or writing a file.
#[derive(Debug, thiserror::Error)]
pub enum IoError {
    /// Underlying read/write failure.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The file is not valid for its format.
    #[error("malformed {format} file: {message}")]
    Malformed {
        /// Format name.
        format: &'static str,
        /// What was wrong, with a line or byte position where known.
        message: String,
    },
    /// The format exists but this direction or feature is not implemented yet.
    #[error("{0} is not supported yet")]
    Unsupported(String),
    /// The file was written by a newer version of the application in a format this one
    /// cannot read.
    #[error("{0}")]
    NewerVersion(String),
    /// The file's format could not be determined.
    #[error("cannot tell the file format of {0}")]
    UnknownFormat(String),
    /// The document has nothing this format can store (e.g. a STEP-only B-rep written to
    /// DXF).
    #[error("nothing to write: {0}")]
    NothingToWrite(String),
}

impl IoError {
    /// Shorthand for [`IoError::Malformed`].
    pub fn malformed(format: &'static str, message: impl Into<String>) -> Self {
        Self::Malformed {
            format,
            message: message.into(),
        }
    }
}

/// The neutral result of an import, and the input to an export.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExchangeDocument {
    /// Document name (from the file's header or name), may be empty.
    pub name: String,
    /// Triangle meshes, one per object.
    pub meshes: Vec<Mesh>,
    /// Exact geometry, products and assembly structure.
    pub brep: BrepExchange,
    /// 2D drawings.
    pub drawings: Vec<Drawing2d>,
    /// The length unit the source file declared, if it declared one. Informational: the
    /// data above is already in millimetres.
    pub source_unit: Option<LengthUnit>,
    /// Non-fatal problems found while importing (skipped entities, repaired geometry).
    pub warnings: Vec<String>,
}

impl ExchangeDocument {
    /// Whether the document holds no geometry at all.
    pub fn is_empty(&self) -> bool {
        self.meshes.iter().all(Mesh::is_empty)
            && self.brep.faces.is_empty()
            && self.brep.solids.is_empty()
            && self.drawings.iter().all(|d| d.entities.is_empty())
    }
}

/// Options for [`Importer::import`].
#[derive(Debug, Clone, PartialEq)]
pub struct ImportOptions {
    /// Unit to interpret unitless formats (STL, OBJ) in. Ignored for formats that declare
    /// their own unit.
    pub unit: LengthUnit,
    /// Clean meshes after reading: weld vertices and drop degenerate triangles.
    pub cleanup_meshes: bool,
    /// Weld distance in millimetres for mesh cleanup; `0.0` merges only identical
    /// positions.
    pub weld_tolerance: f64,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            unit: LengthUnit::Millimeter,
            cleanup_meshes: true,
            weld_tolerance: 0.0,
        }
    }
}

/// Which STEP application protocol to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StepSchema {
    /// AP214 (`AUTOMOTIVE_DESIGN`), the most widely read.
    Ap214,
    /// AP242 (`AP242_MANAGED_MODEL_BASED_3D_ENGINEERING`), the current standard.
    #[default]
    Ap242,
}

/// Options for [`Exporter::export`].
#[derive(Debug, Clone, PartialEq)]
pub struct ExportOptions {
    /// Unit to write coordinates in.
    pub unit: LengthUnit,
    /// Write text rather than binary where the format has both (STL).
    pub ascii: bool,
    /// STEP schema to declare.
    pub step_schema: StepSchema,
    /// Author recorded in file headers that have one (STEP).
    pub author: String,
    /// Organization recorded in file headers that have one (STEP).
    pub organization: String,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            unit: LengthUnit::Millimeter,
            ascii: false,
            step_schema: StepSchema::default(),
            author: String::new(),
            organization: String::new(),
        }
    }
}

/// A seekable buffered input. Implemented for every `BufRead + Seek`, e.g.
/// `BufReader<File>` and `Cursor<&[u8]>`.
pub trait Source: BufRead + Seek {}
impl<T: BufRead + Seek> Source for T {}

/// A seekable output. Implemented for every `Write + Seek`, e.g. `BufWriter<File>` and
/// `Cursor<Vec<u8>>`. Zip-based formats (3MF) need to seek back to write headers.
pub trait Sink: Write + Seek {}
impl<T: Write + Seek> Sink for T {}

/// Reads one format into an [`ExchangeDocument`].
pub trait Importer {
    /// Parse `source` into a new document.
    fn import(
        &self,
        source: &mut dyn Source,
        options: &ImportOptions,
    ) -> Result<ExchangeDocument, IoError>;
}

/// Writes an [`ExchangeDocument`] in one format.
pub trait Exporter {
    /// Serialise `document` to `sink`.
    fn export(
        &self,
        document: &ExchangeDocument,
        sink: &mut dyn Sink,
        options: &ExportOptions,
    ) -> Result<(), IoError>;
}

/// What kind of data a format carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatKind {
    /// Exact B-rep geometry and product structure.
    Brep,
    /// Triangle meshes.
    Mesh,
    /// 2D curves.
    Drawing,
    /// The native parametric project.
    Project,
}

/// Static description of a format for menus and file dialogs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatInfo {
    /// Display name, e.g. `"STEP"`.
    pub name: &'static str,
    /// Longer description for file dialogs.
    pub description: &'static str,
    /// Lower-case extensions without the dot; the first is the one written.
    pub extensions: &'static [&'static str],
    /// What the format carries.
    pub kind: FormatKind,
    /// Whether [`Format::importer`] returns an importer.
    pub can_import: bool,
    /// Whether [`Format::exporter`] returns an exporter.
    pub can_export: bool,
}

/// Supported file formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    /// Native Clone 360 project.
    Native,
    /// ISO 10303-21 STEP (AP203/AP214/AP242).
    Step,
    /// Stereolithography mesh (ASCII or binary).
    Stl,
    /// Wavefront OBJ mesh.
    Obj,
    /// 3D Manufacturing Format.
    ThreeMf,
    /// AutoCAD Drawing Exchange Format.
    Dxf,
}

impl Format {
    /// Every format, in menu order.
    pub const ALL: [Self; 6] = [
        Self::Native,
        Self::Step,
        Self::ThreeMf,
        Self::Stl,
        Self::Obj,
        Self::Dxf,
    ];

    /// Static description.
    pub fn info(self) -> FormatInfo {
        let (name, description, extensions, kind) = match self {
            Self::Native => (
                "Clone 360",
                "Clone 360 project",
                &["c360"][..],
                FormatKind::Project,
            ),
            Self::Step => (
                "STEP",
                "STEP AP214/AP242",
                &["step", "stp"][..],
                FormatKind::Brep,
            ),
            Self::Stl => (
                "STL",
                "Stereolithography mesh",
                &["stl"][..],
                FormatKind::Mesh,
            ),
            Self::Obj => ("OBJ", "Wavefront OBJ mesh", &["obj"][..], FormatKind::Mesh),
            Self::ThreeMf => (
                "3MF",
                "3D Manufacturing Format",
                &["3mf"][..],
                FormatKind::Mesh,
            ),
            Self::Dxf => (
                "DXF",
                "AutoCAD DXF drawing",
                &["dxf"][..],
                FormatKind::Drawing,
            ),
        };
        FormatInfo {
            name,
            description,
            extensions,
            kind,
            can_import: self.importer().is_some(),
            can_export: self.exporter().is_some(),
        }
    }

    /// The importer for this format, if reading is implemented.
    pub fn importer(self) -> Option<&'static dyn Importer> {
        match self {
            Self::Native => None,
            Self::Step => step::Step::IMPORTER,
            Self::Stl => Some(&stl::Stl),
            Self::Obj => Some(&obj::Obj),
            Self::ThreeMf => threemf::ThreeMf::IMPORTER,
            Self::Dxf => dxf::Dxf::IMPORTER,
        }
    }

    /// The exporter for this format, if writing is implemented.
    pub fn exporter(self) -> Option<&'static dyn Exporter> {
        match self {
            Self::Native => None,
            Self::Step => step::Step::EXPORTER,
            Self::Stl => Some(&stl::Stl),
            Self::Obj => Some(&obj::Obj),
            Self::ThreeMf => threemf::ThreeMf::EXPORTER,
            Self::Dxf => dxf::Dxf::EXPORTER,
        }
    }

    /// Guess a format from a file extension (case-insensitive).
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|f| f.info().extensions.contains(&ext.as_str()))
    }

    /// Recognise a format from the first bytes of a file (`head`, ideally at least 1 KiB)
    /// and, if known, the file's total length. Returns `None` if the content is not
    /// conclusive; callers then fall back to the extension.
    pub fn sniff(head: &[u8], total_len: Option<u64>) -> Option<Self> {
        let text = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
        let trimmed = trim_ascii_start(text);

        if trimmed.starts_with(b"ISO-10303-21;") {
            return Some(Self::Step);
        }
        if head.starts_with(b"PK\x03\x04") {
            if contains(head, b"3D/") || contains(head, b"[Content_Types].xml") {
                return Some(Self::ThreeMf);
            }
            if contains(head, b"manifest.json") {
                return Some(Self::Native);
            }
            return None;
        }
        if head.starts_with(b"AutoCAD Binary DXF") {
            return Some(Self::Dxf);
        }
        // Binary STL: 80-byte header, u32 count, 50 bytes per triangle. Checked before ASCII
        // STL because many binary headers also begin with "solid".
        if let (Some(len), Some(count)) = (total_len, head.get(80..84)) {
            let count = u32::from_le_bytes([count[0], count[1], count[2], count[3]]) as u64;
            if len == 84 + 50 * count {
                return Some(Self::Stl);
            }
        }
        if head.contains(&0) {
            return None;
        }
        let mut lines = text
            .split(|&b| b == b'\n')
            .map(|l| l.trim_ascii())
            .filter(|l| !l.is_empty());
        let first = lines.next().unwrap_or_default();
        if first == b"0" || first == b"999" {
            let second = lines.next().unwrap_or_default();
            if second.eq_ignore_ascii_case(b"SECTION") || first == b"999" {
                return Some(Self::Dxf);
            }
        }
        if starts_with_ignore_case(trimmed, b"solid")
            && (contains_ignore_case(head, b"facet") || contains_ignore_case(head, b"endsolid"))
        {
            return Some(Self::Stl);
        }
        let obj_line = |l: &[u8]| {
            [
                &b"v "[..],
                b"vn ",
                b"vt ",
                b"f ",
                b"o ",
                b"g ",
                b"mtllib ",
                b"usemtl ",
            ]
            .iter()
            .any(|p| l.starts_with(p))
        };
        let mut has_vertex = false;
        for line in text.split(|&b| b == b'\n').map(|l| l.trim_ascii()) {
            if line.is_empty() || line.starts_with(b"#") {
                continue;
            }
            if !obj_line(line) && !line.starts_with(b"s ") && !line.starts_with(b"l ") {
                // Ignore a partial last line cut off by the head buffer.
                if std::ptr::eq(line.as_ptr_range().end, text.as_ptr_range().end) {
                    break;
                }
                return None;
            }
            has_vertex |= line.starts_with(b"v ");
        }
        has_vertex.then_some(Self::Obj)
    }
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.info().name)
    }
}

/// Determine the format of the file at `path`: by content first, then by extension.
pub fn detect(path: &Path) -> Result<Format, IoError> {
    detect_open(path, &mut BufReader::new(File::open(path)?))
}

/// Sniff an open file from its start, then rewind it.
fn detect_open(path: &Path, file: &mut BufReader<File>) -> Result<Format, IoError> {
    let len = file.get_ref().metadata()?.len();
    let mut head = Vec::with_capacity(4096);
    Read::by_ref(file).take(4096).read_to_end(&mut head)?;
    file.rewind()?;
    Format::sniff(&head, Some(len))
        .or_else(|| Format::from_path(path))
        .ok_or_else(|| IoError::UnknownFormat(path.display().to_string()))
}

/// Import the file at `path` with default options, detecting its format.
pub fn import(path: impl AsRef<Path>) -> Result<ExchangeDocument, IoError> {
    import_with(path, &ImportOptions::default())
}

/// Import the file at `path`, detecting its format.
pub fn import_with(
    path: impl AsRef<Path>,
    options: &ImportOptions,
) -> Result<ExchangeDocument, IoError> {
    let path = path.as_ref();
    let mut source = BufReader::with_capacity(1 << 16, File::open(path)?);
    let format = detect_open(path, &mut source)?;
    let importer = format
        .importer()
        .ok_or_else(|| IoError::Unsupported(format!("reading {format}")))?;
    let mut doc = importer.import(&mut source, options)?;
    if doc.name.is_empty()
        && let Some(stem) = path.file_stem()
    {
        doc.name = stem.to_string_lossy().into_owned();
    }
    Ok(doc)
}

/// Export `document` to `path` with default options; the format comes from the extension.
pub fn export(path: impl AsRef<Path>, document: &ExchangeDocument) -> Result<(), IoError> {
    export_with(path, document, &ExportOptions::default())
}

/// Export `document` to `path`; the format comes from the extension.
///
/// The file is written next to `path` under a temporary name and renamed into place only
/// when the export succeeds, so a failed export never destroys an existing file.
pub fn export_with(
    path: impl AsRef<Path>,
    document: &ExchangeDocument,
    options: &ExportOptions,
) -> Result<(), IoError> {
    let path = path.as_ref();
    let format = Format::from_path(path)
        .ok_or_else(|| IoError::UnknownFormat(path.display().to_string()))?;
    let exporter = format
        .exporter()
        .ok_or_else(|| IoError::Unsupported(format!("writing {format}")))?;
    write_atomically(path, |sink| exporter.export(document, sink, options))
}

/// Write a file through `write`, atomically: the data goes to a temporary file next to
/// `path`, is flushed to disk, and is renamed over `path` only if `write` succeeded. On
/// failure the temporary file is removed and any existing file at `path` is untouched.
pub(crate) fn write_atomically(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<(), IoError>,
) -> Result<(), IoError> {
    let file_name = path
        .file_name()
        .ok_or_else(|| IoError::UnknownFormat(path.display().to_string()))?;
    let temp = path.with_file_name(format!(".{}.c360-partial", file_name.to_string_lossy()));
    let result = (|| {
        let mut sink = BufWriter::with_capacity(1 << 16, File::create(&temp)?);
        write(&mut sink)?;
        sink.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn trim_ascii_start(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[start..]
}

fn starts_with_ignore_case(bytes: &[u8], prefix: &[u8]) -> bool {
    bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn contains_ignore_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_from_extension() {
        assert_eq!(
            Format::from_path(Path::new("part.STEP")),
            Some(Format::Step)
        );
        assert_eq!(Format::from_path(Path::new("part.stp")), Some(Format::Step));
        assert_eq!(Format::from_path(Path::new("mesh.stl")), Some(Format::Stl));
        assert_eq!(
            Format::from_path(Path::new("print.3MF")),
            Some(Format::ThreeMf)
        );
        assert_eq!(Format::from_path(Path::new("plate.dxf")), Some(Format::Dxf));
        assert_eq!(Format::from_path(Path::new("README")), None);
    }

    #[test]
    fn sniff_text_formats() {
        let step = b"ISO-10303-21;\nHEADER;\n";
        assert_eq!(Format::sniff(step, None), Some(Format::Step));
        let stl = b"solid cube\n  facet normal 0 0 1\n";
        assert_eq!(Format::sniff(stl, None), Some(Format::Stl));
        let dxf = b"  0\r\nSECTION\r\n  2\r\nHEADER\r\n";
        assert_eq!(Format::sniff(dxf, None), Some(Format::Dxf));
        let obj = b"# cube\nmtllib cube.mtl\no Cube\nv 0 0 0\nv 1 0 0\nv 1 1 0\nf 1 2 3\nf 1 2";
        assert_eq!(Format::sniff(obj, None), Some(Format::Obj));
        assert_eq!(Format::sniff(b"hello world\nv 1 2 3\n", None), None);
        assert_eq!(Format::sniff(b"", None), None);
    }

    #[test]
    fn sniff_binary_formats() {
        // A binary STL whose header starts with "solid": the size check wins.
        let mut stl = b"solid but actually binary".to_vec();
        stl.resize(80, 0);
        stl.extend_from_slice(&2u32.to_le_bytes());
        stl.resize(84 + 100, 0);
        assert_eq!(
            Format::sniff(&stl, Some(stl.len() as u64)),
            Some(Format::Stl)
        );
        assert_eq!(Format::sniff(&stl, Some(stl.len() as u64 + 1)), None);

        let zip = b"PK\x03\x04\x14\x00\x00\x00\x08\x00........[Content_Types].xml";
        assert_eq!(Format::sniff(zip, None), Some(Format::ThreeMf));
        assert_eq!(Format::sniff(b"PK\x03\x04other", None), None);
    }

    #[test]
    fn registry_is_consistent() {
        for f in Format::ALL {
            let info = f.info();
            assert!(!info.extensions.is_empty());
            assert_eq!(
                Format::from_path(Path::new(&format!("x.{}", info.extensions[0]))),
                Some(f)
            );
        }
        assert!(Format::Stl.info().can_import && Format::Stl.info().can_export);
        assert!(!Format::Native.info().can_import);
    }
}
