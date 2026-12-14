//! The shell's view of a design: browser tree, timeline and parameters.
//!
//! A [`DesignView`] is a read-only projection of a [`c360_model::Document`] and its last
//! [`Regeneration`], rebuilt whenever the document changes. Panels draw it; every edit
//! goes to the document, never to the view.
//!
//! Browser node ids encode what they stand for (see [`node`]), so selection, rename and
//! delete can find the model object behind a row without a lookup table.

use std::collections::BTreeMap;

use c360_model::naming::{OriginAxis, OriginPlane};
use c360_model::params::ParamKind;
use c360_model::units::Unit;
use c360_model::{
    BodyId, ComponentId, Document, FeatureId, FeatureStatus, OccurrenceId, Regeneration,
};

use crate::icons;
use crate::selection::{EntityKind, EntityRef};
use crate::units::{Dimension, LengthUnit};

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
    /// A triangle-mesh body (Insert Mesh).
    MeshBody,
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
            Self::MeshBody => icons::POLYGON,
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
            Self::Body | Self::MeshBody => Some(EntityKind::Body),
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
                | NodeKind::MeshBody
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
    /// Thread.
    Thread,
    /// Fillet.
    Fillet,
    /// Chamfer.
    Chamfer,
    /// Shell.
    Shell,
    /// Draft.
    Draft,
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
    /// Geometry imported from a file (Insert Mesh).
    Import,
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
            Self::Thread => icons::SPIRAL,
            Self::Fillet => icons::SQUARE_HALF,
            Self::Chamfer => icons::TRIANGLE,
            Self::Shell => icons::SELECTION_FOREGROUND,
            Self::Draft => icons::TRIANGLE,
            Self::Combine => icons::UNITE,
            Self::Move => icons::ARROWS_OUT_CARDINAL,
            Self::Pattern => icons::DOTS_NINE,
            Self::Mirror => icons::FLIP_HORIZONTAL,
            Self::Primitive => icons::CUBE,
            Self::Construction => icons::PARALLELOGRAM,
            Self::Import => icons::POLYGON,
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
    /// The model feature.
    pub id: FeatureId,
    /// What it is.
    pub kind: FeatureKind,
    /// Display name, e.g. "Extrude2".
    pub name: String,
    /// Suppressed features are skipped on recompute.
    pub suppressed: bool,
    /// Evaluation state.
    pub health: Health,
    /// The warning or error from the last recompute.
    pub message: Option<String>,
    /// Inputs to show in the tooltip (label, value).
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
    /// The model parameter.
    pub id: c360_model::ParamId,
    /// Name used in expressions.
    pub name: String,
    /// Quantity kind.
    pub dimension: Dimension,
    /// Expression text as typed.
    pub expression: String,
    /// Evaluated value in display base units (mm, degrees), or the error message.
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
    /// Browser node of the sketch being edited, if any (shows the contextual Sketch tab).
    pub active_sketch: Option<NodeId>,
    /// Browser row of the activated component (the root row when the root is active).
    pub active_component: NodeId,
    /// Rows of grounded occurrences (drawn with a pin).
    pub grounded: Vec<NodeId>,
    /// Rows of joints (not rigid groups, links or joint origins), and whether each is
    /// locked.
    pub locked_joints: BTreeMap<NodeId, bool>,
    /// Occurrence rows of linked components, and whether the source has changed (set by
    /// the shell, which watches the files).
    pub linked: BTreeMap<NodeId, bool>,
}

