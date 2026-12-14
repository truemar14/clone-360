//! The design document and every edit that can be made to it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::component::{Component, ComponentError, ComponentTree, Occurrence, Placement};
use crate::expr::EvalSettings;
use crate::feature::{BodyOperation, Feature, FeatureKind};
use crate::history::{Change, Entry, UndoStack};
use crate::ids::{BodyId, ComponentId, FeatureId, IdAllocator, OccurrenceId, ParamId};
use crate::params::{ParamError, ParamKind, Parameter, ParameterTable};
use crate::units::{Dimension, Unit};

/// Errors from editing a document.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ModelError {
    /// A parameter edit failed.
    #[error(transparent)]
    Param(#[from] ParamError),
    /// A component edit failed.
    #[error(transparent)]
    Component(#[from] ComponentError),
    /// No such feature.
    #[error("feature {0} does not exist")]
    FeatureNotFound(FeatureId),
    /// A feature references something it may not use.
    #[error("{feature} cannot use {dependency}: {reason}")]
    BadDependency {
        /// The feature being added or edited.
        feature: String,
        /// The offending dependency.
        dependency: FeatureId,
        /// Why it is not allowed.
        reason: &'static str,
    },
    /// A reorder would put a feature before something it depends on.
    #[error("cannot move {feature}: {reason}")]
    Reorder {
        /// The feature being moved.
        feature: String,
        /// What it would break.
        reason: String,
    },
    /// A parameter of the wrong dimension was plugged into a feature input.
    #[error("parameter `{param}` is a {found} but this input needs a {expected}")]
    WrongDimension {
        /// Parameter name.
        param: String,
        /// What the input needs.
        expected: Dimension,
        /// What the parameter is.
        found: Dimension,
    },
    /// Another feature already has this name.
    #[error("a feature named `{0}` already exists")]
    NameTaken(String),
    /// Undo or redo was requested while a group is still open.
    #[error("cannot undo or redo while an edit group is open")]
    GroupOpen,
    /// Any other invalid edit.
    #[error("{0}")]
    Invalid(String),
}

/// Document-wide settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentSettings {
    /// Unit for unitless numbers in length inputs and for display.
    pub length_unit: Unit,
}

impl Default for DocumentSettings {
    fn default() -> Self {
        Self {
            length_unit: Unit::Millimeter,
        }
    }
}

impl DocumentSettings {
    /// Settings for expression evaluation.
    pub fn eval_settings(&self) -> EvalSettings {
        EvalSettings {
            length_unit: self.length_unit,
            angle_unit: Unit::Degree,
        }
    }
}

/// A feature and its timeline flags.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeatureNode {
    /// The definition.
    pub feature: Feature,
    /// Suppressed features are skipped by regeneration.
    #[serde(default)]
    pub suppressed: bool,
}

/// Everything a document saves: the source of truth from which all geometry is rebuilt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentData {
    /// Document-wide settings.
    pub settings: DocumentSettings,
    /// The component tree.
    pub components: ComponentTree,
    /// User and model parameters.
    pub parameters: ParameterTable,
    /// Feature definitions by id.
    pub features: BTreeMap<FeatureId, FeatureNode>,
    /// Feature order.
    pub timeline: Vec<FeatureId>,
    /// Number of features before the timeline marker; features at or after it are rolled
    /// back (not computed).
    pub marker: usize,
    /// User-assigned body names. Saved as a list of `{body, name}` pairs because JSON
    /// object keys must be strings and [`BodyId`] is a struct.
    #[serde(default, with = "body_name_pairs")]
    pub body_names: BTreeMap<BodyId, String>,
    /// Bodies moved out of the component of the feature that made them (New Component
    /// from bodies, Create Components from Bodies), as `{body, component}` pairs.
    #[serde(default, with = "body_component_pairs")]
    pub body_components: BTreeMap<BodyId, ComponentId>,
    /// Physical materials assigned to single bodies (overriding their component's), as
    /// `{body, name}` pairs.
    #[serde(
        default,
        with = "body_name_pairs",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub body_materials: BTreeMap<BodyId, String>,
    /// The component new features go into (Fusion's activated component); `None` or a
    /// component that no longer exists means the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_component: Option<ComponentId>,
    /// Id allocator, saved so ids stay unique after reload.
    pub ids: IdAllocator,
}

mod body_name_pairs {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::ids::BodyId;

    #[derive(Serialize, Deserialize)]
    struct Pair<N> {
        body: BodyId,
        name: N,
    }

    pub(super) fn serialize<S: Serializer>(
        names: &BTreeMap<BodyId, String>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(names.iter().map(|(&body, name)| Pair { body, name }))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<BodyId, String>, D::Error> {
        let pairs = Vec::<Pair<String>>::deserialize(deserializer)?;
        Ok(pairs.into_iter().map(|p| (p.body, p.name)).collect())
    }
}

mod body_component_pairs {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::ids::{BodyId, ComponentId};

