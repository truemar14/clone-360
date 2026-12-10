//! The native project format, `.c360`.
//!
//! A `.c360` file is a ZIP archive. JSON design records under `design/` are the source of
//! truth: opening a file rebuilds everything from them alone. Binary caches (exact B-rep,
//! display meshes) are optional, encoded with `postcard`, and tied to the design records by
//! a content hash so a stale cache is never used. The layout is specified in
//! `docs/roadmap/FILE_FORMATS.md`; in short:
//!
//! ```text
//! model.c360
//! ├── manifest.json          format, schema version, writer version, document id, hash
//! ├── design/document.json   settings, id allocator (and any record not listed below)
//! ├── design/parameters.json user and model parameters
//! ├── design/timeline.json   features, timeline order, rollback marker
//! ├── design/components.json component tree and occurrences
//! ├── design/naming.json     user-assigned body names
//! ├── brep/*.bin             optional caches (postcard)
//! └── mesh/*.bin
//! ```
//!
//! The design records are written by serializing [`DocumentData`] to JSON and routing its
//! top-level fields to files, so a field the model adds later lands in
//! `design/document.json` without a change here. Reading merges every `design/*.json`
//! record back into one object. Writing is deterministic: the same document always
//! produces the same bytes, which keeps saves diffable and makes the hash stable.
//!
//! # Versioning
//!
//! [`SCHEMA_VERSION`] is bumped on every incompatible change to the records, with a
//! migration appended to the migration list that upgrades the previous schema. Files from
//! any older schema open in every later version; files from a newer schema are refused with
//! a message that names both versions.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufReader, Read, Seek, Write};
use std::path::Path;

use c360_model::{Document, DocumentData};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::{IoError, Mesh};

/// File extension, without the dot.
pub const EXTENSION: &str = "c360";

/// Value of [`Manifest::format`]; identifies the archive as a design file.
pub const FORMAT_ID: &str = "c360-design";

/// Schema version this build writes, and the newest it reads.
pub const SCHEMA_VERSION: u32 = 1;

/// Format name used in error messages.
const FORMAT_NAME: &str = "c360";

const MANIFEST: &str = "manifest.json";
const DESIGN_DIR: &str = "design/";
/// Record that receives every top-level field not routed elsewhere.
const DOCUMENT_RECORD: &str = "design/document.json";

/// Where each top-level field of [`DocumentData`] is stored. Fields not listed go to
/// [`DOCUMENT_RECORD`].
const ROUTES: &[(&str, &str)] = &[
    ("parameters", "design/parameters.json"),
    ("features", "design/timeline.json"),
    ("timeline", "design/timeline.json"),
    ("marker", "design/timeline.json"),
    ("components", "design/components.json"),
    ("body_names", "design/naming.json"),
];

/// Largest single entry read from an archive (decompressed), to stop ZIP bombs.
const MAX_ENTRY_BYTES: u64 = 1 << 30;
/// Largest total read from an archive (decompressed).
const MAX_TOTAL_BYTES: u64 = 4 << 30;

/// Upgrades the design records of one schema version to the next. Entry `i` of
/// [`MIGRATIONS`] upgrades schema `i + 1` to `i + 2`. Records are keyed by their path in
/// the archive (`design/timeline.json`, ...).
pub type Migration = fn(&mut Records) -> Result<(), String>;

/// Design records by archive path, as JSON values.
pub type Records = BTreeMap<String, Value>;

/// Every migration, oldest first. Its length must be `SCHEMA_VERSION - 1`.
pub const MIGRATIONS: &[Migration] = &[];

const _: () = assert!(MIGRATIONS.len() as u32 + 1 == SCHEMA_VERSION);

/// `manifest.json`: what the file is and who wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Always [`FORMAT_ID`].
    pub format: String,
    /// Schema version of the design records.
    pub schema: u32,
    /// Version of the application that wrote the file.
    #[serde(default)]
    pub app_version: String,
    /// Stable id of the design. Kept across saves (and Save As) so references from other
    /// documents survive moves and renames.
    #[serde(default)]
    pub document_id: String,
    /// Display unit of the design, for tools that only read the manifest (`mm`, `in`, ...).
    #[serde(default)]
    pub length_unit: String,
    /// Content hash of the design records ([`design_hash`]); caches carry the same value.
    #[serde(default)]
    pub design_hash: String,
}

