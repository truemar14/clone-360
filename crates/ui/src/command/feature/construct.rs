//! Construction planes, axes and points built by [`FeatureCommand`]: turning picks into
//! references and back.

use c360_model::feature::{AxisDefinition, ExtentTarget, PlaneDefinition, PointDefinition};
use c360_model::naming::{
    AxisRef, EntityKey, OriginAxis, OriginPlane, PlaneRef, PointRef, TopoRef,
};
use c360_model::{Document, FeatureId, FeatureKind, Regeneration};
use c360_topology::{EdgeId, FaceId};

use super::{FeatureCommand, FeatureType};
use crate::design::{self, OriginItem};
use crate::selection::{EntityKind, EntityRef};

/// The construction feature behind a browser or canvas pick.
fn construction_feature(e: EntityRef) -> Option<FeatureId> {
    (e.kind == EntityKind::Construction)
        .then(|| design::node_feature(e.id))
        .flatten()
}

/// A persistent reference to a picked body face.
fn face_ref(e: EntityRef, regen: &Regeneration) -> Option<TopoRef> {
    let (body, i) = design::topo_of(e).filter(|_| e.kind == EntityKind::Face)?;
    regen.face_ref(body, FaceId::new(i))
}

/// The pick that shows a stored face or edge reference, while it resolves.
fn topo_entity(r: &TopoRef, regen: &Regeneration) -> Option<EntityRef> {
    match &r.key {
        EntityKey::Face(_) => {
            let (body, face, _) = regen.resolve_face(r)?;
            Some(design::topo_ref(EntityKind::Face, body, face.index()))
        }
        EntityKey::Edge(_) => {
            let (body, edge, _) = regen.resolve_edge(r)?;
            Some(design::topo_ref(EntityKind::Edge, body, edge.index()))
        }
        EntityKey::Vertex(_) => None,
    }
}

/// The plane a pick names: an origin plane, a construction plane or a planar face.
pub(crate) fn plane_ref(
    e: EntityRef,
    doc: &Document,
    regen: &Regeneration,
) -> Result<PlaneRef, String> {
    if e.kind == EntityKind::Face {
        return Ok(PlaneRef::Face(
            face_ref(e, regen).ok_or("The face is gone")?,
        ));
    }
    if e.kind == EntityKind::Construction
        && let Some(OriginItem::Plane(plane)) = design::origin_item(e.id)
    {
        return Ok(PlaneRef::Origin {
            component: doc.active_component(),
            plane,
        });
    }
    match construction_feature(e).and_then(|f| Some((f, &doc.feature(f)?.feature.kind))) {
        Some((f, FeatureKind::ConstructionPlane(_))) => Ok(PlaneRef::Construction(f)),
        _ => Err("Select a plane".into()),
    }
}

/// The axis a pick names: an origin or construction axis, a sketch line, a straight or
/// circular edge, or a cylindrical face.
pub(super) fn axis_ref(
    e: EntityRef,
    doc: &Document,
    regen: &Regeneration,
) -> Result<AxisRef, String> {
    if e.kind == EntityKind::Edge {
        let (body, i) = design::topo_of(e).ok_or("Select an axis")?;
        let r = regen
            .edge_ref(body, EdgeId::new(i))
            .ok_or("The edge is gone")?;
        return Ok(AxisRef::Entity(r));
    }
    if e.kind == EntityKind::Face {
        return Ok(AxisRef::Entity(
            face_ref(e, regen).ok_or("The face is gone")?,
        ));
    }
    if let Some(r) = super::axis_ref(e, doc, regen) {
        return Ok(r);
    }
    match construction_feature(e).and_then(|f| Some((f, &doc.feature(f)?.feature.kind))) {
        Some((f, FeatureKind::ConstructionAxis(_))) => Ok(AxisRef::Construction(f)),
        _ => Err("Select an axis or a sketch line".into()),
    }
}