    #[derive(Serialize, Deserialize)]
    struct Pair {
        body: BodyId,
        component: ComponentId,
    }

    pub(super) fn serialize<S: Serializer>(
        map: &BTreeMap<BodyId, ComponentId>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            map.iter()
                .map(|(&body, &component)| Pair { body, component }),
        )
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<BodyId, ComponentId>, D::Error> {
        let pairs = Vec::<Pair>::deserialize(deserializer)?;
        Ok(pairs.into_iter().map(|p| (p.body, p.component)).collect())
    }
}

impl DocumentData {
    fn new() -> Self {
        let mut ids = IdAllocator::default();
        let root = ids.component();
        Self {
            settings: DocumentSettings::default(),
            components: ComponentTree::new(root, "Root"),
            parameters: ParameterTable::default(),
            features: BTreeMap::new(),
            timeline: Vec::new(),
            marker: 0,
            body_names: BTreeMap::new(),
            body_components: BTreeMap::new(),
            body_materials: BTreeMap::new(),
            active_component: None,
            ids,
        }
    }

    /// Position of a feature in the timeline.
    pub fn index_of(&self, id: FeatureId) -> Option<usize> {
        self.timeline.iter().position(|&f| f == id)
    }
}

/// A parametric design: component tree, parameters and feature timeline, with undo/redo
/// and cached regeneration results.
#[derive(Debug)]
pub struct Document {
    pub(crate) data: DocumentData,
    pub(crate) history: UndoStack,
    /// Bumped on every change to `data`, so views know when to regenerate.
    revision: u64,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    /// An empty design with a root component.
    pub fn new() -> Self {
        Self::from_data(DocumentData::new())
    }

    /// Wrap loaded data. History starts empty; nothing is computed until
    /// regeneration.
    pub fn from_data(mut data: DocumentData) -> Self {
        let settings = data.settings.eval_settings();
        data.parameters.evaluate(&settings);
        Self {
            data,
            history: UndoStack::default(),
            revision: 0,
        }
    }

    /// A counter that changes whenever the saved state changes (edits, undo, redo).
    /// Views compare it with the value they last saw to decide whether to regenerate.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The saved state.
    pub fn data(&self) -> &DocumentData {
        &self.data
    }

    /// The undo history.
    pub fn history(&self) -> &UndoStack {
        &self.history
    }

    /// Document settings.
    pub fn settings(&self) -> &DocumentSettings {
        &self.data.settings
    }

    /// The component tree.
    pub fn components(&self) -> &ComponentTree {
        &self.data.components
    }

    /// The root component.
    pub fn root_component(&self) -> ComponentId {
        self.data.components.root()
    }

    /// Parameters, with values from the last evaluation.
    pub fn parameters(&self) -> &ParameterTable {
        &self.data.parameters
    }

    /// The value of a parameter in internal units (mm, rad).
    pub fn parameter_value(&self, id: ParamId) -> Result<f64, ParamError> {
        self.data.parameters.value(id)
    }

    /// Feature ids in timeline order.
    pub fn timeline(&self) -> &[FeatureId] {
        &self.data.timeline
    }

    /// A feature and its flags.
    pub fn feature(&self, id: FeatureId) -> Option<&FeatureNode> {
        self.data.features.get(&id)
    }

    /// Find a feature by name.
    pub fn feature_by_name(&self, name: &str) -> Option<FeatureId> {
        self.data
            .features
            .iter()
            .find(|(_, n)| n.feature.name == name)
            .map(|(&id, _)| id)
    }

    /// Position of a feature in the timeline.
    pub fn index_of(&self, id: FeatureId) -> Option<usize> {
        self.data.index_of(id)
    }

    /// Number of features before the marker.
    pub fn marker(&self) -> usize {
        self.data.marker
    }

    /// Display name of a body.
    pub fn body_name(&self, body: BodyId) -> String {
        self.data
            .body_names
            .get(&body)
            .cloned()
            .or_else(|| self.imported_body_name(body))
            .unwrap_or_else(|| format!("Body {body}"))
    }

    /// The name an imported file gave a body (a STEP product or solid name), if any.
    pub fn imported_body_name(&self, body: BodyId) -> Option<String> {
        let crate::feature::FeatureKind::Import(import) = &self.feature(body.feature)?.feature.kind
        else {
            return None;
        };
        match &import.payload {
            crate::import::ImportPayload::Step(step) => step
                .bodies()
                .ok()?
                .bodies
                .get(body.index as usize)
                .map(|(name, _)| name.clone())
                .filter(|n| !n.trim().is_empty()),
            crate::import::ImportPayload::Mesh(_) => None,
        }
    }

