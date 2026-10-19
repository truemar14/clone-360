//! Snapshot undo/redo for the stub design.
//!
//! `model` will own real, command-based undo; until then the shell snapshots the whole
//! [`DesignView`](crate::design::DesignView) before each commit. Designs in the shell are
//! small, so cloning is cheap.

/// Undo and redo stacks of labelled snapshots.
#[derive(Debug, Clone)]
pub struct History<T> {
    undo: Vec<(String, T)>,
    redo: Vec<(String, T)>,
    limit: usize,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self::new(100)
    }
}

impl<T> History<T> {
    /// Empty history keeping at most `limit` undo steps.
    pub fn new(limit: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: limit.max(1),
        }
    }

    /// Record the state *before* an edit called `label`. Clears the redo stack.
    pub fn record(&mut self, label: impl Into<String>, before: T) {
        self.undo.push((label.into(), before));
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Undo: swap `current` with the last snapshot. Returns the undone label.
    pub fn undo(&mut self, current: &mut T) -> Option<String> {
        let (label, mut state) = self.undo.pop()?;
        std::mem::swap(current, &mut state);
        self.redo.push((label.clone(), state));
        Some(label)
    }

    /// Redo: the inverse of [`Self::undo`]. Returns the redone label.
    pub fn redo(&mut self, current: &mut T) -> Option<String> {
        let (label, mut state) = self.redo.pop()?;
        std::mem::swap(current, &mut state);
        self.undo.push((label.clone(), state));
        Some(label)
    }

    /// Label of the edit [`Self::undo`] would revert.
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|(l, _)| l.as_str())
    }

    /// Label of the edit [`Self::redo`] would reapply.
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|(l, _)| l.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_round_trip() {
        let mut h = History::default();
        let mut doc = 1;
        h.record("set 2", doc);
        doc = 2;
        h.record("set 3", doc);
        doc = 3;
        assert_eq!(h.undo(&mut doc).as_deref(), Some("set 3"));
        assert_eq!(doc, 2);
        assert_eq!(h.undo(&mut doc).as_deref(), Some("set 2"));
        assert_eq!(doc, 1);
        assert_eq!(h.undo(&mut doc), None);
        assert_eq!(h.redo(&mut doc).as_deref(), Some("set 2"));
        assert_eq!(doc, 2);
        assert_eq!(h.redo_label(), Some("set 3"));
    }

    #[test]
    fn new_edit_clears_redo_and_limit_applies() {
        let mut h = History::new(2);
        let mut doc = 0;
        for i in 1..=3 {
            h.record(format!("{i}"), doc);
            doc = i;
        }
        h.undo(&mut doc);
        h.record("x", doc);
        assert_eq!(h.redo_label(), None);
        assert_eq!(h.undo(&mut doc).as_deref(), Some("x"));
        assert_eq!(h.undo(&mut doc).as_deref(), Some("2"));
        assert_eq!(h.undo(&mut doc), None, "oldest step was dropped");
    }
}