/// The point a pick names: the origin, a construction point or a sketch point.
pub(super) fn point_ref(
    e: EntityRef,
    doc: &Document,
    regen: &Regeneration,
) -> Result<PointRef, String> {
    if e.kind == EntityKind::Vertex {
        return Err("Points at body vertices are not supported yet; pick the origin, a construction point or a sketch point".into());
    }
    if let Some((sketch, point)) = design::sketch_entity_of(e) {
        let is_point = point == c360_model::sketch::SketchData::ORIGIN
            || regen
                .sketches
                .get(&sketch)
                .is_some_and(|g| g.point(point).is_some());
        return if is_point {
            Ok(PointRef::SketchPoint { sketch, point })
        } else {
            Err("Select a point".into())
        };
    }
    if e.kind == EntityKind::Construction && design::origin_item(e.id) == Some(OriginItem::Point) {
        return Ok(PointRef::Origin(doc.active_component()));
    }
    match construction_feature(e).and_then(|f| Some((f, &doc.feature(f)?.feature.kind))) {
        Some((f, FeatureKind::ConstructionPoint(_))) => Ok(PointRef::Construction(f)),
        _ => Err("Select a point".into()),
    }
}

/// What an extrude's To Object pick stops at: a plane or face, or a point.
pub(super) fn extent_target(
    e: EntityRef,
    doc: &Document,
    regen: &Regeneration,
) -> Result<ExtentTarget, String> {
    if let Ok(plane) = plane_ref(e, doc, regen) {
        return Ok(ExtentTarget::Plane(plane));
    }
    point_ref(e, doc, regen)
        .map(ExtentTarget::Point)
        .map_err(|_| "Extrude to a face, a plane or a point".into())
}

/// The pick that shows a stored extrude target, while it resolves.
pub(super) fn extent_entity(t: &ExtentTarget, regen: &Regeneration) -> Option<EntityRef> {
    match t {
        ExtentTarget::Plane(p) => plane_entity(p, regen),
        ExtentTarget::Point(p) => point_entity(p),
    }
}

/// The pick that shows a stored plane.
fn plane_entity(r: &PlaneRef, regen: &Regeneration) -> Option<EntityRef> {
    match r {
        PlaneRef::Origin { plane, .. } => Some(EntityRef::new(
            EntityKind::Construction,
            design::origin_node(OriginItem::Plane(*plane)),
        )),
        PlaneRef::Construction(f) => Some(EntityRef::new(
            EntityKind::Construction,
            design::feature_node(*f),
        )),
        PlaneRef::Face(r) => topo_entity(r, regen),
    }
}

/// The pick that shows a stored axis.
pub(super) fn axis_entity(r: &AxisRef, regen: &Regeneration) -> Option<EntityRef> {
    match r {
        AxisRef::Construction(f) => Some(EntityRef::new(
            EntityKind::Construction,
            design::feature_node(*f),
        )),
        AxisRef::Entity(t) => topo_entity(t, regen),
        other => super::axis_entity(other),
    }
}

/// The pick that shows a stored point.
fn point_entity(r: &PointRef) -> Option<EntityRef> {
    match r {
        PointRef::Origin(_) => Some(EntityRef::new(
            EntityKind::Construction,
            design::origin_node(OriginItem::Point),
        )),
        PointRef::Construction(f) => Some(EntityRef::new(
            EntityKind::Construction,
            design::feature_node(*f),
        )),
        PointRef::SketchPoint { sketch, point } => Some(design::sketch_entity_ref(*sketch, *point)),
        PointRef::Vertex(_) => None,
    }
}

