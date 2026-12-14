//! Component commands: New Component, Create Components from Bodies and Move/Copy.
//!
//! New Component makes an empty component inside the active one, or moves the picked
//! bodies into a new one. Move/Copy moves bodies (a Move feature in the timeline) or
//! component occurrences (their placements) by a translation or a rotation about an axis,
//! with a live preview: the command keeps one history group open, rebuilds its edit in it
//! whenever an input changes, closes it on OK and aborts it on Cancel.

use c360_core_math::nalgebra::UnitQuaternion;
use c360_core_math::{Point3, Rigid3, Vector3};
use c360_model::feature::{MoveFeature, MoveTransform};
use c360_model::{
    BodyId, ComponentId, Document, Feature, FeatureId, FeatureKind, ModelError, OccurrenceId,
    Placement, Regeneration,
};

use super::{Command, CommandContext, CommandError, CommandSpec, DialogCommand};
use crate::design::{self, DesignView, sentence};
use crate::selection::{EntityKind, EntityRef};

/// The Operation option that puts a new feature into a new component.
pub(crate) const NEW_COMPONENT: usize = 4;

/// Field indices of New Component.
pub(crate) mod nc {
    pub const NAME: usize = 0;
    pub const BODIES: usize = 1;
    pub const ACTIVATE: usize = 2;
}

/// Field indices of Move/Copy.
pub(crate) mod mv {
    pub const OBJECT: usize = 0;
    pub const OBJECTS: usize = 1;
    pub const TYPE: usize = 2;
    pub const X: usize = 3;
    pub const Y: usize = 4;
    pub const Z: usize = 5;
    pub const AXIS: usize = 6;
    pub const ANGLE: usize = 7;
    pub const COPY: usize = 8;
}

/// A name `base1`, `base2`, ... no component has yet.
pub(crate) fn unique_component_name(doc: &Document, base: &str) -> String {
    (1..)
        .map(|n| format!("{base}{n}"))
        .find(|n| doc.components().iter().all(|c| &c.name != n))
        .expect("unbounded")
}

/// Fusion's New Component operation: move feature `id` (just made with New Body) into a
/// new component inside the one it was made in. Call inside the command's open group.
pub(crate) fn into_new_component(doc: &mut Document, id: FeatureId) -> Result<(), ModelError> {
    let Some(node) = doc.feature(id) else {
        return Ok(());
    };
    let mut feature = node.feature.clone();
    let name = unique_component_name(doc, "Component");
    let (component, _) = doc.add_component(feature.component, &name)?;
    feature.component = component;
    doc.update_feature(id, feature)
}

/// Where component `inner` sits relative to component `outer`, through the world
/// placements of their first instances.
fn relative(regen: &Regeneration, outer: ComponentId, inner: ComponentId) -> Rigid3 {
    let world = |c| {
        regen
            .primary_instance(c)
            .map_or_else(Rigid3::identity, |i| regen.instances[i].world)
    };
    world(outer).inverse() * world(inner)
}

/// What New Component and Create Components from Bodies do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    NewComponent,
    FromBodies,
}

/// New Component, or Create Components from Bodies.
#[derive(Debug)]
pub struct ComponentCommand {
    form: DialogCommand,
    kind: Kind,
}

