//! Fillet, Chamfer, Shell, Draft and Thread: dialogs that change existing bodies (or,
//! for a cosmetic thread, annotate their faces), with a live preview, editable from the
//! timeline.
//!
//! These work like [`FeatureCommand`](super::FeatureCommand): a history group opens when
//! the command starts, the feature is added (or updated, when editing) as the inputs
//! change, OK closes the group into one undo step and Cancel aborts it.
//!
//! What sets them apart is that the preview changes the very edges and faces the user
//! picks: a rounded edge is gone once the fillet shows. So every pick is turned into a
//! persistent [`TopoRef`] when it is made, and after each regeneration the picks are shown
//! again from those references: an edge that is still there as itself, a rounded edge as
//! the fillet faces made from it, and a removed face (shell) not at all but still counted
//! in its field.

use c360_model::Regeneration;
use c360_model::feature::{
    ChamferFeature, ChamferKind, DraftFeature, FilletFeature, ShellFeature, ThreadFeature,
    ThreadSpec,
};
use c360_model::naming::{EntityKey, FaceRole, TopoRef};
use c360_model::{BodyId, Document, Feature, FeatureId, FeatureKind, ParamId, PlaneRef};
use c360_topology::{EdgeId, FaceId};

use super::{Command, CommandContext, CommandError, CommandSpec, DialogCommand};
use crate::design::{self, DesignView, Health, sentence};
use crate::selection::{EntityKind, EntityRef, PickMode};

/// Which feature the command builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifyType {
    /// Fillet.
    Fillet,
    /// Chamfer.
    Chamfer,
    /// Shell.
    Shell,
    /// Draft.
    Draft,
    /// Thread.
    Thread,
}

impl ModifyType {
    /// The feature type a command id builds, if it is one of these.
    pub fn for_command(id: &str) -> Option<Self> {
        match id {
            "fillet" => Some(Self::Fillet),
            "chamfer" => Some(Self::Chamfer),
            "shell" => Some(Self::Shell),
            "draft" => Some(Self::Draft),
            "thread" => Some(Self::Thread),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Fillet => "Fillet",
            Self::Chamfer => "Chamfer",
            Self::Shell => "Shell",
            Self::Draft => "Draft",
            Self::Thread => "Thread",
        }
    }

    /// The selection fields, by index.
    fn pick_fields(self) -> &'static [usize] {
        match self {
            Self::Fillet => &[fl::EDGES],
            Self::Chamfer => &[ch::EDGES],
            Self::Shell => &[sh::FACES],
            Self::Draft => &[dr::PLANE, dr::FACES],
            Self::Thread => &[th::FACES],
        }
    }
}

// Field indices; they follow the specs in the registry.
mod fl {
    pub const EDGES: usize = 0;
    pub const RADIUS: usize = 1;
}
mod ch {
    pub const EDGES: usize = 0;
    pub const TYPE: usize = 1;
    pub const DISTANCE: usize = 2;
    pub const DISTANCE2: usize = 3;
    pub const ANGLE: usize = 4;
}
mod sh {
    pub const FACES: usize = 0;
    pub const THICKNESS: usize = 1;
    pub const DIRECTION: usize = 2;
    /// Not a field: the zero inside thickness of an outward shell.
    pub const ZERO: usize = 3;
}
mod th {
    pub const FACES: usize = 0;
    pub const MODELED: usize = 1;
    pub const SIZE: usize = 2;
    pub const FULL: usize = 3;
    pub const LENGTH: usize = 4;
}
mod dr {
    pub const PLANE: usize = 0;
    pub const FACES: usize = 1;
    pub const ANGLE: usize = 2;
    pub const FLIP: usize = 3;
}

/// What one pick stands for.
#[derive(Debug, Clone, PartialEq)]
enum Pick {
    /// A face or edge of a body.
    Topo(TopoRef),
    /// A whole body (shell).
    Body(BodyId),
    /// Something that does not change when bodies regenerate (an origin plane).
    Fixed(EntityRef),
}

/// The picks of one selection field.
#[derive(Debug, Default)]
struct Picks {
    /// The dialog field.
    field: usize,
    /// What the field holds, in pick order.
    refs: Vec<Pick>,
    /// The entities that show `refs` in the current regeneration, and what each stands
    /// for. References with nothing to show are in `refs` only.
    shown: Vec<(EntityRef, Vec<Pick>)>,
    /// How many entities the field showed last, to tell when the user clears it.
    last_len: usize,
}

impl Picks {
    fn new(field: usize) -> Self {
        Self {
            field,
            ..Self::default()
        }
    }

    fn visible(&self) -> Vec<&Pick> {
        self.shown.iter().flat_map(|(_, p)| p).collect()
    }

    fn hidden(&self) -> usize {
        let visible = self.visible();
        self.refs.iter().filter(|r| !visible.contains(r)).count()
    }
}

/// A Fillet, Chamfer, Shell or Draft command. See the [module docs](self).
#[derive(Debug)]
pub struct ModifyCommand {
    form: DialogCommand,
    kind: ModifyType,
    /// The feature being edited, if this is an edit.
    editing: Option<FeatureId>,
    /// The feature the preview lives in (the edited one, or the one added).
    preview: Option<FeatureId>,
    /// The parameter behind each value field, once one exists.
    params: [Option<ParamId>; 5],
    /// The selection fields.
    picks: Vec<Picks>,
    /// The regeneration `picks[..].shown` refers to.
    shown_revision: Option<u64>,
    /// The feature and expressions of the last preview, to skip unchanged frames.
    applied: Option<String>,
    /// Why the last preview could not be built.
    error: Option<String>,
    /// Marker position to restore after editing.
    restore_marker: Option<usize>,
    /// The first preview key of an edit, to tell an unchanged edit.
    initial: Option<String>,
}

