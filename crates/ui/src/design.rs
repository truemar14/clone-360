//! The shell's view of a design: browser tree, timeline and parameters.
//!
//! Until `model` grows a real document, [`DesignView::sample`] provides stub data so every
//! panel can be reviewed and exercised. Commands mutate a `DesignView` directly; the shell
//! snapshots it for undo. When `model` lands, this becomes a projection of
//! `c360_model::Document` and commits go through model commands instead.

use crate::icons;
use crate::selection::{EntityKind, EntityRef};
use crate::units::{self, Dimension, LengthUnit};

/// Identifier of a browser node, unique within a design.
pub type NodeId = u64;

/// What a browser node represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// The root component or a component occurrence.
    Component,
    /// The "Document Settings" folder.
    DocumentSettings,
    /// The "Named Views" folder.
    NamedViews,
    /// The origin folder.
    Origin,
    /// An origin or construction plane.
    Plane,
    /// An origin or construction axis.
    Axis,
    /// An origin or construction point.
    Point,
    /// A folder grouping children (Bodies, Sketches, Construction, Joints).
    Folder,
    /// A solid or surface body.
    Body,
    /// A sketch.
    Sketch,
    /// A joint.
    Joint,
}

impl NodeKind {
    /// Icon glyph for the tree.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Component => icons::PACKAGE,
            Self::DocumentSettings => icons::GEAR_SIX,
            Self::NamedViews => icons::CAMERA,
            Self::Origin => icons::CROSSHAIR,
            Self::Plane => icons::PARALLELOGRAM,
            Self::Axis => icons::LINE_SEGMENT,
            Self::Point => icons::DOT_OUTLINE,
            Self::Folder => icons::FOLDER_SIMPLE,
            Self::Body => icons::CUBE,
            Self::Sketch => icons::PENCIL_SIMPLE,
            Self::Joint => icons::LINK,
        }
    }

    /// Whether the node has a visibility toggle.
    pub fn has_visibility(self) -> bool {
        !matches!(self, Self::DocumentSettings | Self::NamedViews)
    }

    /// The pickable entity this node stands for, if any.
    pub fn entity_kind(self) -> Option<EntityKind> {
        match self {
            Self::Component => Some(EntityKind::Component),
            Self::Plane | Self::Axis | Self::Point => Some(EntityKind::Construction),
            Self::Body => Some(EntityKind::Body),
            Self::Sketch => Some(EntityKind::Sketch),
            Self::Joint => Some(EntityKind::Joint),
            Self::DocumentSettings | Self::NamedViews | Self::Origin | Self::Folder => None,
        }
    }
}

/// One row of the browser tree.
#[derive(Debug, Clone, PartialEq)]
pub struct BrowserNode {
    /// Unique id.
    pub id: NodeId,
    /// What the node is.
    pub kind: NodeKind,
    /// Display name (editable for components, bodies, sketches, planes, joints).
    pub name: String,
    /// Visibility eye state.
    pub visible: bool,
    /// Whether children are shown.
    pub expanded: bool,
    /// Built-in items (origin planes and axes) cannot be renamed or deleted.
    pub builtin: bool,
    /// Child nodes.
    pub children: Vec<BrowserNode>,
}

impl BrowserNode {
    fn new(id: NodeId, kind: NodeKind, name: &str) -> Self {
        Self {
            id,
            kind,
            name: name.to_owned(),
            visible: true,
            expanded: false,
            builtin: false,
            children: Vec::new(),
        }
    }

    /// The entity reference for picking, if the node is pickable.
    pub fn entity(&self) -> Option<EntityRef> {
        self.kind.entity_kind().map(|k| EntityRef::new(k, self.id))
    }

    /// Whether the name may be edited.
    pub fn renamable(&self) -> bool {
        matches!(
            self.kind,
            NodeKind::Component
                | NodeKind::Body
                | NodeKind::Sketch
                | NodeKind::Plane
                | NodeKind::Axis
                | NodeKind::Point
                | NodeKind::Joint
        ) && !self.builtin
    }

