//! Model: the parametric document.
//!
//! A [`Document`] holds the design timeline: an ordered list of [`Feature`]s (sketches,
//! extrudes, fillets, ...) whose evaluation through a `kernel::ModelingKernel` produces
//! the current bodies. Editing a parameter or reordering the timeline triggers a
//! recompute from the first affected feature. Components, joints and assemblies build on
//! the same document model.
//!
//! # API direction
//!
//! - All edits go through commands so undo/redo is uniform; [`UndoStack`] stores
//!   reversible commands, not document snapshots.
//! - Features reference geometry by persistent names (stable across recomputes), never by
//!   raw topology ids.
//! - User parameters and expressions (`width * 2`) are resolved here.
//! - The document is UI-agnostic: `ui` observes it, `io` serialises it.

use c360_sketch::Sketch;

/// One step in the design timeline.
#[derive(Debug, Clone, PartialEq)]
pub enum Feature {
    /// A 2D sketch on a plane.
    Sketch(Sketch),
    /// Extrude a sketch profile by a distance (mm).
    Extrude {
        /// Index of the source sketch feature in the timeline.
        sketch: usize,
        /// Extrusion distance in mm.
        distance: f64,
    },
}

/// A design document: its timeline plus the undo history.
#[derive(Debug, Default)]
pub struct Document {
    /// Features in timeline order.
    pub timeline: Vec<Feature>,
    undo: UndoStack,
}

impl Document {
    /// Create an empty document.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a feature to the end of the timeline as an undoable command.
    pub fn push_feature(&mut self, feature: Feature) {
        self.timeline.push(feature);
        self.undo.record(Command::PushFeature);
    }

    /// Undo the most recent command. Returns `false` if there was nothing to undo.
    pub fn undo(&mut self) -> bool {
        match self.undo.undo.pop() {
            Some(Command::PushFeature) => {
                if let Some(feature) = self.timeline.pop() {
                    self.undo.redo.push(RedoEntry::PushFeature(feature));
                }
                true
            }
            None => false,
        }
    }

    /// Redo the most recently undone command. Returns `false` if there was nothing to redo.
    pub fn redo(&mut self) -> bool {
        match self.undo.redo.pop() {
            Some(RedoEntry::PushFeature(feature)) => {
                self.timeline.push(feature);
                self.undo.undo.push(Command::PushFeature);
                true
            }
            None => false,
        }
    }
}

/// A reversible document edit.
#[derive(Debug, Clone, PartialEq)]
enum Command {
    PushFeature,
}

#[derive(Debug, Clone, PartialEq)]
enum RedoEntry {
    PushFeature(Feature),
}

/// Undo/redo history for a [`Document`].
#[derive(Debug, Default)]
pub struct UndoStack {
    undo: Vec<Command>,
    redo: Vec<RedoEntry>,
}

impl UndoStack {
    fn record(&mut self, command: Command) {
        self.undo.push(command);
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_push_feature() {
        let mut doc = Document::new();
        doc.push_feature(Feature::Sketch(Sketch::default()));
        assert_eq!(doc.timeline.len(), 1);
        assert!(doc.undo());
        assert!(doc.timeline.is_empty());
        assert!(doc.redo());
        assert_eq!(doc.timeline.len(), 1);
        assert!(!doc.redo());
    }
}
