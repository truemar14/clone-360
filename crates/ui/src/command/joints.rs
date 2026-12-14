//! Joint commands: Joint, As-built Joint, Joint Origin, Rigid Group, Drive Joints and
//! Motion Link.
//!
//! Joint and As-built Joint keep a live preview like Move/Copy: one history group stays
//! open, the joint is rebuilt in it whenever an input changes, and regeneration solves
//! the assembly so component one is shown where the joint puts it. On OK the solved
//! placements are written into the same group, so undo takes back the joint and the move
//! together. Drive Joints solves with the asked value and writes the placements; it adds
//! nothing to the timeline, as in Fusion.

use std::collections::BTreeMap;

use c360_core_math::Rigid3;
use c360_model::assembly::{self, Assembly, Drive, Request};
use c360_model::joint::{
    Dof, DofLimits, JointDof, JointFeature, JointGeometry, JointOriginFeature, JointSide,
    JointType, MotionLinkFeature, RigidGroupFeature, Snap,
};
use c360_model::{
    ComponentId, Document, Feature, FeatureId, FeatureKind, OccurrenceId, ParamId, Placement,
    Regeneration, Unit,
};

use super::{Command, CommandContext, CommandError, CommandSpec, DialogCommand};
use crate::design::{self, DesignView, sentence};
use crate::selection::{EntityKind, EntityRef};

/// Field indices of Joint.
pub(crate) mod jt {
    pub const ONE: usize = 0;
    pub const TWO: usize = 1;
    pub const TYPE: usize = 2;
    pub const ANGLE: usize = 3;
    pub const OFFSET: usize = 4;
    pub const FLIP: usize = 5;
    pub const MIN: usize = 6;
    pub const MAX: usize = 7;
    pub const REST: usize = 8;
}

/// Field indices of As-built Joint.
pub(crate) mod ab {
    pub const COMPONENTS: usize = 0;
    pub const TYPE: usize = 1;
    pub const POSITION: usize = 2;
}

/// Field indices of Joint Origin.
pub(crate) mod jo {
    pub const SNAP: usize = 0;
    pub const ANGLE: usize = 1;
    pub const OFFSET: usize = 2;
    pub const FLIP: usize = 3;
}

/// Field indices of Drive Joints.
pub(crate) mod dj {
    pub const JOINT: usize = 0;
    pub const ROTATION: usize = 1;
    pub const DISTANCE: usize = 2;
}

/// Field indices of Motion Link.
pub(crate) mod ml {
    pub const JOINTS: usize = 0;
    pub const FIRST: usize = 1;
    pub const SECOND: usize = 2;
    pub const REVERSE: usize = 3;
}

/// One side of a joint as picked: the occurrence path, the geometry, and the component.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Picked {
    pub path: Vec<OccurrenceId>,
    pub geometry: JointGeometry,
    pub component: ComponentId,
    /// The geometry's joint frame in its component's space.
    pub frame: Rigid3,
}

/// The occurrence path of a pick on `component` (its `instance`, 0 meaning the first).
fn instance_path(regen: &Regeneration, component: ComponentId, instance: u32) -> Option<usize> {
    if instance == 0 {
        return regen.primary_instance(component);
    }
    let i = instance as usize;
    (regen.instances.get(i)?.component == component).then_some(i)
}

/// The joint feature behind a Joint row, and its kind.
pub(crate) fn joint_feature(e: EntityRef, doc: &Document) -> Option<(FeatureId, &FeatureKind)> {
    if !matches!(e.kind, EntityKind::Joint | EntityKind::Feature) {
        return None;
    }
    let id = design::node_feature(e.id)?;
    Some((id, &doc.feature(id)?.feature.kind))
}

/// A joint origin from a face, edge or vertex pick, or a Joint Origin row.
pub(crate) fn pick_side(
    e: EntityRef,
    doc: &Document,
    regen: &Regeneration,
) -> Result<Picked, String> {
    use c360_model::regen::joints::{edge_frame, face_frame};
    if let Some((id, FeatureKind::JointOrigin(_))) = joint_feature(e, doc) {
        let component = doc.feature(id).map(|n| n.feature.component).ok_or("gone")?;
        let i = regen
            .primary_instance(component)
            .ok_or("its component is not placed")?;
        let frame = *regen
            .joint_origins
            .get(&id)
            .ok_or("the joint origin failed")?;
        return Ok(Picked {
            path: regen.instances[i].path.clone(),
            geometry: JointGeometry::JointOrigin(id),
            component,
            frame,
        });
    }
    let (body_id, index) = design::topo_of(e).ok_or("pick a face, edge or point")?;
    let body = regen.body(body_id).ok_or("the body is gone")?;
    let component = body.component;
    let i = instance_path(regen, component, e.instance).ok_or("that copy is gone")?;
    let path = regen.instances[i].path.clone();
    let solid = &body.solid;
    let to_local = body.placement.inverse();
    let (geometry, frame) = match e.kind {
        EntityKind::Face => {
            let f = solid
                .faces()
                .map(|(f, _)| f)
                .nth(index as usize)
                .ok_or("no face")?;
            let r = regen
                .face_ref(body_id, f)
                .ok_or("the face cannot be named")?;
            let frame = face_frame(solid, f, Snap::Center)?;
            (
                JointGeometry::Face {
                    face: r,
                    snap: Snap::Center,
                },
                frame,
            )
        }
        EntityKind::Edge => {
            let ed = solid
                .edges()
                .map(|(x, _)| x)
                .nth(index as usize)
                .ok_or("no edge")?;
            let r = regen
                .edge_ref(body_id, ed)
                .ok_or("the edge cannot be named")?;
            let frame = edge_frame(solid, ed, Snap::Center)?;
            (
                JointGeometry::Edge {
                    edge: r,
                    snap: Snap::Center,
                },
                frame,
            )
        }
        EntityKind::Vertex => {
            let v = solid
                .vertices()
                .map(|(v, _)| v)
                .nth(index as usize)
                .ok_or("no point")?;
            // A vertex is an end of an edge; prefer a circular edge (its normal is a
            // better joint axis than a straight edge's direction).
            let mut ends: Vec<(c360_topology::EdgeId, Snap, bool)> = solid
                .edges()
                .filter_map(|(x, ed)| {
                    let snap = if ed.start == v {
                        Snap::Start
                    } else if ed.end == v {
                        Snap::End
                    } else {
                        return None;
                    };
                    let circle = matches!(ed.curve, c360_topology::geom::EdgeCurve::Circle(_));
                    Some((x, snap, circle))
                })
                .collect();
            ends.sort_by_key(|(_, _, circle)| !circle);
            let (ed, snap, _) = *ends.first().ok_or("the point is on no edge")?;
            let r = regen
                .edge_ref(body_id, ed)
                .ok_or("the edge cannot be named")?;
            let frame = edge_frame(solid, ed, snap)?;
            (JointGeometry::Edge { edge: r, snap }, frame)
        }
        _ => return Err("pick a face, edge or point".into()),
    };
    Ok(Picked {
        path,
        geometry,
        component,
        frame: to_local * frame,
    })
}