    /// Features that consume `id`'s output and would break without it.
    pub fn dependents(&self, id: FeatureId) -> Vec<FeatureId> {
        self.data
            .timeline
            .iter()
            .copied()
            .filter(|&f| self.data.features[&f].feature.dependencies().contains(&id))
            .collect()
    }

    // -----------------------------------------------------------------------------------
    // Change plumbing

    fn apply(&mut self, label: &str, change: Change) -> Result<(), ModelError> {
        let inverse = change.apply(&mut self.data)?;
        self.revision += 1;
        self.history.record(label, inverse);
        self.reevaluate_parameters();
        Ok(())
    }

    fn reevaluate_parameters(&mut self) {
        let settings = self.data.settings.eval_settings();
        self.data.parameters.evaluate(&settings);
    }

    /// Start a group: every edit until the matching [`end_group`](Self::end_group) undoes
    /// and redoes as one step. Groups nest.
    pub fn begin_group(&mut self, label: &str) {
        self.history.begin(label);
    }

    /// Close the innermost group. Returns false if none was open.
    pub fn end_group(&mut self) -> bool {
        self.history.end()
    }

    /// Close the innermost group and revert every edit made in it, as if it never
    /// happened (a cancelled command with a live preview). Returns false if none was open.
    pub fn abort_group(&mut self) -> bool {
        let Some(group) = self.history.open.pop() else {
            return false;
        };
        // Reverting edits that just succeeded cannot fail.
        let _ = group.revert(&mut self.data);
        self.revision += 1;
        self.reevaluate_parameters();
        true
    }

    /// Run `f` as one undoable step. If it fails, every edit it made is rolled back and
    /// the error is returned.
    pub fn transaction<T>(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut Self) -> Result<T, ModelError>,
    ) -> Result<T, ModelError> {
        self.history.begin(label);
        match f(self) {
            Ok(v) => {
                self.history.end();
                Ok(v)
            }
            Err(e) => {
                let group = self.history.open.pop().expect("group opened above");
                // Rolling back changes that just succeeded cannot fail.
                let _ = group.revert(&mut self.data);
                self.revision += 1;
                self.reevaluate_parameters();
                Err(e)
            }
        }
    }

    /// Undo the last step. Returns false if there was nothing to undo.
    pub fn undo(&mut self) -> Result<bool, ModelError> {
        self.step(true)
    }

    /// Redo the last undone step. Returns false if there was nothing to redo.
    pub fn redo(&mut self) -> Result<bool, ModelError> {
        self.step(false)
    }

    fn step(&mut self, undo: bool) -> Result<bool, ModelError> {
        if self.history.in_group() {
            return Err(ModelError::GroupOpen);
        }
        let (from, to): (&mut Vec<Entry>, _) = if undo {
            (&mut self.history.undo, &mut self.history.redo)
        } else {
            (&mut self.history.redo, &mut self.history.undo)
        };
        let Some(entry) = from.pop() else {
            return Ok(false);
        };
        match entry.clone().revert(&mut self.data) {
            Ok(reversed) => {
                to.push(reversed);
                self.revision += 1;
                self.reevaluate_parameters();
                Ok(true)
            }
            Err(e) => {
                from.push(entry);
                Err(e)
            }
        }
    }

    // -----------------------------------------------------------------------------------
    // Settings

    /// Change the default length unit.
    pub fn set_length_unit(&mut self, unit: Unit) -> Result<(), ModelError> {
        if unit.dimension() != Dimension::LENGTH {
            return Err(ModelError::Invalid(format!(
                "{unit:?} is not a length unit"
            )));
        }
        let settings = DocumentSettings { length_unit: unit };
        self.apply("Change units", Change::SetSettings(settings))
    }

    // -----------------------------------------------------------------------------------
    // Parameters

    /// Create a user parameter.
    pub fn add_user_parameter(
        &mut self,
        name: &str,
        expression: &str,
        unit: Unit,
        comment: &str,
    ) -> Result<ParamId, ModelError> {
        let id = self.data.ids.param();
        let param = Parameter {
            id,
            name: name.to_string(),
            expression: expression.to_string(),
            unit,
            comment: comment.to_string(),
            kind: ParamKind::User,
            favorite: false,
        };
        self.apply("Add parameter", Change::InsertParameter(Box::new(param)))?;
        Ok(id)
    }

    /// Create an auto-named model parameter (`d1`, `d2`, ...) for a feature input. It is
    /// owned by the first feature added that uses it and deleted with that feature.
    pub fn model_parameter(&mut self, expression: &str, unit: Unit) -> Result<ParamId, ModelError> {
        let id = self.data.ids.param();
        let name = self.data.parameters.next_model_name();
        let param = Parameter {
            id,
            name,
            expression: expression.to_string(),
            unit,
            comment: String::new(),
            kind: ParamKind::Model { owner: None },
            favorite: false,
        };
        self.apply("Add parameter", Change::InsertParameter(Box::new(param)))?;
        Ok(id)
    }