/// Browser node ids.
///
/// Fixed rows have small ids; feature rows are `FEATURE + feature id`; body rows are
/// `BODY + body key` (see [`body_key`]).
pub mod node {
    use super::NodeId;
    /// The root component.
    pub const ROOT: NodeId = 1;
    /// "Document Settings".
    pub const SETTINGS: NodeId = 2;
    /// "Named Views".
    pub const NAMED_VIEWS: NodeId = 3;
    /// The origin folder; its point, axes and planes follow (see [`super::origin_node`]).
    pub const ORIGIN: NodeId = 10;
    /// The "Bodies" folder.
    pub const BODIES: NodeId = 20;
    /// The "Sketches" folder.
    pub const SKETCHES: NodeId = 30;
    /// The "Construction" folder.
    pub const CONSTRUCTION: NodeId = 40;
    /// The "Joints" folder.
    pub const JOINTS: NodeId = 50;
    /// Offset of feature rows (sketches, construction features).
    pub const FEATURE: NodeId = 1 << 40;
    /// Offset of body rows.
    pub const BODY: NodeId = 2 << 40;
    /// Offset of occurrence rows: `OCCURRENCE + (occurrence id << 4)`, with that
    /// occurrence's folders at `+ 1` (Bodies), `+ 2` (Sketches), `+ 3` (Construction).
    pub const OCCURRENCE: NodeId = 3 << 40;
}

/// The browser row of a component occurrence.
pub fn occurrence_node(occ: OccurrenceId) -> NodeId {
    node::OCCURRENCE + (occ.0 << 4)
}

/// The occurrence behind an occurrence row (not its folders).
pub fn node_occurrence(id: NodeId) -> Option<OccurrenceId> {
    let rel = id.checked_sub(node::OCCURRENCE)?;
    (rel & 0xf == 0).then_some(OccurrenceId(rel >> 4))
}

/// The occurrence a component pick stands for (`None` for the root component).
pub fn component_occurrence(e: EntityRef) -> Option<OccurrenceId> {
    (e.kind == EntityKind::Component)
        .then(|| node_occurrence(e.id))
        .flatten()
}

/// The component pick for an occurrence.
pub fn component_ref(occ: OccurrenceId) -> EntityRef {
    EntityRef::new(EntityKind::Component, occurrence_node(occ))
}

/// What an origin row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginItem {
    /// The origin point.
    Point,
    /// An origin axis.
    Axis(OriginAxis),
    /// An origin plane.
    Plane(OriginPlane),
}

const ORIGIN_ITEMS: [(OriginItem, NodeKind, &str); 7] = [
    (OriginItem::Point, NodeKind::Point, "O"),
    (OriginItem::Axis(OriginAxis::X), NodeKind::Axis, "X"),
    (OriginItem::Axis(OriginAxis::Y), NodeKind::Axis, "Y"),
    (OriginItem::Axis(OriginAxis::Z), NodeKind::Axis, "Z"),
    (OriginItem::Plane(OriginPlane::XY), NodeKind::Plane, "XY"),
    (OriginItem::Plane(OriginPlane::XZ), NodeKind::Plane, "XZ"),
    (OriginItem::Plane(OriginPlane::YZ), NodeKind::Plane, "YZ"),
];

/// The browser node of an origin item.
pub fn origin_node(item: OriginItem) -> NodeId {
    let i = ORIGIN_ITEMS
        .iter()
        .position(|(o, ..)| *o == item)
        .expect("every origin item is listed");
    node::ORIGIN + 1 + i as NodeId
}

/// The origin item behind a browser node.
pub fn origin_item(id: NodeId) -> Option<OriginItem> {
    let i = id.checked_sub(node::ORIGIN + 1)?;
    ORIGIN_ITEMS.get(i as usize).map(|(o, ..)| *o)
}

/// A compact number for a body, unique in the design.
pub fn body_key(body: BodyId) -> u64 {
    (body.feature.0 << 16) | u64::from(body.index & 0xffff)
}

/// The body with a [`body_key`].
pub fn body_from_key(key: u64) -> BodyId {
    BodyId {
        feature: FeatureId(key >> 16),
        index: (key & 0xffff) as u32,
    }
}

/// The browser node of a feature's own row (sketch or construction feature).
pub fn feature_node(id: FeatureId) -> NodeId {
    node::FEATURE + id.0
}