impl ModifyCommand {
    /// A new feature of `kind`.
    pub fn new(spec: &'static CommandSpec, kind: ModifyType) -> Self {
        Self {
            form: DialogCommand::new(spec),
            kind,
            editing: None,
            preview: None,
            params: [None; 5],
            picks: kind.pick_fields().iter().map(|f| Picks::new(*f)).collect(),
            shown_revision: None,
            applied: None,
            error: None,
            restore_marker: None,
            initial: None,
        }
    }

    /// Edit feature `id`, prefilling the dialog from it. Returns `None` if `id` is not a
    /// feature of a type this command builds.
    pub fn edit(spec: &'static CommandSpec, id: FeatureId, doc: &Document) -> Option<Self> {
        let feature = &doc.feature(id)?.feature;
        let kind = match &feature.kind {
            FeatureKind::Fillet(_) => ModifyType::Fillet,
            FeatureKind::Chamfer(_) => ModifyType::Chamfer,
            FeatureKind::Shell(_) => ModifyType::Shell,
            FeatureKind::Draft(_) => ModifyType::Draft,
            FeatureKind::Thread(_) => ModifyType::Thread,
            _ => return None,
        };
        if ModifyType::for_command(spec.id) != Some(kind) {
            return None;
        }
        let mut cmd = Self::new(spec, kind);
        cmd.editing = Some(id);
        cmd.preview = Some(id);
        let expression = |p: ParamId| {
            doc.parameters()
                .get(p)
                .map(|p| p.expression.clone())
                .unwrap_or_default()
        };
        let topo = |refs: &[TopoRef]| refs.iter().cloned().map(Pick::Topo).collect::<Vec<_>>();
        match &feature.kind {
            FeatureKind::Fillet(f) => {
                cmd.picks[0].refs = topo(&f.edges);
                cmd.set_param(fl::RADIUS, f.radius, &expression(f.radius));
            }
            FeatureKind::Chamfer(c) => {
                cmd.picks[0].refs = topo(&c.edges);
                let ty = match &c.kind {
                    ChamferKind::EqualDistance { distance } => {
                        cmd.set_param(ch::DISTANCE, *distance, &expression(*distance));
                        0
                    }
                    ChamferKind::TwoDistances { first, second } => {
                        cmd.set_param(ch::DISTANCE, *first, &expression(*first));
                        cmd.set_param(ch::DISTANCE2, *second, &expression(*second));
                        1
                    }
                    ChamferKind::DistanceAngle { distance, angle } => {
                        cmd.set_param(ch::DISTANCE, *distance, &expression(*distance));
                        cmd.set_param(ch::ANGLE, *angle, &expression(*angle));
                        2
                    }
                };
                cmd.form.set_choice(ch::TYPE, ty);
            }
            FeatureKind::Shell(s) => {
                let mut refs = topo(&s.faces);
                refs.extend(s.bodies.iter().copied().map(Pick::Body));
                cmd.picks[0].refs = refs;
                let inside = doc.parameter_value(s.inside_thickness).unwrap_or(0.0);
                match s.outside_thickness {
                    Some(out) if inside.abs() < 1e-9 => {
                        cmd.params[sh::ZERO] = Some(s.inside_thickness);
                        cmd.set_param(sh::THICKNESS, out, &expression(out));
                        cmd.form.set_choice(sh::DIRECTION, 1);
                    }
                    _ => {
                        let p = s.inside_thickness;
                        cmd.set_param(sh::THICKNESS, p, &expression(p));
                    }
                }
            }
            FeatureKind::Draft(d) => {
                cmd.picks[0].refs = vec![plane_pick(&d.plane)];
                cmd.picks[1].refs = topo(&d.faces);
                cmd.set_param(dr::ANGLE, d.angle, &expression(d.angle));
                cmd.form.set_toggle(dr::FLIP, d.flip);
            }
            FeatureKind::Thread(t) => {
                cmd.picks[0].refs = topo(&t.faces);
                cmd.form.set_toggle(th::MODELED, t.spec.modeled);
                let size = c360_model::threads::find(&t.spec.designation).map(|s| s.designation);
                if let Some(i) = c360_model::threads::SIZES
                    .iter()
                    .position(|s| Some(s.designation) == size)
                {
                    cmd.form.set_choice(th::SIZE, i);
                }
                cmd.form.set_toggle(th::FULL, t.full_length);
                if let Some(length) = t.length {
                    cmd.set_param(th::LENGTH, length, &expression(length));
                }
            }
            _ => {}
        }
        Some(cmd)
    }

    /// The dialog's fields.
    pub fn form_mut(&mut self) -> &mut DialogCommand {
        &mut self.form
    }

    fn set_param(&mut self, field: usize, param: ParamId, expression: &str) {
        self.params[field] = Some(param);
        self.form.set_text(field, expression);
    }

    fn label(&self) -> String {
        match self.editing {
            Some(_) => format!("Edit {}", self.kind.name()),
            None => self.kind.name().to_owned(),
        }
    }