impl ComponentCommand {
    /// The command for a spec id, if it is one of these.
    pub fn for_command(spec: &'static CommandSpec) -> Option<Self> {
        let kind = match spec.id {
            "new_component" => Kind::NewComponent,
            "create_components_from_bodies" => Kind::FromBodies,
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

    fn bodies(&self, field: usize) -> Vec<BodyId> {
        let mut out: Vec<BodyId> = Vec::new();
        for e in self.form.picked(field) {
            if let Some(b) = design::node_body(e.id)
                && e.kind == EntityKind::Body
                && !out.contains(&b)
            {
                out.push(b);
            }
        }
        out
    }
}

impl Command for ComponentCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.form.spec()
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        self.form.begin(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        self.form.update(ui, cx);
        if self.kind == Kind::NewComponent && self.form.picked(nc::BODIES).is_empty() {
            ui.weak("With no bodies picked, the component starts empty.");
        }
    }

    fn hint(&self) -> String {
        self.form.hint()
    }

    fn validate(&self, design: &DesignView) -> Result<(), CommandError> {
        self.form.validate_inputs(design)?;
        if self.kind == Kind::NewComponent && self.form.text(nc::NAME).trim().is_empty() {
            return Err(CommandError::InvalidValue {
                field: "Name".into(),
                message: "enter a name".into(),
            });
        }
        Ok(())
    }

    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError> {
        self.form.sync_selection(cx);
        self.validate(cx.design)?;
        let parent = cx.document.active_component();
        let regen = cx.regen;
        let fail = |e: ModelError| CommandError::Unavailable(sentence(&e.to_string()));
        match self.kind {
            Kind::NewComponent => {
                let name = self.form.text(nc::NAME).trim().to_owned();
                let bodies = self.bodies(nc::BODIES);
                let component = if bodies.is_empty() {
                    cx.document.add_component(parent, &name).map_err(fail)?.0
                } else {
                    let source = cx
                        .document
                        .body_component(bodies[0])
                        .unwrap_or_else(|| cx.document.root_component());
                    let placement = Placement::from_isometry(&relative(regen, parent, source));
                    cx.document
                        .new_component_from_bodies(parent, &name, &bodies, placement)
                        .map_err(fail)?
                        .0
                };
                if self.form.toggle(nc::ACTIVATE) {
                    let _ = cx.document.set_active_component(component);
                }
                *cx.message = Some(format!("Created component {name}"));
            }
            Kind::FromBodies => {
                let bodies = self.bodies(0);
                cx.document.begin_group("Create components from bodies");
                for body in &bodies {
                    let source = cx
                        .document
                        .body_component(*body)
                        .unwrap_or_else(|| cx.document.root_component());
                    let placement = Placement::from_isometry(&relative(regen, parent, source));
                    let name = cx
                        .document
                        .data()
                        .body_names
                        .get(body)
                        .cloned()
                        .unwrap_or_else(|| unique_component_name(cx.document, "Component"));
                    if let Err(e) =
                        cx.document
                            .new_component_from_bodies(parent, &name, &[*body], placement)
                    {
                        cx.document.abort_group();
                        return Err(fail(e));
                    }
                }
                cx.document.end_group();
                *cx.message = Some(format!("Created {} component(s)", bodies.len()));
            }
        }
        DialogCommand::release_selection(cx);
        Ok(())
    }

    fn cancel(&mut self, cx: &mut CommandContext<'_>) {
        DialogCommand::release_selection(cx);
    }
}

/// A straight line through the world: a point on it and its direction.
pub(crate) type Line = (Point3, Vector3);

/// The world axis of a pick: an origin or construction axis, a sketch line, or a straight
/// or circular edge (on the placed copy that was picked).
pub(crate) fn world_axis(e: EntityRef, regen: &Regeneration) -> Option<Line> {
    use c360_topology::geom::EdgeCurve;
    if let Some((sketch, line)) = design::sketch_entity_of(e) {
        let g = regen.sketches.get(&sketch)?;
        let id = *g.entities.get(&line)?;
        if !matches!(
            g.sketch.entity(id).map(|x| &x.kind),
            Some(c360_sketch::EntityKind::Line { .. })
        ) {
            return None;
        }
        let a = g.to_world(g.sketch.curve_point(id, 0.0)?);
        let b = g.to_world(g.sketch.curve_point(id, 1.0)?);
        return Some((a, b - a));
    }
    if e.kind == EntityKind::Construction {
        if let Some(design::OriginItem::Axis(axis)) = design::origin_item(e.id) {
            return Some((
                Point3::origin(),
                c360_model::regen::origin_axis_direction(axis),
            ));
        }
        let a = regen.axes.get(&design::node_feature(e.id)?)?;
        return Some((a.origin, a.direction.into_inner()));
    }
    let (body_id, index) = design::topo_of(e)?;
    if e.kind != EntityKind::Edge {
        return None;
    }
    let body = regen.body(body_id)?;
    let edge_id = body.solid.edges().map(|(id, _)| id).nth(index as usize)?;
    let edge = body.solid.edge(edge_id);
    let (origin, dir) = match &edge.curve {
        EdgeCurve::Line(l) => (body.solid.vertex(edge.start).point, l.direction),
        EdgeCurve::Circle(c) => (c.frame.origin, c.frame.z.into_inner()),
        _ => return None,
    };
    let offset = regen.instance_offset(body.component, e.instance as usize);
    Some((offset * origin, offset * dir))
}

/// What Move/Copy moves.
#[derive(Debug, Clone, PartialEq)]
enum Objects {
    Bodies(Vec<BodyId>),
    Components(Vec<OccurrenceId>),
}

/// Move/Copy of bodies or components.
#[derive(Debug)]
pub struct MoveCommand {
    form: DialogCommand,
    /// Inputs of the last preview, to skip unchanged frames.
    applied: Option<String>,
    /// Why the last preview could not be built.
    error: Option<String>,
    /// The Move feature of a body move, once previewed.
    feature: Option<FeatureId>,
    /// The rotation axis as it was when picked (the preview moves what it lies on).
    axis: Option<(EntityRef, Line)>,
}

impl MoveCommand {
    /// A new Move/Copy.
    pub fn new(spec: &'static CommandSpec) -> Self {
        Self {
            form: DialogCommand::new(spec),
            applied: None,
            error: None,
            feature: None,
            axis: None,
        }
    }