    /// Evaluate a tool input expression without creating a parameter: a length in the
    /// document's length unit (bare numbers), an angle in degrees, or a count, returned in
    /// internal units (mm, radians).
    pub fn evaluate(&self, expression: &str, unit: Unit) -> Result<f64, ModelError> {
        let unit = if unit.dimension() == crate::units::Dimension::LENGTH {
            self.data.settings.length_unit
        } else {
            unit
        };
        self.data
            .parameters
            .evaluate_expression(expression, unit, &self.data.settings.eval_settings())
            .map_err(|error| {
                ModelError::Param(ParamError::Expression {
                    name: expression.trim().to_string(),
                    error,
                })
            })
    }

    /// A model parameter in the document's length unit.
    pub fn length(&mut self, expression: &str) -> Result<ParamId, ModelError> {
        let unit = self.data.settings.length_unit;
        self.model_parameter(expression, unit)
    }

    /// A model parameter in degrees.
    pub fn angle(&mut self, expression: &str) -> Result<ParamId, ModelError> {
        self.model_parameter(expression, Unit::Degree)
    }

    /// A unitless model parameter (instance counts).
    pub fn count(&mut self, expression: &str) -> Result<ParamId, ModelError> {
        self.model_parameter(expression, Unit::Unitless)
    }

    fn param(&self, id: ParamId) -> Result<&Parameter, ModelError> {
        Ok(self
            .data
            .parameters
            .get(id)
            .ok_or(ParamError::NotFound(id))?)
    }

    /// Change a parameter's expression.
    pub fn set_parameter_expression(
        &mut self,
        id: ParamId,
        expression: &str,
    ) -> Result<(), ModelError> {
        let mut param = self.param(id)?.clone();
        param.expression = expression.to_string();
        self.apply("Edit parameter", Change::ReplaceParameters(vec![param]))
    }

    /// Change a parameter's comment.
    pub fn set_parameter_comment(&mut self, id: ParamId, comment: &str) -> Result<(), ModelError> {
        let mut param = self.param(id)?.clone();
        param.comment = comment.to_string();
        self.apply("Edit parameter", Change::ReplaceParameters(vec![param]))
    }

    /// Star or unstar a parameter in the favourites list.
    pub fn set_parameter_favorite(
        &mut self,
        id: ParamId,
        favorite: bool,
    ) -> Result<(), ModelError> {
        let mut param = self.param(id)?.clone();
        if param.favorite == favorite {
            return Ok(());
        }
        param.favorite = favorite;
        self.apply("Favorite parameter", Change::ReplaceParameters(vec![param]))
    }

    /// Rename a parameter, rewriting every expression that references it.
    pub fn rename_parameter(&mut self, id: ParamId, name: &str) -> Result<(), ModelError> {
        let plan = self.data.parameters.rename_plan(id, name)?;
        self.apply("Rename parameter", Change::ReplaceParameters(plan))
    }

    /// Delete a user parameter that nothing references.
    pub fn delete_parameter(&mut self, id: ParamId) -> Result<(), ModelError> {
        let param = self.param(id)?;
        if let Some(user) = self
            .data
            .features
            .values()
            .find(|n| n.feature.parameters().contains(&id))
        {
            return Err(ParamError::InUse {
                name: param.name.clone(),
                used_by: vec![user.feature.name.clone()],
            }
            .into());
        }
        self.apply("Delete parameter", Change::RemoveParameter(id))
    }

    // -----------------------------------------------------------------------------------
    // Components

    /// Create a new component and place one occurrence of it inside `parent`.
    pub fn add_component(
        &mut self,
        parent: ComponentId,
        name: &str,
    ) -> Result<(ComponentId, OccurrenceId), ModelError> {
        let mut parent_def = self
            .data
            .components
            .get(parent)
            .ok_or(ComponentError::NotFound(parent))?
            .clone();
        let id = self.data.ids.component();
        let occ = self.data.ids.occurrence();
        parent_def.occurrences.push(Occurrence {
            id: occ,
            component: id,
            placement: Placement::IDENTITY,
            grounded: false,
            visible: true,
        });
        self.transaction("New component", |doc| {
            doc.apply(
                "New component",
                Change::InsertComponent(Box::new(Component {
                    id,
                    name: name.to_string(),
                    part_number: String::new(),
                    material: None,
                    link: None,
                    occurrences: Vec::new(),
                })),
            )?;
            doc.apply(
                "New component",
                Change::ReplaceComponent(Box::new(parent_def)),
            )?;
            Ok((id, occ))
        })
    }

    /// The component new features go into: the activated component, or the root.
    pub fn active_component(&self) -> ComponentId {
        self.data
            .active_component
            .filter(|c| self.data.components.contains(*c))
            .unwrap_or_else(|| self.data.components.root())
    }