/// The pick that shows a stored joint side, if it still resolves.
fn side_pick(side: &JointSide, regen: &Regeneration) -> Option<EntityRef> {
    let instance = regen
        .instances
        .iter()
        .position(|i| i.path == side.occurrence)?;
    let component = regen.instances[instance].component;
    let copy = if regen.primary_instance(component) == Some(instance) {
        0
    } else {
        instance as u32
    };
    match &side.geometry {
        JointGeometry::Face { face, .. } => {
            let (body, f, _) = regen.resolve_face(face)?;
            let index = regen.body(body)?.solid.faces().position(|(x, _)| x == f)?;
            Some(design::topo_ref(EntityKind::Face, body, index as u32).on_instance(copy))
        }
        JointGeometry::Edge { edge, .. } => {
            let (body, e, _) = regen.resolve_edge(edge)?;
            let index = regen.body(body)?.solid.edges().position(|(x, _)| x == e)?;
            Some(design::topo_ref(EntityKind::Edge, body, index as u32).on_instance(copy))
        }
        JointGeometry::JointOrigin(f) => {
            Some(EntityRef::new(EntityKind::Joint, design::feature_node(*f)))
        }
        _ => None,
    }
}

/// The expression of a parameter, for prefilling a field.
fn expression(doc: &Document, p: Option<ParamId>, default: &str) -> String {
    p.and_then(|p| doc.parameters().get(p))
        .map_or_else(|| default.to_owned(), |p| p.expression.clone())
}

/// A limit as typed: empty for none, else an expression in degrees or mm.
fn limit_value(doc: &Document, text: &str, angle: bool) -> Result<Option<f64>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let unit = if angle {
        Unit::Degree
    } else {
        doc.settings().length_unit
    };
    doc.evaluate(t, unit).map(Some).map_err(|e| e.to_string())
}

/// A limit or value for display: degrees for angles, up to four decimals.
fn shown(value: f64, angle: bool) -> String {
    let (v, unit) = if angle {
        (value.to_degrees(), "deg")
    } else {
        (value, "mm")
    };
    let text = format!("{v:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let text = if text == "-0" { "0" } else { text };
    format!("{text} {unit}")
}

/// Write the solver's placements into the open group.
fn write_solved(doc: &mut Document, regen: &Regeneration) -> Result<(), CommandError> {
    doc.set_occurrence_placements("Joint", &regen.solved)
        .map_err(|e| CommandError::Unavailable(sentence(&e.to_string())))
}

/// What Joint and As-built Joint make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Joint,
    AsBuilt,
}

/// Joint and As-built Joint, new or edited.
#[derive(Debug)]
pub struct JointCommand {
    form: DialogCommand,
    kind: Kind,
    /// The joint being edited (its definition before the edit is restored on Cancel).
    editing: Option<FeatureId>,
    /// The stored joint, for sides that were not picked again.
    base: Option<JointFeature>,
    /// Inputs of the last preview.
    applied: Option<String>,
    /// Why the last preview could not be built.
    error: Option<String>,
    /// The previewed joint.
    preview: Option<FeatureId>,
}

impl JointCommand {
    /// A new Joint or As-built Joint.
    pub fn new(spec: &'static CommandSpec) -> Self {
        Self {
            form: DialogCommand::new(spec),
            kind: if spec.id == "as_built_joint" {
                Kind::AsBuilt
            } else {
                Kind::Joint
            },
            editing: None,
            base: None,
            applied: None,
            error: None,
            preview: None,
        }
    }

