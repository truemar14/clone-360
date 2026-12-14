//! Selection model: what can be picked, what is under the cursor, and what is selected.
//!
//! The shell owns one [`Selection`]. The browser tree, the timeline and (once it lands) the
//! viewport's picking all feed it, and the viewport reads [`Selection::hovered`] and
//! [`Selection::selected`] to draw pre-highlight and highlight. While a command dialog has
//! an active selection field, that field's filter replaces the user's filter.

use serde::{Deserialize, Serialize};

/// The kinds of things a user can pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EntityKind {
    /// A component occurrence.
    Component,
    /// A solid or surface body.
    Body,
    /// A B-rep face.
    Face,
    /// A B-rep edge.
    Edge,
    /// A B-rep vertex.
    Vertex,
    /// A whole sketch.
    Sketch,
    /// A sketch curve or point.
    SketchEntity,
    /// A closed sketch region usable as an extrude profile.
    SketchProfile,
    /// A construction plane, axis or point (including the origin's).
    Construction,
    /// A joint between components.
    Joint,
    /// A timeline feature (picked in the timeline).
    Feature,
}

impl EntityKind {
    /// Every kind, in filter-menu order.
    pub const ALL: [Self; 11] = [
        Self::Component,
        Self::Body,
        Self::Face,
        Self::Edge,
        Self::Vertex,
        Self::Sketch,
        Self::SketchEntity,
        Self::SketchProfile,
        Self::Construction,
        Self::Joint,
        Self::Feature,
    ];

    /// Singular and plural display names.
    pub fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Component => ("component", "components"),
            Self::Body => ("body", "bodies"),
            Self::Face => ("face", "faces"),
            Self::Edge => ("edge", "edges"),
            Self::Vertex => ("vertex", "vertices"),
            Self::Sketch => ("sketch", "sketches"),
            Self::SketchEntity => ("sketch entity", "sketch entities"),
            Self::SketchProfile => ("profile", "profiles"),
            Self::Construction => ("construction", "construction"),
            Self::Joint => ("joint", "joints"),
            Self::Feature => ("feature", "features"),
        }
    }

    const fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// A reference to something pickable.
///
/// `id` is opaque to the UI. With the stub design it is the browser node id; once `model`
/// lands it will carry the persistent name of the face, edge or body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EntityRef {
    /// What kind of thing this is.
    pub kind: EntityKind,
    /// Opaque identifier, unique per kind.
    pub id: u64,
    /// For bodies, faces, edges and vertices: which placed copy of the body's component
    /// was picked, as an index into the regeneration's instances. 0 (the root instance)
    /// stands for the component's first instance, where the body is stored.
    #[serde(default)]
    pub instance: u32,
}

impl EntityRef {
    /// Create a reference.
    pub const fn new(kind: EntityKind, id: u64) -> Self {
        Self {
            kind,
            id,
            instance: 0,
        }
    }

    /// The same entity on another placed copy of its component.
    pub const fn on_instance(self, instance: u32) -> Self {
        Self { instance, ..self }
    }
}

/// Which [`EntityKind`]s may be picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionFilter(u16);

impl SelectionFilter {
    /// Nothing is pickable.
    pub const NONE: Self = Self(0);
    /// Everything is pickable (the default outside commands).
    pub const ALL: Self = Self(u16::MAX);

    /// A filter allowing exactly `kinds`.
    pub const fn of(kinds: &[EntityKind]) -> Self {
        let mut bits = 0;
        let mut i = 0;
        while i < kinds.len() {
            bits |= kinds[i].bit();
            i += 1;
        }
        Self(bits)
    }

    /// Whether `kind` passes the filter.
    pub const fn allows(self, kind: EntityKind) -> bool {
        self.0 & kind.bit() != 0
    }

    /// Allow or block `kind`.
    pub fn set(&mut self, kind: EntityKind, allowed: bool) {
        if allowed {
            self.0 |= kind.bit();
        } else {
            self.0 &= !kind.bit();
        }
    }

    /// The allowed kinds, in [`EntityKind::ALL`] order.
    pub fn kinds(self) -> impl Iterator<Item = EntityKind> {
        EntityKind::ALL.into_iter().filter(move |k| self.allows(*k))
    }