    /// Activate a component, as Fusion's browser radio button does. Activation is saved
    /// with the design but is not an undoable edit, and does not change the revision.
    pub fn set_active_component(&mut self, id: ComponentId) -> Result<(), ModelError> {
        if !self.data.components.contains(id) {
            return Err(ComponentError::NotFound(id).into());
        }
        self.data.active_component = (id != self.data.components.root()).then_some(id);
        Ok(())
    }

    /// The component a body belongs to: the one it was moved to, or its feature's.
    pub fn body_component(&self, body: BodyId) -> Option<ComponentId> {
        self.data
            .body_components
            .get(&body)
            .copied()
            .filter(|c| self.data.components.contains(*c))
            .or_else(|| self.feature(body.feature).map(|n| n.feature.component))
    }

    /// Place another occurrence of an existing component inside `parent` (Copy and
    /// Paste, Insert of a component already in the design).
    pub fn add_occurrence(
        &mut self,
        parent: ComponentId,
        component: ComponentId,
        placement: Placement,
    ) -> Result<OccurrenceId, ModelError> {
        if component == self.data.components.root() {
            return Err(ComponentError::Root.into());
        }
        if !self.data.components.contains(component) {
            return Err(ComponentError::NotFound(component).into());
        }
        let mut parent_def = self
            .data
            .components
            .get(parent)
            .ok_or(ComponentError::NotFound(parent))?
            .clone();
        let occ = self.data.ids.occurrence();
        parent_def.occurrences.push(Occurrence {
            id: occ,
            component,
            placement,
            grounded: false,
            visible: true,
        });
        self.apply(
            "Paste component",
            Change::ReplaceComponent(Box::new(parent_def)),
        )?;
        Ok(occ)
    }

    /// Create a component inside `parent` and move `bodies` into it. The new occurrence
    /// sits where the bodies' current component sits, so nothing moves on screen.
    pub fn new_component_from_bodies(
        &mut self,
        parent: ComponentId,
        name: &str,
        bodies: &[BodyId],
        placement: Placement,
    ) -> Result<(ComponentId, OccurrenceId), ModelError> {
        self.transaction("New component", |doc| {
            let (id, occ) = doc.add_component(parent, name)?;
            if placement != Placement::IDENTITY {
                doc.set_occurrence_placement(occ, placement)?;
            }
            for &body in bodies {
                doc.apply(
                    "New component",
                    Change::SetBodyComponent {
                        body,
                        component: Some(id),
                    },
                )?;
            }
            Ok((id, occ))
        })
    }

    /// Move a body into another component (or, with `None`, back to its feature's).
    pub fn set_body_component(
        &mut self,
        body: BodyId,
        component: Option<ComponentId>,
    ) -> Result<(), ModelError> {
        self.apply("Move body", Change::SetBodyComponent { body, component })
    }

    /// Ground or unground an occurrence: a grounded occurrence never moves with joints
    /// or drags.
    pub fn set_occurrence_grounded(
        &mut self,
        occ: OccurrenceId,
        grounded: bool,
    ) -> Result<(), ModelError> {
        self.edit_occurrence(occ, if grounded { "Ground" } else { "Unground" }, |o| {
            o.grounded = grounded;
        })
    }

    /// Show or hide an occurrence.
    pub fn set_occurrence_visible(
        &mut self,
        occ: OccurrenceId,
        visible: bool,
    ) -> Result<(), ModelError> {
        self.edit_occurrence(occ, "Show/hide component", |o| o.visible = visible)
    }

    /// The occurrence with id `occ`.
    pub fn occurrence(&self, occ: OccurrenceId) -> Option<&Occurrence> {
        let (parent, i) = self.data.components.find_occurrence(occ)?;
        self.data.components.get(parent)?.occurrences.get(i)
    }

    fn edit_occurrence(
        &mut self,
        occ: OccurrenceId,
        label: &str,
        f: impl FnOnce(&mut Occurrence),
    ) -> Result<(), ModelError> {
        let (parent, index) = self
            .data
            .components
            .find_occurrence(occ)
            .ok_or(ComponentError::OccurrenceNotFound(occ))?;
        let mut def = self
            .data
            .components
            .get(parent)
            .expect("found above")
            .clone();
        f(&mut def.occurrences[index]);
        self.apply(label, Change::ReplaceComponent(Box::new(def)))
    }

    /// Rename a component.
    pub fn rename_component(&mut self, id: ComponentId, name: &str) -> Result<(), ModelError> {
        let mut def = self
            .data
            .components
            .get(id)
            .ok_or(ComponentError::NotFound(id))?
            .clone();
        def.name = name.to_string();
        self.apply("Rename component", Change::ReplaceComponent(Box::new(def)))
    }