    /// Edit joint `id`.
    pub fn edit(
        spec: &'static CommandSpec,
        id: FeatureId,
        doc: &Document,
        regen: &Regeneration,
    ) -> Option<Self> {
        let FeatureKind::Joint(j) = &doc.feature(id)?.feature.kind else {
            return None;
        };
        let mut cmd = Self::new(spec);
        cmd.kind = Kind::Joint;
        cmd.editing = Some(id);
        cmd.preview = Some(id);
        cmd.base = Some(j.clone());
        let label = |side: &JointSide| match side.geometry {
            JointGeometry::Frame(_) => Some("As built".to_owned()),
            JointGeometry::Origin => Some("Component origin".to_owned()),
            _ => Some("Stored origin".to_owned()),
        };
        for (field, side) in [(jt::ONE, &j.one), (jt::TWO, &j.two)] {
            match side_pick(side, regen) {
                Some(p) => cmd.form.set_picked(field, vec![p], None),
                None => cmd.form.set_picked(field, Vec::new(), label(side)),
            }
        }
        let index = JointType::ALL
            .iter()
            .position(|t| *t == j.kind)
            .unwrap_or(0);
        cmd.form.set_choice(jt::TYPE, index);
        cmd.form
            .set_text(jt::ANGLE, &expression(doc, j.angle, "0 deg"));
        cmd.form
            .set_text(jt::OFFSET, &expression(doc, j.offset, "0 mm"));
        cmd.form.set_toggle(jt::FLIP, j.flip);
        let angle = j.kind.dofs().first().is_some_and(|d| d.is_angle());
        let l = j.limit(0);
        cmd.form
            .set_text(jt::MIN, &l.min.map(|v| shown(v, angle)).unwrap_or_default());
        cmd.form
            .set_text(jt::MAX, &l.max.map(|v| shown(v, angle)).unwrap_or_default());
        cmd.form.set_text(
            jt::REST,
            &l.rest.map(|v| shown(v, angle)).unwrap_or_default(),
        );
        Some(cmd)
    }

    /// The dialog's fields.
    pub fn form_mut(&mut self) -> &mut DialogCommand {
        &mut self.form
    }

    fn joint_type(&self) -> JointType {
        let field = if self.kind == Kind::AsBuilt {
            ab::TYPE
        } else {
            jt::TYPE
        };
        JointType::ALL[self.form.choice(field).min(JointType::ALL.len() - 1)]
    }

    fn label(&self) -> &'static str {
        if self.editing.is_some() {
            "Edit Joint"
        } else {
            "Joint"
        }
    }

    /// Rebuild the preview in a fresh group if the inputs changed.
    fn sync_preview(&mut self, cx: &mut CommandContext<'_>) {
        let key = self.form.inputs_key();
        if self.applied.as_deref() == Some(key.as_str()) {
            return;
        }
        self.applied = Some(key);
        cx.document.abort_group();
        cx.document.begin_group(self.label());
        self.preview = self.editing;
        self.error = None;
        if self.form.validate_inputs(cx.design).is_err() {
            return;
        }
        if let Err(e) = self.apply(cx) {
            cx.document.abort_group();
            cx.document.begin_group(self.label());
            self.preview = self.editing;
            self.error = Some(e);
        }
    }

    /// The joint the dialog describes, built in the open group (parameters included).
    fn build(&self, cx: &mut CommandContext<'_>) -> Result<JointFeature, String> {
        let kind = self.joint_type();
        match self.kind {
            Kind::Joint => {
                let side =
                    |field: usize, stored: Option<&JointSide>| -> Result<JointSide, String> {
                        if let Some(&e) = self.form.picked(field).first() {
                            let p = pick_side(e, cx.document, cx.regen)?;
                            Ok(JointSide {
                                occurrence: p.path,
                                geometry: p.geometry,
                            })
                        } else {
                            stored
                                .cloned()
                                .ok_or_else(|| "pick a joint origin on each component".into())
                        }
                    };
                let one = side(jt::ONE, self.base.as_ref().map(|b| &b.one))?;
                let two = side(jt::TWO, self.base.as_ref().map(|b| &b.two))?;
                if one.occurrence == two.occurrence {
                    return Err("pick origins on two different components".into());
                }
                let base = self.base.as_ref();
                let angle_text = self.form.text(jt::ANGLE).to_owned();
                let offset_text = self.form.text(jt::OFFSET).to_owned();
                let angle = reuse(cx.document, base.and_then(|b| b.angle), &angle_text, true)?;
                let offset = reuse(
                    cx.document,
                    base.and_then(|b| b.offset),
                    &offset_text,
                    false,
                )?;
                let first_angle = kind.dofs().first().is_some_and(|d| d.is_angle());
                let min = limit_value(cx.document, self.form.text(jt::MIN), first_angle)?;
                let max = limit_value(cx.document, self.form.text(jt::MAX), first_angle)?;
                if let (Some(a), Some(b)) = (min, max)
                    && a > b
                {
                    return Err("the minimum is above the maximum".into());
                }
                let rest = limit_value(cx.document, self.form.text(jt::REST), first_angle)?;
                if let Some(r) = rest
                    && (min.is_some_and(|a| r < a) || max.is_some_and(|b| r > b))
                {
                    return Err("the rest position is outside the limits".into());
                }
                let mut limits = base.map(|b| b.limits.clone()).unwrap_or_default();
                if !kind.dofs().is_empty() {
                    limits.resize(kind.dofs().len(), DofLimits::default());
                    limits[0].min = min;
                    limits[0].max = max;
                    limits[0].rest = rest;
                } else {
                    limits.clear();
                }
                while limits.last().is_some_and(DofLimits::is_empty) {
                    limits.pop();
                }
                Ok(JointFeature {
                    kind,
                    one,
                    two,
                    flip: self.form.toggle(jt::FLIP),
                    angle: Some(angle),
                    offset: Some(offset),
                    limits,
                    locked: base.is_some_and(|b| b.locked),
                    as_built: base.is_some_and(|b| b.as_built),
                })
            }
            Kind::AsBuilt => {
                let occs: Vec<OccurrenceId> = self
                    .form
                    .picked(ab::COMPONENTS)
                    .iter()
                    .filter_map(|e| design::component_occurrence(*e))
                    .collect();
                let [a, b] = occs[..] else {
                    return Err("pick two components".into());
                };
                let &pos = self
                    .form
                    .picked(ab::POSITION)
                    .first()
                    .ok_or("pick where the joint goes")?;
                let p = pick_side(pos, cx.document, cx.regen)?;
                as_built(cx.regen, kind, a, b, p)
            }
        }
    }

    fn apply(&mut self, cx: &mut CommandContext<'_>) -> Result<(), String> {
        let joint = self.build(cx)?;
        let kind = FeatureKind::Joint(joint);
        match self.editing {
            Some(id) => {
                let mut f = cx
                    .document
                    .feature(id)
                    .ok_or("the joint is gone")?
                    .feature
                    .clone();
                f.kind = kind;
                cx.document
                    .update_feature(id, f)
                    .map_err(|e| e.to_string())?;
            }
            None => {
                let id = cx
                    .document
                    .add_feature(Feature {
                        name: String::new(),
                        component: cx.document.active_component(),
                        kind,
                    })
                    .map_err(|e| e.to_string())?;
                self.preview = Some(id);
            }
        }
        Ok(())
    }
}