    /// Depth-first search.
    pub fn find(&self, id: NodeId) -> Option<&Self> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(id))
    }

    /// Depth-first search, mutable.
    pub fn find_mut(&mut self, id: NodeId) -> Option<&mut Self> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter_mut().find_map(|c| c.find_mut(id))
    }

    /// Remove a descendant. Returns it if found.
    pub fn remove(&mut self, id: NodeId) -> Option<Self> {
        if let Some(i) = self.children.iter().position(|c| c.id == id) {
            return Some(self.children.remove(i));
        }
        self.children.iter_mut().find_map(|c| c.remove(id))
    }
}

/// Kind of a timeline feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureKind {
    /// Sketch.
    Sketch,
    /// Extrude.
    Extrude,
    /// Revolve.
    Revolve,
    /// Sweep.
    Sweep,
    /// Loft.
    Loft,
    /// Hole.
    Hole,
    /// Fillet.
    Fillet,
    /// Chamfer.
    Chamfer,
    /// Shell.
    Shell,
    /// Combine.
    Combine,
    /// Move/copy.
    Move,
    /// Pattern.
    Pattern,
    /// Mirror.
    Mirror,
    /// Primitive (box, cylinder, sphere, coil...).
    Primitive,
    /// Construction plane, axis or point.
    Construction,
    /// New component.
    Component,
    /// Joint.
    Joint,
    /// Anything else.
    Other,
}

impl FeatureKind {
    /// Icon glyph for the timeline.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Sketch => icons::PENCIL_SIMPLE,
            Self::Extrude => icons::ARROW_FAT_UP,
            Self::Revolve => icons::ARROW_ARC_RIGHT,
            Self::Sweep => icons::PATH,
            Self::Loft => icons::STACK,
            Self::Hole => icons::CIRCLE_DASHED,
            Self::Fillet => icons::SQUARE_HALF,
            Self::Chamfer => icons::TRIANGLE,
            Self::Shell => icons::SELECTION_FOREGROUND,
            Self::Combine => icons::UNITE,
            Self::Move => icons::ARROWS_OUT_CARDINAL,
            Self::Pattern => icons::DOTS_NINE,
            Self::Mirror => icons::FLIP_HORIZONTAL,
            Self::Primitive => icons::CUBE,
            Self::Construction => icons::PARALLELOGRAM,
            Self::Component => icons::PACKAGE,
            Self::Joint => icons::LINK,
            Self::Other => icons::DIAMOND,
        }
    }
}

/// Evaluation health of a feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    /// Computed fine.
    Ok,
    /// Computed with a warning.
    Warning,
    /// Failed to compute.
    Error,
}

/// One entry in the timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    /// Unique id.
    pub id: u64,
    /// What it is.
    pub kind: FeatureKind,
    /// Display name, e.g. "Extrude2".
    pub name: String,
    /// Suppressed features are skipped on recompute.
    pub suppressed: bool,
    /// Evaluation state.
    pub health: Health,
    /// The command that created it, for "Edit Feature".
    pub command: &'static str,
    /// Dialog inputs as entered (label, text), for "Edit Feature".
    pub inputs: Vec<(String, String)>,
    /// The browser node the feature produced, if any.
    pub node: Option<NodeId>,
}

/// Whether a parameter is user-defined or created by a feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParameterSource {
    /// Added in the Parameters dialog.
    User,
    /// Created by a feature dimension (e.g. `d3` of `Extrude1`).
    Model,
}

/// A named value that dimensions and dialog fields can reference.
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    /// Name used in expressions.
    pub name: String,
    /// Quantity kind.
    pub dimension: Dimension,
    /// Expression text as typed.
    pub expression: String,
    /// Evaluated value in base units, or the error message.
    pub value: Result<f64, String>,
    /// Free-text comment.
    pub comment: String,
    /// Starred in the dialog.
    pub favorite: bool,
    /// Origin of the parameter.
    pub source: ParameterSource,
    /// Owning feature name for model parameters.
    pub feature: Option<String>,
}

