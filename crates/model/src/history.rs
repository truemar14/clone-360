//! Undo/redo as a stack of reversible document changes.
//!
//! Every mutation of a [`Document`](crate::Document) is expressed as a primitive
//! `Change`. Applying a change returns its exact inverse, so the history stores inverses
//! rather than snapshots. Changes made inside a group (one user action such as "create an
//! extrude with its two parameters") undo and redo together.

use crate::component::{Component, ComponentError};
use crate::document::{DocumentData, DocumentSettings, FeatureNode, ModelError};
use crate::feature::Feature;
use crate::ids::{BodyId, ComponentId, FeatureId, ParamId};
use crate::params::Parameter;

/// A primitive, reversible edit of [`DocumentData`].
///
/// Feature insertions, removals and moves carry the marker position to set afterwards so
/// that their inverses restore the marker exactly.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Change {
    InsertFeature {
        index: usize,
        id: FeatureId,
        node: Box<FeatureNode>,
        marker: usize,
    },
    RemoveFeature {
        id: FeatureId,
        marker: usize,
    },
    ReplaceFeature {
        id: FeatureId,
        feature: Box<Feature>,
    },
    MoveFeature {
        id: FeatureId,
        to: usize,
        marker: usize,
    },
    SetSuppressed {
        id: FeatureId,
        suppressed: bool,
    },
    SetMarker(usize),
    InsertParameter(Box<Parameter>),
    RemoveParameter(ParamId),
    ReplaceParameters(Vec<Parameter>),
    InsertComponent(Box<Component>),
    RemoveComponent(ComponentId),
    ReplaceComponent(Box<Component>),
    SetBodyName {
        body: BodyId,
        name: Option<String>,
    },
    SetBodyComponent {
        body: BodyId,
        component: Option<ComponentId>,
    },
    SetBodyMaterial {
        body: BodyId,
        material: Option<String>,
    },
    SetSettings(DocumentSettings),
}

impl Change {
    /// Apply to `data` and return the change that undoes it. On error `data` is unchanged.
    pub(crate) fn apply(self, data: &mut DocumentData) -> Result<Change, ModelError> {
        Ok(match self {
            Change::InsertFeature {
                index,
                id,
                node,
                marker,
            } => {
                if data.features.contains_key(&id) {
                    return Err(ModelError::Invalid(format!("feature {id} already exists")));
                }
                if index > data.timeline.len() || marker > data.timeline.len() + 1 {
                    return Err(ModelError::Invalid("timeline index out of range".into()));
                }
                let old_marker = data.marker;
                data.timeline.insert(index, id);
                data.features.insert(id, *node);
                data.marker = marker;
                Change::RemoveFeature {
                    id,
                    marker: old_marker,
                }
            }
            Change::RemoveFeature { id, marker } => {
                let index = data.index_of(id).ok_or(ModelError::FeatureNotFound(id))?;
                if marker > data.timeline.len() - 1 {
                    return Err(ModelError::Invalid("marker out of range".into()));
                }
                let old_marker = data.marker;
                data.timeline.remove(index);
                let node = data.features.remove(&id).expect("timeline and map agree");
                data.marker = marker;
                Change::InsertFeature {
                    index,
                    id,
                    node: Box::new(node),
                    marker: old_marker,
                }
            }
            Change::ReplaceFeature { id, feature } => {
                let node = data
                    .features
                    .get_mut(&id)
                    .ok_or(ModelError::FeatureNotFound(id))?;
                let old = std::mem::replace(&mut node.feature, *feature);
                Change::ReplaceFeature {
                    id,
                    feature: Box::new(old),
                }
            }
            Change::MoveFeature { id, to, marker } => {
                let from = data.index_of(id).ok_or(ModelError::FeatureNotFound(id))?;
                if to >= data.timeline.len() || marker > data.timeline.len() {
                    return Err(ModelError::Invalid("timeline index out of range".into()));
                }
                let old_marker = data.marker;
                let moved = data.timeline.remove(from);
                data.timeline.insert(to, moved);
                data.marker = marker;
                Change::MoveFeature {
                    id,
                    to: from,
                    marker: old_marker,
                }
            }
            Change::SetSuppressed { id, suppressed } => {
                let node = data
                    .features
                    .get_mut(&id)
                    .ok_or(ModelError::FeatureNotFound(id))?;
                let old = std::mem::replace(&mut node.suppressed, suppressed);
                Change::SetSuppressed {
                    id,
                    suppressed: old,
                }
            }
            Change::SetMarker(marker) => {
                if marker > data.timeline.len() {
                    return Err(ModelError::Invalid("marker out of range".into()));
                }
                Change::SetMarker(std::mem::replace(&mut data.marker, marker))
            }
            Change::InsertParameter(param) => {
                let id = param.id;
                data.parameters.insert(*param)?;
                Change::RemoveParameter(id)
            }
            Change::RemoveParameter(id) => {
                let old = data.parameters.remove(id)?;
                Change::InsertParameter(Box::new(old))
            }
            Change::ReplaceParameters(params) => {
                Change::ReplaceParameters(data.parameters.replace_all(params)?)
            }
            Change::InsertComponent(component) => {
                let id = component.id;
                if data.components.contains(id) {
                    return Err(ModelError::Invalid(format!(
                        "component {id} already exists"
                    )));
                }
                data.components.insert_component(*component);
                Change::RemoveComponent(id)
            }
            Change::RemoveComponent(id) => {
                if data.features.values().any(|n| n.feature.component == id) {
                    return Err(ComponentError::InUse(id).into());
                }
                let old = data.components.remove_component(id)?;
                Change::InsertComponent(Box::new(old))
            }
            Change::ReplaceComponent(component) => {
                let old = data.components.replace_component(*component)?;
                Change::ReplaceComponent(Box::new(old))
            }
            Change::SetBodyName { body, name } => {
                let old = match name {
                    Some(n) => data.body_names.insert(body, n),
                    None => data.body_names.remove(&body),
                };
                Change::SetBodyName { body, name: old }
            }
            Change::SetBodyMaterial { body, material } => {
                let old = match material {
                    Some(m) => data.body_materials.insert(body, m),
                    None => data.body_materials.remove(&body),
                };
                Change::SetBodyMaterial {
                    body,
                    material: old,
                }
            }
            Change::SetBodyComponent { body, component } => {
                if let Some(c) = component
                    && !data.components.contains(c)
                {
                    return Err(ComponentError::NotFound(c).into());
                }
                let old = match component {
                    Some(c) => data.body_components.insert(body, c),
                    None => data.body_components.remove(&body),
                };
                Change::SetBodyComponent {
                    body,
                    component: old,
                }
            }
            Change::SetSettings(settings) => {
                Change::SetSettings(std::mem::replace(&mut data.settings, settings))
            }
        })
    }
}