impl Manifest {
    /// A manifest for a new design with a fresh [`Manifest::document_id`].
    pub fn new() -> Self {
        Self {
            format: FORMAT_ID.to_owned(),
            schema: SCHEMA_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            document_id: new_document_id(),
            length_unit: String::new(),
            design_hash: String::new(),
        }
    }
}

impl Default for Manifest {
    fn default() -> Self {
        Self::new()
    }
}

/// Which cache folder an entry lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CacheKind {
    /// Exact B-rep (`brep/`).
    Brep,
    /// Display tessellation (`mesh/`).
    Mesh,
}

impl CacheKind {
    fn dir(self) -> &'static str {
        match self {
            Self::Brep => "brep/",
            Self::Mesh => "mesh/",
        }
    }

    fn from_path(path: &str) -> Option<(Self, &str)> {
        [Self::Brep, Self::Mesh].into_iter().find_map(|kind| {
            let name = path.strip_prefix(kind.dir())?.strip_suffix(".bin")?;
            (!name.is_empty() && !name.contains('/')).then_some((kind, name))
        })
    }
}

/// An encoded cache entry: postcard bytes of a [`CacheEnvelope`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cache {
    /// Folder.
    pub kind: CacheKind,
    /// File stem: letters, digits, `-`, `_` and `.`.
    pub name: String,
    /// Encoded envelope.
    pub bytes: Vec<u8>,
}

impl Cache {
    /// Encode `payload` for the design whose records hash to `design_hash`.
    pub fn encode<T: Serialize>(
        kind: CacheKind,
        name: &str,
        design_hash: &str,
        payload: &T,
    ) -> Result<Self, IoError> {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            return Err(IoError::Unsupported(format!("cache name {name:?}")));
        }
        let envelope = CacheEnvelope {
            design_hash: design_hash.to_owned(),
            payload,
        };
        let bytes = postcard::to_stdvec(&envelope)
            .map_err(|e| IoError::malformed(FORMAT_NAME, format!("encoding cache {name}: {e}")))?;
        Ok(Self {
            kind,
            name: name.to_owned(),
            bytes,
        })
    }

    /// Decode the payload if it was made for `design_hash`. `None` if stale or unreadable.
    pub fn decode<T: DeserializeOwned>(&self, design_hash: &str) -> Option<T> {
        let envelope: CacheEnvelope<T> = postcard::from_bytes(&self.bytes).ok()?;
        (envelope.design_hash == design_hash).then_some(envelope.payload)
    }

    /// The hash of the design this cache was computed for, if the entry is readable.
    pub fn design_hash(&self) -> Option<String> {
        // The envelope starts with the hash; postcard reads it without the payload type.
        postcard::take_from_bytes::<String>(&self.bytes)
            .ok()
            .map(|(hash, _)| hash)
    }

    fn path(&self) -> String {
        format!("{}{}.bin", self.kind.dir(), self.name)
    }
}

/// What a cache file holds: the hash of the design it was computed from, then the data.
#[derive(Debug, Serialize, Deserialize)]
struct CacheEnvelope<T> {
    design_hash: String,
    payload: T,
}

/// A display mesh in a form that postcard can store; see [`CacheKind::Mesh`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshCache {
    /// Object name.
    pub name: String,
    /// Vertex positions (mm).
    pub positions: Vec<[f64; 3]>,
    /// Per-vertex normals, empty or one per position.
    pub normals: Vec<[f64; 3]>,
    /// Triangles.
    pub triangles: Vec<[u32; 3]>,
}

impl From<&Mesh> for MeshCache {
    fn from(mesh: &Mesh) -> Self {
        Self {
            name: mesh.name.clone(),
            positions: mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect(),
            normals: mesh.normals.iter().map(|n| [n.x, n.y, n.z]).collect(),
            triangles: mesh.triangles.clone(),
        }
    }
}

impl From<MeshCache> for Mesh {
    fn from(cache: MeshCache) -> Self {
        let mut mesh = Mesh::named(cache.name);
        mesh.positions = cache
            .positions
            .into_iter()
            .map(|[x, y, z]| c360_core_math::Point3::new(x, y, z))
            .collect();
        mesh.normals = cache
            .normals
            .into_iter()
            .map(|[x, y, z]| c360_core_math::Vector3::new(x, y, z))
            .collect();
        mesh.triangles = cache.triangles;
        mesh
    }
}