    /// Set a component's physical material (`None` goes back to the default).
    pub fn set_component_material(
        &mut self,
        id: ComponentId,
        material: Option<&str>,
    ) -> Result<(), ModelError> {
        let mut def = self
            .data
            .components
            .get(id)
            .ok_or(ComponentError::NotFound(id))?
            .clone();
        def.material = material.map(str::to_string);
        self.apply("Physical material", Change::ReplaceComponent(Box::new(def)))
    }

    /// Mark a component as linked to another design (or unlink it).
    pub fn set_component_link(
        &mut self,
        id: ComponentId,
        link: Option<crate::component::DesignLink>,
    ) -> Result<(), ModelError> {
        let mut def = self
            .data
            .components
            .get(id)
            .ok_or(ComponentError::NotFound(id))?
            .clone();
        def.link = link;
        self.apply("Link design", Change::ReplaceComponent(Box::new(def)))
    }

    /// Set a component's part number (shown in the bill of materials).
    pub fn set_part_number(
        &mut self,
        id: ComponentId,
        part_number: &str,
    ) -> Result<(), ModelError> {
        let mut def = self
            .data
            .components
            .get(id)
            .ok_or(ComponentError::NotFound(id))?
            .clone();
        def.part_number = part_number.to_string();
        self.apply("Part number", Change::ReplaceComponent(Box::new(def)))
    }

    /// Move an occurrence.
    pub fn set_occurrence_placement(
        &mut self,
        occ: OccurrenceId,
        placement: Placement,
    ) -> Result<(), ModelError> {
        let (parent, index) = self
            .data
            .components
            .find_occurrence(occ)
            .ok_or(ComponentError::OccurrenceNotFound(occ))?;
        let mut def = self
            .data
            .components
            .get(parent)
            .expect("found above")
            .clone();
        def.occurrences[index].placement = placement;
        self.apply("Move component", Change::ReplaceComponent(Box::new(def)))
    }

    /// Move several occurrences at once (one undo step), for example to where the joint
    /// solver put them. Each placement is relative to the occurrence's parent.
    pub fn set_occurrence_placements(
        &mut self,
        label: &str,
        placements: &BTreeMap<OccurrenceId, c360_core_math::Rigid3>,
    ) -> Result<(), ModelError> {
        if placements.is_empty() {
            return Ok(());
        }
        self.transaction(label, |doc| {
            for (occ, p) in placements {
                doc.set_occurrence_placement(*occ, Placement::from_isometry(p))?;
            }
            Ok(())
        })
    }

    /// Remove an occurrence. If it was the component's last occurrence and no feature
    /// belongs to the component, the component definition is removed too.
    pub fn delete_occurrence(&mut self, occ: OccurrenceId) -> Result<(), ModelError> {
        let (parent, index) = self
            .data
            .components
            .find_occurrence(occ)
            .ok_or(ComponentError::OccurrenceNotFound(occ))?;
        let mut def = self
            .data
            .components
            .get(parent)
            .expect("found above")
            .clone();
        let removed = def.occurrences.remove(index);
        self.transaction("Delete component", |doc| {
            doc.apply("Delete component", Change::ReplaceComponent(Box::new(def)))?;
            let still_placed = doc.data.components.iter().any(|c| {
                c.occurrences
                    .iter()
                    .any(|o| o.component == removed.component)
            });
            let has_features = doc
                .data
                .features
                .values()
                .any(|n| n.feature.component == removed.component)
                || doc
                    .data
                    .body_components
                    .values()
                    .any(|c| *c == removed.component);
            if !still_placed && !has_features {
                doc.apply(
                    "Delete component",
                    Change::RemoveComponent(removed.component),
                )?;
            }
            Ok(())
        })
    }

    // -----------------------------------------------------------------------------------
    // Bodies

    /// Rename a body (`None` restores the default name).
    pub fn rename_body(&mut self, body: BodyId, name: Option<&str>) -> Result<(), ModelError> {
        self.apply(
            "Rename body",
            Change::SetBodyName {
                body,
                name: name.map(str::to_string),
            },
        )
    }

    /// Give one body its own physical material (`None`: use its component's).
    pub fn set_body_material(
        &mut self,
        body: BodyId,
        material: Option<&str>,
    ) -> Result<(), ModelError> {
        self.apply(
            "Physical material",
            Change::SetBodyMaterial {
                body,
                material: material.map(str::to_string),
            },
        )
    }

    // -----------------------------------------------------------------------------------
    // Features

    fn unique_feature_name(&self, base: &str) -> String {
        (1..)
            .map(|n| format!("{base}{n}"))
            .find(|n| self.feature_by_name(n).is_none())
            .expect("unbounded")
    }