    /// The dialog's fields.
    pub fn form_mut(&mut self) -> &mut DialogCommand {
        &mut self.form
    }

    fn objects(&self) -> Objects {
        let picks = self.form.picked(mv::OBJECTS);
        if self.form.choice(mv::OBJECT) == 1 {
            let mut occs: Vec<OccurrenceId> = Vec::new();
            for e in picks {
                if let Some(o) = design::component_occurrence(*e)
                    && !occs.contains(&o)
                {
                    occs.push(o);
                }
            }
            Objects::Components(occs)
        } else {
            let mut bodies: Vec<BodyId> = Vec::new();
            for e in picks {
                if e.kind == EntityKind::Body
                    && let Some(b) = design::node_body(e.id)
                    && !bodies.contains(&b)
                {
                    bodies.push(b);
                }
            }
            Objects::Bodies(bodies)
        }
    }

    fn rotating(&self) -> bool {
        self.form.choice(mv::TYPE) == 1
    }

    /// The world motion the dialog describes.
    fn motion(&self, cx: &CommandContext<'_>) -> Result<Rigid3, String> {
        let value = |i| {
            self.form
                .value(i, cx.design)
                .ok_or_else(|| "enter a value".to_string())
        };
        if self.rotating() {
            let axis = self
                .form
                .picked(mv::AXIS)
                .first()
                .copied()
                .ok_or("pick an axis to rotate about")?;
            let (origin, dir) = match self.axis {
                Some((e, line)) if e == axis => line,
                _ => return Err("that axis cannot be used here".into()),
            };
            let dir =
                c360_core_math::UnitVector3::try_new(dir, 1e-12).ok_or("the axis has no length")?;
            // Angle fields evaluate in degrees.
            let turn = UnitQuaternion::from_axis_angle(&dir, value(mv::ANGLE)?.to_radians());
            let o = origin.coords;
            Ok(Rigid3::translation(o.x, o.y, o.z)
                * Rigid3::from_parts(Default::default(), turn)
                * Rigid3::translation(-o.x, -o.y, -o.z))
        } else {
            Ok(Rigid3::translation(
                value(mv::X)?,
                value(mv::Y)?,
                value(mv::Z)?,
            ))
        }
    }

    /// Rebuild the preview in a fresh group if the inputs changed.
    fn sync_preview(&mut self, cx: &mut CommandContext<'_>) {
        let axis = self.form.picked(mv::AXIS).first().copied();
        if axis != self.axis.map(|(e, _)| e) {
            self.axis = axis.and_then(|e| Some((e, world_axis(e, cx.regen)?)));
        }
        let key = self.form.inputs_key();
        if self.applied.as_deref() == Some(key.as_str()) {
            return;
        }
        self.applied = Some(key);
        cx.document.abort_group();
        cx.document.begin_group("Move");
        self.feature = None;
        self.error = None;
        if self.form.validate_inputs(cx.design).is_err() {
            return;
        }
        if let Err(e) = self.apply(cx) {
            // Leave nothing half-done in the group.
            cx.document.abort_group();
            cx.document.begin_group("Move");
            self.feature = None;
            self.error = Some(e);
        }
    }

