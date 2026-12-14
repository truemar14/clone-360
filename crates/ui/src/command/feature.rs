//! Extrude, Revolve and construction geometry: dialogs that build real timeline
//! features, with a live preview.
//!
//! The command opens a history group when it starts. While its inputs are valid, the
//! feature is added to (or, when editing, updated in) the document, so the viewport
//! shows the result as the user types. OK closes the group into one undo step; Cancel
//! aborts it, which reverts the preview and leaves no history.

use c360_model::feature::{
    BodyOperation, ExtentTarget, ExtrudeExtent, ExtrudeFeature, ExtrudeStart, RevolveExtent,
    RevolveFeature,
};
use c360_model::naming::{AxisRef, EntityKey};
use c360_model::sketch::ProfileRef;
use c360_model::{Document, Feature, FeatureId, FeatureKind, ParamId, Regeneration};

use super::{Command, CommandContext, CommandError, CommandSpec, DialogCommand};
use crate::design::{self, DesignView, Health, sentence};
use crate::selection::{EntityKind, EntityRef, PickMode};

mod construct;
pub use construct::command_for as construction_command;
pub(crate) use construct::plane_ref;

/// Which feature the command builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureType {
    /// Extrude.
    Extrude,
    /// Revolve.
    Revolve,
    /// Offset Plane.
    OffsetPlane,
    /// Plane at Angle.
    PlaneAtAngle,
    /// Midplane.
    Midplane,
    /// Plane Through Three Points.
    PlaneThreePoints,
    /// Axis Through Two Points.
    AxisTwoPoints,
    /// Axis Through Two Planes.
    AxisTwoPlanes,
    /// Point Through Three Planes.
    PointThreePlanes,
    /// Point at Edge and Plane.
    PointAxisPlane,
    /// Axis Through Cylinder/Cone/Torus.
    AxisAlong,
}

impl FeatureType {
    /// The feature type a command id builds, if it is one of these.
    pub fn for_command(id: &str) -> Option<Self> {
        Some(match id {
            "extrude" => Self::Extrude,
            "revolve" => Self::Revolve,
            "offset_plane" => Self::OffsetPlane,
            "plane_at_angle" => Self::PlaneAtAngle,
            "midplane" => Self::Midplane,
            "plane_through_three_points" => Self::PlaneThreePoints,
            "axis_through_two_points" => Self::AxisTwoPoints,
            "axis_through_two_planes" => Self::AxisTwoPlanes,
            "point_through_three_planes" => Self::PointThreePlanes,
            "point_at_edge_and_plane" => Self::PointAxisPlane,
            "axis_through_cylinder" => Self::AxisAlong,
            _ => return None,
        })
    }

    fn is_construction(self) -> bool {
        !matches!(self, Self::Extrude | Self::Revolve)
    }
}

// Field indices; they follow the specs in the registry.
mod ex {
    pub const PROFILE: usize = 0;
    pub const DIRECTION: usize = 1;
    pub const EXTENT: usize = 2;
    pub const OBJECT: usize = 3;
    pub const DISTANCE: usize = 4;
    pub const DISTANCE2: usize = 5;
    pub const TAPER: usize = 6;
    pub const FLIP: usize = 7;
    pub const OPERATION: usize = 8;
}
mod rv {
    pub const PROFILE: usize = 0;
    pub const AXIS: usize = 1;
    pub const TYPE: usize = 2;
    pub const ANGLE: usize = 3;
    pub const ANGLE2: usize = 4;
    pub const OPERATION: usize = 5;
}

pub(crate) const OPERATIONS: [BodyOperation; 4] = [
    BodyOperation::Join,
    BodyOperation::Cut,
    BodyOperation::Intersect,
    BodyOperation::NewBody,
];

/// An Extrude or Revolve command. See the [module docs](self).
#[derive(Debug)]
pub struct FeatureCommand {
    form: DialogCommand,
    kind: FeatureType,
    /// The feature being edited, if this is an edit.
    editing: Option<FeatureId>,
    /// The feature the preview lives in (the edited one, or the one added).
    preview: Option<FeatureId>,
    /// The parameter behind each value field, once one exists.
    params: [Option<ParamId>; 10],
    /// Stored profiles of an edited feature that could not be shown as picks.
    existing_profiles: Vec<ProfileRef>,
    /// Stored axis of an edited revolve, kept until the user picks another.
    existing_axis: Option<AxisRef>,
    /// The extrude's To Object pick and what it names, taken when it was picked: the
    /// preview renumbers the faces of a body it joins or cuts.
    object: Option<(EntityRef, Result<ExtentTarget, String>)>,
    /// The regeneration [`Self::object`] was last shown in.
    object_revision: Option<u64>,
    /// Inputs of the last preview, to skip unchanged frames.
    applied: Option<String>,
    /// Why the last preview could not be built.
    error: Option<String>,
    /// Marker position to restore after editing (the feature is rolled back to).
    restore_marker: Option<usize>,
    /// The edited feature as stored, for the settings the dialog does not show (start,
    /// taper, target bodies, whole-length symmetric, to-object extents).
    base: Option<FeatureKind>,
    /// The dialog's inputs when editing began, to tell an unchanged edit.
    initial: Option<String>,
}

