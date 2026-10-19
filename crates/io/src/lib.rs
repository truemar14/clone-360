//! I/O: reading and writing designs and meshes.
//!
//! Exchange formats (STEP AP203/AP214/AP242, STL, OBJ, later IGES/3MF) and the native
//! project file. Formats are behind the [`Importer`] / [`Exporter`] traits so the UI can
//! list them generically.
//!
//! # API direction
//!
//! - The native format is a versioned, forward-migratable container holding the full
//!   parametric timeline (not just resulting bodies).
//! - Importers return `model` data; mesh formats (STL/OBJ) import as mesh bodies, STEP as
//!   B-rep bodies.
//! - Parsing is streaming where the format allows, and never panics on malformed input.

use std::io::{Read, Write};
use std::path::Path;

use c360_model::Document;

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
        /// What was wrong.
        message: String,
    },
    /// The format exists but this direction or feature is not implemented yet.
    #[error("{0} is not supported yet")]
    Unsupported(&'static str),
}

/// Supported file formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Native Clone 360 project.
    Native,
    /// ISO 10303 STEP.
    Step,
    /// Stereolithography mesh (ASCII or binary).
    Stl,
    /// Wavefront OBJ mesh.
    Obj,
}

impl Format {
    /// Guess a format from a file extension (case-insensitive).
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "c360" => Some(Self::Native),
            "step" | "stp" => Some(Self::Step),
            "stl" => Some(Self::Stl),
            "obj" => Some(Self::Obj),
            _ => None,
        }
    }
}

/// Reads a format into a document.
pub trait Importer {
    /// Parse `reader` into a new document.
    fn import(&self, reader: &mut dyn Read) -> Result<Document, IoError>;
}

/// Writes a document in a format.
pub trait Exporter {
    /// Serialise `document` to `writer`.
    fn export(&self, document: &Document, writer: &mut dyn Write) -> Result<(), IoError>;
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
        assert_eq!(Format::from_path(Path::new("mesh.stl")), Some(Format::Stl));
        assert_eq!(Format::from_path(Path::new("README")), None);
    }
}