    fn apply(&mut self, cx: &mut CommandContext<'_>) -> Result<(), String> {
        let copy = self.form.toggle(mv::COPY);
        match self.objects() {
            Objects::Bodies(bodies) if bodies.is_empty() => Err("pick bodies to move".into()),
            Objects::Components(occs) if occs.is_empty() => Err("pick components to move".into()),
            Objects::Bodies(bodies) => {
                let transform = if self.rotating() {
                    let axis = self
                        .form
                        .picked(mv::AXIS)
                        .first()
                        .copied()
                        .ok_or("pick an axis to rotate about")?;
                    let axis = super::feature::axis_ref(axis, cx.document, cx.regen)
                        .or_else(|| {
                            let (body, index) = design::topo_of(axis)?;
                            let solid = &cx.regen.body(body)?.solid;
                            let edge = solid.edges().map(|(id, _)| id).nth(index as usize)?;
                            cx.regen
                                .edge_ref(body, edge)
                                .map(c360_model::naming::AxisRef::Entity)
                        })
                        .or_else(|| {
                            let f = design::node_feature(axis.id)?;
                            cx.regen
                                .axes
                                .contains_key(&f)
                                .then_some(c360_model::naming::AxisRef::Construction(f))
                        })
                        .ok_or("that axis cannot be used here")?;
                    let angle = cx
                        .document
                        .angle(self.form.text(mv::ANGLE))
                        .map_err(|e| e.to_string())?;
                    MoveTransform::Rotate { axis, angle }
                } else {
                    let mut p = |i| {
                        cx.document
                            .length(self.form.text(i))
                            .map_err(|e| e.to_string())
                    };
                    MoveTransform::Translate {
                        x: p(mv::X)?,
                        y: p(mv::Y)?,
                        z: p(mv::Z)?,
                    }
                };
                let id = cx
                    .document
                    .add_feature(Feature {
                        name: String::new(),
                        component: cx.document.active_component(),
                        kind: FeatureKind::Move(MoveFeature {
                            bodies,
                            transform,
                            copy,
                        }),
                    })
                    .map_err(|e| e.to_string())?;
                self.feature = Some(id);
                Ok(())
            }
            Objects::Components(occs) => {
                let motion = self.motion(cx)?;
                for occ in occs {
                    move_occurrence(cx.document, occ, &motion, copy).map_err(|e| e.to_string())?;
                }
                Ok(())
            }
        }
    }
}

/// Move occurrence `occ` (or, with `copy`, a new occurrence of its component placed where
/// it is) by the world motion `motion`.
pub(crate) fn move_occurrence(
    doc: &mut Document,
    occ: OccurrenceId,
    motion: &Rigid3,
    copy: bool,
) -> Result<OccurrenceId, ModelError> {
    let (parent, _) = doc.components().find_occurrence(occ).ok_or(
        c360_model::component::ComponentError::OccurrenceNotFound(occ),
    )?;
    let current = doc.occurrence(occ).expect("found above").clone();
    // The parent's world placement (of its first copy), from the document as it is now:
    // a live preview may have changed it since the last regeneration.
    let parent_world = doc
        .components()
        .flatten()
        .into_iter()
        .find(|(path, ..)| path.last() == Some(&occ))
        .map(|(_, _, world)| world * current.placement.to_isometry().inverse())
        .unwrap_or_else(Rigid3::identity);
    let local = parent_world.inverse() * motion * parent_world * current.placement.to_isometry();
    let placement = Placement::from_isometry(&local);
    if copy {
        doc.add_occurrence(parent, current.component, placement)
    } else {
        doc.set_occurrence_placement(occ, placement)?;
        Ok(occ)
    }
}

impl Command for MoveCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.form.spec()
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        // A component picked first chooses the Components mode, as in Fusion.
        if cx
            .selection
            .selected()
            .iter()
            .any(|e| e.kind == EntityKind::Component)
        {
            self.form.set_choice(mv::OBJECT, 1);
        }
        cx.document.begin_group("Move");
        self.form.begin(cx);
        self.sync_preview(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        self.form.update(ui, cx);
        self.sync_preview(cx);
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, sentence(e));
        } else if let Some(id) = self.feature
            && let Some(f) = cx.design.timeline.iter().find(|f| f.id == id)
            && let Some(m) = &f.message
        {
            ui.colored_label(ui.visuals().warn_fg_color, m);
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
        if let Some(id) = self.feature
            && let Some(f) = design.timeline.iter().find(|f| f.id == id)
            && f.health == design::Health::Error
        {
            return Err(CommandError::Unavailable(
                f.message.clone().unwrap_or_else(|| "The move fails".into()),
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
        cx.document.end_group();
        *cx.message = Some(if self.form.toggle(mv::COPY) {
            "Copied".into()
        } else {
            "Moved".into()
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
    use crate::design::{NodeKind, node, occurrence_node};
    use crate::selection::PickMode;
    use crate::shell::Shell;
    use crate::shell::tests::{box_document, sketch_document};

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

    fn center(shell: &Shell, body: BodyId) -> Point3 {
        let b = shell.regen.body(body).unwrap().solid.bounding_box();
        Point3::from((b.min.coords + b.max.coords) / 2.0)
    }

    #[test]
    fn new_component_activates_and_takes_the_next_feature() {
        let mut shell = Shell::new(sketch_document(), "Test");
        let mut cmd =
            ComponentCommand::for_command(registry::find("new_component").unwrap()).unwrap();
        with_cx(&mut shell, |cx| cmd.begin(cx));
        cmd.form_mut().set_text(nc::NAME, "Bracket");
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        let active = shell.document.active_component();
        assert_ne!(active, shell.document.root_component());
        assert_eq!(
            shell.document.components().get(active).unwrap().name,
            "Bracket"
        );
        shell.refresh_view();
        let row = shell
            .design
            .root
            .children
            .iter()
            .find(|n| n.kind == NodeKind::Component)
            .expect("an occurrence row")
            .clone();
        assert_eq!(row.name, "Bracket:1");
        assert_eq!(shell.design.active_component, row.id);

        // An extrude now goes into the active component.
        let spec = registry::find("extrude").unwrap();
        let mut ex = crate::command::FeatureCommand::new(
            spec,
            crate::command::FeatureType::for_command("extrude").unwrap(),
        );
        with_cx(&mut shell, |cx| ex.begin(cx));
        with_cx(&mut shell, |cx| ex.commit(cx)).unwrap();
        let body = &shell.regen.bodies[0];
        assert_eq!(body.component, active);
        let row = shell.design.root.find(row.id).unwrap();
        let bodies = row.children.iter().find(|n| n.name == "Bodies").unwrap();
        assert_eq!(
            bodies.children.len(),
            1,
            "the body shows under the component"
        );
        assert!(
            shell
                .design
                .root
                .find(node::BODIES)
                .unwrap()
                .children
                .is_empty()
        );
    }

    #[test]
    fn extrude_with_new_component_operation() {
        let mut shell = Shell::new(sketch_document(), "Test");
        let spec = registry::find("extrude").unwrap();
        let mut ex = crate::command::FeatureCommand::new(
            spec,
            crate::command::FeatureType::for_command("extrude").unwrap(),
        );
        with_cx(&mut shell, |cx| ex.begin(cx));
        ex.form_mut().set_choice(8, NEW_COMPONENT);
        // The first OK refreshes the preview for the changed option, as in the app.
        let _ = with_cx(&mut shell, |cx| ex.commit(cx));
        with_cx(&mut shell, |cx| ex.commit(cx)).unwrap();
        let body = &shell.regen.bodies[0];
        assert_ne!(body.component, shell.document.root_component());
        assert_eq!(
            shell
                .document
                .components()
                .get(body.component)
                .unwrap()
                .name,
            "Component1"
        );
        // One undo takes back the extrude and its component.
        shell.document.undo().unwrap();
        shell.sync();
        assert!(shell.regen.bodies.is_empty());
        assert_eq!(shell.document.components().iter().count(), 1);
    }

    #[test]
    fn components_from_bodies_then_move_and_copy() {
        let mut shell = Shell::new(box_document(), "Test");
        let body = shell.regen.bodies[0].id;
        let before = center(&shell, body);
        shell.selection.pick(
            EntityRef::new(EntityKind::Body, design::body_node(body)),
            PickMode::Replace,
        );
        let mut cmd =
            ComponentCommand::for_command(registry::find("create_components_from_bodies").unwrap())
                .unwrap();
        with_cx(&mut shell, |cx| cmd.begin(cx));
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        let component = shell.regen.body(body).unwrap().component;
        assert_ne!(component, shell.document.root_component());
        assert!(
            (center(&shell, body) - before).norm() < 1e-9,
            "nothing moved"
        );
        let occ = shell.regen.instances[shell.regen.primary_instance(component).unwrap()]
            .occurrence()
            .unwrap();

        // Move the component 30 mm along X, previewed live; then copy it 50 mm up Y.
        shell
            .selection
            .pick(design::component_ref(occ), PickMode::Replace);
        let mut mv = MoveCommand::new(registry::find("move_copy").unwrap());
        with_cx(&mut shell, |cx| mv.begin(cx));
        assert_eq!(mv.form.choice(mv::OBJECT), 1, "components mode");
        mv.form_mut().set_text(mv::X, "30 mm");
        with_cx(&mut shell, |cx| mv.sync_preview(cx));
        assert!((center(&shell, body) - before - Vector3::new(30.0, 0.0, 0.0)).norm() < 1e-9);
        with_cx(&mut shell, |cx| mv.commit(cx)).unwrap();

        shell
            .selection
            .pick(design::component_ref(occ), PickMode::Replace);
        let mut cp = MoveCommand::new(registry::find("move_copy").unwrap());
        with_cx(&mut shell, |cx| cp.begin(cx));
        cp.form_mut().set_text(mv::Y, "50 mm");
        cp.form_mut().set_toggle(mv::COPY, true);
        with_cx(&mut shell, |cx| cp.sync_preview(cx));
        with_cx(&mut shell, |cx| cp.commit(cx)).unwrap();
        let copies: Vec<usize> = shell
            .regen
            .instances_of(component)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(copies.len(), 2);
        let offset = shell.regen.instance_offset(component, copies[1]);
        assert!((offset.translation.vector - Vector3::new(0.0, 50.0, 0.0)).norm() < 1e-9);

        // The viewport draws both copies; a pick on the second says so, and measuring it
        // measures that copy.
        let mut scene = c360_render::Scene::new();
        let mut sync = crate::scene_sync::SceneSync::default();
        shell.refresh_view();
        sync.update(&mut scene, &shell);
        assert!(sync.instance_of(body, 0).is_some());
        let second = sync.instance_of(body, copies[1] as u32).expect("drawn");
        let pick = sync
            .entity(
                c360_render::SceneItem::Body(second),
                crate::selection::SelectionFilter::ALL,
            )
            .unwrap();
        assert_eq!(pick.instance, copies[1] as u32);
        let mut cache = crate::inspect::MeshCache::default();
        let m = crate::inspect::measure(pick, &shell.regen, shell.kernel(), &mut cache, |_| {
            String::new()
        })
        .unwrap();
        let centroid = m
            .facts
            .iter()
            .find_map(|(_, q)| match q {
                crate::inspect::Quantity::Point(p) => Some(*p),
                _ => None,
            })
            .unwrap();
        let expected = before + Vector3::new(30.0, 50.0, 0.0);
        assert!((centroid - expected).norm() < 1e-6, "{centroid:?}");

        // Ground the first copy from the browser state, and delete the second.
        shell.document.set_occurrence_grounded(occ, true).unwrap();
        shell.sync();
        assert!(shell.design.grounded.contains(&occurrence_node(occ)));
    }

    #[test]
    fn move_bodies_adds_a_move_feature() {
        let mut shell = Shell::new(box_document(), "Test");
        let body = shell.regen.bodies[0].id;
        let before = center(&shell, body);
        shell.selection.pick(
            EntityRef::new(EntityKind::Body, design::body_node(body)),
            PickMode::Replace,
        );
        let mut mv = MoveCommand::new(registry::find("move_copy").unwrap());
        with_cx(&mut shell, |cx| mv.begin(cx));
        mv.form_mut().set_text(mv::Z, "-15 mm");
        with_cx(&mut shell, |cx| mv.sync_preview(cx));
        with_cx(&mut shell, |cx| mv.commit(cx)).unwrap();
        assert_eq!(shell.document.timeline().len(), 3);
        assert!((center(&shell, body) - before - Vector3::new(0.0, 0.0, -15.0)).norm() < 1e-9);
        shell.document.undo().unwrap();
        shell.sync();
        assert_eq!(shell.document.timeline().len(), 2);
        assert!((center(&shell, body) - before).norm() < 1e-9);
    }
}