/// A design file in memory.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeFile {
    /// The manifest. On save, `format`, `schema`, `app_version`, `length_unit` and
    /// `design_hash` are refreshed; `document_id` is kept.
    pub manifest: Manifest,
    /// The design: the source of truth.
    pub data: DocumentData,
    /// Optional caches. On load, only caches whose hash matches the design are kept.
    pub caches: Vec<Cache>,
    /// Non-fatal problems found while reading (stale caches dropped, repaired ids).
    pub warnings: Vec<String>,
}

impl NativeFile {
    /// A file for `document` with a new document id and no caches.
    pub fn new(document: &Document) -> Self {
        Self {
            manifest: Manifest::new(),
            data: document.data().clone(),
            caches: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// The design as an editable document (empty undo history).
    pub fn into_document(self) -> Document {
        Document::from_data(self.data)
    }

    /// The cache `kind/name`, decoded, if present and current.
    pub fn cache<T: DeserializeOwned>(&self, kind: CacheKind, name: &str) -> Option<T> {
        self.caches
            .iter()
            .find(|c| c.kind == kind && c.name == name)?
            .decode(&self.manifest.design_hash)
    }
}

/// Split a document into design records (archive path to JSON value).
pub fn design_records(data: &DocumentData) -> Result<Records, IoError> {
    let value = serde_json::to_value(data)
        .map_err(|e| IoError::malformed(FORMAT_NAME, format!("serializing the design: {e}")))?;
    let Value::Object(fields) = value else {
        return Err(IoError::malformed(
            FORMAT_NAME,
            "design is not a JSON object",
        ));
    };
    let mut records: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    records.entry(DOCUMENT_RECORD.to_owned()).or_default();
    for (key, value) in fields {
        let path = ROUTES
            .iter()
            .find(|(field, _)| *field == key)
            .map_or(DOCUMENT_RECORD, |(_, path)| path);
        records
            .entry((*path).to_owned())
            .or_default()
            .insert(key, value);
    }
    Ok(records
        .into_iter()
        .map(|(path, fields)| (path, Value::Object(fields)))
        .collect())
}

/// Content hash of design records: 64-bit FNV-1a over each record's path and bytes, as 16
/// hex digits. Stable across platforms and versions of this crate.
pub fn design_hash(records: &Records) -> Result<String, IoError> {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for (path, value) in records {
        feed(path.as_bytes());
        feed(&[0]);
        feed(&record_bytes(path, value)?);
        feed(&[0]);
    }
    Ok(format!("{hash:016x}"))
}

fn record_bytes(path: &str, value: &Value) -> Result<Vec<u8>, IoError> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| IoError::malformed(FORMAT_NAME, format!("writing {path}: {e}")))?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Write `file` to `writer`. Refreshes the manifest fields listed on [`NativeFile`] and
/// returns the manifest as written.
pub fn write<W: Write + Seek>(file: &NativeFile, writer: W) -> Result<Manifest, IoError> {
    let records = design_records(&file.data)?;
    verify_readable(&records)?;
    let mut manifest = file.manifest.clone();
    manifest.format = FORMAT_ID.to_owned();
    manifest.schema = SCHEMA_VERSION;
    manifest.app_version = env!("CARGO_PKG_VERSION").to_owned();
    manifest.length_unit = file.data.settings.length_unit.symbol().to_owned();
    if manifest.document_id.is_empty() {
        manifest.document_id = new_document_id();
    }
    manifest.design_hash = design_hash(&records)?;

    let zip_err = |e: ZipError| IoError::malformed(FORMAT_NAME, e.to_string());
    let mut zip = ZipWriter::new(writer);
    // A fixed timestamp (the ZIP epoch) keeps the output deterministic.
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    let manifest_value = serde_json::to_value(&manifest)
        .map_err(|e| IoError::malformed(FORMAT_NAME, e.to_string()))?;
    zip.start_file(MANIFEST, options).map_err(zip_err)?;
    zip.write_all(&record_bytes(MANIFEST, &manifest_value)?)?;
    for (path, value) in &records {
        zip.start_file(path.as_str(), options).map_err(zip_err)?;
        zip.write_all(&record_bytes(path, value)?)?;
    }
    let mut caches: Vec<&Cache> = file.caches.iter().collect();
    caches.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    caches.dedup_by(|a, b| a.kind == b.kind && a.name == b.name);
    for cache in caches {
        // Postcard output is already dense; deflate gains little on float data.
        let stored = options.compression_method(CompressionMethod::Stored);
        zip.start_file(cache.path(), stored).map_err(zip_err)?;
        zip.write_all(&cache.bytes)?;
    }
    zip.finish().map_err(zip_err)?;
    Ok(manifest)
}

/// Read a design file from `reader`.
pub fn read<R: Read + Seek>(reader: R) -> Result<NativeFile, IoError> {
    let mut zip = ZipArchive::new(reader).map_err(|e| match e {
        ZipError::Io(e) => IoError::Io(e),
        e => IoError::malformed(FORMAT_NAME, format!("not a .c360 archive: {e}")),
    })?;
    let mut budget = MAX_TOTAL_BYTES;
    let manifest_bytes = read_entry(&mut zip, MANIFEST, &mut budget)?.ok_or_else(|| {
        IoError::malformed(FORMAT_NAME, "manifest.json is missing; not a .c360 file")
    })?;
    let manifest_value: Value = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| IoError::malformed(FORMAT_NAME, format!("manifest.json: {e}")))?;
    let format = manifest_value.get("format").and_then(Value::as_str);
    if format != Some(FORMAT_ID) {
        return Err(IoError::malformed(
            FORMAT_NAME,
            format!("manifest.json names format {format:?}, expected {FORMAT_ID:?}"),
        ));
    }
    let schema = manifest_value
        .get("schema")
        .and_then(Value::as_u64)
        .and_then(|s| u32::try_from(s).ok())
        .filter(|&s| s >= 1)
        .ok_or_else(|| IoError::malformed(FORMAT_NAME, "manifest.json has no valid schema"))?;
    if schema > SCHEMA_VERSION {
        let writer = manifest_value
            .get("app_version")
            .and_then(Value::as_str)
            .unwrap_or("a newer version");
        return Err(IoError::NewerVersion(format!(
            "this design was saved by Clone 360 {writer} (file schema {schema}); this version \
             reads schema {SCHEMA_VERSION} and older. Update Clone 360 to open it"
        )));
    }
    let mut manifest: Manifest = serde_json::from_value(manifest_value)
        .map_err(|e| IoError::malformed(FORMAT_NAME, format!("manifest.json: {e}")))?;