/// The feature behind a feature row.
pub fn node_feature(id: NodeId) -> Option<FeatureId> {
    (node::FEATURE..node::BODY)
        .contains(&id)
        .then(|| FeatureId(id - node::FEATURE))
}

/// The browser node of a body.
pub fn body_node(body: BodyId) -> NodeId {
    node::BODY + body_key(body)
}

/// The body behind a body row.
pub fn node_body(id: NodeId) -> Option<BodyId> {
    id.checked_sub(node::BODY).map(body_from_key)
}

/// A closed region of a sketch as a pickable entity: `(feature << 20) | region index`
/// (the index into the regeneration's [`SketchGeometry::regions`]).
///
/// [`SketchGeometry::regions`]: c360_model::SketchGeometry::regions
pub fn profile_ref(sketch: FeatureId, region: usize) -> EntityRef {
    EntityRef::new(
        EntityKind::SketchProfile,
        (sketch.0 << 20) | (region as u64 & 0xf_ffff),
    )
}

/// The sketch and region index of a profile entity.
pub fn profile_of(e: EntityRef) -> Option<(FeatureId, usize)> {
    (e.kind == EntityKind::SketchProfile)
        .then_some((FeatureId(e.id >> 20), (e.id & 0xf_ffff) as usize))
}

/// A point or curve of a sketch as a pickable entity: `(feature << 32) | entity`.
pub fn sketch_entity_ref(sketch: FeatureId, entity: c360_model::SketchEntityId) -> EntityRef {
    EntityRef::new(
        EntityKind::SketchEntity,
        (sketch.0 << 32) | u64::from(entity.0),
    )
}

/// The sketch and entity of a sketch-entity pick.
pub fn sketch_entity_of(e: EntityRef) -> Option<(FeatureId, c360_model::SketchEntityId)> {
    (e.kind == EntityKind::SketchEntity).then_some((
        FeatureId(e.id >> 32),
        c360_model::SketchEntityId((e.id & 0xffff_ffff) as u32),
    ))
}

/// A face, edge or vertex of a body as a pickable entity: `(body key << 24) | index`.
pub fn topo_ref(kind: EntityKind, body: BodyId, index: u32) -> EntityRef {
    EntityRef::new(kind, (body_key(body) << 24) | u64::from(index & 0xff_ffff))
}

/// The body and index behind a face, edge or vertex entity.
pub fn topo_of(entity: EntityRef) -> Option<(BodyId, u32)> {
    matches!(
        entity.kind,
        EntityKind::Face | EntityKind::Edge | EntityKind::Vertex
    )
    .then(|| {
        (
            body_from_key(entity.id >> 24),
            (entity.id & 0xff_ffff) as u32,
        )
    })
}

/// Map a model feature kind to the timeline icon kind.
pub fn feature_kind(kind: &c360_model::FeatureKind) -> FeatureKind {
    use c360_model::FeatureKind as M;
    match kind {
        M::Sketch(_) => FeatureKind::Sketch,
        M::Extrude(_) => FeatureKind::Extrude,
        M::Revolve(_) => FeatureKind::Revolve,
        M::Sweep(_) => FeatureKind::Sweep,
        M::Loft(_) => FeatureKind::Loft,
        M::Thread(_) => FeatureKind::Thread,
        M::Fillet(_) => FeatureKind::Fillet,
        M::Chamfer(_) => FeatureKind::Chamfer,
        M::Shell(_) => FeatureKind::Shell,
        M::Draft(_) => FeatureKind::Draft,
        M::Hole(_) => FeatureKind::Hole,
        M::RectangularPattern(_) | M::CircularPattern(_) => FeatureKind::Pattern,
        M::Mirror(_) => FeatureKind::Mirror,
        M::Combine(_) => FeatureKind::Combine,
        M::Move(_) => FeatureKind::Move,
        M::ConstructionPlane(_) | M::ConstructionAxis(_) | M::ConstructionPoint(_) => {
            FeatureKind::Construction
        }
        M::Import(_) => FeatureKind::Import,
        M::Joint(_)
        | M::JointOrigin(_)
        | M::RigidGroup(_)
        | M::MotionLink(_)
        | M::ContactSet(_) => FeatureKind::Joint,
    }
}