    /// The parameter for value field `field`, created or updated from its text.
    fn param(&mut self, doc: &mut Document, field: usize, angle: bool) -> Result<ParamId, String> {
        let text = self.form.text(field).trim().to_owned();
        self.param_from(doc, field, &text, angle)
    }

    fn param_from(
        &mut self,
        doc: &mut Document,
        slot: usize,
        text: &str,
        angle: bool,
    ) -> Result<ParamId, String> {
        match self.params[slot] {
            Some(p) => {
                let same = doc
                    .parameters()
                    .get(p)
                    .is_some_and(|x| x.expression == text);
                if !same {
                    doc.set_parameter_expression(p, text)
                        .map_err(|e| e.to_string())?;
                }
                Ok(p)
            }
            None => {
                let p = if angle {
                    doc.angle(text)
                } else {
                    doc.length(text)
                }
                .map_err(|e| e.to_string())?;
                self.params[slot] = Some(p);
                Ok(p)
            }
        }
    }

    /// Show every field's references as entities of the current regeneration, once per
    /// regeneration.
    fn remap(&mut self, cx: &mut CommandContext<'_>) {
        if self.shown_revision == Some(cx.regen.revision) {
            return;
        }
        self.shown_revision = Some(cx.regen.revision);
        let active = self.form.active_field();
        for picks in &mut self.picks {
            let old: Vec<EntityRef> = picks.shown.iter().map(|(e, _)| *e).collect();
            picks.shown.clear();
            for r in &picks.refs {
                for e in show(r, cx.regen, self.preview) {
                    match picks.shown.iter_mut().find(|(x, _)| *x == e) {
                        Some((_, list)) => list.push(r.clone()),
                        None => picks.shown.push((e, vec![r.clone()])),
                    }
                }
            }
            let entities: Vec<EntityRef> = picks.shown.iter().map(|(e, _)| *e).collect();
            let hidden = picks.hidden();
            let label = (hidden > 0).then(|| match self.kind {
                ModifyType::Shell => format!("{hidden} removed face(s)"),
                _ => format!("{hidden} stored selection(s)"),
            });
            picks.last_len = entities.len();
            self.form.set_picked(picks.field, entities.clone(), label);
            if active == Some(picks.field) {
                // Swap the field's old entities in the selection for the new ones, keeping
                // anything the user picked meanwhile.
                for e in &old {
                    cx.selection.deselect(*e);
                }
                for e in entities {
                    cx.selection.pick(e, PickMode::Add);
                }
            }
        }
    }

    /// Take the dialog's picks: drop references the user deselected, add new picks.
    fn collect(&mut self, cx: &CommandContext<'_>) {
        for picks in &mut self.picks {
            let picked = self.form.picked(picks.field).to_vec();
            let cleared = picked.is_empty() && picks.last_len > 0;
            let old_visible: Vec<Pick> = picks.visible().into_iter().cloned().collect();
            picks.shown.retain(|(e, _)| picked.contains(e));
            for e in &picked {
                if !picks.shown.iter().any(|(x, _)| x == e) {
                    let new = pick_of(*e, cx, self.preview);
                    picks.shown.push((*e, new));
                }
            }
            let visible: Vec<Pick> = picks.visible().into_iter().cloned().collect();
            if cleared {
                picks.refs.clear();
            } else {
                picks
                    .refs
                    .retain(|r| visible.contains(r) || !old_visible.contains(r));
            }
            for r in visible {
                if !picks.refs.contains(&r) {
                    picks.refs.push(r);
                }
            }
            picks.last_len = picked.len();
        }
    }

    fn refs(&self, index: usize) -> &[Pick] {
        self.picks.get(index).map_or(&[], |p| &p.refs)
    }