    let names: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .map(|n| n.into_owned())
        .collect();
    let mut records = Records::new();
    let mut caches = Vec::new();
    for name in &names {
        if let Some(rest) = name.strip_prefix(DESIGN_DIR) {
            if rest.is_empty() || rest.contains('/') || !rest.ends_with(".json") {
                continue; // Folders and future nested records (sketches/) are not merged here.
            }
            let bytes = read_entry(&mut zip, name, &mut budget)?.unwrap_or_default();
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|e| IoError::malformed(FORMAT_NAME, format!("{name}: {e}")))?;
            records.insert(name.clone(), value);
        } else if let Some((kind, stem)) = CacheKind::from_path(name) {
            let bytes = read_entry(&mut zip, name, &mut budget)?.unwrap_or_default();
            caches.push(Cache {
                kind,
                name: stem.to_owned(),
                bytes,
            });
        }
    }
    if records.is_empty() {
        return Err(IoError::malformed(
            FORMAT_NAME,
            "the file has no design records",
        ));
    }
    let mut warnings = Vec::new();
    // The hash is of the records as stored; caches were written against that.
    let stored_hash = design_hash(&records)?;
    if !manifest.design_hash.is_empty() && manifest.design_hash != stored_hash {
        warnings.push(
            "design records were edited outside Clone 360; caches will be rebuilt".to_owned(),
        );
    }
    migrate(&mut records, schema, MIGRATIONS)?;
    let mut merged = merge_records(records)?;
    repair_ids(&mut merged, &mut warnings);
    // Through text, not `from_value`: serde_json turns integer-keyed maps (sketch entity
    // ids) back into integers only when it parses the keys itself.
    let merged = serde_json::to_vec(&Value::Object(merged))
        .map_err(|e| IoError::malformed(FORMAT_NAME, format!("design records: {e}")))?;
    let data: DocumentData = serde_json::from_slice(&merged)
        .map_err(|e| IoError::malformed(FORMAT_NAME, format!("design records: {e}")))?;
    validate(&data)?;

    let cache_count = caches.len();
    if manifest.design_hash == stored_hash && schema == SCHEMA_VERSION {
        caches.retain(|c| c.design_hash().as_deref() == Some(stored_hash.as_str()));
    } else {
        caches.clear();
    }
    if caches.len() < cache_count {
        warnings.push(format!(
            "{} out-of-date cache entries were ignored",
            cache_count - caches.len()
        ));
    }
    // From here on the manifest describes the document as loaded.
    manifest.schema = SCHEMA_VERSION;
    if manifest.document_id.is_empty() {
        manifest.document_id = new_document_id();
    }
    manifest.design_hash = design_hash(&design_records(&data)?)?;
    if manifest.design_hash != stored_hash && !caches.is_empty() {
        // Records were migrated, repaired or filled with defaults: caches keyed to the
        // stored hash no longer match.
        warnings.push(format!(
            "{} cache entries were made for an older form of this design and were ignored",
            caches.len()
        ));
        caches.clear();
    }
    Ok(NativeFile {
        manifest,
        data,
        caches,
        warnings,
    })
}