impl FeatureCommand {
    /// Whether the Operation is New Component.
    fn new_component(&self) -> bool {
        let field = match self.kind {
            FeatureType::Extrude => ex::OPERATION,
            FeatureType::Revolve => rv::OPERATION,
            _ => return false,
        };
        self.form.choice(field) == super::assemble::NEW_COMPONENT
    }

    /// A new feature of `kind`.
    pub fn new(spec: &'static CommandSpec, kind: FeatureType) -> Self {
        Self {
            form: DialogCommand::new(spec),
            kind,
            editing: None,
            preview: None,
            params: [None; 10],
            existing_profiles: Vec::new(),
            existing_axis: None,
            object: None,
            object_revision: None,
            applied: None,
            error: None,
            restore_marker: None,
            base: None,
            initial: None,
        }
    }

    /// Edit feature `id`, prefilling the dialog from it. Returns `None` if `id` is not a
    /// feature of a type this command builds.
    pub fn edit(
        spec: &'static CommandSpec,
        id: FeatureId,
        doc: &Document,
        regen: &Regeneration,
    ) -> Option<Self> {
        let feature = &doc.feature(id)?.feature;
        let expression = |p: ParamId| {
            doc.parameters()
                .get(p)
                .map(|p| p.expression.clone())
                .unwrap_or_default()
        };
        let (kind, profiles) = match &feature.kind {
            FeatureKind::Extrude(e) => (FeatureType::Extrude, &e.profiles),
            FeatureKind::Revolve(r) => (FeatureType::Revolve, &r.profiles),
            other => {
                let mut cmd = Self::new(spec, FeatureType::Extrude);
                cmd.kind = cmd.prefill_construction(other, doc, regen)?;
                cmd.editing = Some(id);
                cmd.preview = Some(id);
                cmd.base = Some(other.clone());
                return Some(cmd);
            }
        };
        let mut cmd = Self::new(spec, kind);
        cmd.editing = Some(id);
        cmd.preview = Some(id);
        cmd.base = Some(feature.kind.clone());
        // Profiles that are still there become picks; the rest are kept as they are.
        let mut picks = Vec::new();
        for r in profiles {
            let found = regen.sketches.get(&r.sketch).and_then(|g| {
                let region = g.find_region(r)?;
                g.regions.iter().position(|x| std::ptr::eq(x, region))
            });
            match found {
                Some(i) => picks.push(design::profile_ref(r.sketch, i)),
                None => cmd.existing_profiles.push(r.clone()),
            }
        }
        let existing = (!cmd.existing_profiles.is_empty())
            .then(|| format!("{} stored profile(s)", cmd.existing_profiles.len()));
        cmd.form.set_picked(0, picks, existing);
        match &feature.kind {
            FeatureKind::Extrude(e) => {
                let (direction, extent) = match &e.extent {
                    ExtrudeExtent::Distance { distance } => {
                        cmd.set_param(ex::DISTANCE, *distance, &expression(*distance));
                        (0, 0)
                    }
                    ExtrudeExtent::TwoSides { first, second } => {
                        cmd.set_param(ex::DISTANCE, *first, &expression(*first));
                        cmd.set_param(ex::DISTANCE2, *second, &expression(*second));
                        (1, 0)
                    }
                    ExtrudeExtent::Symmetric { distance, .. } => {
                        cmd.set_param(ex::DISTANCE, *distance, &expression(*distance));
                        (2, 0)
                    }
                    ExtrudeExtent::ToObject { target } => {
                        let shown = construct::extent_entity(target, regen);
                        if let Some(e) = shown {
                            cmd.object = Some((e, Ok(target.clone())));
                            cmd.object_revision = Some(regen.revision);
                        }
                        cmd.form.set_picked(
                            ex::OBJECT,
                            shown.into_iter().collect(),
                            shown.is_none().then(|| "stored object".to_owned()),
                        );
                        (0, 1)
                    }
                    ExtrudeExtent::All => (0, 2),
                };
                if let Some(taper) = e.taper {
                    cmd.set_param(ex::TAPER, taper, &expression(taper));
                }
                cmd.form.set_choice(ex::DIRECTION, direction);
                cmd.form.set_choice(ex::EXTENT, extent);
                cmd.form.set_toggle(ex::FLIP, e.flip);
                cmd.form
                    .set_choice(ex::OPERATION, operation_index(e.operation));
            }
            FeatureKind::Revolve(r) => {
                let ty = match &r.extent {
                    RevolveExtent::Full => 0,
                    RevolveExtent::Angle { angle } => {
                        cmd.set_param(rv::ANGLE, *angle, &expression(*angle));
                        1
                    }
                    RevolveExtent::Symmetric { angle } => {
                        cmd.set_param(rv::ANGLE, *angle, &expression(*angle));
                        2
                    }
                    RevolveExtent::TwoSides { first, second } => {
                        cmd.set_param(rv::ANGLE, *first, &expression(*first));
                        cmd.set_param(rv::ANGLE2, *second, &expression(*second));
                        3
                    }
                };
                cmd.form.set_choice(rv::TYPE, ty);
                cmd.form
                    .set_choice(rv::OPERATION, operation_index(r.operation));
                cmd.existing_axis = Some(r.axis.clone());
                let axis_pick = axis_entity(&r.axis);
                let shown = axis_pick.is_some();
                cmd.form.set_picked(
                    rv::AXIS,
                    axis_pick.into_iter().collect(),
                    (!shown).then(|| "stored axis".to_owned()),
                );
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
        let name = self.form.spec().name;
        if self.editing.is_some() {
            format!("Edit {name}")
        } else {
            name.to_owned()
        }
    }

    /// The parameter for value field `field`, created or updated from its text.
    fn param(&mut self, doc: &mut Document, field: usize, angle: bool) -> Result<ParamId, String> {
        let text = self.form.text(field).trim().to_owned();
        match self.params[field] {
            Some(p) => {
                let same = doc
                    .parameters()
                    .get(p)
                    .is_some_and(|x| x.expression == text);
                if !same {
                    doc.set_parameter_expression(p, &text)
                        .map_err(|e| e.to_string())?;
                }
                Ok(p)
            }
            None => {
                let p = if angle {
                    doc.angle(&text)
                } else {
                    doc.length(&text)
                }
                .map_err(|e| e.to_string())?;
                self.params[field] = Some(p);
                Ok(p)
            }
        }
    }

    fn profiles(&self, regen: &Regeneration, field: usize) -> Vec<ProfileRef> {
        let mut out: Vec<ProfileRef> = self
            .form
            .picked(field)
            .iter()
            .filter_map(|e| {
                let (sketch, region) = design::profile_of(*e)?;
                Some(
                    regen
                        .sketches
                        .get(&sketch)?
                        .regions
                        .get(region)?
                        .reference
                        .clone(),
                )
            })
            .collect();
        if self.form.keeps_existing(field) {
            // Stored profiles that could not be shown stay until the user picks anew.
            out.extend(self.existing_profiles.iter().cloned());
        }
        out
    }

    /// Build the feature definition from the dialog.
    fn build(&mut self, cx: &mut CommandContext<'_>) -> Result<FeatureKind, String> {
        if self.kind.is_construction() {
            return self.build_construction(cx);
        }
        match self.kind {
            FeatureType::Extrude => {
                let profiles = self.profiles(cx.regen, ex::PROFILE);
                if profiles.is_empty() {
                    return Err("Select a profile".into());
                }
                let base = match &self.base {
                    Some(FeatureKind::Extrude(e)) => Some(e.clone()),
                    _ => None,
                };
                let extent = match (
                    self.form.choice(ex::EXTENT),
                    self.form.choice(ex::DIRECTION),
                ) {
                    (2, _) => ExtrudeExtent::All,
                    (1, 0) => ExtrudeExtent::ToObject {
                        target: self.object_target(base.as_ref())?,
                    },
                    (1, _) => return Err("To Object extrudes go one side".into()),
                    (_, 1) => ExtrudeExtent::TwoSides {
                        first: self.param(cx.document, ex::DISTANCE, false)?,
                        second: self.param(cx.document, ex::DISTANCE2, false)?,
                    },
                    (_, 2) => ExtrudeExtent::Symmetric {
                        distance: self.param(cx.document, ex::DISTANCE, false)?,
                        whole_length: matches!(
                            base.as_ref().map(|b| &b.extent),
                            Some(ExtrudeExtent::Symmetric {
                                whole_length: true,
                                ..
                            })
                        ),
                    },
                    _ => ExtrudeExtent::Distance {
                        distance: self.param(cx.document, ex::DISTANCE, false)?,
                    },
                };
                Ok(FeatureKind::Extrude(ExtrudeFeature {
                    profiles,
                    start: base
                        .as_ref()
                        .map_or(ExtrudeStart::Profile, |b| b.start.clone()),
                    extent,
                    flip: self.form.toggle(ex::FLIP),
                    taper: self.taper(cx.document)?,
                    operation: OPERATIONS[self.form.choice(ex::OPERATION).min(3)],
                    targets: base.map(|b| b.targets).unwrap_or_default(),
                }))
            }
            FeatureType::Revolve => {
                let profiles = self.profiles(cx.regen, rv::PROFILE);
                if profiles.is_empty() {
                    return Err("Select a profile".into());
                }
                let axis = match self.form.picked(rv::AXIS).first() {
                    Some(e) => axis_ref(*e, cx.document, cx.regen)
                        .ok_or("The axis must be an origin axis or a sketch line")?,
                    None => self
                        .existing_axis
                        .clone()
                        .filter(|_| self.form.keeps_existing(rv::AXIS))
                        .ok_or("Select an axis")?,
                };
                let extent = match self.form.choice(rv::TYPE) {
                    1 => RevolveExtent::Angle {
                        angle: self.param(cx.document, rv::ANGLE, true)?,
                    },
                    2 => RevolveExtent::Symmetric {
                        angle: self.param(cx.document, rv::ANGLE, true)?,
                    },
                    3 => RevolveExtent::TwoSides {
                        first: self.param(cx.document, rv::ANGLE, true)?,
                        second: self.param(cx.document, rv::ANGLE2, true)?,
                    },
                    _ => RevolveExtent::Full,
                };
                let targets = match &self.base {
                    Some(FeatureKind::Revolve(r)) => r.targets.clone(),
                    _ => Vec::new(),
                };
                Ok(FeatureKind::Revolve(RevolveFeature {
                    profiles,
                    axis,
                    extent,
                    operation: OPERATIONS[self.form.choice(rv::OPERATION).min(3)],
                    targets,
                }))
            }
            _ => unreachable!("construction features are built above"),
        }
    }

    /// What a To Object extrude stops at: the pick, or the stored target of an edited
    /// extrude that cannot be shown.
    fn object_target(&self, base: Option<&ExtrudeFeature>) -> Result<ExtentTarget, String> {
        match &self.object {
            Some((_, target)) => target.clone(),
            None => match base.map(|b| &b.extent) {
                Some(ExtrudeExtent::ToObject { target })
                    if self.form.keeps_existing(ex::OBJECT) =>
                {
                    Ok(target.clone())
                }
                _ => Err("Select a face, plane or point to extrude to".into()),
            },
        }
    }

    /// The taper angle's parameter, or `None` for no taper. An edited extrude keeps its
    /// own taper parameter even at zero, so expressions that use it stay linked.
    fn taper(&mut self, doc: &mut Document) -> Result<Option<ParamId>, String> {
        let p = self.param(doc, ex::TAPER, true)?;
        let value = doc.parameters().value(p).map_err(|e| e.to_string())?;
        let stored = matches!(&self.base, Some(FeatureKind::Extrude(e)) if e.taper == Some(p));
        Ok((stored || value.abs() > 1e-12).then_some(p))
    }

    /// Take a new To Object pick, and show the taken one as an entity of the current
    /// regeneration once per regeneration.
    fn track_object(&mut self, cx: &mut CommandContext<'_>) {
        if self.kind != FeatureType::Extrude {
            return;
        }
        let picked = self.form.picked(ex::OBJECT).first().copied();
        let Some(e) = picked else {
            self.object = None;
            return;
        };
        match &self.object {
            Some((shown, target)) if *shown == e => {
                if self.object_revision == Some(cx.regen.revision) {
                    return;
                }
                self.object_revision = Some(cx.regen.revision);
                let Some(now) = target
                    .as_ref()
                    .ok()
                    .and_then(|t| construct::extent_entity(t, cx.regen))
                else {
                    return;
                };
                if now == e {
                    return;
                }
                self.form.set_picked(ex::OBJECT, vec![now], None);
                if self.form.active_field() == Some(ex::OBJECT) {
                    cx.selection.deselect(e);
                    cx.selection.pick(now, PickMode::Add);
                }
                if let Some((shown, _)) = &mut self.object {
                    *shown = now;
                }
            }
            _ => {
                let target = construct::extent_target(e, cx.document, cx.regen).and_then(|t| {
                    // Faces the preview made are no target; faces it only split or
                    // trimmed still name the feature that made them.
                    let own = self.preview.is_some_and(|p| match &t {
                        ExtentTarget::Plane(c360_model::naming::PlaneRef::Face(r)) => {
                            matches!(&r.key, EntityKey::Face(k) if k.feature == p)
                        }
                        _ => false,
                    });
                    if own {
                        Err("Pick a face that this extrude does not make".into())
                    } else {
                        Ok(t)
                    }
                });
                self.object = Some((e, target));
                self.object_revision = Some(cx.regen.revision);
            }
        }
    }

    /// Bring the preview feature up to date with the dialog.
    fn sync_preview(&mut self, cx: &mut CommandContext<'_>) {
        self.track_object(cx);
        if self.form.validate_inputs(cx.design).is_err() {
            return;
        }
        let key = self.form.inputs_key();
        if self.applied.as_deref() == Some(key.as_str()) {
            return;
        }
        self.applied = Some(key);
        let kind = match self.build(cx) {
            Ok(kind) => kind,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let result = match self.preview {
            Some(id) => match cx.document.feature(id) {
                Some(node) => {
                    let mut feature = node.feature.clone();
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

pub(crate) fn operation_index(op: BodyOperation) -> usize {
    OPERATIONS.iter().position(|o| *o == op).unwrap_or(3)
}

/// The axis a pick names: an origin axis or a sketch line.
pub(crate) fn axis_ref(e: EntityRef, doc: &Document, regen: &Regeneration) -> Option<AxisRef> {
    if let Some((sketch, line)) = design::sketch_entity_of(e) {
        let geometry = regen.sketches.get(&sketch)?;
        let solver = *geometry.entities.get(&line)?;
        return matches!(
            geometry.sketch.entity(solver).map(|x| &x.kind),
            Some(c360_sketch::EntityKind::Line { .. })
        )
        .then_some(AxisRef::SketchLine { sketch, line });
    }
    match design::origin_item(e.id) {
        Some(design::OriginItem::Axis(axis)) if e.kind == EntityKind::Construction => {
            Some(AxisRef::Origin {
                component: doc.active_component(),
                axis,
            })
        }
        _ => None,
    }
}

/// The pick that shows a stored axis, if it can be shown.
pub(crate) fn axis_entity(axis: &AxisRef) -> Option<EntityRef> {
    match axis {
        AxisRef::Origin { axis, .. } => Some(EntityRef::new(
            EntityKind::Construction,
            design::origin_node(design::OriginItem::Axis(*axis)),
        )),
        AxisRef::SketchLine { sketch, line } => Some(design::sketch_entity_ref(*sketch, *line)),
        _ => None,
    }
}

impl Command for FeatureCommand {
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
            // Show the stored picks of the first field.
            cx.selection.clear();
            for e in self.form.picked(0).to_vec() {
                cx.selection.pick(e, PickMode::Add);
            }
            self.applied = Some(self.form.inputs_key());
            self.initial = self.applied.clone();
        } else if !self.kind.is_construction()
            && let Some(only) = preselected_profile(cx)
        {
            // One profile in sight (or in the selected sketch): pick it, as Fusion does.
            cx.selection.clear();
            cx.selection.pick(only, PickMode::Add);
        }
        self.form.begin(cx);
        // With the profile given, a new revolve goes straight on to its axis.
        if self.kind == FeatureType::Revolve
            && self.editing.is_none()
            && !self.form.picked(rv::PROFILE).is_empty()
            && self.form.picked(rv::AXIS).is_empty()
        {
            self.form.focus(rv::AXIS, cx);
        }
        self.sync_preview(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        self.form.update(ui, cx);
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
        self.form.sync_selection(cx);
        self.sync_preview(cx);
        if cx.document.revision() != cx.regen.revision {
            // The inputs changed in this very frame: check the result before keeping it.
            return Err(CommandError::Unavailable(
                "Updating the preview, try again".into(),
            ));
        }
        if self.editing.is_some() && self.initial.as_deref() == Some(&self.form.inputs_key()) {
            // Nothing changed: leave no history step (this also rolls the marker forward).
            cx.document.abort_group();
            DialogCommand::release_selection(cx);
            return Ok(());
        }
        self.validate(cx.design)?;
        self.drop_unused_params(cx.document);
        if self.new_component()
            && let Some(id) = self.preview
            && let Err(e) = super::assemble::into_new_component(cx.document, id)
        {
            return Err(CommandError::Unavailable(sentence(&e.to_string())));
        }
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

/// The profile to start with when nothing usable is selected: the only closed region of
/// the selected sketch or, with nothing selected, of the newest sketch.
pub(crate) fn preselected_profile(cx: &CommandContext<'_>) -> Option<EntityRef> {
    let sketch = match cx.selection.selected() {
        [] => cx.document.timeline().iter().rev().copied().find(|f| {
            cx.regen.sketches.contains_key(f) && cx.design.is_visible(design::feature_node(*f))
        })?,
        [e] if e.kind == EntityKind::Sketch => design::node_feature(e.id)?,
        _ => return None,
    };
    let geometry = cx.regen.sketches.get(&sketch)?;
    (geometry.regions.len() == 1).then(|| design::profile_ref(sketch, 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::registry;
    use crate::shell::Shell;
    use crate::shell::tests::sketch_document;
    use c360_core_math::Tolerance;
    use c360_kernel::{ModelingKernel, RustKernel};
    use c360_model::naming::OriginAxis;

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

    fn start(shell: &mut Shell, id: &str) -> FeatureCommand {
        let spec = registry::find(id).unwrap();
        let mut cmd = FeatureCommand::new(spec, FeatureType::for_command(id).unwrap());
        with_cx(shell, |cx| cmd.begin(cx));
        cmd
    }

    #[test]
    fn extrude_previews_live_and_commits_as_one_step() {
        let mut shell = Shell::new(sketch_document(), "Test");
        let mut cmd = start(&mut shell, "extrude");
        // The only profile is picked and previewed at the default 10 mm.
        assert_eq!(shell.document.timeline().len(), 2);
        assert!((volume(&shell) - 40.0 * 20.0 * 10.0).abs() < 1e-6);
        cmd.form_mut().set_text(ex::DISTANCE, "25 mm");
        with_cx(&mut shell, |cx| cmd.sync_preview(cx));
        assert!((volume(&shell) - 40.0 * 20.0 * 25.0).abs() < 1e-6);
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        assert_eq!(shell.document.timeline().len(), 2);
        assert!(shell.document.undo().unwrap());
        assert_eq!(
            shell.document.timeline().len(),
            1,
            "one undo removes it all"
        );
        assert_eq!(shell.document.parameters().len(), 0, "and its parameter");
    }

    #[test]
    fn a_selected_sketch_hands_over_its_profile() {
        let mut shell = Shell::new(sketch_document(), "Test");
        let sketch = shell.document.timeline()[0];
        shell.selection.pick(
            EntityRef::new(EntityKind::Sketch, design::feature_node(sketch)),
            PickMode::Replace,
        );
        let cmd = start(&mut shell, "extrude");
        assert_eq!(
            cmd.form.picked(ex::PROFILE),
            [design::profile_ref(sketch, 0)]
        );
        assert_eq!(shell.document.timeline().len(), 2, "previewed");
    }

    #[test]
    fn a_feature_added_while_rolled_back_lands_at_the_marker() {
        let mut shell = Shell::new(sketch_document(), "Test");
        let mut first = start(&mut shell, "extrude");
        with_cx(&mut shell, |cx| first.commit(cx)).unwrap();
        let later = shell.document.timeline()[1];
        shell.document.set_marker(1).unwrap();
        shell.sync();
        let mut middle = start(&mut shell, "extrude");
        middle.form_mut().set_choice(ex::DIRECTION, 2);
        with_cx(&mut shell, |cx| {
            middle.sync_preview(cx);
        });
        with_cx(&mut shell, |cx| middle.commit(cx)).unwrap();
        let timeline = shell.document.timeline().to_vec();
        assert_eq!(timeline.len(), 3);
        assert_eq!(
            timeline[2], later,
            "inserted before the rolled-back feature"
        );
        assert_eq!(shell.document.marker(), 2);
        shell.document.roll_to_end().unwrap();
        shell.sync();
        assert_eq!(
            shell.regen.bodies.len(),
            2,
            "both compute when rolled forward"
        );
    }

    #[test]
    fn editing_keeps_settings_the_dialog_does_not_show() {
        let mut doc = sketch_document();
        let sketch = doc.timeline()[0];
        let regen = c360_model::regenerate(&doc, &RustKernel);
        let profile = regen.sketches[&sketch].regions[0].reference.clone();
        let distance = doc.length("10 mm").unwrap();
        let taper = doc.angle("0 deg").unwrap();
        doc.add_feature(Feature {
            name: String::new(),
            component: doc.root_component(),
            kind: FeatureKind::Extrude(ExtrudeFeature {
                profiles: vec![profile],
                start: ExtrudeStart::Profile,
                extent: ExtrudeExtent::Symmetric {
                    distance,
                    whole_length: true,
                },
                flip: false,
                taper: Some(taper),
                operation: BodyOperation::NewBody,
                targets: Vec::new(),
            }),
        })
        .unwrap();
        let mut shell = Shell::new(doc, "Test");
        let id = shell.document.timeline()[1];
        let spec = registry::find("extrude").unwrap();
        let mut edit = FeatureCommand::edit(spec, id, &shell.document, &shell.regen).unwrap();
        with_cx(&mut shell, |cx| edit.begin(cx));
        edit.form_mut().set_text(ex::DISTANCE, "20 mm");
        with_cx(&mut shell, |cx| edit.sync_preview(cx));
        with_cx(&mut shell, |cx| edit.commit(cx)).unwrap();
        let FeatureKind::Extrude(e) = &shell.document.feature(id).unwrap().feature.kind else {
            panic!("still an extrude");
        };
        assert!(matches!(
            e.extent,
            ExtrudeExtent::Symmetric {
                whole_length: true,
                ..
            }
        ));
        assert_eq!(e.taper, Some(taper));
        assert!(
            (volume(&shell) - 40.0 * 20.0 * 20.0).abs() < 1e-6,
            "{}",
            volume(&shell)
        );
    }

    #[test]
    fn extrude_to_a_face_it_cuts_then_taper_it() {
        use c360_model::naming::{OriginPlane, PlaneRef};
        use c360_topology::geom::FaceSurface;
        let mut doc = crate::shell::tests::box_document();
        let mut square = c360_model::sketch::SketchData::new(PlaneRef::Origin {
            component: doc.root_component(),
            plane: OriginPlane::XZ,
        });
        square.add_rectangle([18.0, 8.0], [22.0, 12.0]);
        doc.add_feature(Feature {
            name: String::new(),
            component: doc.root_component(),
            kind: FeatureKind::Sketch(square),
        })
        .unwrap();
        let mut shell = Shell::new(doc, "Test");
        let sketch = shell.document.timeline()[2];
        // The box's far cap, 10 mm from the sketch plane.
        let body = &shell.regen.bodies[0];
        let (cap, _) = body
            .solid
            .faces()
            .find(|(f, _)| match body.solid.face_surface(*f) {
                Some(FaceSurface::Plane(p)) => p.frame.origin.y.abs() > 5.0,
                _ => false,
            })
            .unwrap();
        let cap = design::topo_ref(EntityKind::Face, body.id, cap.index());
        shell.selection.pick(
            EntityRef::new(EntityKind::Sketch, design::feature_node(sketch)),
            PickMode::Replace,
        );
        let mut cmd = start(&mut shell, "extrude");
        cmd.form_mut().set_choice(ex::EXTENT, 1);
        cmd.form_mut().set_choice(ex::OPERATION, 1);
        with_cx(&mut shell, |cx| {
            cmd.form.focus(ex::OBJECT, cx);
            cx.selection.clear();
            cx.selection.pick(cap, PickMode::Add);
            cmd.form.sync_selection(cx);
            cmd.sync_preview(cx);
        });
        // A few more frames: the cut renumbers the cap's face, the pick follows it.
        for _ in 0..3 {
            with_cx(&mut shell, |cx| {
                cmd.form.sync_selection(cx);
                cmd.sync_preview(cx);
            });
        }
        assert!(cmd.error.is_none(), "{:?}", cmd.error);
        let cut = 8000.0 - 16.0 * 10.0;
        assert!((volume(&shell) - cut).abs() < 1e-6, "{}", volume(&shell));
        let shown = cmd.form.picked(ex::OBJECT)[0];
        let (b, f) = design::topo_of(shown).unwrap();
        let solid = &shell.regen.body(b).unwrap().solid;
        assert!(
            matches!(
                solid.face_surface(c360_topology::FaceId::new(f)),
                Some(FaceSurface::Plane(p)) if p.frame.origin.y.abs() > 5.0
            ),
            "the pick still shows the cap"
        );
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();

        // Edit it: the stored face is shown, and a taper narrows the cut.
        let id = shell.document.timeline()[3];
        let spec = registry::find("extrude").unwrap();
        let mut edit = FeatureCommand::edit(spec, id, &shell.document, &shell.regen).unwrap();
        assert_eq!(edit.form.choice(ex::EXTENT), 1);
        assert_eq!(edit.form.picked(ex::OBJECT).len(), 1);
        with_cx(&mut shell, |cx| edit.begin(cx));
        edit.form_mut().set_text(ex::TAPER, "-5 deg");
        with_cx(&mut shell, |cx| edit.sync_preview(cx));
        assert!(edit.error.is_none(), "{:?}", edit.error);
        with_cx(&mut shell, |cx| edit.commit(cx)).unwrap();
        let top = 4.0 - 20.0 * 5f64.to_radians().tan();
        let frustum = 10.0 / 3.0 * (16.0 + top * top + 4.0 * top);
        assert!(
            (volume(&shell) - (8000.0 - frustum)).abs() < 1e-6,
            "{}",
            volume(&shell)
        );
        let FeatureKind::Extrude(e) = &shell.document.feature(id).unwrap().feature.kind else {
            panic!("still an extrude");
        };
        assert!(e.taper.is_some());
        assert!(matches!(e.extent, ExtrudeExtent::ToObject { .. }));
    }

    #[test]
    fn an_unchanged_edit_leaves_no_history_step() {
        let mut shell = Shell::new(sketch_document(), "Test");
        let mut cmd = start(&mut shell, "extrude");
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        let label = shell.document.history().undo_label().map(str::to_owned);
        let id = shell.document.timeline()[1];
        shell.document.set_marker(0).unwrap();
        shell.sync();
        let spec = registry::find("extrude").unwrap();
        let mut edit = FeatureCommand::edit(spec, id, &shell.document, &shell.regen).unwrap();
        with_cx(&mut shell, |cx| edit.begin(cx));
        assert_eq!(shell.document.marker(), 2);
        with_cx(&mut shell, |cx| edit.commit(cx)).unwrap();
        assert_eq!(shell.document.marker(), 0, "marker back where it was");
        assert_eq!(
            shell.document.history().undo_label().map(str::to_owned),
            Some("Move timeline marker".to_owned()),
            "the marker move stays the last step, nothing after it ({label:?})"
        );
    }

    #[test]
    fn a_revolve_axis_must_be_a_line() {
        let mut shell = Shell::new(sketch_document(), "Test");
        let sketch = shell.document.timeline()[0];
        let mut cmd = start(&mut shell, "revolve");
        let point = design::sketch_entity_ref(sketch, c360_model::sketch::SketchData::ORIGIN);
        shell.selection.pick(point, PickMode::Replace);
        with_cx(&mut shell, |cx| {
            cmd.form.sync_selection(cx);
            cmd.sync_preview(cx);
        });
        assert_eq!(
            cmd.error.as_deref(),
            Some("The axis must be an origin axis or a sketch line")
        );
    }

    #[test]
    fn cancelling_leaves_no_trace() {
        let mut shell = Shell::new(sketch_document(), "Test");
        let before = shell.document.history().undo_label().map(str::to_owned);
        let mut cmd = start(&mut shell, "extrude");
        assert_eq!(shell.document.timeline().len(), 2);
        with_cx(&mut shell, |cx| cmd.cancel(cx));
        assert_eq!(shell.document.timeline().len(), 1);
        assert!(shell.regen.bodies.is_empty());
        assert_eq!(shell.document.parameters().len(), 0);
        assert_eq!(
            shell.document.history().undo_label().map(str::to_owned),
            before
        );
    }

    #[test]
    fn a_bad_distance_is_reported_and_blocks_ok() {
        let mut shell = Shell::new(sketch_document(), "Test");
        let mut cmd = start(&mut shell, "extrude");
        cmd.form_mut().set_text(ex::DISTANCE, "nope mm");
        with_cx(&mut shell, |cx| cmd.sync_preview(cx));
        assert!(cmd.validate(&shell.design).is_err());
        assert!(with_cx(&mut shell, |cx| cmd.commit(cx)).is_err());
    }

    #[test]
    fn editing_an_extrude_changes_it_in_place() {
        let mut shell = Shell::new(sketch_document(), "Test");
        let mut cmd = start(&mut shell, "extrude");
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        let id = shell.document.timeline()[1];
        // Something after it, so editing rolls the marker back.
        shell
            .document
            .add_feature(Feature {
                name: String::new(),
                component: shell.document.root_component(),
                kind: shell
                    .document
                    .feature(shell.document.timeline()[0])
                    .unwrap()
                    .feature
                    .kind
                    .clone(),
            })
            .unwrap();
        shell.sync();
        let spec = registry::find("extrude").unwrap();
        let mut edit = FeatureCommand::edit(spec, id, &shell.document, &shell.regen).unwrap();
        assert_eq!(edit.form_mut().text(ex::DISTANCE), "10 mm");
        assert_eq!(edit.form_mut().picked(ex::PROFILE).len(), 1);
        with_cx(&mut shell, |cx| edit.begin(cx));
        assert_eq!(shell.document.marker(), 2, "rolled back to the feature");
        edit.form_mut().set_text(ex::DISTANCE, "5 mm");
        edit.form_mut().set_choice(ex::OPERATION, 3);
        with_cx(&mut shell, |cx| edit.sync_preview(cx));
        with_cx(&mut shell, |cx| edit.commit(cx)).unwrap();
        assert_eq!(shell.document.marker(), 3, "rolled forward again");
        assert_eq!(shell.document.timeline().len(), 3);
        assert!((volume(&shell) - 40.0 * 20.0 * 5.0).abs() < 1e-6);
        assert_eq!(
            shell.document.parameters().len(),
            1,
            "the edit reuses the parameter"
        );
        assert!(shell.document.undo().unwrap());
        shell.sync();
        assert!((volume(&shell) - 40.0 * 20.0 * 10.0).abs() < 1e-6);
    }

    #[test]
    fn revolve_about_an_origin_axis() {
        let mut shell = Shell::new(sketch_document(), "Test");
        let mut cmd = start(&mut shell, "revolve");
        assert!(cmd.hint().contains("axis"), "{}", cmd.hint());
        let axis = axis_entity(&AxisRef::Origin {
            component: shell.document.root_component(),
            axis: OriginAxis::X,
        })
        .unwrap();
        shell.selection.pick(axis, PickMode::Replace);
        with_cx(&mut shell, |cx| {
            cmd.form.sync_selection(cx);
            cmd.sync_preview(cx);
        });
        assert_eq!(cmd.form.picked(rv::AXIS), [axis]);
        assert!(cmd.error.is_none(), "{:?}", cmd.error);
        let full = std::f64::consts::PI * 20.0 * 20.0 * 40.0;
        assert!(
            (volume(&shell) - full).abs() / full < 1e-3,
            "{}",
            volume(&shell)
        );
        cmd.form_mut().set_choice(rv::TYPE, 1);
        with_cx(&mut shell, |cx| cmd.sync_preview(cx));
        assert!(
            (volume(&shell) - full / 4.0).abs() / full < 1e-3,
            "{}",
            volume(&shell)
        );
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        let spec = registry::find("revolve").unwrap();
        let id = shell.document.timeline()[1];
        let mut edit = FeatureCommand::edit(spec, id, &shell.document, &shell.regen).unwrap();
        assert_eq!(edit.form_mut().picked(rv::AXIS), [axis]);
        assert_eq!(edit.form_mut().choice(rv::TYPE), 1);
        assert_eq!(edit.form_mut().text(rv::ANGLE), "90 deg");
    }
}