/// A parameter for `text`: the stored one updated when editing, else a new one.
fn reuse(
    doc: &mut Document,
    existing: Option<ParamId>,
    text: &str,
    angle: bool,
) -> Result<ParamId, String> {
    if let Some(p) = existing {
        doc.set_parameter_expression(p, text)
            .map_err(|e| e.to_string())?;
        return Ok(p);
    }
    if angle {
        doc.angle(text)
    } else {
        doc.length(text)
    }
    .map_err(|e| e.to_string())
}

/// An as-built joint: the picked origin on one of the components, and the same frame
/// held fixed on the other, so the joint holds where they are now.
pub(crate) fn as_built(
    regen: &Regeneration,
    kind: JointType,
    a: OccurrenceId,
    b: OccurrenceId,
    origin: Picked,
) -> Result<JointFeature, String> {
    let world = |occ: OccurrenceId| -> Result<(Vec<OccurrenceId>, Rigid3), String> {
        let i = regen
            .occurrence_instance(occ)
            .ok_or("a component is no longer placed")?;
        Ok((regen.instances[i].path.clone(), regen.instances[i].world))
    };
    let (pa, wa) = world(a)?;
    let (pb, wb) = world(b)?;
    let origin_world = regen
        .instances
        .iter()
        .find(|i| i.path == origin.path)
        .map(|i| i.world)
        .ok_or("the position's component is not placed")?
        * origin.frame;
    let side = |path: Vec<OccurrenceId>, w: Rigid3| {
        if path == origin.path {
            JointSide {
                occurrence: path,
                geometry: origin.geometry.clone(),
            }
        } else {
            JointSide {
                occurrence: path,
                geometry: JointGeometry::Frame(Placement::from_isometry(
                    &(w.inverse() * origin_world),
                )),
            }
        }
    };
    if origin.path != pa && origin.path != pb {
        return Err("pick the position on one of the two components".into());
    }
    Ok(JointFeature {
        kind,
        one: side(pa, wa),
        two: side(pb, wb),
        // Both frames are the same frame in the world: aligned, not face to face.
        flip: true,
        angle: None,
        offset: None,
        limits: Vec::new(),
        locked: false,
        as_built: true,
    })
}

impl Command for JointCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.form.spec()
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        cx.document.begin_group(self.label());
        self.form.begin(cx);
        self.sync_preview(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        self.form.update(ui, cx);
        self.sync_preview(cx);
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, sentence(e));
        } else if let Some(id) = self.preview
            && let Some(f) = cx.design.timeline.iter().find(|f| f.id == id)
            && let Some(m) = &f.message
        {
            ui.colored_label(ui.visuals().warn_fg_color, m);
        } else if self.kind == Kind::Joint && !self.joint_type().dofs().is_empty() {
            ui.weak("Limits apply to the first motion; leave them empty for none.");
        }
    }

    fn hint(&self) -> String {
        self.form.hint()
    }

    fn validate(&self, design: &DesignView) -> Result<(), CommandError> {
        self.form.validate_inputs(design)?;
        if let Some(e) = &self.error {
            return Err(CommandError::Unavailable(sentence(e)));
        }
        if let Some(id) = self.preview
            && let Some(f) = design.timeline.iter().find(|f| f.id == id)
            && f.health == design::Health::Error
        {
            return Err(CommandError::Unavailable(
                f.message
                    .clone()
                    .unwrap_or_else(|| "The joint fails".into()),
            ));
        }
        Ok(())
    }

    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError> {
        self.form.sync_selection(cx);
        self.sync_preview(cx);
        if cx.document.revision() != cx.regen.revision {
            return Err(CommandError::Unavailable(
                "Updating the preview, try again".into(),
            ));
        }
        self.validate(cx.design)?;
        if self.preview.is_none() {
            return Err(CommandError::Unavailable(
                "Pick a joint origin on each component".into(),
            ));
        }
        write_solved(cx.document, cx.regen)?;
        cx.document.end_group();
        *cx.message = Some(match self.editing {
            Some(_) => "Joint updated".into(),
            None => format!("{} joint added", self.joint_type().label()),
        });
        DialogCommand::release_selection(cx);
        Ok(())
    }

    fn cancel(&mut self, cx: &mut CommandContext<'_>) {
        cx.document.abort_group();
        DialogCommand::release_selection(cx);
    }
}

/// Joint Origin, Rigid Group and Motion Link: one feature added on OK.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SimpleKind {
    JointOrigin,
    RigidGroup,
    MotionLink,
    ContactSet,
}

/// Joint Origin, Rigid Group, Motion Link or Contact Set.
#[derive(Debug)]
pub struct AssemblyFeatureCommand {
    form: DialogCommand,
    kind: SimpleKind,
}