/// The plane a Plane at Angle turns from: the sketch plane of a sketch line, otherwise
/// the origin plane that contains the axis direction best.
fn hinge_plane(axis: &AxisRef, doc: &Document, regen: &Regeneration) -> Result<PlaneRef, String> {
    let component = doc.active_component();
    let origin = |plane| PlaneRef::Origin { component, plane };
    match axis {
        AxisRef::SketchLine { sketch, .. } => match doc.feature(*sketch).map(|n| &n.feature.kind) {
            Some(FeatureKind::Sketch(s)) => Ok(s.plane.clone()),
            _ => Err("The sketch of the line is gone".into()),
        },
        AxisRef::Origin { axis, .. } => Ok(origin(match axis {
            OriginAxis::X => OriginPlane::XZ,
            OriginAxis::Y => OriginPlane::XY,
            OriginAxis::Z => OriginPlane::YZ,
        })),
        AxisRef::Construction(f) => {
            let d = regen
                .axes
                .get(f)
                .ok_or("The axis failed to compute")?
                .direction;
            let lean = |p| c360_model::regen::origin_plane_frame(p).z.dot(&d).abs();
            let plane = [OriginPlane::XZ, OriginPlane::XY, OriginPlane::YZ]
                .into_iter()
                .min_by(|a, b| lean(*a).total_cmp(&lean(*b)))
                .expect("three planes");
            if lean(plane) > 1e-6 {
                return Err(
                    "Plane at Angle needs an axis parallel to an origin plane, or a sketch line"
                        .into(),
                );
            }
            Ok(origin(plane))
        }
        AxisRef::Entity(_) => Err("Axes along body edges are not supported yet".into()),
    }
}

impl FeatureCommand {
    fn picks<T>(
        &self,
        field: usize,
        want: usize,
        what: &str,
        mut to_ref: impl FnMut(EntityRef) -> Result<T, String>,
    ) -> Result<Vec<T>, String> {
        let picked = self.form.picked(field);
        if picked.len() < want {
            return Err(format!("Select {what}"));
        }
        picked.iter().take(want).map(|e| to_ref(*e)).collect()
    }

    /// Build a construction feature from the dialog.
    pub(super) fn build_construction(
        &mut self,
        cx: &mut crate::command::CommandContext<'_>,
    ) -> Result<FeatureKind, String> {
        let (doc, regen) = (&*cx.document, cx.regen);
        Ok(match self.kind {
            FeatureType::OffsetPlane => {
                let plane = self
                    .picks(0, 1, "a plane", |e| plane_ref(e, doc, regen))?
                    .remove(0);
                let distance = self.param(cx.document, 1, false)?;
                FeatureKind::ConstructionPlane(PlaneDefinition::Offset { plane, distance })
            }
            FeatureType::PlaneAtAngle => {
                let axis = self
                    .picks(0, 1, "a line", |e| axis_ref(e, doc, regen))?
                    .remove(0);
                // An edited plane keeps the plane its angle is measured from while its
                // axis stays.
                let stored = match &self.base {
                    Some(FeatureKind::ConstructionPlane(PlaneDefinition::AtAngle {
                        plane,
                        axis: a,
                        ..
                    })) if *a == axis => Some(plane.clone()),
                    _ => None,
                };
                let plane = match stored {
                    Some(p) => p,
                    None => hinge_plane(&axis, doc, regen)?,
                };
                let angle = self.param(cx.document, 1, true)?;
                FeatureKind::ConstructionPlane(PlaneDefinition::AtAngle { plane, axis, angle })
            }
            FeatureType::Midplane => {
                let mut p = self.picks(0, 2, "two planes", |e| plane_ref(e, doc, regen))?;
                let (b, a) = (p.pop().expect("two"), p.pop().expect("two"));
                FeatureKind::ConstructionPlane(PlaneDefinition::Midplane { a, b })
            }
            FeatureType::PlaneThreePoints => {
                let mut p = self.picks(0, 3, "three points", |e| point_ref(e, doc, regen))?;
                let (c, b, a) = (
                    p.pop().expect("3"),
                    p.pop().expect("3"),
                    p.pop().expect("3"),
                );
                FeatureKind::ConstructionPlane(PlaneDefinition::ThreePoints { a, b, c })
            }
            FeatureType::AxisTwoPoints => {
                let mut p = self.picks(0, 2, "two points", |e| point_ref(e, doc, regen))?;
                let (b, a) = (p.pop().expect("two"), p.pop().expect("two"));
                FeatureKind::ConstructionAxis(AxisDefinition::TwoPoints { a, b })
            }
            FeatureType::AxisTwoPlanes => {
                let mut p = self.picks(0, 2, "two planes", |e| plane_ref(e, doc, regen))?;
                let (b, a) = (p.pop().expect("two"), p.pop().expect("two"));
                FeatureKind::ConstructionAxis(AxisDefinition::TwoPlanes { a, b })
            }
            FeatureType::PointThreePlanes => {
                let mut p = self.picks(0, 3, "three planes", |e| plane_ref(e, doc, regen))?;
                let (c, b, a) = (
                    p.pop().expect("3"),
                    p.pop().expect("3"),
                    p.pop().expect("3"),
                );
                FeatureKind::ConstructionPoint(PointDefinition::ThreePlanes { a, b, c })
            }
            FeatureType::PointAxisPlane => {
                let axis = self
                    .picks(0, 1, "a line", |e| axis_ref(e, doc, regen))?
                    .remove(0);
                let plane = self
                    .picks(1, 1, "a plane", |e| plane_ref(e, doc, regen))?
                    .remove(0);
                FeatureKind::ConstructionPoint(PointDefinition::AxisPlane { axis, plane })
            }
            FeatureType::AxisAlong => {
                let axis = self
                    .picks(0, 1, "a cylindrical face", |e| axis_ref(e, doc, regen))?
                    .remove(0);
                FeatureKind::ConstructionAxis(AxisDefinition::Along(axis))
            }
            FeatureType::Extrude | FeatureType::Revolve => unreachable!("not construction"),
        })
    }