    /// Check that `feature`, placed at timeline `index`, only uses existing parameters of
    /// the right dimension and features that come before `index`.
    fn validate_feature(
        &self,
        feature: &Feature,
        index: usize,
        timeline: &[FeatureId],
        id: Option<FeatureId>,
    ) -> Result<(), ModelError> {
        if !self.data.components.contains(feature.component) {
            return Err(ComponentError::NotFound(feature.component).into());
        }
        for slot in feature.parameter_slots() {
            let param = self.param(slot.param)?;
            let found = param.unit.dimension();
            if found != slot.dimension {
                return Err(ModelError::WrongDimension {
                    param: param.name.clone(),
                    expected: slot.dimension,
                    found,
                });
            }
        }
        for dep in feature.dependencies() {
            let reason = if Some(dep) == id {
                "a feature cannot reference itself"
            } else {
                match timeline.iter().position(|&f| f == dep) {
                    None => "it does not exist",
                    Some(i) if i >= index => "it comes later in the timeline",
                    Some(_) => continue,
                }
            };
            return Err(ModelError::BadDependency {
                feature: feature.name.clone(),
                dependency: dep,
                reason,
            });
        }
        if let FeatureKind::Combine(c) = &feature.kind
            && c.operation == BodyOperation::NewBody
        {
            return Err(ModelError::Invalid(
                "combine needs join, cut or intersect".into(),
            ));
        }
        Ok(())
    }

    /// Mark unowned model parameters used by `feature` as owned by `id`.
    fn claim_parameters(&mut self, id: FeatureId, feature: &Feature) -> Result<(), ModelError> {
        let claimed: Vec<Parameter> = feature
            .parameters()
            .into_iter()
            .filter_map(|p| self.data.parameters.get(p))
            .filter(|p| p.kind == ParamKind::Model { owner: None })
            .map(|p| Parameter {
                kind: ParamKind::Model { owner: Some(id) },
                ..p.clone()
            })
            .collect();
        if claimed.is_empty() {
            return Ok(());
        }
        self.apply("Add feature", Change::ReplaceParameters(claimed))
    }

    /// Add a feature at the timeline marker (the end, unless rolled back) and move the
    /// marker past it. An empty name gets a default such as `Extrude3`.
    pub fn add_feature(&mut self, feature: Feature) -> Result<FeatureId, ModelError> {
        self.insert_feature(self.data.marker, feature)
    }

    /// Insert a feature at a timeline position.
    pub fn insert_feature(
        &mut self,
        index: usize,
        mut feature: Feature,
    ) -> Result<FeatureId, ModelError> {
        if index > self.data.timeline.len() {
            return Err(ModelError::Invalid("timeline index out of range".into()));
        }
        if feature.name.is_empty() {
            feature.name = self.unique_feature_name(feature.kind.type_name());
        } else if self.feature_by_name(&feature.name).is_some() {
            return Err(ModelError::NameTaken(feature.name));
        }
        self.validate_feature(&feature, index, &self.data.timeline, None)?;
        let id = self.data.ids.feature();
        let marker = if index <= self.data.marker {
            self.data.marker + 1
        } else {
            self.data.marker
        };
        let label = format!("Add {}", feature.name);
        self.transaction(&label, |doc| {
            doc.claim_parameters(id, &feature)?;
            doc.apply(
                &label,
                Change::InsertFeature {
                    index,
                    id,
                    node: Box::new(FeatureNode {
                        feature,
                        suppressed: false,
                    }),
                    marker,
                },
            )?;
            Ok(id)
        })
    }

    /// Replace a feature's definition (edit feature). Its new inputs may only reference
    /// features before it.
    pub fn update_feature(&mut self, id: FeatureId, feature: Feature) -> Result<(), ModelError> {
        let index = self.index_of(id).ok_or(ModelError::FeatureNotFound(id))?;
        if feature.name.is_empty() {
            return Err(ModelError::Invalid("a feature needs a name".into()));
        }
        let current = &self.data.features[&id].feature;
        if feature.name != current.name
            && self
                .feature_by_name(&feature.name)
                .is_some_and(|other| other != id)
        {
            return Err(ModelError::NameTaken(feature.name));
        }
        self.validate_feature(&feature, index, &self.data.timeline, Some(id))?;
        let label = format!("Edit {}", feature.name);
        self.transaction(&label, |doc| {
            doc.claim_parameters(id, &feature)?;
            doc.apply(
                &label,
                Change::ReplaceFeature {
                    id,
                    feature: Box::new(feature),
                },
            )
        })
    }

    /// Rename a feature.
    pub fn rename_feature(&mut self, id: FeatureId, name: &str) -> Result<(), ModelError> {
        let mut feature = self
            .feature(id)
            .ok_or(ModelError::FeatureNotFound(id))?
            .feature
            .clone();
        feature.name = name.to_string();
        self.update_feature(id, feature)
    }