    fn topo_refs(&self, index: usize) -> Vec<TopoRef> {
        self.refs(index)
            .iter()
            .filter_map(|p| match p {
                Pick::Topo(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    }

    /// Build the feature definition from the dialog.
    fn build(&mut self, cx: &mut CommandContext<'_>) -> Result<FeatureKind, String> {
        match self.kind {
            ModifyType::Fillet => {
                let edges = self.topo_refs(0);
                if edges.is_empty() {
                    return Err("Select edges to round".into());
                }
                Ok(FeatureKind::Fillet(FilletFeature {
                    edges,
                    radius: self.param(cx.document, fl::RADIUS, false)?,
                    tangent_chain: true,
                }))
            }
            ModifyType::Chamfer => {
                let edges = self.topo_refs(0);
                if edges.is_empty() {
                    return Err("Select edges to bevel".into());
                }
                let kind = match self.form.choice(ch::TYPE) {
                    1 => ChamferKind::TwoDistances {
                        first: self.param(cx.document, ch::DISTANCE, false)?,
                        second: self.param(cx.document, ch::DISTANCE2, false)?,
                    },
                    2 => ChamferKind::DistanceAngle {
                        distance: self.param(cx.document, ch::DISTANCE, false)?,
                        angle: self.param(cx.document, ch::ANGLE, true)?,
                    },
                    _ => ChamferKind::EqualDistance {
                        distance: self.param(cx.document, ch::DISTANCE, false)?,
                    },
                };
                Ok(FeatureKind::Chamfer(ChamferFeature {
                    edges,
                    kind,
                    tangent_chain: true,
                }))
            }
            ModifyType::Shell => {
                let faces = self.topo_refs(0);
                let bodies: Vec<BodyId> = self
                    .refs(0)
                    .iter()
                    .filter_map(|p| match p {
                        Pick::Body(b) => Some(*b),
                        _ => None,
                    })
                    .collect();
                if faces.is_empty() && bodies.is_empty() {
                    return Err("Select faces to remove or a body".into());
                }
                let thickness = self.param(cx.document, sh::THICKNESS, false)?;
                let (inside, outside) = if self.form.choice(sh::DIRECTION) == 1 {
                    let zero = self.param_from(cx.document, sh::ZERO, "0 mm", false)?;
                    (zero, Some(thickness))
                } else {
                    (thickness, None)
                };
                Ok(FeatureKind::Shell(ShellFeature {
                    faces,
                    bodies,
                    inside_thickness: inside,
                    outside_thickness: outside,
                }))
            }
            ModifyType::Draft => {
                let plane = self
                    .refs(dr::PLANE)
                    .first()
                    .ok_or("Select the pull direction: a plane or a flat face")?;
                let plane = plane_ref(plane, cx.document)
                    .ok_or("The pull direction must be a plane or a flat face")?;
                let faces = self.topo_refs(dr::FACES);
                if faces.is_empty() {
                    return Err("Select faces to draft".into());
                }
                Ok(FeatureKind::Draft(DraftFeature {
                    faces,
                    plane,
                    angle: self.param(cx.document, dr::ANGLE, true)?,
                    flip: self.form.toggle(dr::FLIP),
                }))
            }
            ModifyType::Thread => {
                let faces = self.topo_refs(th::FACES);
                if faces.is_empty() {
                    return Err("Select cylindrical faces to thread".into());
                }
                let size = c360_model::threads::SIZES
                    .get(self.form.choice(th::SIZE))
                    .ok_or("Pick a thread size")?;
                let full_length = self.form.toggle(th::FULL);
                let length = if full_length {
                    None
                } else {
                    Some(self.param(cx.document, th::LENGTH, false)?)
                };
                Ok(FeatureKind::Thread(ThreadFeature {
                    faces,
                    spec: ThreadSpec {
                        standard: size.standard,
                        designation: size.designation.to_owned(),
                        class: String::new(),
                        modeled: self.form.toggle(th::MODELED),
                    },
                    full_length,
                    length,
                }))
            }
        }
    }

    /// Bring the preview feature up to date with the dialog.
    fn sync_preview(&mut self, cx: &mut CommandContext<'_>) {
        if self.form.validate_inputs(cx.design).is_err() {
            return;
        }
        let kind = match self.build(cx) {
            Ok(kind) => kind,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        self.error = None;
        let expressions: Vec<String> = self
            .params
            .iter()
            .flatten()
            .filter_map(|p| cx.document.parameters().get(*p))
            .map(|p| p.expression.clone())
            .collect();
        let key = format!("{kind:?}|{expressions:?}");
        if self.editing.is_some() && self.initial.is_none() {
            // The stored feature, as the dialog reads it back: no change to apply.
            self.initial = Some(key.clone());
            self.applied = Some(key);
            return;
        }
        if self.applied.as_deref() == Some(key.as_str()) {
            return;
        }
        self.applied = Some(key);
        let result = match self.preview {
            Some(id) => match cx.document.feature(id) {
                Some(node) => {
                    let mut feature = node.feature.clone();
                    if feature.kind == kind {
                        // Only an expression changed; the parameter edit already applies.
                        return;
                    }
                    feature.kind = kind;
                    cx.document.update_feature(id, feature)
                }
                None => Err(c360_model::ModelError::FeatureNotFound(id)),
            },
            None => cx
                .document
                .add_feature(Feature {
                    name: String::new(),
                    component: cx.document.active_component(),
                    kind,
                })
                .map(|id| {
                    self.preview = Some(id);
                }),
        };
        self.error = result.err().map(|e| e.to_string());
    }

    /// The preview feature's state in the last regeneration.
    fn health(&self, design: &DesignView) -> Option<(Health, Option<String>)> {
        let id = self.preview?;
        design
            .timeline
            .iter()
            .find(|f| f.id == id)
            .map(|f| (f.health, f.message.clone()))
    }

    /// Delete parameters this command created that the final feature does not use.
    fn drop_unused_params(&self, doc: &mut Document) {
        let used = self
            .preview
            .and_then(|id| doc.feature(id))
            .map(|n| n.feature.parameters())
            .unwrap_or_default();
        for p in self.params.iter().flatten() {
            if !used.contains(p) {
                let _ = doc.delete_parameter(*p);
            }
        }
    }
}

/// What entity `e` of the current regeneration stands for. Picks of what the preview
/// itself made (an edge along a fillet) are not inputs and give nothing.
fn pick_of(e: EntityRef, cx: &CommandContext<'_>, preview: Option<FeatureId>) -> Vec<Pick> {
    let topo = match (e.kind, design::topo_of(e)) {
        (EntityKind::Edge, Some((body, i))) => cx.regen.edge_ref(body, EdgeId::new(i)),
        (EntityKind::Face, Some((body, i))) => cx.regen.face_ref(body, FaceId::new(i)),
        (EntityKind::Body, _) => {
            return design::node_body(e.id)
                .filter(|b| cx.regen.body(*b).is_some())
                .map(Pick::Body)
                .into_iter()
                .collect();
        }
        _ => return vec![Pick::Fixed(e)],
    };
    topo.filter(|t| preview.is_none_or(|p| !t.features().contains(&p)))
        .map(Pick::Topo)
        .into_iter()
        .collect()
}

/// The entities that show `pick` in `regen`: the entity itself while it is there, the
/// faces the preview made from a consumed edge, or nothing.
fn show(pick: &Pick, regen: &Regeneration, preview: Option<FeatureId>) -> Vec<EntityRef> {
    match pick {
        Pick::Fixed(e) => vec![*e],
        Pick::Body(b) => regen
            .body(*b)
            .map(|_| EntityRef::new(EntityKind::Body, design::body_node(*b)))
            .into_iter()
            .collect(),
        Pick::Topo(t) => match &t.key {
            EntityKey::Edge(key) => {
                if let Some((b, e, false)) = regen.resolve_edge(t) {
                    return vec![design::topo_ref(EntityKind::Edge, b, e.index())];
                }
                let Some(preview) = preview else {
                    return Vec::new();
                };
                regen
                    .bodies
                    .iter()
                    .flat_map(|b| {
                        b.faces.iter().filter_map(move |(f, k)| {
                            let from = matches!(
                                &k.role,
                                FaceRole::FromEdge { edge, .. } if **edge == *key
                            );
                            (k.feature == preview && from)
                                .then(|| design::topo_ref(EntityKind::Face, b.id, f.index()))
                        })
                    })
                    .collect()
            }
            EntityKey::Face(_) => match regen.resolve_face(t) {
                Some((b, f, false)) => vec![design::topo_ref(EntityKind::Face, b, f.index())],
                _ => Vec::new(),
            },
            _ => Vec::new(),
        },
    }
}

/// The pick that shows a stored plane.
fn plane_pick(plane: &PlaneRef) -> Pick {
    match plane {
        PlaneRef::Origin { plane, .. } => Pick::Fixed(EntityRef::new(
            EntityKind::Construction,
            design::origin_node(design::OriginItem::Plane(*plane)),
        )),
        PlaneRef::Construction(f) => Pick::Fixed(EntityRef::new(
            EntityKind::Construction,
            design::feature_node(*f),
        )),
        PlaneRef::Face(t) => Pick::Topo(t.clone()),
    }
}

/// The plane a pick names: an origin or construction plane, or a body face.
fn plane_ref(pick: &Pick, doc: &Document) -> Option<PlaneRef> {
    match pick {
        Pick::Topo(t) => matches!(t.key, EntityKey::Face(_)).then(|| PlaneRef::Face(t.clone())),
        Pick::Fixed(e) if e.kind == EntityKind::Construction => {
            if let Some(design::OriginItem::Plane(plane)) = design::origin_item(e.id) {
                return Some(PlaneRef::Origin {
                    component: doc.active_component(),
                    plane,
                });
            }
            let f = design::node_feature(e.id)?;
            matches!(
                doc.feature(f).map(|n| &n.feature.kind),
                Some(FeatureKind::ConstructionPlane(_))
            )
            .then_some(PlaneRef::Construction(f))
        }
        _ => None,
    }
}

impl Command for ModifyCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.form.spec()
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        cx.document.begin_group(&self.label());
        if let Some(id) = self.editing {
            // Roll back to just after the feature, as Fusion does while editing.
            let marker = cx.document.marker();
            if let Some(i) = cx.document.timeline().iter().position(|f| *f == id)
                && marker != i + 1
            {
                self.restore_marker = Some(marker);
                let _ = cx.document.set_marker(i + 1);
            }
        }
        self.remap(cx);
        if self.editing.is_some() {
            // Show the stored picks of the first field.
            cx.selection.clear();
            let first = self.picks[0].field;
            for e in self.form.picked(first).to_vec() {
                cx.selection.pick(e, PickMode::Add);
            }
        }
        self.form.begin(cx);
        self.collect(cx);
        // A draft with its plane given goes straight on to the faces.
        if self.kind == ModifyType::Draft
            && self.editing.is_none()
            && !self.refs(dr::PLANE).is_empty()
            && self.refs(dr::FACES).is_empty()
        {
            self.form.focus(dr::FACES, cx);
        }
        self.sync_preview(cx);
        if self.editing.is_some() && self.initial.is_none() {
            // The stored feature could not be read back; any OK applies the dialog.
            self.initial = Some(String::new());
        }
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        self.remap(cx);
        self.form.update(ui, cx);
        self.collect(cx);
        self.sync_preview(cx);
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, sentence(e));
        } else if let Some((Health::Error | Health::Warning, Some(message))) =
            self.health(cx.design)
        {
            ui.colored_label(ui.visuals().warn_fg_color, sentence(&message));
        }
    }