    /// Fill the dialog from a stored construction feature. Returns `None` if a reference
    /// cannot be shown as a pick (it names a body face, edge or vertex).
    pub(super) fn prefill_construction(
        &mut self,
        kind: &FeatureKind,
        doc: &Document,
        regen: &Regeneration,
    ) -> Option<FeatureType> {
        let expression = |p: c360_model::ParamId| {
            doc.parameters()
                .get(p)
                .map(|p| p.expression.clone())
                .unwrap_or_default()
        };
        let set = |cmd: &mut Self, field: usize, picks: Option<Vec<EntityRef>>| -> Option<()> {
            cmd.form.set_picked(field, picks?, None);
            Some(())
        };
        let planes = |rs: &[&PlaneRef]| {
            rs.iter()
                .map(|r| plane_entity(r, regen))
                .collect::<Option<Vec<_>>>()
        };
        let points = |rs: &[&PointRef]| {
            rs.iter()
                .map(|r| point_entity(r))
                .collect::<Option<Vec<_>>>()
        };
        Some(match kind {
            FeatureKind::ConstructionPlane(PlaneDefinition::Offset { plane, distance }) => {
                set(self, 0, planes(&[plane]))?;
                self.set_param(1, *distance, &expression(*distance));
                FeatureType::OffsetPlane
            }
            FeatureKind::ConstructionPlane(PlaneDefinition::AtAngle { axis, angle, .. }) => {
                set(self, 0, axis_entity(axis, regen).map(|e| vec![e]))?;
                self.set_param(1, *angle, &expression(*angle));
                FeatureType::PlaneAtAngle
            }
            FeatureKind::ConstructionPlane(PlaneDefinition::Midplane { a, b }) => {
                set(self, 0, planes(&[a, b]))?;
                FeatureType::Midplane
            }
            FeatureKind::ConstructionPlane(PlaneDefinition::ThreePoints { a, b, c }) => {
                set(self, 0, points(&[a, b, c]))?;
                FeatureType::PlaneThreePoints
            }
            FeatureKind::ConstructionAxis(AxisDefinition::TwoPoints { a, b }) => {
                set(self, 0, points(&[a, b]))?;
                FeatureType::AxisTwoPoints
            }
            FeatureKind::ConstructionAxis(AxisDefinition::Along(axis)) => {
                set(self, 0, axis_entity(axis, regen).map(|e| vec![e]))?;
                FeatureType::AxisAlong
            }
            FeatureKind::ConstructionAxis(AxisDefinition::TwoPlanes { a, b }) => {
                set(self, 0, planes(&[a, b]))?;
                FeatureType::AxisTwoPlanes
            }
            FeatureKind::ConstructionPoint(PointDefinition::ThreePlanes { a, b, c }) => {
                set(self, 0, planes(&[a, b, c]))?;
                FeatureType::PointThreePlanes
            }
            FeatureKind::ConstructionPoint(PointDefinition::AxisPlane { axis, plane }) => {
                set(self, 0, axis_entity(axis, regen).map(|e| vec![e]))?;
                set(self, 1, planes(&[plane]))?;
                FeatureType::PointAxisPlane
            }
            _ => return None,
        })
    }
}