/// Save `file` to `path` atomically: the archive is written next to `path` under a
/// temporary name, flushed to disk and renamed over `path` only once complete, so a failed
/// or interrupted save never damages an existing file. Returns the manifest as written.
pub fn save(path: impl AsRef<Path>, file: &NativeFile) -> Result<Manifest, IoError> {
    let mut manifest = None;
    crate::write_atomically(path.as_ref(), |sink| {
        manifest = Some(write(file, sink)?);
        Ok(())
    })?;
    manifest.ok_or_else(|| IoError::malformed(FORMAT_NAME, "nothing was written"))
}

/// Open the design file at `path`.
pub fn load(path: impl AsRef<Path>) -> Result<NativeFile, IoError> {
    read(BufReader::new(File::open(path)?))
}

/// Run `migrations` over `records`, upgrading them from schema `from` to
/// `migrations.len() + 1`.
pub fn migrate(records: &mut Records, from: u32, migrations: &[Migration]) -> Result<(), IoError> {
    let start = usize::try_from(from.saturating_sub(1)).unwrap_or(usize::MAX);
    for (i, step) in migrations.iter().enumerate().skip(start) {
        step(records).map_err(|message| {
            IoError::malformed(
                FORMAT_NAME,
                format!("upgrading schema {} to {}: {message}", i + 1, i + 2),
            )
        })?;
    }
    Ok(())
}

/// Parse `records` back the way [`read`] does, so a design that cannot be reopened (a
/// NaN written as `null`, a map key JSON cannot hold) fails to save instead of producing a
/// file that will not open.
fn verify_readable(records: &Records) -> Result<(), IoError> {
    let merged = merge_records(records.clone())?;
    let bytes = serde_json::to_vec(&Value::Object(merged))
        .map_err(|e| IoError::malformed(FORMAT_NAME, e.to_string()))?;
    serde_json::from_slice::<DocumentData>(&bytes)
        .map(drop)
        .map_err(|e| {
            IoError::malformed(
                FORMAT_NAME,
                format!("the design holds a value that cannot be saved ({e})"),
            )
        })
}

fn merge_records(records: Records) -> Result<Map<String, Value>, IoError> {
    let mut merged = Map::new();
    for (path, value) in records {
        let Value::Object(fields) = value else {
            return Err(IoError::malformed(
                FORMAT_NAME,
                format!("{path} is not a JSON object"),
            ));
        };
        for (key, value) in fields {
            if merged.insert(key.clone(), value).is_some() {
                return Err(IoError::malformed(
                    FORMAT_NAME,
                    format!("field {key:?} appears in more than one design record"),
                ));
            }
        }
    }
    Ok(merged)
}

/// Make sure the id allocator hands out ids above every id in the file (features,
/// parameters, components and occurrences share one counter), so a file edited by hand
/// cannot make new ids collide with old ones.
fn repair_ids(merged: &mut Map<String, Value>, warnings: &mut Vec<String>) {
    let keys = |field: &str, inner: &str| -> Vec<u64> {
        merged
            .get(field)
            .and_then(|v| {
                if inner.is_empty() {
                    Some(v)
                } else {
                    v.get(inner)
                }
            })
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|m| m.keys())
            .filter_map(|k| k.parse().ok())
            .collect()
    };
    let occurrences = merged
        .get("components")
        .and_then(|c| c.get("components"))
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|m| m.values())
        .filter_map(|c| c.get("occurrences").and_then(Value::as_array))
        .flatten()
        .filter_map(|o| o.get("id").and_then(Value::as_u64));
    let timeline = merged
        .get("timeline")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64);
    let max_id = keys("features", "")
        .into_iter()
        .chain(keys("parameters", "params"))
        .chain(keys("components", "components"))
        .chain(occurrences)
        .chain(timeline)
        .max();
    let Some(max_id) = max_id else {
        return;
    };
    let Some(next) = merged
        .get_mut("ids")
        .and_then(|ids| ids.get_mut("next"))
        .filter(|n| n.as_u64().is_some_and(|n| n <= max_id))
    else {
        return;
    };
    *next = Value::from(max_id + 1);
    warnings.push("repaired the id counter of a hand-edited file".to_owned());
}