/// The design as the shell sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct DesignView {
    /// Document name shown in the tab and browser root.
    pub name: String,
    /// Document length unit.
    pub units: LengthUnit,
    /// Browser tree; the root is the top-level component.
    pub root: BrowserNode,
    /// Timeline features in order.
    pub timeline: Vec<Feature>,
    /// Rollback marker: features at index `>= marker` are rolled back.
    pub marker: usize,
    /// User and model parameters.
    pub parameters: Vec<Parameter>,
    /// Sketch being edited, if any (shows the contextual Sketch tab).
    pub active_sketch: Option<NodeId>,
    next_id: u64,
    /// Highest index handed out per name prefix, so deleted names are never reused.
    name_counters: std::collections::BTreeMap<&'static str, u64>,
}

/// Ids of well-known folders in [`DesignView::sample`].
mod folder {
    pub const BODIES: u64 = 20;
    pub const SKETCHES: u64 = 30;
    pub const CONSTRUCTION: u64 = 40;
    pub const JOINTS: u64 = 50;
}

impl DesignView {
    /// An empty design with the standard folders.
    pub fn empty(name: &str) -> Self {
        let mut root = BrowserNode::new(1, NodeKind::Component, name);
        root.expanded = true;
        root.children = vec![
            BrowserNode::new(2, NodeKind::DocumentSettings, "Document Settings"),
            BrowserNode::new(3, NodeKind::NamedViews, "Named Views"),
            origin_folder(10),
            BrowserNode::new(folder::BODIES, NodeKind::Folder, "Bodies"),
            BrowserNode::new(folder::SKETCHES, NodeKind::Folder, "Sketches"),
            BrowserNode::new(folder::CONSTRUCTION, NodeKind::Folder, "Construction"),
            BrowserNode::new(folder::JOINTS, NodeKind::Folder, "Joints"),
        ];
        Self {
            name: name.to_owned(),
            units: LengthUnit::Mm,
            root,
            timeline: Vec::new(),
            marker: 0,
            parameters: Vec::new(),
            active_sketch: None,
            next_id: 1000,
            name_counters: Default::default(),
        }
    }

    /// A small bracket design with a populated browser, timeline and parameters.
    pub fn sample() -> Self {
        let mut d = Self::empty("Bracket v3");
        d.add_user_parameter("width", "40 mm", "Overall width");
        d.add_user_parameter("height", "width * 0.75", "Overall height");
        d.add_user_parameter("thickness", "4 mm", "");
        d.add_user_parameter("hole_dia", "6.5 mm", "M6 clearance");
        let steps: [(FeatureKind, &str, &[(&str, &str)]); 10] = [
            (FeatureKind::Sketch, "create_sketch", &[("Plane", "XY")]),
            (
                FeatureKind::Extrude,
                "extrude",
                &[("Distance", "thickness")],
            ),
            (FeatureKind::Sketch, "create_sketch", &[("Plane", "XZ")]),
            (FeatureKind::Extrude, "extrude", &[("Distance", "height")]),
            (FeatureKind::Fillet, "fillet", &[("Radius", "2 mm")]),
            (FeatureKind::Hole, "hole", &[("Diameter", "hole_dia")]),
            (
                FeatureKind::Pattern,
                "rectangular_pattern",
                &[("Quantity", "2")],
            ),
            (FeatureKind::Chamfer, "chamfer", &[("Distance", "0.5 mm")]),
            (
                FeatureKind::Construction,
                "offset_plane",
                &[("Distance", "20 mm")],
            ),
            (FeatureKind::Sketch, "create_sketch", &[("Plane", "Plane1")]),
        ];
        for (kind, command, inputs) in steps {
            let inputs = inputs
                .iter()
                .map(|(l, v)| ((*l).to_owned(), (*v).to_owned()))
                .collect();
            d.add_feature(kind, command, inputs);
        }
        d.timeline[7].health = Health::Warning;
        if let Some(sketch) = d.root.find_mut(folder::SKETCHES) {
            sketch.expanded = true;
        }
        if let Some(bodies) = d.root.find_mut(folder::BODIES) {
            bodies.expanded = true;
        }
        let mut bolt = BrowserNode::new(d.alloc_id(), NodeKind::Component, "M6 Bolt:1");
        let bolt_bodies = d.alloc_id();
        let bolt_body = d.alloc_id();
        let bolt_origin = d.alloc_ids(ORIGIN_IDS);
        bolt.children = vec![origin_folder(bolt_origin), {
            let mut f = BrowserNode::new(bolt_bodies, NodeKind::Folder, "Bodies");
            f.children
                .push(BrowserNode::new(bolt_body, NodeKind::Body, "Bolt"));
            f
        }];
        d.root.children.push(bolt);
        let joint = BrowserNode::new(d.alloc_id(), NodeKind::Joint, "Rigid1");
        if let Some(joints) = d.root.find_mut(folder::JOINTS) {
            joints.children.push(joint);
        }
        d
    }