impl AssemblyFeatureCommand {
    /// The command for a spec id, if it is one of these.
    pub fn for_command(spec: &'static CommandSpec) -> Option<Self> {
        let kind = match spec.id {
            "joint_origin" => SimpleKind::JointOrigin,
            "rigid_group" => SimpleKind::RigidGroup,
            "motion_link" => SimpleKind::MotionLink,
            "contact_set" => SimpleKind::ContactSet,
            _ => return None,
        };
        Some(Self {
            form: DialogCommand::new(spec),
            kind,
        })
    }

    /// The dialog's fields.
    pub fn form_mut(&mut self) -> &mut DialogCommand {
        &mut self.form
    }

    fn build(&self, cx: &mut CommandContext<'_>) -> Result<(ComponentId, FeatureKind), String> {
        let doc = &mut *cx.document;
        let regen = cx.regen;
        match self.kind {
            SimpleKind::JointOrigin => {
                let &e = self
                    .form
                    .picked(jo::SNAP)
                    .first()
                    .ok_or("pick a face, edge or point")?;
                let p = pick_side(e, doc, regen)?;
                let angle = doc
                    .angle(self.form.text(jo::ANGLE))
                    .map_err(|e| e.to_string())?;
                let offset = doc
                    .length(self.form.text(jo::OFFSET))
                    .map_err(|e| e.to_string())?;
                Ok((
                    p.component,
                    FeatureKind::JointOrigin(JointOriginFeature {
                        geometry: p.geometry,
                        flip: self.form.toggle(jo::FLIP),
                        angle: Some(angle),
                        offset: Some(offset),
                    }),
                ))
            }
            SimpleKind::RigidGroup | SimpleKind::ContactSet => {
                let children = self.form.toggle(1);
                let mut paths: Vec<Vec<OccurrenceId>> = Vec::new();
                for e in self.form.picked(0) {
                    let Some(occ) = design::component_occurrence(*e) else {
                        continue;
                    };
                    let Some(i) = regen.occurrence_instance(occ) else {
                        continue;
                    };
                    let path = regen.instances[i].path.clone();
                    if children {
                        for inst in &regen.instances {
                            if inst.path.len() > path.len()
                                && inst.path.starts_with(&path)
                                && !paths.contains(&inst.path)
                            {
                                paths.push(inst.path.clone());
                            }
                        }
                    }
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
                if paths.len() < 2 {
                    return Err("pick two or more components".into());
                }
                let kind = if self.kind == SimpleKind::ContactSet {
                    FeatureKind::ContactSet(c360_model::joint::ContactSetFeature {
                        occurrences: paths,
                    })
                } else {
                    FeatureKind::RigidGroup(RigidGroupFeature { occurrences: paths })
                };
                Ok((doc.active_component(), kind))
            }
            SimpleKind::MotionLink => {
                let joints: Vec<(FeatureId, JointType)> = self
                    .form
                    .picked(ml::JOINTS)
                    .iter()
                    .filter_map(|e| match joint_feature(*e, doc) {
                        Some((id, FeatureKind::Joint(j))) => Some((id, j.kind)),
                        _ => None,
                    })
                    .collect();
                let [(a, ka), (b, kb)] = joints[..] else {
                    return Err("pick two joints".into());
                };
                let (Some(&da), Some(&db)) = (ka.dofs().first(), kb.dofs().first()) else {
                    return Err("rigid and ball joints have no motion to link".into());
                };
                let first = limit_value(doc, self.form.text(ml::FIRST), da.is_angle())?
                    .ok_or("enter how far the first joint moves")?;
                let second = limit_value(doc, self.form.text(ml::SECOND), db.is_angle())?
                    .ok_or("enter how far the second joint moves")?;
                Ok((
                    doc.active_component(),
                    FeatureKind::MotionLink(MotionLinkFeature {
                        first: JointDof { joint: a, dof: 0 },
                        second: JointDof { joint: b, dof: 0 },
                        first_value: first,
                        second_value: second,
                        reverse: self.form.toggle(ml::REVERSE),
                    }),
                ))
            }
        }
    }
}

impl Command for AssemblyFeatureCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.form.spec()
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        self.form.begin(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        self.form.update(ui, cx);
        if self.kind == SimpleKind::MotionLink {
            ui.weak("While the first joint moves this far, the second moves that far.");
        }
    }

    fn hint(&self) -> String {
        self.form.hint()
    }

    fn validate(&self, design: &DesignView) -> Result<(), CommandError> {
        self.form.validate_inputs(design)
    }

    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError> {
        self.form.sync_selection(cx);
        self.validate(cx.design)?;
        let fail = |e: String| CommandError::Unavailable(sentence(&e));
        cx.document.begin_group(self.form.spec().name);
        let result = self.build(cx).and_then(|(component, kind)| {
            cx.document
                .add_feature(Feature {
                    name: String::new(),
                    component,
                    kind,
                })
                .map_err(|e| e.to_string())
        });
        match result {
            Ok(id) => {
                cx.document.end_group();
                *cx.message = Some(format!(
                    "{} added",
                    cx.document
                        .feature(id)
                        .map_or("Feature", |n| n.feature.name.as_str())
                ));
                DialogCommand::release_selection(cx);
                Ok(())
            }
            Err(e) => {
                cx.document.abort_group();
                Err(fail(e))
            }
        }
    }

    fn cancel(&mut self, cx: &mut CommandContext<'_>) {
        DialogCommand::release_selection(cx);
    }
}

/// Drive Joints: set a joint's angle or distance and move the mechanism there.
#[derive(Debug)]
pub struct DriveCommand {
    form: DialogCommand,
    /// The assembly and joint values when the command started.
    start: Option<(Assembly, BTreeMap<FeatureId, Vec<f64>>)>,
    /// The joint whose values the fields show.
    shown: Option<FeatureId>,
    applied: Option<String>,
    error: Option<String>,
}