    /// Delete a feature and the model parameters it owns. Features that used its output
    /// stay in the timeline and report an error on the next regeneration. An owned
    /// parameter that another feature also uses passes to that feature; one that only
    /// other parameters reference becomes a user parameter.
    pub fn delete_feature(&mut self, id: FeatureId) -> Result<(), ModelError> {
        let index = self.index_of(id).ok_or(ModelError::FeatureNotFound(id))?;
        let name = self.data.features[&id].feature.name.clone();
        let owned: Vec<Parameter> = self
            .data
            .parameters
            .iter()
            .filter(|p| p.kind == ParamKind::Model { owner: Some(id) })
            .cloned()
            .collect();
        let marker = if index < self.data.marker {
            self.data.marker - 1
        } else {
            self.data.marker
        };
        let label = format!("Delete {name}");
        self.transaction(&label, |doc| {
            doc.apply(&label, Change::RemoveFeature { id, marker })?;
            for p in owned {
                let other_user = doc
                    .data
                    .timeline
                    .iter()
                    .copied()
                    .find(|f| doc.data.features[f].feature.parameters().contains(&p.id));
                let change = if let Some(user) = other_user {
                    Change::ReplaceParameters(vec![Parameter {
                        kind: ParamKind::Model { owner: Some(user) },
                        ..p
                    }])
                } else if !doc.data.parameters.dependents(p.id).is_empty() {
                    Change::ReplaceParameters(vec![Parameter {
                        kind: ParamKind::User,
                        ..p
                    }])
                } else {
                    Change::RemoveParameter(p.id)
                };
                doc.apply(&label, change)?;
            }
            Ok(())
        })
    }

    /// Move a feature to timeline position `to` (its index after the move). Refused if it
    /// would land before a feature it depends on, or after one that depends on it.
    pub fn move_feature(&mut self, id: FeatureId, to: usize) -> Result<(), ModelError> {
        let from = self.index_of(id).ok_or(ModelError::FeatureNotFound(id))?;
        if to >= self.data.timeline.len() {
            return Err(ModelError::Invalid("timeline index out of range".into()));
        }
        if from == to {
            return Ok(());
        }
        let marker = self.data.marker;
        let name = self.data.features[&id].feature.name.clone();
        if (from < marker) != (to < marker) {
            return Err(ModelError::Reorder {
                feature: name,
                reason: "it would cross the timeline marker; move the marker first".into(),
            });
        }
        let mut order = self.data.timeline.clone();
        order.remove(from);
        order.insert(to, id);
        for (i, f) in order.iter().enumerate() {
            for dep in self.data.features[f].feature.dependencies() {
                if order.iter().position(|&d| d == dep).is_some_and(|j| j >= i) {
                    let reason = if *f == id {
                        format!(
                            "it uses {}, which would come after it",
                            self.data.features[&dep].feature.name
                        )
                    } else {
                        format!(
                            "{} uses it and would come before it",
                            self.data.features[f].feature.name
                        )
                    };
                    return Err(ModelError::Reorder {
                        feature: name,
                        reason,
                    });
                }
            }
        }
        self.apply(
            &format!("Move {name}"),
            Change::MoveFeature { id, to, marker },
        )
    }

    /// Suppress or unsuppress a feature.
    pub fn set_suppressed(&mut self, id: FeatureId, suppressed: bool) -> Result<(), ModelError> {
        let node = self.feature(id).ok_or(ModelError::FeatureNotFound(id))?;
        if node.suppressed == suppressed {
            return Ok(());
        }
        let label = format!(
            "{} {}",
            if suppressed { "Suppress" } else { "Unsuppress" },
            node.feature.name
        );
        self.apply(&label, Change::SetSuppressed { id, suppressed })
    }

    /// Move the timeline marker so that exactly `position` features are active.
    pub fn set_marker(&mut self, position: usize) -> Result<(), ModelError> {
        if position > self.data.timeline.len() {
            return Err(ModelError::Invalid("marker out of range".into()));
        }
        if position == self.data.marker {
            return Ok(());
        }
        self.apply("Move timeline marker", Change::SetMarker(position))
    }

    /// Roll the timeline back to just before `id`.
    pub fn roll_back_to(&mut self, id: FeatureId) -> Result<(), ModelError> {
        let index = self.index_of(id).ok_or(ModelError::FeatureNotFound(id))?;
        self.set_marker(index)
    }

    /// Roll the timeline to just after `id`.
    pub fn roll_to_after(&mut self, id: FeatureId) -> Result<(), ModelError> {
        let index = self.index_of(id).ok_or(ModelError::FeatureNotFound(id))?;
        self.set_marker(index + 1)
    }

    /// Move the marker to the end of the timeline.
    pub fn roll_to_end(&mut self) -> Result<(), ModelError> {
        self.set_marker(self.data.timeline.len())
    }
}