/// One undoable step: the inverses of the changes it made, in the order they were made.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Entry {
    pub(crate) label: String,
    pub(crate) inverses: Vec<Change>,
}

impl Entry {
    /// Undo (or redo) this entry: apply the inverses newest first. Returns the entry that
    /// reverses it again. If a change fails half way, the ones already applied are rolled
    /// back so `data` is left as it was.
    pub(crate) fn revert(self, data: &mut DocumentData) -> Result<Entry, ModelError> {
        let mut produced = Vec::with_capacity(self.inverses.len());
        for change in self.inverses.into_iter().rev() {
            match change.apply(data) {
                Ok(inverse) => produced.push(inverse),
                Err(e) => {
                    for undo in produced.into_iter().rev() {
                        // Inverses of changes that just succeeded cannot fail.
                        let _ = undo.apply(data);
                    }
                    return Err(e);
                }
            }
        }
        Ok(Entry {
            label: self.label,
            inverses: produced,
        })
    }
}

/// Undo and redo stacks plus the currently open group.
#[derive(Debug, Default)]
pub struct UndoStack {
    pub(crate) undo: Vec<Entry>,
    pub(crate) redo: Vec<Entry>,
    /// Open groups, outermost first. Changes go into the innermost; closing a nested group
    /// merges it into its parent.
    pub(crate) open: Vec<Entry>,
}

impl UndoStack {
    /// Record the inverse of a change that was just applied.
    pub(crate) fn record(&mut self, label: &str, inverse: Change) {
        match self.open.last_mut() {
            Some(group) => group.inverses.push(inverse),
            None => {
                self.undo.push(Entry {
                    label: label.to_string(),
                    inverses: vec![inverse],
                });
                self.redo.clear();
            }
        }
    }

    pub(crate) fn begin(&mut self, label: &str) {
        self.open.push(Entry {
            label: label.to_string(),
            inverses: Vec::new(),
        });
    }

    /// Close the innermost group. Returns false if none was open.
    pub(crate) fn end(&mut self) -> bool {
        let Some(group) = self.open.pop() else {
            return false;
        };
        match self.open.last_mut() {
            Some(parent) => parent.inverses.extend(group.inverses),
            None if !group.inverses.is_empty() => {
                self.undo.push(group);
                self.redo.clear();
            }
            None => {}
        }
        true
    }

    /// Label of the step [`Document::undo`](crate::Document::undo) would revert.
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|e| e.label.as_str())
    }

    /// Label of the step [`Document::redo`](crate::Document::redo) would reapply.
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|e| e.label.as_str())
    }

    /// Number of undoable steps.
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Number of redoable steps.
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Whether a group is open.
    pub fn in_group(&self) -> bool {
        !self.open.is_empty()
    }
}