/// The UI length unit of a model unit (millimetres for anything else).
pub fn length_unit(unit: Unit) -> LengthUnit {
    match unit {
        Unit::Centimeter => LengthUnit::Cm,
        Unit::Meter => LengthUnit::M,
        Unit::Inch => LengthUnit::In,
        Unit::Foot => LengthUnit::Ft,
        _ => LengthUnit::Mm,
    }
}

/// The model unit of a UI length unit.
pub fn model_unit(unit: LengthUnit) -> Unit {
    match unit {
        LengthUnit::Mm => Unit::Millimeter,
        LengthUnit::Cm => Unit::Centimeter,
        LengthUnit::M => Unit::Meter,
        LengthUnit::In => Unit::Inch,
        LengthUnit::Ft => Unit::Foot,
    }
}

/// Browser state that survives rebuilding the view: eye toggles and expanded rows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeStates {
    /// Rows whose visibility differs from the default.
    pub visible: BTreeMap<NodeId, bool>,
    /// Rows whose expansion differs from the default.
    pub expanded: BTreeMap<NodeId, bool>,
}

impl DesignView {
    /// The view of an empty design.
    pub fn empty(name: &str) -> Self {
        Self::project(
            &Document::new(),
            &Regeneration::default(),
            name,
            &NodeStates::default(),
        )
    }