/// The command that edits a stored construction feature.
pub fn command_for(kind: &FeatureKind) -> Option<&'static str> {
    Some(match kind {
        FeatureKind::ConstructionPlane(d) => match d {
            PlaneDefinition::Offset { .. } => "offset_plane",
            PlaneDefinition::AtAngle { .. } => "plane_at_angle",
            PlaneDefinition::Midplane { .. } => "midplane",
            PlaneDefinition::ThreePoints { .. } => "plane_through_three_points",
            PlaneDefinition::NormalToAxis { .. } => return None,
        },
        FeatureKind::ConstructionAxis(d) => match d {
            AxisDefinition::TwoPoints { .. } => "axis_through_two_points",
            AxisDefinition::TwoPlanes { .. } => "axis_through_two_planes",
            AxisDefinition::Along(AxisRef::Entity(TopoRef {
                key: EntityKey::Face(_),
                ..
            })) => "axis_through_cylinder",
            _ => return None,
        },
        FeatureKind::ConstructionPoint(d) => match d {
            PointDefinition::ThreePlanes { .. } => "point_through_three_planes",
            PointDefinition::AxisPlane { .. } => "point_at_edge_and_plane",
            PointDefinition::At(_) => return None,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, CommandContext, registry};
    use crate::shell::Shell;
    use crate::shell::tests::box_document;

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

    fn origin(item: OriginItem) -> EntityRef {
        EntityRef::new(EntityKind::Construction, design::origin_node(item))
    }

    fn run(shell: &mut Shell, id: &str, picks: &[&[EntityRef]], value: Option<&str>) -> FeatureId {
        let spec = registry::find(id).unwrap();
        let mut cmd = FeatureCommand::new(spec, FeatureType::for_command(id).unwrap());
        shell.selection.clear();
        with_cx(shell, |cx| cmd.begin(cx));
        for (field, p) in picks.iter().enumerate() {
            with_cx(shell, |cx| cmd.form.focus(field, cx));
            for e in *p {
                shell.selection.pick(*e, crate::selection::PickMode::Add);
            }
            with_cx(shell, |cx| cmd.form.sync_selection(cx));
        }
        if let Some(v) = value {
            cmd.form.set_text(1, v);
        }
        with_cx(shell, |cx| cmd.sync_preview(cx));
        with_cx(shell, |cx| cmd.commit(cx)).unwrap_or_else(|e| panic!("{id}: {e:?}"));
        *shell.document.timeline().last().unwrap()
    }

    #[test]
    fn construction_commands_build_planes_axes_and_points() {
        let mut shell = Shell::new(box_document(), "Box");
        let ground = origin(OriginItem::Plane(OriginPlane::XZ));
        let right = origin(OriginItem::Plane(OriginPlane::YZ));
        let front = origin(OriginItem::Plane(OriginPlane::XY));

        let lifted = run(&mut shell, "offset_plane", &[&[ground]], Some("15 mm"));
        assert!((shell.regen.planes[&lifted].origin.y - 15.0).abs() < 1e-9);
        let lifted_pick = EntityRef::new(EntityKind::Construction, design::feature_node(lifted));
        let mid = run(&mut shell, "midplane", &[&[ground, lifted_pick]], None);
        assert!((shell.regen.planes[&mid].origin.y - 7.5).abs() < 1e-9);
        let axis = run(
            &mut shell,
            "axis_through_two_planes",
            &[&[lifted_pick, right]],
            None,
        );
        assert!(shell.regen.axes[&axis].direction.z.abs() > 0.999);
        let corner = run(
            &mut shell,
            "point_through_three_planes",
            &[&[lifted_pick, right, front]],
            None,
        );
        assert!(
            (shell.regen.points[&corner] - c360_core_math::Point3::new(0.0, 15.0, 0.0)).norm()
                < 1e-9
        );
        let x = origin(OriginItem::Axis(OriginAxis::X));
        let tilted = run(&mut shell, "plane_at_angle", &[&[x]], Some("90 deg"));
        assert!(
            shell.regen.planes[&tilted].z.z.abs() > 0.999,
            "ground turned upright"
        );
        let axis_pick = EntityRef::new(EntityKind::Construction, design::feature_node(axis));
        let pierce = run(
            &mut shell,
            "point_at_edge_and_plane",
            &[&[axis_pick], &[front]],
            None,
        );
        assert!((shell.regen.points[&pierce].y - 15.0).abs() < 1e-9);

        // The browser lists them by kind, and Measure reads them.
        let kind = |f| {
            shell
                .design
                .root
                .find(design::feature_node(f))
                .map(|n| n.kind)
        };
        assert_eq!(kind(lifted), Some(design::NodeKind::Plane));
        assert_eq!(kind(axis), Some(design::NodeKind::Axis));
        assert_eq!(kind(corner), Some(design::NodeKind::Point));

        // A vertex pick explains why it can't be used yet.
        let body = shell.regen.bodies[0].id;
        let vertex = design::topo_ref(EntityKind::Vertex, body, 0);
        let spec = registry::find("axis_through_two_points").unwrap();
        let mut cmd = FeatureCommand::new(spec, FeatureType::AxisTwoPoints);
        with_cx(&mut shell, |cx| cmd.begin(cx));
        shell
            .selection
            .pick(vertex, crate::selection::PickMode::Add);
        shell
            .selection
            .pick(origin(OriginItem::Point), crate::selection::PickMode::Add);
        with_cx(&mut shell, |cx| cmd.form.sync_selection(cx));
        with_cx(&mut shell, |cx| cmd.sync_preview(cx));
        assert!(
            cmd.error.as_deref().is_some_and(|e| e.contains("vertices")),
            "{:?}",
            cmd.error
        );
        with_cx(&mut shell, |cx| cmd.cancel(cx));
    }

    /// The box face whose outward normal is `n`.
    fn face_facing(shell: &Shell, n: c360_core_math::Vector3) -> EntityRef {
        let body = &shell.regen.bodies[0];
        let (face, _) = body
            .solid
            .faces()
            .find(|(f, data)| match body.solid.face_surface(*f) {
                Some(c360_topology::geom::FaceSurface::Plane(p)) => {
                    let z = if data.same_sense {
                        p.frame.z
                    } else {
                        -p.frame.z
                    };
                    z.dot(&n) > 0.999
                }
                _ => false,
            })
            .unwrap();
        design::topo_ref(EntityKind::Face, body.id, face.index())
    }

    #[test]
    fn planes_and_axes_from_body_faces_and_edges() {
        let mut shell = Shell::new(box_document(), "Box");
        let y = c360_core_math::Vector3::y();
        let top = face_facing(&shell, y);
        let bottom = face_facing(&shell, -y);
        // The box is 10 mm tall: 5 mm above its top face is y = 15.
        let above = run(&mut shell, "offset_plane", &[&[top]], Some("5 mm"));
        let p = shell.regen.planes[&above];
        assert!((p.origin.y - 15.0).abs() < 1e-9 && p.z.dot(&y) > 0.999);
        let mid = run(&mut shell, "midplane", &[&[top, bottom]], None);
        assert!((shell.regen.planes[&mid].origin.y - 5.0).abs() < 1e-9);
        // A vertical edge of the box pierces a plane 3 mm up at y = 3.
        let body = &shell.regen.bodies[0];
        let (edge, _) = body
            .solid
            .edges()
            .find(|(_, e)| match &e.curve {
                c360_topology::geom::EdgeCurve::Line(l) => {
                    l.direction.normalize().dot(&y).abs() > 0.999
                }
                _ => false,
            })
            .unwrap();
        let edge = design::topo_ref(EntityKind::Edge, body.id, edge.index());
        let ground = origin(OriginItem::Plane(OriginPlane::XZ));
        let low = run(&mut shell, "offset_plane", &[&[ground]], Some("3 mm"));
        let low_pick = EntityRef::new(EntityKind::Construction, design::feature_node(low));
        let point = run(
            &mut shell,
            "point_at_edge_and_plane",
            &[&[edge], &[low_pick]],
            None,
        );
        assert!((shell.regen.points[&point].y - 3.0).abs() < 1e-9);
        // Editing shows the stored face again.
        let spec = registry::find("offset_plane").unwrap();
        let cmd = FeatureCommand::edit(spec, above, &shell.document, &shell.regen).unwrap();
        assert_eq!(cmd.form.picked(0), [top]);
    }

    #[test]
    fn editing_a_plane_at_angle_keeps_its_base_plane() {
        let mut doc = box_document();
        let angle = doc.angle("30 deg").unwrap();
        let root = doc.root_component();
        let front = PlaneRef::Origin {
            component: root,
            plane: OriginPlane::XY,
        };
        let x = AxisRef::Origin {
            component: root,
            axis: OriginAxis::X,
        };
        let id = doc
            .add_feature(c360_model::Feature {
                name: String::new(),
                component: root,
                kind: FeatureKind::ConstructionPlane(PlaneDefinition::AtAngle {
                    plane: front.clone(),
                    axis: x,
                    angle,
                }),
            })
            .unwrap();
        let mut shell = Shell::new(doc, "Box");
        let spec = registry::find("plane_at_angle").unwrap();
        let mut cmd = FeatureCommand::edit(spec, id, &shell.document, &shell.regen).unwrap();
        with_cx(&mut shell, |cx| cmd.begin(cx));
        cmd.form.set_text(1, "31 deg");
        with_cx(&mut shell, |cx| cmd.sync_preview(cx));
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        match &shell.document.feature(id).unwrap().feature.kind {
            FeatureKind::ConstructionPlane(PlaneDefinition::AtAngle { plane, .. }) => {
                assert_eq!(plane, &front);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn editing_an_offset_plane_changes_its_distance() {
        let mut shell = Shell::new(box_document(), "Box");
        let ground = origin(OriginItem::Plane(OriginPlane::XZ));
        let plane = run(&mut shell, "offset_plane", &[&[ground]], Some("15 mm"));
        let spec = registry::find(
            command_for(&shell.document.feature(plane).unwrap().feature.kind).unwrap(),
        )
        .unwrap();
        let mut cmd = FeatureCommand::edit(spec, plane, &shell.document, &shell.regen).unwrap();
        assert_eq!(cmd.form.picked(0), [ground]);
        assert_eq!(cmd.form.text(1), "15 mm");
        with_cx(&mut shell, |cx| cmd.begin(cx));
        cmd.form.set_text(1, "30 mm");
        with_cx(&mut shell, |cx| cmd.sync_preview(cx));
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        assert!((shell.regen.planes[&plane].origin.y - 30.0).abs() < 1e-9);
    }
}