    /// Human-readable list, e.g. "faces, edges".
    pub fn describe(self) -> String {
        if self == Self::ALL || EntityKind::ALL.iter().all(|k| self.allows(*k)) {
            return "anything".to_owned();
        }
        let names: Vec<_> = self.kinds().map(|k| k.names().1).collect();
        if names.is_empty() {
            "nothing".to_owned()
        } else {
            names.join(", ")
        }
    }
}

impl Default for SelectionFilter {
    fn default() -> Self {
        Self::ALL
    }
}

/// How a pick combines with the existing selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickMode {
    /// Replace the selection (plain click).
    Replace,
    /// Add to the selection (Shift+click).
    Add,
    /// Toggle membership (Ctrl/Cmd+click).
    Toggle,
}

impl PickMode {
    /// The mode implied by keyboard modifiers held during a click.
    pub fn from_modifiers(modifiers: egui::Modifiers) -> Self {
        if modifiers.command {
            Self::Toggle
        } else if modifiers.shift {
            Self::Add
        } else {
            Self::Replace
        }
    }
}

/// The current hover and selection, plus the active filter.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    user_filter: SelectionFilter,
    command_filter: Option<SelectionFilter>,
    hovered: Option<EntityRef>,
    selected: Vec<EntityRef>,
    revision: u64,
}

impl Selection {
    /// The filter in effect: a command's, if one is picking, else the user's.
    pub fn filter(&self) -> SelectionFilter {
        self.command_filter.unwrap_or(self.user_filter)
    }

    /// The filter of the command that is picking, if one is.
    pub fn command_filter(&self) -> Option<SelectionFilter> {
        self.command_filter
    }

    /// The user's own filter (Select ▸ Selection Filters).
    pub fn user_filter_mut(&mut self) -> &mut SelectionFilter {
        &mut self.user_filter
    }

    /// Install a command's filter while one of its selection fields is active, dropping
    /// selected items the filter rejects. `None` restores the user's filter.
    pub fn set_command_filter(&mut self, filter: Option<SelectionFilter>) {
        if self.command_filter == filter {
            return;
        }
        self.command_filter = filter;
        let f = self.filter();
        self.selected.retain(|e| f.allows(e.kind));
        if self.hovered.is_some_and(|e| !f.allows(e.kind)) {
            self.hovered = None;
        }
        self.revision += 1;
    }

    /// The entity under the cursor, if it passes the filter.
    pub fn hovered(&self) -> Option<EntityRef> {
        self.hovered
    }

    /// Set the pre-highlighted entity. Entities the filter rejects are ignored.
    pub fn set_hovered(&mut self, entity: Option<EntityRef>) {
        let entity = entity.filter(|e| self.filter().allows(e.kind));
        self.hovered = entity;
    }

    /// Selected entities, oldest first.
    pub fn selected(&self) -> &[EntityRef] {
        &self.selected
    }

    /// Whether `entity` is selected.
    pub fn contains(&self, entity: EntityRef) -> bool {
        self.selected.contains(&entity)
    }

    /// Number of selected entities.
    pub fn len(&self) -> usize {
        self.selected.len()
    }

    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    /// Increases on every change; lets panels and the viewport cache derived state.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Apply a pick. Returns `false` if the filter rejected it.
    pub fn pick(&mut self, entity: EntityRef, mode: PickMode) -> bool {
        if !self.filter().allows(entity.kind) {
            return false;
        }
        match mode {
            PickMode::Replace => {
                self.selected.clear();
                self.selected.push(entity);
            }
            PickMode::Add => {
                if !self.contains(entity) {
                    self.selected.push(entity);
                }
            }
            PickMode::Toggle => {
                if let Some(i) = self.selected.iter().position(|e| *e == entity) {
                    self.selected.remove(i);
                } else {
                    self.selected.push(entity);
                }
            }
        }
        self.revision += 1;
        true
    }

    /// Remove one entity from the selection.
    pub fn deselect(&mut self, entity: EntityRef) {
        let before = self.selected.len();
        self.selected.retain(|e| *e != entity);
        if self.selected.len() != before {
            self.revision += 1;
        }
    }