    /// Project a document and its regeneration into browser rows, timeline entries and
    /// parameters.
    pub fn project(doc: &Document, regen: &Regeneration, name: &str, states: &NodeStates) -> Self {
        let units = length_unit(doc.settings().length_unit);
        let root_component = doc.root_component();
        // Folders per component: bodies, sketches, construction.
        let mut contents: BTreeMap<ComponentId, [Vec<BrowserNode>; 3]> = BTreeMap::new();
        for (i, body) in regen.bodies.iter().enumerate() {
            let name = doc
                .data()
                .body_names
                .get(&body.id)
                .cloned()
                .or_else(|| doc.imported_body_name(body.id))
                .unwrap_or_else(|| format!("Body{}", i + 1));
            contents.entry(body.component).or_default()[0].push(BrowserNode::new(
                body_node(body.id),
                NodeKind::Body,
                &name,
            ));
        }
        for body in &regen.meshes {
            let name = doc
                .data()
                .body_names
                .get(&body.id)
                .cloned()
                .or_else(
                    || match doc.feature(body.id.feature).map(|n| &n.feature.kind) {
                        Some(c360_model::FeatureKind::Import(i)) => std::path::Path::new(&i.source)
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned()),
                        _ => None,
                    },
                )
                .unwrap_or_else(|| "Mesh".to_owned());
            contents.entry(body.component).or_default()[0].push(BrowserNode::new(
                body_node(body.id),
                NodeKind::MeshBody,
                &name,
            ));
        }
        let mut timeline = Vec::new();
        let mut joints = Vec::new();
        let mut locked_joints = BTreeMap::new();
        for &id in doc.timeline() {
            let Some(n) = doc.feature(id) else { continue };
            let kind = feature_kind(&n.feature.kind);
            let row = match kind {
                FeatureKind::Sketch => Some((1, NodeKind::Sketch)),
                FeatureKind::Construction => Some((
                    2,
                    match &n.feature.kind {
                        c360_model::FeatureKind::ConstructionAxis(_) => NodeKind::Axis,
                        c360_model::FeatureKind::ConstructionPoint(_) => NodeKind::Point,
                        _ => NodeKind::Plane,
                    },
                )),
                _ => None,
            };
            let mut node = row.map(|(folder, node_kind)| {
                let row = BrowserNode::new(feature_node(id), node_kind, &n.feature.name);
                contents.entry(n.feature.component).or_default()[folder].push(row);
                feature_node(id)
            });
            if let c360_model::FeatureKind::Joint(j) = &n.feature.kind {
                locked_joints.insert(feature_node(id), j.locked);
            }
            if kind == FeatureKind::Joint {
                joints.push(BrowserNode::new(
                    feature_node(id),
                    NodeKind::Joint,
                    &n.feature.name,
                ));
                node = Some(feature_node(id));
            }
            let status = regen.status(id);
            let health = match status {
                FeatureStatus::Error(_) => Health::Error,
                FeatureStatus::Warning(_) => Health::Warning,
                _ => Health::Ok,
            };
            timeline.push(Feature {
                id,
                kind,
                name: n.feature.name.clone(),
                suppressed: n.suppressed,
                health,
                message: status.message().map(sentence),
                inputs: inputs(doc, &n.feature),
                node,
            });
        }
        let folders = |contents: &mut BTreeMap<ComponentId, [Vec<BrowserNode>; 3]>,
                       component: ComponentId,
                       ids: [NodeId; 3]| {
            let [bodies, sketches, construction] = contents.remove(&component).unwrap_or_default();
            [
                ("Bodies", bodies),
                ("Sketches", sketches),
                ("Construction", construction),
            ]
            .into_iter()
            .zip(ids)
            .map(|((name, children), id)| {
                let mut folder = BrowserNode::new(id, NodeKind::Folder, name);
                folder.children = children;
                folder
            })
            .collect::<Vec<_>>()
        };
        let mut root = BrowserNode::new(node::ROOT, NodeKind::Component, name);
        root.expanded = true;
        root.children = vec![
            BrowserNode::new(
                node::SETTINGS,
                NodeKind::DocumentSettings,
                "Document Settings",
            ),
            BrowserNode::new(node::NAMED_VIEWS, NodeKind::NamedViews, "Named Views"),
            origin_folder(),
        ];
        root.children.extend(folders(
            &mut contents,
            root_component,
            [node::BODIES, node::SKETCHES, node::CONSTRUCTION],
        ));
        let mut joints_folder = BrowserNode::new(node::JOINTS, NodeKind::Folder, "Joints");
        joints_folder.children = joints;
        root.children.push(joints_folder);
        // Component occurrences, each with its own folders. A component placed several
        // times lists its contents under its first occurrence only.
        let mut shown: std::collections::BTreeSet<ComponentId> = Default::default();
        let mut ordinal: BTreeMap<ComponentId, usize> = BTreeMap::new();
        let mut grounded = Vec::new();
        root.children.extend(occurrence_rows(
            doc,
            root_component,
            &mut contents,
            &mut shown,
            &mut ordinal,
            &mut grounded,
            &folders,
        ));
        // Folders with content start open, like Fusion's.
        fn open_folders(node: &mut BrowserNode) {
            for child in &mut node.children {
                if child.kind == NodeKind::Folder && !child.children.is_empty() {
                    child.expanded = true;
                }
                if child.kind == NodeKind::Component {
                    open_folders(child);
                }
            }
        }
        open_folders(&mut root);
        apply_states(&mut root, states);

        let parameters = doc
            .parameters()
            .iter()
            .map(|p| {
                let dimension = if p.unit.dimension() == c360_model::Dimension::LENGTH {
                    Dimension::Length
                } else if p.unit.dimension() == c360_model::Dimension::ANGLE {
                    Dimension::Angle
                } else {
                    Dimension::Scalar
                };
                let value = doc
                    .parameter_value(p.id)
                    .map(|v| match dimension {
                        Dimension::Angle => v.to_degrees(),
                        _ => v,
                    })
                    .map_err(|e| e.to_string());
                let (source, feature) = match p.kind {
                    ParamKind::User => (ParameterSource::User, None),
                    ParamKind::Model { owner } => (
                        ParameterSource::Model,
                        owner
                            .and_then(|f| doc.feature(f))
                            .map(|n| n.feature.name.clone()),
                    ),
                };
                Parameter {
                    id: p.id,
                    name: p.name.clone(),
                    dimension,
                    expression: p.expression.clone(),
                    value,
                    comment: p.comment.clone(),
                    favorite: p.favorite,
                    source,
                    feature,
                }
            })
            .collect();