/// Structural checks the model relies on.
fn validate(data: &DocumentData) -> Result<(), IoError> {
    let bad = |m: String| Err(IoError::malformed(FORMAT_NAME, m));
    let mut seen = std::collections::BTreeSet::new();
    for id in &data.timeline {
        if !data.features.contains_key(id) {
            return bad(format!("timeline lists feature {id} that is not defined"));
        }
        if !seen.insert(*id) {
            return bad(format!("feature {id} appears twice in the timeline"));
        }
    }
    if let Some(id) = data.features.keys().find(|id| !seen.contains(id)) {
        return bad(format!("feature {id} is defined but not in the timeline"));
    }
    if data.marker > data.timeline.len() {
        return bad(format!(
            "timeline marker {} is past the end ({} features)",
            data.marker,
            data.timeline.len()
        ));
    }
    Ok(())
}

fn read_entry<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    name: &str,
    budget: &mut u64,
) -> Result<Option<Vec<u8>>, IoError> {
    let entry = match zip.by_name(name) {
        Ok(entry) => entry,
        Err(ZipError::FileNotFound) => return Ok(None),
        Err(ZipError::Io(e)) => return Err(IoError::Io(e)),
        Err(e) => return Err(IoError::malformed(FORMAT_NAME, format!("{name}: {e}"))),
    };
    let limit = MAX_ENTRY_BYTES.min(*budget);
    // The declared size is only a hint; a hostile header must not reserve gigabytes.
    let hint = entry.size().min(limit).min(64 << 20);
    let mut bytes = Vec::with_capacity(usize::try_from(hint).unwrap_or(0));
    entry.take(limit + 1).read_to_end(&mut bytes)?;
    let read = bytes.len() as u64;
    if read > limit {
        return Err(IoError::malformed(
            FORMAT_NAME,
            format!("{name} is larger than this version accepts"),
        ));
    }
    *budget -= read;
    Ok(Some(bytes))
}