    /// Empty the selection.
    pub fn clear(&mut self) {
        if !self.selected.is_empty() {
            self.selected.clear();
            self.revision += 1;
        }
    }

    /// Number of selected entities of `kind`.
    pub fn count(&self, kind: EntityKind) -> usize {
        self.selected.iter().filter(|e| e.kind == kind).count()
    }

    /// Summary for the status bar, e.g. "2 faces, 1 edge selected".
    pub fn summary(&self) -> String {
        if self.selected.is_empty() {
            return "Nothing selected".to_owned();
        }
        let parts: Vec<_> = EntityKind::ALL
            .iter()
            .filter_map(|&kind| {
                let n = self.count(kind);
                let (one, many) = kind.names();
                (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }))
            })
            .collect();
        format!("{} selected", parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACE: EntityRef = EntityRef::new(EntityKind::Face, 1);
    const FACE2: EntityRef = EntityRef::new(EntityKind::Face, 2);
    const EDGE: EntityRef = EntityRef::new(EntityKind::Edge, 1);
    const BODY: EntityRef = EntityRef::new(EntityKind::Body, 7);

    #[test]
    fn filter_bits() {
        let mut f = SelectionFilter::of(&[EntityKind::Face, EntityKind::Edge]);
        assert!(f.allows(EntityKind::Face));
        assert!(!f.allows(EntityKind::Body));
        f.set(EntityKind::Body, true);
        f.set(EntityKind::Face, false);
        assert_eq!(
            f.kinds().collect::<Vec<_>>(),
            [EntityKind::Body, EntityKind::Edge]
        );
        assert_eq!(f.describe(), "bodies, edges");
        assert_eq!(SelectionFilter::ALL.describe(), "anything");
        assert_eq!(SelectionFilter::NONE.describe(), "nothing");
    }

    #[test]
    fn pick_modes() {
        let mut s = Selection::default();
        assert!(s.pick(FACE, PickMode::Replace));
        assert!(s.pick(EDGE, PickMode::Add));
        assert!(s.pick(EDGE, PickMode::Add));
        assert_eq!(s.selected(), [FACE, EDGE]);
        s.pick(FACE, PickMode::Toggle);
        assert_eq!(s.selected(), [EDGE]);
        s.pick(FACE2, PickMode::Replace);
        assert_eq!(s.selected(), [FACE2]);
        s.clear();
        assert!(s.is_empty());
    }

    #[test]
    fn command_filter_overrides_and_prunes() {
        let mut s = Selection::default();
        s.pick(FACE, PickMode::Add);
        s.pick(BODY, PickMode::Add);
        s.set_command_filter(Some(SelectionFilter::of(&[EntityKind::Face])));
        assert_eq!(s.selected(), [FACE]);
        assert!(!s.pick(BODY, PickMode::Add));
        s.set_hovered(Some(BODY));
        assert_eq!(s.hovered(), None);
        s.set_hovered(Some(FACE2));
        assert_eq!(s.hovered(), Some(FACE2));
        s.set_command_filter(None);
        assert!(s.pick(BODY, PickMode::Add));
    }

    #[test]
    fn revision_tracks_changes() {
        let mut s = Selection::default();
        let r0 = s.revision();
        s.clear();
        assert_eq!(
            s.revision(),
            r0,
            "clearing an empty selection is not a change"
        );
        s.pick(FACE, PickMode::Replace);
        assert!(s.revision() > r0);
    }

    #[test]
    fn summary_groups_by_kind() {
        let mut s = Selection::default();
        assert_eq!(s.summary(), "Nothing selected");
        s.pick(FACE, PickMode::Add);
        s.pick(FACE2, PickMode::Add);
        s.pick(EDGE, PickMode::Add);
        assert_eq!(s.summary(), "2 faces, 1 edge selected");
    }

    #[test]
    fn modifiers_map_to_modes() {
        assert_eq!(
            PickMode::from_modifiers(egui::Modifiers::NONE),
            PickMode::Replace
        );
        assert_eq!(
            PickMode::from_modifiers(egui::Modifiers::SHIFT),
            PickMode::Add
        );
        assert_eq!(
            PickMode::from_modifiers(egui::Modifiers::COMMAND),
            PickMode::Toggle
        );
    }
}