        Self {
            name: name.to_owned(),
            units,
            root,
            timeline,
            marker: doc.marker(),
            parameters,
            active_sketch: None,
            active_component: active_component_row(doc),
            grounded,
            locked_joints,
            linked: BTreeMap::new(),
        }
    }

    /// Display name of an entity, for selection fields.
    pub fn entity_name(&self, entity: EntityRef) -> String {
        match self.root.find(entity.id) {
            Some(node) if node.kind.entity_kind() == Some(entity.kind) => node.name.clone(),
            _ => {
                let (kind, _) = entity.kind.names();
                let mut c = kind.chars();
                let kind: String = c
                    .next()
                    .map(|f| f.to_uppercase().chain(c).collect())
                    .unwrap_or_default();
                kind
            }
        }
    }

    /// Look up a parameter value by name (mm or degrees).
    pub fn parameter_value(&self, name: &str) -> Option<f64> {
        self.parameters
            .iter()
            .find(|p| p.name == name)
            .and_then(|p| p.value.as_ref().ok().copied())
    }

    /// Whether a placed copy of a component is shown: every occurrence on its path that
    /// has a row is visible there (with its parents).
    pub fn instance_visible(&self, instance: &c360_model::regen::Instance) -> bool {
        instance.visible
            && instance.path.iter().all(|occ| {
                let id = occurrence_node(*occ);
                self.root.find(id).is_none() || self.is_visible(id)
            })
            && self.root.visible
    }

    /// Whether a row's own eye and those of its parents up to (not including) its
    /// component row are open: visibility inside the component, which each placed copy
    /// of the component combines with [`DesignView::instance_visible`].
    pub fn is_visible_in_component(&self, id: NodeId) -> bool {
        fn walk(node: &BrowserNode, id: NodeId) -> Option<bool> {
            if node.id == id {
                return Some(node.visible);
            }
            node.children.iter().find_map(|c| walk(c, id)).map(|v| {
                if node.kind == NodeKind::Component {
                    v
                } else {
                    v && (node.visible || !node.kind.has_visibility())
                }
            })
        }
        walk(&self.root, id).unwrap_or(false)
    }

    /// Whether a browser row is shown (its eye and every parent's eye are open).
    pub fn is_visible(&self, id: NodeId) -> bool {
        fn walk(node: &BrowserNode, id: NodeId) -> Option<bool> {
            if node.id == id {
                return Some(node.visible);
            }
            node.children
                .iter()
                .find_map(|c| walk(c, id))
                .map(|v| v && (node.visible || !node.kind.has_visibility()))
        }
        walk(&self.root, id).unwrap_or(false)
    }
}