    fn alloc_id(&mut self) -> u64 {
        self.alloc_ids(1)
    }

    /// Reserve `n` consecutive ids and return the first.
    fn alloc_ids(&mut self, n: u64) -> u64 {
        let first = self.next_id + 1;
        self.next_id += n;
        first
    }

    /// A fresh `{prefix}{n}` name: above every index used so far by features, browser
    /// nodes and parameters, including deleted ones, so references never silently
    /// re-attach to a new object.
    fn unique_name(&mut self, prefix: &'static str) -> String {
        let mut max = self.name_counters.get(prefix).copied().unwrap_or(0);
        max = max.max(max_index(
            self.timeline.iter().map(|f| f.name.as_str()),
            prefix,
        ));
        max = max.max(max_index(
            self.parameters.iter().map(|p| p.name.as_str()),
            prefix,
        ));
        max = max.max(max_node_index(&self.root, prefix));
        let n = max.saturating_add(1);
        self.name_counters.insert(prefix, n);
        format!("{prefix}{n}")
    }

    /// Insert a feature at the rollback marker and create its browser node.
    ///
    /// Returns the new feature's id.
    pub fn add_feature(
        &mut self,
        kind: FeatureKind,
        command: &'static str,
        inputs: Vec<(String, String)>,
    ) -> u64 {
        let prefix = match kind {
            FeatureKind::Sketch => "Sketch",
            FeatureKind::Extrude => "Extrude",
            FeatureKind::Revolve => "Revolve",
            FeatureKind::Sweep => "Sweep",
            FeatureKind::Loft => "Loft",
            FeatureKind::Hole => "Hole",
            FeatureKind::Fillet => "Fillet",
            FeatureKind::Chamfer => "Chamfer",
            FeatureKind::Shell => "Shell",
            FeatureKind::Combine => "Combine",
            FeatureKind::Move => "Move",
            FeatureKind::Pattern => "Pattern",
            FeatureKind::Mirror => "Mirror",
            FeatureKind::Primitive => "Body",
            FeatureKind::Construction => "Plane",
            FeatureKind::Component => "Component",
            FeatureKind::Joint => "Joint",
            FeatureKind::Other => "Feature",
        };
        let name = self.unique_name(prefix);
        let node = match kind {
            FeatureKind::Sketch => Some((folder::SKETCHES, NodeKind::Sketch, name.clone())),
            FeatureKind::Construction => {
                Some((folder::CONSTRUCTION, NodeKind::Plane, name.clone()))
            }
            FeatureKind::Joint => Some((folder::JOINTS, NodeKind::Joint, name.clone())),
            FeatureKind::Extrude
            | FeatureKind::Revolve
            | FeatureKind::Sweep
            | FeatureKind::Loft
            | FeatureKind::Primitive => {
                Some((folder::BODIES, NodeKind::Body, self.unique_name("Body")))
            }
            _ => None,
        };
        let node = node.map(|(parent, node_kind, node_name)| {
            let id = self.alloc_id();
            let parent = match self.root.find_mut(parent) {
                Some(p) => p,
                None => &mut self.root,
            };
            parent
                .children
                .push(BrowserNode::new(id, node_kind, &node_name));
            id
        });
        let id = self.alloc_id();
        let feature = Feature {
            id,
            kind,
            name: name.clone(),
            suppressed: false,
            health: Health::Ok,
            command,
            inputs,
            node,
        };
        let at = self.marker.min(self.timeline.len());
        self.timeline.insert(at, feature);
        self.marker = at + 1;
        if kind != FeatureKind::Sketch {
            self.add_model_parameters(&name);
        }
        id
    }