/// A random-enough 128-bit id as 32 hex digits, without a dependency: the process's
/// randomly keyed SipHash over the time, process id and a counter.
fn new_document_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut id = String::with_capacity(32);
    for salt in 0..2u8 {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(nanos);
        h.write_u32(std::process::id());
        h.write_u64(count);
        h.write_u8(salt);
        let _ = write!(id, "{:016x}", h.finish());
    }
    id
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use c360_model::Unit;

    use super::*;

    fn sample() -> Document {
        let mut doc = Document::new();
        doc.set_length_unit(Unit::Inch).unwrap();
        doc.add_user_parameter("width", "40 mm", Unit::Millimeter, "overall width")
            .unwrap();
        doc.add_user_parameter("height", "width / 2", Unit::Millimeter, "")
            .unwrap();
        doc
    }

    fn round_trip(file: &NativeFile) -> NativeFile {
        let mut bytes = Cursor::new(Vec::new());
        write(file, &mut bytes).unwrap();
        bytes.set_position(0);
        read(bytes).unwrap()
    }

    fn archive(entries: &[(&str, &[u8])]) -> Cursor<Vec<u8>> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        let mut out = zip.finish().unwrap();
        out.set_position(0);
        out
    }

    fn entries(file: &NativeFile) -> BTreeMap<String, Vec<u8>> {
        let mut bytes = Cursor::new(Vec::new());
        write(file, &mut bytes).unwrap();
        bytes.set_position(0);
        let mut zip = ZipArchive::new(bytes).unwrap();
        let names: Vec<String> = zip
            .file_names()
            .filter_map(Result::ok)
            .map(|n| n.into_owned())
            .collect();
        names
            .into_iter()
            .map(|n| {
                let mut v = Vec::new();
                zip.by_name(&n).unwrap().read_to_end(&mut v).unwrap();
                (n, v)
            })
            .collect()
    }

    #[test]
    fn document_round_trips() {
        let doc = sample();
        let file = NativeFile::new(&doc);
        let back = round_trip(&file);
        assert_eq!(back.clone().into_document().data(), doc.data());
        assert_eq!(back.manifest.document_id, file.manifest.document_id);
        assert_eq!(back.manifest.schema, SCHEMA_VERSION);
        assert!(back.warnings.is_empty(), "{:?}", back.warnings);
        let reopened = back.into_document();
        let height = reopened.parameters().by_name("height").unwrap().id;
        assert!((reopened.parameter_value(height).unwrap() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn layout_matches_the_spec() {
        let names: Vec<String> = entries(&NativeFile::new(&sample())).into_keys().collect();
        assert_eq!(
            names,
            [
                "design/components.json",
                "design/document.json",
                "design/naming.json",
                "design/parameters.json",
                "design/timeline.json",
                "manifest.json",
            ]
        );
    }

    #[test]
    fn output_is_deterministic() {
        let file = NativeFile::new(&sample());
        let mut a = Cursor::new(Vec::new());
        let mut b = Cursor::new(Vec::new());
        write(&file, &mut a).unwrap();
        write(&file, &mut b).unwrap();
        assert_eq!(a.into_inner(), b.into_inner());
    }

    #[test]
    fn manifest_is_refreshed() {
        let file = NativeFile::new(&sample());
        let mut sink = Cursor::new(Vec::new());
        let manifest = write(&file, &mut sink).unwrap();
        assert_eq!(manifest.format, FORMAT_ID);
        assert_eq!(manifest.length_unit, "in");
        assert_eq!(manifest.design_hash.len(), 16);
        assert_eq!(
            manifest.design_hash,
            design_hash(&design_records(&file.data).unwrap()).unwrap()
        );
    }

    #[test]
    fn document_ids_are_unique() {
        let a = Manifest::new().document_id;
        let b = Manifest::new().document_id;
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }

    #[test]
    fn mesh_cache_round_trips_and_goes_stale() {
        let doc = sample();
        let mut file = NativeFile::new(&doc);
        let hash = design_hash(&design_records(&file.data).unwrap()).unwrap();
        let mut mesh = Mesh::named("Body1");
        mesh.positions = vec![
            c360_core_math::Point3::new(0.0, 0.0, 0.0),
            c360_core_math::Point3::new(1.0, 0.0, 0.0),
            c360_core_math::Point3::new(0.0, 1.0, 0.0),
        ];
        mesh.triangles = vec![[0, 1, 2]];
        let cache = MeshCache::from(&mesh);
        file.caches
            .push(Cache::encode(CacheKind::Mesh, "body1", &hash, &cache).unwrap());
        let back = round_trip(&file);
        let restored: MeshCache = back.cache(CacheKind::Mesh, "body1").unwrap();
        assert_eq!(Mesh::from(restored), mesh);

        // A cache computed for another design is dropped on load.
        file.caches = vec![Cache::encode(CacheKind::Mesh, "body1", "0000", &cache).unwrap()];
        let back = round_trip(&file);
        assert!(back.caches.is_empty());
        assert!(back.warnings.iter().any(|w| w.contains("out-of-date")));
    }

    #[test]
    fn bad_cache_names_are_refused() {
        for name in ["", "../x", "a/b", "a b"] {
            assert!(Cache::encode(CacheKind::Brep, name, "h", &1u8).is_err());
        }
    }

    #[test]
    fn newer_schema_is_refused_with_versions() {
        let manifest = format!(
            r#"{{"format":"{FORMAT_ID}","schema":{},"app_version":"9.0.0"}}"#,
            SCHEMA_VERSION + 1
        );
        let err = read(archive(&[(MANIFEST, manifest.as_bytes())])).unwrap_err();
        let text = err.to_string();
        assert!(matches!(err, IoError::NewerVersion(_)), "{text}");
        assert!(text.contains("9.0.0") && text.contains("Update"), "{text}");
    }

    #[test]
    fn non_design_files_are_refused() {
        assert!(matches!(
            read(Cursor::new(b"solid x\nendsolid x\n".to_vec())),
            Err(IoError::Malformed { .. })
        ));
        assert!(read(archive(&[("3D/3dmodel.model", b"<model/>")])).is_err());
        let wrong = br#"{"format":"other","schema":1}"#;
        assert!(read(archive(&[(MANIFEST, wrong)])).is_err());
    }

    #[test]
    fn broken_records_are_errors_not_panics() {
        let good = entries(&NativeFile::new(&sample()));
        let manifest = good[MANIFEST].as_slice();
        let cases: [&[(&str, &[u8])]; 4] = [
            &[(MANIFEST, manifest)],
            &[(MANIFEST, manifest), ("design/timeline.json", b"{not json")],
            &[(MANIFEST, manifest), ("design/timeline.json", b"[1,2]")],
            &[
                (MANIFEST, manifest),
                ("design/document.json", br#"{"marker":0}"#),
                ("design/timeline.json", br#"{"marker":0}"#),
            ],
        ];
        for case in cases {
            assert!(matches!(
                read(archive(case)),
                Err(IoError::Malformed { .. })
            ));
        }
    }

    #[test]
    fn inconsistent_timeline_is_refused() {
        let mut data = sample().data().clone();
        data.marker = 5;
        let file = NativeFile {
            data,
            ..NativeFile::new(&sample())
        };
        let mut bytes = Cursor::new(Vec::new());
        write(&file, &mut bytes).unwrap();
        bytes.set_position(0);
        let err = read(bytes).unwrap_err().to_string();
        assert!(err.contains("marker"), "{err}");
    }

    #[test]
    fn unknown_fields_go_to_the_document_record() {
        let records = design_records(sample().data()).unwrap();
        let doc = records[DOCUMENT_RECORD].as_object().unwrap();
        assert!(doc.contains_key("settings") && doc.contains_key("ids"));
        let timeline = records["design/timeline.json"].as_object().unwrap();
        assert!(timeline.contains_key("features") && timeline.contains_key("marker"));
    }

    #[test]
    fn migrations_run_in_order_from_the_file_schema() {
        fn v1_to_v2(r: &mut Records) -> Result<(), String> {
            r.insert("design/v2.json".into(), serde_json::json!({ "step": [1] }));
            Ok(())
        }
        fn v2_to_v3(r: &mut Records) -> Result<(), String> {
            let step = r
                .get_mut("design/v2.json")
                .and_then(|v| v.get_mut("step"))
                .and_then(Value::as_array_mut)
                .ok_or("v2 record missing")?;
            step.push(2.into());
            Ok(())
        }
        let chain: &[Migration] = &[v1_to_v2, v2_to_v3];
        let mut records = Records::new();
        migrate(&mut records, 1, chain).unwrap();
        assert_eq!(records["design/v2.json"]["step"], serde_json::json!([1, 2]));

        // A schema-2 file skips the first step; a broken one reports which step failed.
        let mut records = Records::new();
        let err = migrate(&mut records, 2, chain).unwrap_err().to_string();
        assert!(err.contains("schema 2 to 3"), "{err}");
    }

    #[test]
    fn hand_edited_id_counter_is_repaired() {
        let mut merged = Map::new();
        merged.insert("timeline".into(), serde_json::json!([3, 7]));
        merged.insert("ids".into(), serde_json::json!({ "next": 4 }));
        let mut warnings = Vec::new();
        repair_ids(&mut merged, &mut warnings);
        assert_eq!(merged["ids"]["next"], 8);
        assert_eq!(warnings.len(), 1);

        // Parameters, components and occurrences count too; a sane counter is untouched.
        let mut merged = Map::new();
        merged.insert(
            "parameters".into(),
            serde_json::json!({ "params": { "9": {} } }),
        );
        merged.insert(
            "components".into(),
            serde_json::json!({ "components": { "1": { "occurrences": [{ "id": 12 }] } } }),
        );
        merged.insert("ids".into(), serde_json::json!({ "next": 5 }));
        repair_ids(&mut merged, &mut warnings);
        assert_eq!(merged["ids"]["next"], 13);
        merged.insert("ids".into(), serde_json::json!({ "next": 20 }));
        repair_ids(&mut merged, &mut warnings);
        assert_eq!(merged["ids"]["next"], 20);
        assert_eq!(warnings.len(), 2);
    }

    #[test]
    fn save_and_load_on_disk() {
        let dir = std::env::temp_dir().join(format!("c360-native-{}", new_document_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("part.c360");
        let doc = sample();
        let manifest = save(&path, &NativeFile::new(&doc)).unwrap();
        let back = load(&path).unwrap();
        assert_eq!(back.clone().into_document().data(), doc.data());
        assert_eq!(back.manifest, manifest);
        // Saving again replaces the file and leaves no temporary file behind.
        save(&path, &back).unwrap();
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(names.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