/// Short descriptions of a feature's inputs for the timeline tooltip.
fn inputs(doc: &Document, feature: &c360_model::Feature) -> Vec<(String, String)> {
    use c360_model::FeatureKind as M;
    let param = |p: c360_model::ParamId| {
        doc.parameters()
            .get(p)
            .map_or_else(String::new, |p| p.expression.clone())
    };
    match &feature.kind {
        M::Sketch(s) => vec![(
            "Plane".into(),
            match &s.plane {
                c360_model::PlaneRef::Origin { plane, .. } => format!("{plane:?}"),
                c360_model::PlaneRef::Construction(f) => doc
                    .feature(*f)
                    .map_or_else(|| "plane".into(), |n| n.feature.name.clone()),
                c360_model::PlaneRef::Face(_) => "Face".into(),
            },
        )],
        M::Extrude(e) => {
            let mut v = vec![("Operation".into(), operation_name(e.operation).into())];
            match &e.extent {
                c360_model::feature::ExtrudeExtent::Distance { distance } => {
                    v.push(("Distance".into(), param(*distance)));
                }
                c360_model::feature::ExtrudeExtent::Symmetric { distance, .. } => {
                    v.push(("Symmetric".into(), param(*distance)));
                }
                c360_model::feature::ExtrudeExtent::TwoSides { first, second } => {
                    v.push(("Side 1".into(), param(*first)));
                    v.push(("Side 2".into(), param(*second)));
                }
                c360_model::feature::ExtrudeExtent::All => v.push(("Extent".into(), "All".into())),
                c360_model::feature::ExtrudeExtent::ToObject { .. } => {
                    v.push(("Extent".into(), "To object".into()));
                }
            }
            if let Some(t) = e.taper {
                v.push(("Taper".into(), param(t)));
            }
            v
        }
        M::Revolve(r) => {
            let mut v = vec![("Operation".into(), operation_name(r.operation).into())];
            match &r.extent {
                c360_model::feature::RevolveExtent::Full => {
                    v.push(("Angle".into(), "360 deg".into()));
                }
                c360_model::feature::RevolveExtent::Angle { angle }
                | c360_model::feature::RevolveExtent::Symmetric { angle } => {
                    v.push(("Angle".into(), param(*angle)));
                }
                c360_model::feature::RevolveExtent::TwoSides { first, second } => {
                    v.push(("Angle 1".into(), param(*first)));
                    v.push(("Angle 2".into(), param(*second)));
                }
            }
            v
        }
        _ => feature
            .parameter_slots()
            .iter()
            .map(|s| {
                let name = doc
                    .parameters()
                    .get(s.param)
                    .map_or_else(String::new, |p| p.name.clone());
                (name, param(s.param))
            })
            .collect(),
    }
}

fn apply_states(node: &mut BrowserNode, states: &NodeStates) {
    if let Some(&v) = states.visible.get(&node.id) {
        node.visible = v;
    }
    if let Some(&e) = states.expanded.get(&node.id) {
        node.expanded = e;
    }
    for c in &mut node.children {
        apply_states(c, states);
    }
}

/// The browser row of the activated component.
fn active_component_row(doc: &Document) -> NodeId {
    let active = doc.active_component();
    if active == doc.root_component() {
        return node::ROOT;
    }
    doc.components()
        .flatten()
        .into_iter()
        .find(|(_, c, _)| *c == active)
        .and_then(|(path, ..)| path.last().map(|o| occurrence_node(*o)))
        .unwrap_or(node::ROOT)
}

type Folders<'a> = dyn Fn(
        &mut BTreeMap<ComponentId, [Vec<BrowserNode>; 3]>,
        ComponentId,
        [NodeId; 3],
    ) -> Vec<BrowserNode>
    + 'a;

/// Rows for the occurrences inside `component`, recursively.
fn occurrence_rows(
    doc: &Document,
    component: ComponentId,
    contents: &mut BTreeMap<ComponentId, [Vec<BrowserNode>; 3]>,
    shown: &mut std::collections::BTreeSet<ComponentId>,
    ordinal: &mut BTreeMap<ComponentId, usize>,
    grounded: &mut Vec<NodeId>,
    folders: &Folders<'_>,
) -> Vec<BrowserNode> {
    let Some(def) = doc.components().get(component) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for occ in &def.occurrences {
        let Some(child) = doc.components().get(occ.component) else {
            continue;
        };
        let n = ordinal.entry(occ.component).or_default();
        *n += 1;
        let id = occurrence_node(occ.id);
        let mut row = BrowserNode::new(id, NodeKind::Component, &format!("{}:{n}", child.name));
        if occ.grounded {
            grounded.push(id);
        }
        // Each component's contents show once, under its first occurrence; nested
        // occurrences appear under it too (a cycle in loaded data stops here).
        if shown.insert(occ.component) {
            row.children = folders(contents, occ.component, [id + 1, id + 2, id + 3])
                .into_iter()
                .filter(|f| !f.children.is_empty())
                .collect();
            row.children.extend(occurrence_rows(
                doc,
                occ.component,
                contents,
                shown,
                ordinal,
                grounded,
                folders,
            ));
        }
        rows.push(row);
    }
    rows
}