    fn hint(&self) -> String {
        self.form.hint()
    }

    fn validate(&self, design: &DesignView) -> Result<(), CommandError> {
        self.form.validate_inputs(design)?;
        if let Some(e) = &self.error {
            return Err(CommandError::Unavailable(e.clone()));
        }
        match self.health(design) {
            Some((Health::Error, message)) => Err(CommandError::Unavailable(
                message.map_or_else(|| "The feature fails to compute".into(), |m| sentence(&m)),
            )),
            None => Err(CommandError::Unavailable("Nothing to create yet".into())),
            _ => Ok(()),
        }
    }

    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError> {
        self.remap(cx);
        self.form.sync_selection(cx);
        self.collect(cx);
        self.sync_preview(cx);
        if cx.document.revision() != cx.regen.revision {
            return Err(CommandError::Unavailable(
                "Updating the preview, try again".into(),
            ));
        }
        if self.editing.is_some() && self.initial.is_some() && self.initial == self.applied {
            // Nothing changed: leave no history step (this also rolls the marker forward).
            cx.document.abort_group();
            DialogCommand::release_selection(cx);
            return Ok(());
        }
        self.validate(cx.design)?;
        self.drop_unused_params(cx.document);
        if let Some(marker) = self.restore_marker.take() {
            let _ = cx
                .document
                .set_marker(marker.min(cx.document.timeline().len()));
        }
        cx.document.end_group();
        let name = self
            .preview
            .and_then(|id| cx.document.feature(id))
            .map(|n| n.feature.name.clone())
            .unwrap_or_default();
        *cx.message = Some(if self.editing.is_some() {
            format!("Edited {name}")
        } else {
            format!("Created {name}")
        });
        DialogCommand::release_selection(cx);
        Ok(())
    }