impl DriveCommand {
    /// A new Drive Joints.
    pub fn new(spec: &'static CommandSpec) -> Self {
        Self {
            form: DialogCommand::new(spec),
            start: None,
            shown: None,
            applied: None,
            error: None,
        }
    }

    /// The dialog's fields.
    pub fn form_mut(&mut self) -> &mut DialogCommand {
        &mut self.form
    }

    fn joint(&self, doc: &Document) -> Option<(FeatureId, JointType)> {
        let &e = self.form.picked(dj::JOINT).first()?;
        match joint_feature(e, doc)? {
            (id, FeatureKind::Joint(j)) => Some((id, j.kind)),
            _ => None,
        }
    }

    /// Show the picked joint's current values in the fields.
    fn show_values(&mut self, cx: &CommandContext<'_>) {
        let joint = self.joint(cx.document);
        if joint.map(|j| j.0) == self.shown {
            return;
        }
        self.shown = joint.map(|j| j.0);
        let Some((id, kind)) = joint else { return };
        let Some((_, values)) = &self.start else {
            return;
        };
        let values = values.get(&id).cloned().unwrap_or_default();
        for (dof, v) in kind.dofs().iter().zip(values) {
            match dof {
                Dof::RotateZ => self.form.set_text(dj::ROTATION, &shown(v, true)),
                _ => self.form.set_text(dj::DISTANCE, &shown(v, false)),
            }
        }
        // Showing the values is not an edit.
        self.applied = Some(self.form.inputs_key());
    }

    fn sync_preview(&mut self, cx: &mut CommandContext<'_>) {
        self.show_values(cx);
        let key = self.form.inputs_key();
        if self.applied.as_deref() == Some(key.as_str()) {
            return;
        }
        self.applied = Some(key);
        cx.document.abort_group();
        cx.document.begin_group("Drive Joints");
        self.error = None;
        if let Err(e) = self.apply(cx) {
            cx.document.abort_group();
            cx.document.begin_group("Drive Joints");
            self.error = Some(e);
        }
    }

    fn apply(&mut self, cx: &mut CommandContext<'_>) -> Result<(), String> {
        let (id, kind) = self.joint(cx.document).ok_or("pick a joint to drive")?;
        let (asm, values) = self.start.as_ref().ok_or("the assembly is not solved")?;
        let current = values.get(&id).ok_or("the joint failed")?;
        let mut drives = Vec::new();
        let mut used_distance = false;
        for (k, dof) in kind.dofs().iter().enumerate() {
            let now = current.get(k).copied().unwrap_or(0.0);
            let delta = match dof {
                Dof::RotateZ => {
                    // Angle fields evaluate in degrees.
                    let target = self
                        .form
                        .value(dj::ROTATION, cx.design)
                        .ok_or("enter an angle")?
                        .to_radians();
                    assembly::wrap_angle(target - now)
                }
                _ if !used_distance => {
                    used_distance = true;
                    let target = self
                        .form
                        .value(dj::DISTANCE, cx.design)
                        .ok_or("enter a distance")?;
                    target - now
                }
                _ => 0.0,
            };
            if delta.abs() > 1e-12 {
                drives.push(Drive {
                    joint: id,
                    dof: k,
                    delta,
                });
            }
        }
        if kind.dofs().is_empty() {
            return Err("rigid and ball joints cannot be driven".into());
        }
        let solution = assembly::solve(
            asm,
            &Request {
                drives,
                ..Request::default()
            },
        );
        if let Some(why) = solution.failed.values().next() {
            return Err(why.clone());
        }
        let moved: BTreeMap<OccurrenceId, Rigid3> = solution
            .moved(asm, 1e-9)
            .into_iter()
            .map(|o| (o, solution.placements[&o]))
            .collect();
        cx.document
            .set_occurrence_placements("Drive Joints", &moved)
            .map_err(|e| e.to_string())
    }
}

impl Command for DriveCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.form.spec()
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        // Start from where the joints put things, written into the document first so
        // the drive and the solve that preceded it undo together.
        cx.document.begin_group("Drive Joints");
        self.start = Some((
            cx.regen.assembly(cx.document),
            cx.regen.joint_values.clone(),
        ));
        self.form.begin(cx);
        self.sync_preview(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        self.form.update(ui, cx);
        self.sync_preview(cx);
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, sentence(e));
        }
    }

    fn hint(&self) -> String {
        self.form.hint()
    }

    fn validate(&self, design: &DesignView) -> Result<(), CommandError> {
        self.form.validate_inputs(design)?;
        match &self.error {
            Some(e) => Err(CommandError::Unavailable(sentence(e))),
            None => Ok(()),
        }
    }

    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError> {
        self.form.sync_selection(cx);
        self.sync_preview(cx);
        self.validate(cx.design)?;
        cx.document.end_group();
        *cx.message = Some("Joint driven".into());
        DialogCommand::release_selection(cx);
        Ok(())
    }

    fn cancel(&mut self, cx: &mut CommandContext<'_>) {
        cx.document.abort_group();
        DialogCommand::release_selection(cx);
    }
}