    /// Replace the inputs of an existing feature ("Edit Feature").
    pub fn edit_feature(&mut self, id: u64, inputs: Vec<(String, String)>) -> bool {
        match self.timeline.iter_mut().find(|f| f.id == id) {
            Some(f) => {
                f.inputs = inputs;
                true
            }
            None => false,
        }
    }

    /// Delete a feature and the browser node it produced.
    pub fn delete_feature(&mut self, id: u64) -> bool {
        let Some(i) = self.timeline.iter().position(|f| f.id == id) else {
            return false;
        };
        let feature = self.timeline.remove(i);
        if i < self.marker {
            self.marker -= 1;
        }
        if let Some(node) = feature.node {
            self.root.remove(node);
            if self.active_sketch == Some(node) {
                self.active_sketch = None;
            }
        }
        self.parameters
            .retain(|p| p.feature.as_deref() != Some(feature.name.as_str()));
        self.recompute_parameters();
        true
    }

    /// Move the rollback marker, clamped to the timeline.
    pub fn set_marker(&mut self, marker: usize) {
        self.marker = marker.min(self.timeline.len());
    }

    /// Rename a browser node. Returns `false` if it does not exist, is not renamable or
    /// the name is blank.
    pub fn rename_node(&mut self, id: NodeId, name: &str) -> bool {
        let name = name.trim();
        match self.root.find_mut(id) {
            Some(node) if node.renamable() && !name.is_empty() => {
                node.name = name.to_owned();
                if id == self.root.id {
                    self.name = name.to_owned();
                }
                true
            }
            _ => false,
        }
    }

    /// Toggle a node's visibility eye.
    pub fn toggle_visibility(&mut self, id: NodeId) {
        if let Some(node) = self.root.find_mut(id)
            && node.kind.has_visibility()
        {
            node.visible = !node.visible;
        }
    }

    /// Display name of an entity, for selection fields.
    pub fn entity_name(&self, entity: EntityRef) -> String {
        match self.root.find(entity.id) {
            Some(node) => node.name.clone(),
            None => format!("{} {}", entity.kind.names().0, entity.id),
        }
    }

    /// Add a user parameter and recompute all parameter values.
    pub fn add_user_parameter(&mut self, name: &str, expression: &str, comment: &str) {
        self.parameters.push(Parameter {
            name: name.to_owned(),
            dimension: Dimension::Length,
            expression: expression.to_owned(),
            value: Err(String::new()),
            comment: comment.to_owned(),
            favorite: false,
            source: ParameterSource::User,
            feature: None,
        });
        self.recompute_parameters();
    }

    fn add_model_parameters(&mut self, feature: &str) {
        let name = self.unique_name("d");
        // The feature's first input that evaluates as a length becomes its dimension.
        let lookup = |name: &str| self.parameter_value(name);
        let expression = self
            .timeline
            .iter()
            .find(|f| f.name == feature)
            .and_then(|f| {
                // Bare numbers are skipped: they are as likely to be counts as lengths.
                f.inputs.iter().find(|(_, v)| {
                    v.chars().any(char::is_alphabetic)
                        && units::evaluate(v, Dimension::Length, self.units, &lookup).is_ok()
                })
            })
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| "10 mm".to_owned());
        self.parameters.push(Parameter {
            name,
            dimension: Dimension::Length,
            expression,
            value: Err(String::new()),
            comment: String::new(),
            favorite: false,
            source: ParameterSource::Model,
            feature: Some(feature.to_owned()),
        });
        self.recompute_parameters();
    }

    /// Look up a parameter value by name (base units).
    pub fn parameter_value(&self, name: &str) -> Option<f64> {
        self.parameters
            .iter()
            .find(|p| p.name == name)
            .and_then(|p| p.value.as_ref().ok().copied())
    }

    /// Re-evaluate every parameter expression, resolving references in any order.
    ///
    /// Parameters in a reference cycle, or referring to failed parameters, get an error.
    pub fn recompute_parameters(&mut self) {
        for p in &mut self.parameters {
            p.value = Err("unresolved".to_owned());
        }
        // Each pass resolves at least one parameter or stops; n passes suffice.
        for _ in 0..=self.parameters.len() {
            let mut progressed = false;
            for i in 0..self.parameters.len() {
                if self.parameters[i].value.is_ok() {
                    continue;
                }
                let resolved = |name: &str| self.parameter_value(name);
                let p = &self.parameters[i];
                let result = units::evaluate(&p.expression, p.dimension, self.units, &resolved);
                match result {
                    Ok(v) => {
                        self.parameters[i].value = Ok(v);
                        progressed = true;
                    }
                    Err(e) => self.parameters[i].value = Err(e.to_string()),
                }
            }
            if !progressed {
                break;
            }
        }
    }
}