    fn cancel(&mut self, cx: &mut CommandContext<'_>) {
        cx.document.abort_group();
        DialogCommand::release_selection(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::registry;
    use crate::shell::Shell;
    use crate::shell::tests::box_document;
    use c360_core_math::{Tolerance, Vector3};
    use c360_kernel::{ModelingKernel, RustKernel};
    use c360_model::naming::OriginPlane;
    use c360_topology::geom::FaceSurface;
    use std::f64::consts::PI;

    fn with_cx<T>(shell: &mut Shell, f: impl FnOnce(&mut CommandContext<'_>) -> T) -> T {
        let mut message = None;
        let out = f(&mut CommandContext {
            regen: &shell.regen,
            design: &shell.design,
            document: &mut shell.document,
            selection: &mut shell.selection,
            message: &mut message,
        });
        shell.sync();
        out
    }

    /// One dialog frame without drawing it.
    fn frame(shell: &mut Shell, cmd: &mut ModifyCommand) {
        with_cx(shell, |cx| {
            cmd.remap(cx);
            cmd.form.sync_selection(cx);
            cmd.collect(cx);
            cmd.sync_preview(cx);
        });
    }

    fn volume(shell: &Shell) -> f64 {
        shell
            .regen
            .bodies
            .iter()
            .map(|b| {
                RustKernel
                    .mass_properties(&b.solid, Tolerance::DEFAULT)
                    .unwrap()
                    .volume
            })
            .sum()
    }

    fn start(shell: &mut Shell, id: &str) -> ModifyCommand {
        let spec = registry::find(id).unwrap();
        let mut cmd = ModifyCommand::new(spec, ModifyType::for_command(id).unwrap());
        with_cx(shell, |cx| cmd.begin(cx));
        cmd
    }

    /// A straight edge of the box running along `dir`.
    fn edge_along(shell: &Shell, dir: Vector3, skip: usize) -> EntityRef {
        let body = &shell.regen.bodies[0];
        let (e, _) = body
            .solid
            .edges()
            .filter(|(_, edge)| edge.curve.tangent_at(edge.t_start).cross(&dir).norm() < 1e-9)
            .nth(skip)
            .unwrap();
        design::topo_ref(EntityKind::Edge, body.id, e.index())
    }

    /// The flat faces of the box facing along `n`.
    fn faces_facing(shell: &Shell, n: Vector3) -> Vec<EntityRef> {
        let body = &shell.regen.bodies[0];
        body.solid
            .faces()
            .filter(|(f, face)| match body.solid.face_surface(*f) {
                Some(FaceSurface::Plane(p)) => {
                    let z = p.frame.z.into_inner();
                    let z = if face.same_sense { z } else { -z };
                    (z - n).norm() < 1e-9
                }
                _ => false,
            })
            .map(|(f, _)| design::topo_ref(EntityKind::Face, body.id, f.index()))
            .collect()
    }

    fn health(shell: &Shell, cmd: &ModifyCommand) -> Health {
        cmd.health(&shell.design).unwrap().0
    }

    const BOX: f64 = 40.0 * 20.0 * 10.0;

    /// Material a fillet of radius `r` takes off a right-angled edge of length `l`.
    fn round_off(r: f64, l: f64) -> f64 {
        r * r * (1.0 - PI / 4.0) * l
    }

    #[test]
    fn fillet_previews_shows_its_picks_and_commits_as_one_step() {
        let mut shell = Shell::new(box_document(), "Test");
        let params = shell.document.parameters().len();
        let edge = edge_along(&shell, Vector3::x(), 0);
        shell.selection.pick(edge, PickMode::Replace);
        let mut cmd = start(&mut shell, "fillet");
        assert_eq!(shell.document.timeline().len(), 3, "previewed");
        assert!((volume(&shell) - (BOX - round_off(2.0, 40.0))).abs() < 1e-3);
        frame(&mut shell, &mut cmd);
        // The rounded edge is gone; its fillet face stands for it.
        let picked = cmd.form.picked(fl::EDGES).to_vec();
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].kind, EntityKind::Face);
        assert_eq!(shell.selection.selected(), picked.as_slice());

        cmd.form_mut().set_text(fl::RADIUS, "3 mm");
        frame(&mut shell, &mut cmd);
        frame(&mut shell, &mut cmd);
        assert!((volume(&shell) - (BOX - round_off(3.0, 40.0))).abs() < 1e-3);
        assert_eq!(cmd.refs(0).len(), 1, "still the one edge");

        // A second edge, parallel to the first, picked on the preview.
        let other = edge_along(&shell, Vector3::x(), 1);
        shell.selection.pick(other, PickMode::Add);
        frame(&mut shell, &mut cmd);
        frame(&mut shell, &mut cmd);
        assert_eq!(cmd.refs(0).len(), 2);
        assert_eq!(health(&shell, &cmd), Health::Ok);
        assert!((volume(&shell) - (BOX - 2.0 * round_off(3.0, 40.0))).abs() < 1e-3);

        // Deselecting a fillet face drops its edge.
        let face = cmd.form.picked(fl::EDGES)[0];
        shell.selection.deselect(face);
        frame(&mut shell, &mut cmd);
        frame(&mut shell, &mut cmd);
        assert_eq!(cmd.refs(0).len(), 1);
        assert!((volume(&shell) - (BOX - round_off(3.0, 40.0))).abs() < 1e-3);

        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        assert_eq!(shell.document.timeline().len(), 3);
        assert!(shell.document.undo().unwrap());
        assert_eq!(shell.document.timeline().len(), 2, "one undo removes it");
        assert_eq!(shell.document.parameters().len(), params, "and its radius");
    }

    #[test]
    fn a_fillet_is_edited_from_the_timeline() {
        let mut shell = Shell::new(box_document(), "Test");
        let edge = edge_along(&shell, Vector3::x(), 0);
        shell.selection.pick(edge, PickMode::Replace);
        let mut cmd = start(&mut shell, "fillet");
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        let id = shell.document.timeline()[2];
        let undo = shell.document.history().undo_label().map(str::to_owned);

        // Opened and closed unchanged: no history step.
        let spec = registry::find("fillet").unwrap();
        let mut edit = ModifyCommand::edit(spec, id, &shell.document).unwrap();
        with_cx(&mut shell, |cx| edit.begin(cx));
        frame(&mut shell, &mut edit);
        assert_eq!(
            edit.form.picked(fl::EDGES).len(),
            1,
            "the stored edge shows"
        );
        assert_eq!(edit.form.text(fl::RADIUS), "2 mm");
        with_cx(&mut shell, |cx| edit.commit(cx)).unwrap();
        assert_eq!(
            shell.document.history().undo_label().map(str::to_owned),
            undo
        );

        let mut edit = ModifyCommand::edit(spec, id, &shell.document).unwrap();
        with_cx(&mut shell, |cx| edit.begin(cx));
        edit.form_mut().set_text(fl::RADIUS, "1 mm");
        frame(&mut shell, &mut edit);
        frame(&mut shell, &mut edit);
        with_cx(&mut shell, |cx| edit.commit(cx)).unwrap();
        assert!((volume(&shell) - (BOX - round_off(1.0, 40.0))).abs() < 1e-3);
        assert_eq!(shell.document.timeline().len(), 3);

        // Through the shell, the way the timeline opens it.
        let ctx = egui::Context::default();
        shell.edit_feature(&ctx, id);
        assert_eq!(shell.active_command().unwrap().spec().id, "fillet");
        shell.cancel_active();
    }

    #[test]
    fn picking_a_face_rounds_its_edges() {
        let mut shell = Shell::new(box_document(), "Test");
        let face = faces_facing(&shell, Vector3::x())[0];
        shell.selection.pick(face, PickMode::Replace);
        let mut cmd = start(&mut shell, "fillet");
        cmd.form_mut().set_text(fl::RADIUS, "1 mm");
        frame(&mut shell, &mut cmd);
        frame(&mut shell, &mut cmd);
        assert_eq!(health(&shell, &cmd), Health::Ok);
        // The 20 × 10 end face loses its four edges to the fillet.
        assert!(volume(&shell) < BOX - round_off(1.0, 50.0));
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
    }

    #[test]
    fn chamfer_by_distance_and_angle() {
        let mut shell = Shell::new(box_document(), "Test");
        let edge = edge_along(&shell, Vector3::x(), 0);
        shell.selection.pick(edge, PickMode::Replace);
        let mut cmd = start(&mut shell, "chamfer");
        assert!((volume(&shell) - (BOX - 0.5 * 40.0)).abs() < 1e-3);
        cmd.form_mut().set_choice(ch::TYPE, 2);
        cmd.form_mut().set_text(ch::DISTANCE, "2 mm");
        cmd.form_mut().set_text(ch::ANGLE, "45 deg");
        frame(&mut shell, &mut cmd);
        frame(&mut shell, &mut cmd);
        assert!((volume(&shell) - (BOX - 0.5 * 4.0 * 40.0)).abs() < 1e-3);
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
    }

    #[test]
    fn shell_keeps_its_removed_face_while_previewing() {
        let mut shell = Shell::new(box_document(), "Test");
        let mut faces = faces_facing(&shell, Vector3::y());
        faces.extend(faces_facing(&shell, -Vector3::y()));
        shell.selection.pick(faces[0], PickMode::Replace);
        let mut cmd = start(&mut shell, "shell");
        frame(&mut shell, &mut cmd);
        // The 40 × 20 face is open; walls 2 mm thick around a 36 × 16 × 8 pocket.
        assert!((volume(&shell) - (BOX - 36.0 * 16.0 * 8.0)).abs() < 1e-3);
        // What is left of the face is the rim of the walls, which stands for it.
        assert_eq!(cmd.form.picked(sh::FACES).len(), 1);
        assert_eq!(cmd.refs(0).len(), 1);
        assert!(cmd.validate(&shell.design).is_ok());
        cmd.form_mut().set_text(sh::THICKNESS, "1 mm");
        frame(&mut shell, &mut cmd);
        frame(&mut shell, &mut cmd);
        assert!((volume(&shell) - (BOX - 38.0 * 18.0 * 9.0)).abs() < 1e-3);
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();

        // Outward: the body keeps its size inside and grows a skin.
        let id = shell.document.timeline()[2];
        let spec = registry::find("shell").unwrap();
        let mut edit = ModifyCommand::edit(spec, id, &shell.document).unwrap();
        with_cx(&mut shell, |cx| edit.begin(cx));
        frame(&mut shell, &mut edit);
        assert_eq!(edit.refs(0).len(), 1);
        edit.form_mut().set_choice(sh::DIRECTION, 1);
        frame(&mut shell, &mut edit);
        frame(&mut shell, &mut edit);
        assert_eq!(health(&shell, &edit), Health::Ok);
        assert!(volume(&shell) > 1000.0);
        with_cx(&mut shell, |cx| edit.commit(cx)).unwrap();
    }

    #[test]
    fn draft_tilts_side_faces_from_an_origin_plane() {
        let mut shell = Shell::new(box_document(), "Test");
        let mut cmd = start(&mut shell, "draft");
        let plane = EntityRef::new(
            EntityKind::Construction,
            design::origin_node(design::OriginItem::Plane(OriginPlane::XZ)),
        );
        shell.selection.pick(plane, PickMode::Add);
        frame(&mut shell, &mut cmd);
        assert_eq!(cmd.form.active_field(), Some(dr::FACES), "on to the faces");
        let mut sides = faces_facing(&shell, Vector3::x());
        sides.extend(faces_facing(&shell, -Vector3::x()));
        for e in sides {
            shell.selection.pick(e, PickMode::Add);
        }
        cmd.form_mut().set_text(dr::ANGLE, "5 deg");
        frame(&mut shell, &mut cmd);
        frame(&mut shell, &mut cmd);
        assert_eq!(health(&shell, &cmd), Health::Ok);
        // Both ends lean in (or out) by 10 tan 5° over the height: a trapezoid prism.
        let change = 20.0 * 10.0 * 10.0 * (5.0f64).to_radians().tan();
        assert!(
            (volume(&shell) - BOX).abs() - change < 1e-3,
            "{}",
            volume(&shell)
        );
        assert!((volume(&shell) - BOX).abs() > 1.0);
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
    }

    #[test]
    fn thread_a_drilled_hole_and_edit_it() {
        use c360_model::feature::{HoleExtent, HoleFeature, HoleKind, PlaneDefinition};
        use c360_model::naming::PointRef;
        let mut doc = box_document();
        let add = |doc: &mut Document, kind| {
            doc.add_feature(Feature {
                name: String::new(),
                component: doc.root_component(),
                kind,
            })
            .unwrap()
        };
        let distance = doc.length("10 mm").unwrap();
        let ground = PlaneRef::Origin {
            component: doc.root_component(),
            plane: OriginPlane::XZ,
        };
        let top = add(
            &mut doc,
            FeatureKind::ConstructionPlane(PlaneDefinition::Offset {
                plane: ground,
                distance,
            }),
        );
        let mut points = c360_model::sketch::SketchData::new(PlaneRef::Construction(top));
        let point = points.add_point(20.0, 10.0);
        let sketch = add(&mut doc, FeatureKind::Sketch(points));
        let (diameter, tip_angle) = (doc.length("5 mm").unwrap(), doc.angle("118 deg").unwrap());
        add(
            &mut doc,
            FeatureKind::Hole(HoleFeature {
                face: PlaneRef::Construction(top),
                positions: vec![PointRef::SketchPoint { sketch, point }],
                kind: HoleKind::Simple,
                diameter,
                extent: HoleExtent::ThroughAll,
                tip_angle,
                targets: Vec::new(),
                tap: None,
                flip: false,
            }),
        );
        let mut shell = Shell::new(doc, "Test");
        let body = &shell.regen.bodies[0];
        let bore = body
            .solid
            .faces()
            .find(|(f, _)| matches!(body.solid.face_surface(*f), Some(FaceSurface::Cylinder(_))))
            .map(|(f, _)| design::topo_ref(EntityKind::Face, body.id, f.index()))
            .unwrap();
        let mut cmd = start(&mut shell, "thread");
        with_cx(&mut shell, |cx| cx.selection.pick(bore, PickMode::Add));
        frame(&mut shell, &mut cmd);
        assert!(cmd.error.is_none(), "{:?}", cmd.error);
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        let id = *shell.document.timeline().last().unwrap();
        assert_eq!(shell.regen.status(id), &c360_model::FeatureStatus::Ok);
        let FeatureKind::Thread(t) = &shell.document.feature(id).unwrap().feature.kind else {
            panic!("a thread");
        };
        assert_eq!(t.spec.designation, "M6x1");
        assert_eq!(t.faces.len(), 1);

        let spec = registry::find("thread").unwrap();
        let mut edit = ModifyCommand::edit(spec, id, &shell.document).unwrap();
        with_cx(&mut shell, |cx| edit.begin(cx));
        assert_eq!(edit.form.picked(th::FACES), [bore], "the face shows again");
        edit.form_mut().set_toggle(th::MODELED, true);
        frame(&mut shell, &mut edit);
        with_cx(&mut shell, |cx| edit.commit(cx)).unwrap();
        assert!(matches!(
            shell.regen.status(id),
            c360_model::FeatureStatus::Warning(_)
        ));
    }
}