/// Lock or unlock joint `id` (one undo step).
pub(crate) fn set_locked(doc: &mut Document, id: FeatureId, locked: bool) -> Result<(), String> {
    let node = doc.feature(id).ok_or("the joint is gone")?;
    let mut f = node.feature.clone();
    let FeatureKind::Joint(j) = &mut f.kind else {
        return Err("only joints can be locked".into());
    };
    j.locked = locked;
    doc.update_feature(id, f).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::registry;
    use crate::shell::Shell;
    use c360_core_math::Vector3;

    /// A design with a grounded base block and a post block off to the side, each its
    /// own component.
    fn two_blocks() -> (Shell, OccurrenceId, OccurrenceId) {
        let doc = crate::shell::tests::two_component_document();
        let mut shell = Shell::new(doc, "Joints");
        shell.sync();
        let occs: Vec<OccurrenceId> = shell
            .document
            .components()
            .get(shell.document.root_component())
            .unwrap()
            .occurrences
            .iter()
            .map(|o| o.id)
            .collect();
        (shell, occs[0], occs[1])
    }

    /// The face of `occ`'s body whose outward normal is `normal`, as a pick.
    fn face_pick(shell: &Shell, occ: OccurrenceId, normal: Vector3) -> EntityRef {
        use c360_topology::geom::FaceSurface;
        let comp = shell.document.occurrence(occ).unwrap().component;
        let body = shell
            .regen
            .bodies
            .iter()
            .find(|b| b.component == comp)
            .unwrap();
        let index = body
            .solid
            .faces()
            .position(|(f, _)| match body.solid.face_surface(f) {
                Some(FaceSurface::Plane(p)) => {
                    let n = if body.solid.face(f).same_sense {
                        p.frame.z.into_inner()
                    } else {
                        -p.frame.z.into_inner()
                    };
                    (n - normal).norm() < 1e-9
                }
                _ => false,
            })
            .unwrap();
        design::topo_ref(EntityKind::Face, body.id, index as u32)
    }

    fn run<C: Command>(
        shell: &mut Shell,
        cmd: &mut C,
        f: impl Fn(&mut C, &mut CommandContext<'_>),
    ) {
        let regen = shell.regen.clone();
        let design = shell.design.clone();
        let mut message = None;
        let mut cx = CommandContext {
            regen: &regen,
            design: &design,
            document: &mut shell.document,
            selection: &mut shell.selection,
            message: &mut message,
        };
        f(cmd, &mut cx);
        shell.sync();
    }

    fn commit<C: Command>(shell: &mut Shell, cmd: &mut C) {
        for _ in 0..3 {
            let regen = shell.regen.clone();
            let design = shell.design.clone();
            let mut message = None;
            let mut cx = CommandContext {
                regen: &regen,
                design: &design,
                document: &mut shell.document,
                selection: &mut shell.selection,
                message: &mut message,
            };
            let r = cmd.commit(&mut cx);
            shell.sync();
            match r {
                Ok(()) => return,
                Err(CommandError::Unavailable(m)) if m.contains("try again") => continue,
                Err(e) => panic!("{e}"),
            }
        }
        panic!("commit never settled");
    }

    /// Click `picks` in the viewport or browser (into the focused field).
    fn select(shell: &mut Shell, picks: &[EntityRef]) {
        shell.selection.clear();
        for &p in picks {
            assert!(
                shell.selection.pick(p, crate::selection::PickMode::Add),
                "{p:?} was refused"
            );
        }
    }

    fn post_bottom_y(shell: &Shell, occ: OccurrenceId) -> f64 {
        let comp = shell.document.occurrence(occ).unwrap().component;
        let body = shell
            .regen
            .bodies
            .iter()
            .find(|b| b.component == comp)
            .unwrap();
        body.solid.bounding_box().min.y
    }

    #[test]
    fn a_joint_previews_commits_writes_placements_and_undoes_in_one_step() {
        let (mut shell, base, post) = two_blocks();
        let spec = registry::find("joint").unwrap();
        let mut cmd = JointCommand::new(spec);
        let one = face_pick(&shell, post, -Vector3::y());
        let two = face_pick(&shell, base, Vector3::y());
        run(&mut shell, &mut cmd, |c, cx| {
            c.begin(cx);
            c.form_mut().focus(jt::ONE, cx);
        });
        select(&mut shell, &[one]);
        run(&mut shell, &mut cmd, |c, cx| {
            c.form_mut().sync_selection(cx);
            c.form_mut().focus(jt::TWO, cx);
        });
        select(&mut shell, &[two]);
        run(&mut shell, &mut cmd, |c, cx| {
            c.form_mut().sync_selection(cx);
            c.form_mut().set_choice(jt::TYPE, 1);
            c.sync_preview(cx);
        });
        assert_eq!(cmd.error, None);
        // The preview already shows the post standing on the base.
        assert!((post_bottom_y(&shell, post) - 10.0).abs() < 1e-6);
        let undo_before = shell.document.history().undo_len();
        commit(&mut shell, &mut cmd);
        assert!(
            shell.regen.solved.is_empty(),
            "placements were written back"
        );
        assert_eq!(shell.document.history().undo_len(), undo_before + 1);
        let joint = *shell.regen.joints.keys().next().unwrap();
        assert!(matches!(
            shell
                .design
                .root
                .find(design::feature_node(joint))
                .map(|n| n.kind),
            Some(design::NodeKind::Joint)
        ));

        // Drive it to 90°.
        let before = shell.regen.joint_values[&joint][0];
        let mut drive = DriveCommand::new(registry::find("drive_joints").unwrap());
        let pick = EntityRef::new(EntityKind::Joint, design::feature_node(joint));
        select(&mut shell, &[pick]);
        run(&mut shell, &mut drive, |c, cx| c.begin(cx));
        run(&mut shell, &mut drive, |c, cx| {
            c.form_mut().set_text(dj::ROTATION, "90 deg");
            c.sync_preview(cx);
        });
        commit(&mut shell, &mut drive);
        let v = shell.regen.joint_values[&joint][0];
        assert!((v.to_degrees() - 90.0).abs() < 1e-4, "{}", v.to_degrees());

        // Undo the drive, then the joint: the post is back where it was.
        shell.document.undo().unwrap();
        shell.sync();
        assert!((shell.regen.joint_values[&joint][0] - before).abs() < 1e-6);
        shell.document.undo().unwrap();
        shell.sync();
        assert!(shell.regen.joints.is_empty());
        assert!((post_bottom_y(&shell, post) - 3.0).abs() < 1e-6);
    }

    #[test]
    fn an_as_built_joint_keeps_components_where_they_are() {
        let (mut shell, base, post) = two_blocks();
        let before = post_bottom_y(&shell, post);
        let spec = registry::find("as_built_joint").unwrap();
        let mut cmd = JointCommand::new(spec);
        let pos = face_pick(&shell, post, -Vector3::y());
        select(
            &mut shell,
            &[design::component_ref(post), design::component_ref(base)],
        );
        run(&mut shell, &mut cmd, |c, cx| {
            c.begin(cx);
            c.form_mut().set_choice(ab::TYPE, 2);
            c.form_mut().focus(ab::POSITION, cx);
        });
        select(&mut shell, &[pos]);
        run(&mut shell, &mut cmd, |c, cx| {
            c.form_mut().sync_selection(cx);
            c.sync_preview(cx);
        });
        assert_eq!(cmd.error, None);
        commit(&mut shell, &mut cmd);
        assert_eq!(shell.regen.joints.len(), 1);
        assert!((post_bottom_y(&shell, post) - before).abs() < 1e-9);
        let j = shell.regen.joints.values().next().unwrap();
        assert!(matches!(
            shell.regen.status(j.id),
            c360_model::FeatureStatus::Ok
        ));
    }

    #[test]
    fn values_show_without_trailing_zeros() {
        assert_eq!(shown(0.0, true), "0 deg");
        assert_eq!(shown(std::f64::consts::FRAC_PI_4, true), "45 deg");
        assert_eq!(shown(12.25, false), "12.25 mm");
        assert_eq!(shown(-1e-9, false), "0 mm");
    }

    #[test]
    fn a_rigid_group_is_added_from_its_dialog() {
        let (mut shell, base, post) = two_blocks();
        let mut group =
            AssemblyFeatureCommand::for_command(registry::find("rigid_group").unwrap()).unwrap();
        select(
            &mut shell,
            &[design::component_ref(base), design::component_ref(post)],
        );
        run(&mut shell, &mut group, |c, cx| c.begin(cx));
        commit(&mut shell, &mut group);
        let id = *shell.regen.groups.keys().next().unwrap();
        assert_eq!(shell.regen.groups[&id].members.len(), 2);
    }

    #[test]
    fn a_joint_can_be_locked() {
        let (mut shell, base, post) = two_blocks();
        let spec = registry::find("joint").unwrap();
        let mut cmd = JointCommand::new(spec);
        let one = face_pick(&shell, post, -Vector3::y());
        let two = face_pick(&shell, base, Vector3::y());
        run(&mut shell, &mut cmd, |c, cx| {
            c.begin(cx);
            c.form_mut().focus(jt::ONE, cx);
        });
        select(&mut shell, &[one]);
        run(&mut shell, &mut cmd, |c, cx| {
            c.form_mut().sync_selection(cx);
            c.form_mut().focus(jt::TWO, cx);
        });
        select(&mut shell, &[two]);
        run(&mut shell, &mut cmd, |c, cx| {
            c.form_mut().sync_selection(cx);
            c.form_mut().set_choice(jt::TYPE, 1);
        });
        commit(&mut shell, &mut cmd);
        let joint = *shell.regen.joints.keys().next().unwrap();
        set_locked(&mut shell.document, joint, true).unwrap();
        shell.sync();
        assert!(shell.regen.joints[&joint].solver.locked);
    }

    #[test]
    fn a_contact_set_lets_touching_components_turn_and_a_joint_keeps_its_rest() {
        let (mut shell, base, post) = two_blocks();
        let mut set =
            AssemblyFeatureCommand::for_command(registry::find("contact_set").unwrap()).unwrap();
        select(
            &mut shell,
            &[design::component_ref(base), design::component_ref(post)],
        );
        run(&mut shell, &mut set, |c, cx| c.begin(cx));
        commit(&mut shell, &mut set);
        assert_eq!(shell.regen.contacts.values().next().unwrap().len(), 2);

        let mut cmd = JointCommand::new(registry::find("joint").unwrap());
        let one = face_pick(&shell, post, -Vector3::y());
        let two = face_pick(&shell, base, Vector3::y());
        run(&mut shell, &mut cmd, |c, cx| {
            c.begin(cx);
            c.form_mut().focus(jt::ONE, cx);
        });
        select(&mut shell, &[one]);
        run(&mut shell, &mut cmd, |c, cx| {
            c.form_mut().sync_selection(cx);
            c.form_mut().focus(jt::TWO, cx);
        });
        select(&mut shell, &[two]);
        run(&mut shell, &mut cmd, |c, cx| {
            c.form_mut().sync_selection(cx);
            c.form_mut().set_choice(jt::TYPE, 1);
            c.form_mut().set_text(jt::MIN, "-90 deg");
            c.form_mut().set_text(jt::MAX, "90 deg");
            c.form_mut().set_text(jt::REST, "30 deg");
        });
        commit(&mut shell, &mut cmd);
        let joint = *shell.regen.joints.keys().next().unwrap();
        let FeatureKind::Joint(j) = &shell.document.feature(joint).unwrap().feature.kind else {
            panic!("not a joint");
        };
        let rest = j.limits[0].rest.unwrap();
        assert!((rest - 30f64.to_radians()).abs() < 1e-9, "{rest}");

        // The post sits face to face on the base: touching is not passing through, so
        // the contact set does not stop it turning.
        shell.animate_joint(joint).unwrap();
        let before = shell.motion_worlds().unwrap();
        for _ in 0..5 {
            assert!(shell.tick_motion(0.1).unwrap().starts_with("Animating"));
        }
        assert_ne!(shell.motion_worlds().unwrap(), before);
        shell.stop_motion();
    }
}