/// Ids used by [`origin_folder`]: the folder plus its seven children.
const ORIGIN_IDS: u64 = 8;

/// The largest `n` among names of the form `{prefix}{n}`, or 0.
fn max_index<'a>(names: impl Iterator<Item = &'a str>, prefix: &str) -> u64 {
    names
        .filter_map(|n| n.strip_prefix(prefix)?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
}

fn max_node_index(node: &BrowserNode, prefix: &str) -> u64 {
    let own = max_index(std::iter::once(node.name.as_str()), prefix);
    node.children
        .iter()
        .map(|c| max_node_index(c, prefix))
        .fold(own, u64::max)
}

/// The origin folder at `id` with its point, axes and planes at `id + 1 ..= id + 7`.
fn origin_folder(id: NodeId) -> BrowserNode {
    let mut origin = BrowserNode::new(id, NodeKind::Origin, "Origin");
    origin.visible = false;
    let items = [
        (NodeKind::Point, "O"),
        (NodeKind::Axis, "X"),
        (NodeKind::Axis, "Y"),
        (NodeKind::Axis, "Z"),
        (NodeKind::Plane, "XY"),
        (NodeKind::Plane, "XZ"),
        (NodeKind::Plane, "YZ"),
    ];
    origin.children = items
        .iter()
        .zip(1..)
        .map(|((kind, name), i)| BrowserNode {
            builtin: true,
            ..BrowserNode::new(id + i, *kind, name)
        })
        .collect();
    origin
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_is_populated() {
        let d = DesignView::sample();
        assert_eq!(d.timeline.len(), 10);
        assert_eq!(d.marker, 10);
        let sketches = d.root.find(folder::SKETCHES).unwrap();
        assert_eq!(sketches.children.len(), 3);
        let bodies = d.root.find(folder::BODIES).unwrap();
        assert_eq!(bodies.children.len(), 2);
        assert!(
            d.parameters.iter().all(|p| p.value.is_ok()),
            "{:?}",
            d.parameters
        );
        assert_eq!(d.parameter_value("height"), Some(30.0));
    }

    #[test]
    fn features_insert_at_marker() {
        let mut d = DesignView::sample();
        d.set_marker(2);
        d.add_feature(FeatureKind::Fillet, "fillet", vec![]);
        assert_eq!(d.timeline[2].name, "Fillet2");
        assert_eq!(d.marker, 3);
        d.set_marker(99);
        assert_eq!(d.marker, d.timeline.len());
    }

    #[test]
    fn deleting_a_feature_removes_its_node_and_parameters() {
        let mut d = DesignView::sample();
        let extrude = d.timeline[1].clone();
        let node = extrude.node.unwrap();
        assert!(d.root.find(node).is_some());
        assert!(d.delete_feature(extrude.id));
        assert!(d.root.find(node).is_none());
        assert_eq!(d.marker, 9);
        assert!(
            d.parameters
                .iter()
                .all(|p| p.feature.as_deref() != Some("Extrude1"))
        );
        assert!(!d.delete_feature(extrude.id));
    }

    #[test]
    fn rename_rules() {
        let mut d = DesignView::sample();
        let body = d.timeline[1].node.unwrap();
        assert!(d.rename_node(body, "  Base plate "));
        assert_eq!(d.root.find(body).unwrap().name, "Base plate");
        assert!(!d.rename_node(body, "   "));
        assert!(!d.rename_node(2, "Settings"), "folders are not renamable");
        assert!(!d.rename_node(15, "Ground"), "origin planes are built in");
        assert!(d.rename_node(1, "Bracket v4"));
        assert_eq!(d.name, "Bracket v4");
    }

    #[test]
    fn parameter_cycles_and_forward_references() {
        let mut d = DesignView::empty("t");
        d.add_user_parameter("a", "b * 2", "");
        d.add_user_parameter("b", "5 mm", "");
        assert_eq!(d.parameter_value("a"), Some(10.0));
        d.add_user_parameter("c", "e + 1 mm", "");
        d.add_user_parameter("e", "c + 1 mm", "");
        assert!(d.parameters[2].value.is_err());
        assert!(d.parameters[3].value.is_err());
    }

    #[test]
    fn ids_and_names_stay_unique_after_deletes() {
        let mut d = DesignView::sample();
        let mut ids = Vec::new();
        fn walk(n: &BrowserNode, ids: &mut Vec<NodeId>) {
            ids.push(n.id);
            n.children.iter().for_each(|c| walk(c, ids));
        }
        walk(&d.root, &mut ids);
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "duplicate node ids in the sample");

        let first_extrude = d.timeline[1].id;
        d.delete_feature(first_extrude);
        let id = d.add_feature(
            FeatureKind::Extrude,
            "extrude",
            vec![
                ("Profile".into(), "Sketch1".into()),
                ("Distance".into(), "thickness * 3".into()),
            ],
        );
        let f = d.timeline.iter().find(|f| f.id == id).unwrap();
        assert_eq!(f.name, "Extrude3");
        let body = d.root.find(f.node.unwrap()).unwrap();
        assert_eq!(body.name, "Body3");
        let param = d.parameters.last().unwrap();
        assert_eq!(
            param.expression, "thickness * 3",
            "selection inputs are skipped"
        );
        assert_eq!(param.value, Ok(12.0));
        // Deleting the newest feature does not free its name either.
        d.delete_feature(id);
        let again = d.add_feature(FeatureKind::Extrude, "extrude", vec![]);
        assert_eq!(
            d.timeline.iter().find(|f| f.id == again).unwrap().name,
            "Extrude4"
        );
        // Names taken by renamed nodes are skipped.
        let sketch = d.timeline[0].node.unwrap();
        d.rename_node(sketch, "Sketch9");
        let s = d.add_feature(FeatureKind::Sketch, "create_sketch", vec![]);
        assert_eq!(
            d.timeline.iter().find(|f| f.id == s).unwrap().name,
            "Sketch10"
        );
        d.rename_node(sketch, &format!("Body{}", u64::MAX));
        d.add_feature(FeatureKind::Primitive, "box", vec![]);
        let mut names: Vec<_> = d.parameters.iter().map(|p| p.name.clone()).collect();
        names.sort();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "duplicate parameter names");
    }

    #[test]
    fn deleting_the_active_sketch_leaves_sketch_mode() {
        let mut d = DesignView::sample();
        let id = d.add_feature(FeatureKind::Sketch, "create_sketch", vec![]);
        let node = d.timeline.iter().find(|f| f.id == id).unwrap().node;
        d.active_sketch = node;
        d.delete_feature(id);
        assert_eq!(d.active_sketch, None);
    }

    #[test]
    fn visibility_toggles() {
        let mut d = DesignView::sample();
        let body = d.timeline[1].node.unwrap();
        d.toggle_visibility(body);
        assert!(!d.root.find(body).unwrap().visible);
        d.toggle_visibility(2);
        assert!(d.root.find(2).unwrap().visible, "settings have no eye");
    }
}