fn origin_folder() -> BrowserNode {
    let mut origin = BrowserNode::new(node::ORIGIN, NodeKind::Origin, "Origin");
    origin.visible = false;
    origin.children = ORIGIN_ITEMS
        .iter()
        .map(|(item, kind, name)| BrowserNode {
            builtin: true,
            ..BrowserNode::new(origin_node(*item), *kind, name)
        })
        .collect();
    origin
}

/// How the dialogs name a body operation.
pub fn operation_name(op: c360_model::feature::BodyOperation) -> &'static str {
    use c360_model::feature::BodyOperation as B;
    match op {
        B::Join => "Join",
        B::Cut => "Cut",
        B::Intersect => "Intersect",
        B::NewBody => "New Body",
    }
}

/// `text` with its first letter capitalised (kernel and regeneration messages start in
/// lower case).
pub fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use c360_model::naming::OriginPlane;
    use c360_model::sketch::SketchData;
    use c360_model::{Feature as ModelFeature, FeatureKind as ModelKind, PlaneRef};

    fn doc_with_sketch() -> (Document, FeatureId) {
        let mut doc = Document::new();
        let mut data = SketchData::new(PlaneRef::Origin {
            component: doc.root_component(),
            plane: OriginPlane::XY,
        });
        data.add_rectangle([0.0, 0.0], [10.0, 5.0]);
        let id = doc
            .add_feature(ModelFeature {
                name: String::new(),
                component: doc.root_component(),
                kind: ModelKind::Sketch(data),
            })
            .unwrap();
        (doc, id)
    }

    #[test]
    fn empty_design_has_the_standard_rows() {
        let d = DesignView::empty("Untitled");
        assert_eq!(d.root.children.len(), 7);
        assert!(d.timeline.is_empty());
        let xy = origin_node(OriginItem::Plane(OriginPlane::XY));
        assert_eq!(d.root.find(xy).unwrap().name, "XY");
        assert_eq!(origin_item(xy), Some(OriginItem::Plane(OriginPlane::XY)));
    }

    #[test]
    fn projection_lists_features_bodies_and_parameters() {
        let (mut doc, sketch) = doc_with_sketch();
        doc.add_user_parameter("w", "2 in", Unit::Inch, "width")
            .unwrap();
        let regen = c360_model::regenerate(&doc, &c360_kernel::RustKernel);
        let d = DesignView::project(&doc, &regen, "Part", &NodeStates::default());
        assert_eq!(d.timeline.len(), 1);
        assert_eq!(d.timeline[0].name, "Sketch1");
        assert_eq!(d.timeline[0].health, Health::Ok);
        let row = d.root.find(feature_node(sketch)).unwrap();
        assert_eq!(row.kind, NodeKind::Sketch);
        assert_eq!(node_feature(row.id), Some(sketch));
        assert_eq!(d.parameter_value("w"), Some(50.8));
        assert!(d.is_visible(row.id));
    }

    #[test]
    fn node_states_survive_rebuilds() {
        let (doc, sketch) = doc_with_sketch();
        let regen = c360_model::regenerate(&doc, &c360_kernel::RustKernel);
        let mut states = NodeStates::default();
        states.visible.insert(feature_node(sketch), false);
        states.visible.insert(node::ORIGIN, true);
        let d = DesignView::project(&doc, &regen, "Part", &states);
        assert!(!d.is_visible(feature_node(sketch)));
        assert!(d.is_visible(origin_node(OriginItem::Plane(OriginPlane::XZ))));
    }

    #[test]
    fn body_keys_round_trip() {
        let b = BodyId {
            feature: FeatureId(77),
            index: 3,
        };
        assert_eq!(body_from_key(body_key(b)), b);
        assert_eq!(node_body(body_node(b)), Some(b));
        assert_eq!(node_feature(body_node(b)), None);
    }
}
