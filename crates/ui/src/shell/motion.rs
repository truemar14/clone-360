//! Moving components without editing the timeline: dragging with the mouse along the
//! joints' free motions, and playing a joint's motion back (Animate Joint).
//!
//! While a motion runs, the occurrences' placements live here and the viewport draws
//! the bodies there; the document is only changed when a drag ends (one undo step).
//! Components in a contact set stop where they would pass through each other.

use std::collections::BTreeMap;

use c360_core_math::{Point3, Rigid3, Vector3};
use c360_kernel::{ModelingKernel, TessellationParams};
use c360_model::assembly::{self, Assembly, Drive, Pull, Request};
use c360_model::contact::{self, ContactMesh};
use c360_model::{ComponentId, FeatureId, OccurrenceId, Regeneration};

use super::Shell;
use crate::selection::EntityRef;

/// How far bodies may sink into each other before it counts as passing through (mm).
const CONTACT_TOLERANCE: f64 = 1e-4;

/// What is moving.
#[derive(Debug, Clone, PartialEq)]
enum Kind {
    /// The pointer drags a point of an occurrence across a plane facing the camera.
    Drag {
        path: Vec<OccurrenceId>,
        /// The grabbed point in the dragged component's space.
        grab: Point3,
        /// A point of the drag plane, and its normal.
        plane: (Point3, Vector3),
        /// The joints move the occurrence; otherwise it slides freely.
        jointed: bool,
    },
    /// A joint turns or slides back and forth.
    Animate {
        joint: FeatureId,
        /// Speed in rad/s or mm/s, signed by direction.
        speed: f64,
        /// Distance travelled, for joints with no limits (one full turn, then back).
        travelled: f64,
        range: f64,
    },
}

/// A running drag or animation.
#[derive(Debug, Clone)]
pub struct Motion {
    kind: Kind,
    /// The assembly as it was when the motion started, with the current placements.
    asm: Assembly,
    /// Components that may not interfere, and their meshes (component space).
    contacts: Vec<Vec<(Vec<OccurrenceId>, ComponentId)>>,
    meshes: BTreeMap<ComponentId, ContactMesh>,
    /// Bumped whenever the placements change.
    epoch: u64,
    /// What the status bar says while it runs.
    status: Option<String>,
}

/// The joint values and drive limits as text for the status bar.
fn describe(value: f64, angle: bool) -> String {
    if angle {
        format!("{:.1}°", value.to_degrees())
    } else {
        format!("{value:.2} mm")
    }
}

impl Motion {
    fn new(kind: Kind, shell: &Shell) -> Self {
        let regen = &shell.regen;
        let asm = regen.assembly(&shell.document);
        let mut contacts = Vec::new();
        let mut meshes = BTreeMap::new();
        for paths in regen.contacts.values() {
            let mut set = Vec::new();
            for p in paths {
                let Some(i) = regen.instances.iter().position(|i| &i.path == p) else {
                    continue;
                };
                let component = regen.instances[i].component;
                meshes
                    .entry(component)
                    .or_insert_with(|| component_mesh(shell, component));
                set.push((p.clone(), component));
            }
            contacts.push(set);
        }
        Self {
            kind,
            asm,
            contacts,
            meshes,
            epoch: 1,
            status: None,
        }
    }

    /// Whether any contact set has two members passing through each other.
    fn interferes(&self, placements: &BTreeMap<OccurrenceId, Rigid3>) -> bool {
        let world = |path: &[OccurrenceId]| {
            path.iter().fold(Rigid3::identity(), |w, o| {
                w * placements.get(o).copied().unwrap_or_else(Rigid3::identity)
            })
        };
        self.contacts.iter().any(|set| {
            set.iter().enumerate().any(|(i, (pa, ca))| {
                set[i + 1..].iter().any(|(pb, cb)| {
                    contact::interfere(
                        &self.meshes[ca],
                        &world(pa),
                        &self.meshes[cb],
                        &world(pb),
                        CONTACT_TOLERANCE,
                    )
                })
            })
        })
    }

    /// Placements for `request` from the current ones, stopped short of interference:
    /// `request(t)` for the largest `t` in `[0, 1]` found that does not interfere.
    fn advance(
        &mut self,
        request: impl Fn(f64) -> Request,
    ) -> Option<(BTreeMap<OccurrenceId, Rigid3>, assembly::Solution)> {
        let full = assembly::solve(&self.asm, &request(1.0));
        if !self.interferes(&full.placements) {
            return Some((full.placements.clone(), full));
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        let mut best = None;
        for _ in 0..10 {
            let t = 0.5 * (lo + hi);
            let s = assembly::solve(&self.asm, &request(t));
            if self.interferes(&s.placements) {
                hi = t;
            } else {
                lo = t;
                best = Some(s);
            }
        }
        best.map(|s| (s.placements.clone(), s))
    }

    fn set(&mut self, placements: BTreeMap<OccurrenceId, Rigid3>) {
        if placements != self.asm.placements {
            self.asm.placements = placements;
            self.epoch += 1;
        }
    }
}

/// The triangles of every body of `component`, in the component's space.
fn component_mesh(shell: &Shell, component: ComponentId) -> ContactMesh {
    let mut out = ContactMesh::default();
    for body in shell
        .regen
        .bodies
        .iter()
        .filter(|b| b.component == component)
    {
        let params = TessellationParams::for_solid(&body.solid);
        let Ok(mesh) = shell.kernel().tessellate(&body.solid, &params) else {
            continue;
        };
        let back = body.placement.inverse();
        out.extend(&ContactMesh::new(
            mesh.triangles().map(|t| t.map(|p| back * p)).collect(),
        ));
    }
    for body in shell
        .regen
        .meshes
        .iter()
        .filter(|b| b.component == component)
    {
        let back = body.placement.inverse();
        let p = &body.mesh.positions;
        out.extend(&ContactMesh::new(
            body.mesh
                .triangles
                .iter()
                .map(|t| t.map(|i| back * Point3::from(p[i as usize])))
                .collect(),
        ));
    }
    out
}

/// The occurrence path of a picked body, face, edge or vertex.
pub(crate) fn pick_path(regen: &Regeneration, e: EntityRef) -> Option<Vec<OccurrenceId>> {
    let body = crate::design::topo_of(e)
        .map(|(b, _)| b)
        .or_else(|| crate::design::node_body(e.id))?;
    let component = regen
        .body(body)
        .map(|b| b.component)
        .or_else(|| regen.mesh(body).map(|m| m.component))?;
    let index = if e.instance == 0 {
        regen.primary_instance(component)?
    } else {
        e.instance as usize
    };
    let i = regen.instances.get(index)?;
    (i.component == component).then(|| i.path.clone())
}

impl Shell {
    /// Whether a drag or animation is running.
    pub fn motion_active(&self) -> bool {
        self.motion.is_some()
    }

    /// Changes whenever the moving placements change (0 when nothing moves).
    pub fn motion_epoch(&self) -> u64 {
        self.motion.as_ref().map_or(0, |m| m.epoch)
    }

    /// Whether a pick may be dragged: it is on a placed, ungrounded component.
    pub fn draggable(&self, e: EntityRef) -> bool {
        if self.active.is_some() || self.sketch.is_some() {
            return false;
        }
        let Some(path) = pick_path(&self.regen, e) else {
            return false;
        };
        let Some(&last) = path.last() else {
            return false;
        };
        !self.document.occurrence(last).is_some_and(|o| o.grounded)
    }

    /// Start dragging the component under pick `e`, grabbed at world point `at`, on a
    /// plane facing `view` (the camera's forward direction). Returns whether it started.
    pub fn begin_drag(&mut self, e: EntityRef, at: Point3, view: Vector3) -> bool {
        if !self.draggable(e) {
            return false;
        }
        self.stop_motion();
        let Some(path) = pick_path(&self.regen, e) else {
            return false;
        };
        let Some(instance) = self.regen.instances.iter().find(|i| i.path == path) else {
            return false;
        };
        let grab = instance.world.inverse() * at;
        let last = *path.last().expect("draggable");
        let asm = self.regen.assembly(&self.document);
        let jointed = asm
            .joints
            .iter()
            .any(|j| j.one.last() == Some(&last) || j.two.last() == Some(&last))
            || asm
                .groups
                .iter()
                .any(|g| g.members.iter().any(|m| m.last() == Some(&last)));
        let normal = view.try_normalize(1e-12).unwrap_or_else(Vector3::z);
        self.motion = Some(Motion::new(
            Kind::Drag {
                path,
                grab,
                plane: (at, normal),
                jointed,
            },
            self,
        ));
        true
    }

    /// Move the drag to the pointer ray `(origin, direction)`.
    pub fn drag_to(&mut self, origin: Point3, direction: Vector3) {
        let Some(motion) = &mut self.motion else {
            return;
        };
        let Kind::Drag {
            path,
            grab,
            plane: (p0, n),
            jointed,
        } = motion.kind.clone()
        else {
            return;
        };
        let along = direction.dot(&n);
        if along.abs() < 1e-9 {
            return;
        }
        let target = origin + direction * ((p0 - origin).dot(&n) / along);
        let placements = motion.asm.placements.clone();
        let world = |path: &[OccurrenceId]| {
            path.iter().fold(Rigid3::identity(), |w, o| {
                w * placements.get(o).copied().unwrap_or_else(Rigid3::identity)
            })
        };
        let Some((&last, parents)) = path.split_last() else {
            return;
        };
        let now = world(&path) * grab;
        if jointed {
            let result = motion.advance(|t| Request {
                pulls: vec![Pull {
                    path: path.clone(),
                    point: grab,
                    target: now + (target - now) * t,
                }],
                ..Request::default()
            });
            if let Some((p, _)) = result {
                motion.set(p);
            }
        } else {
            // A free component slides with the pointer.
            let parent = world(parents);
            let local = placements[&last];
            let step = |t: f64| {
                let shift = parent.inverse_transform_vector(&((target - now) * t));
                let mut p = local;
                p.translation.vector += shift;
                p
            };
            let mut moved = placements.clone();
            moved.insert(last, step(1.0));
            if motion.interferes(&moved) {
                let (mut lo, mut hi) = (0.0, 1.0);
                for _ in 0..10 {
                    let t = 0.5 * (lo + hi);
                    moved.insert(last, step(t));
                    if motion.interferes(&moved) {
                        hi = t;
                    } else {
                        lo = t;
                    }
                }
                moved.insert(last, step(lo));
            }
            motion.set(moved);
        }
    }

    /// Finish a drag: joints with a rest value return to it, then the placements are
    /// written to the document as one undo step.
    pub fn end_drag(&mut self, ctx: Option<&egui::Context>) {
        let Some(mut motion) = self.motion.take() else {
            return;
        };
        if !matches!(motion.kind, Kind::Drag { .. }) {
            self.motion = Some(motion);
            return;
        }
        // Joints with a rest value spring back to it, measured from where the drag
        // left them.
        let solved = assembly::solve(&motion.asm, &Request::default());
        let drives: Vec<Drive> = motion
            .asm
            .joints
            .iter()
            .flat_map(|j| {
                let values = solved.values.get(&j.id).cloned().unwrap_or_default();
                let dofs = j.kind.dofs();
                j.limits.iter().enumerate().filter_map(move |(k, l)| {
                    let rest = l.rest?;
                    let now = *values.get(k)?;
                    let mut delta = rest - now;
                    if dofs.get(k).is_some_and(|d| d.is_angle()) {
                        delta = assembly::wrap_angle(delta);
                    }
                    (delta.abs() > 1e-12).then_some(Drive {
                        joint: j.id,
                        dof: k,
                        delta,
                    })
                })
            })
            .collect();
        if !drives.is_empty()
            && let Some((p, _)) = motion.advance(|t| Request {
                drives: scale_drives(&drives, t),
                ..Request::default()
            })
        {
            motion.set(p);
        }
        let start = self.regen.assembly(&self.document);
        let moved: BTreeMap<OccurrenceId, Rigid3> = motion
            .asm
            .placements
            .iter()
            .filter(|(o, p)| {
                start
                    .placements
                    .get(o)
                    .is_none_or(|q| assembly::distance(p, q, start.scale.max(1.0)) > 1e-9)
            })
            .map(|(o, p)| (*o, *p))
            .collect();
        if moved.is_empty() {
            self.scene_epoch += 1;
            return;
        }
        if let Err(e) = self.document.set_occurrence_placements("Drag", &moved)
            && let Some(ctx) = ctx
        {
            self.notify(ctx, crate::design::sentence(&e.to_string()));
        }
        self.sync();
    }

    /// Play joint `id` back and forth until [`Shell::stop_motion`].
    pub fn animate_joint(&mut self, id: FeatureId) -> Result<(), String> {
        let joint = self
            .regen
            .joints
            .get(&id)
            .ok_or("the joint did not compute")?;
        let kind = joint.solver.kind;
        let dof = *kind
            .dofs()
            .first()
            .ok_or("rigid and ball joints do not move")?;
        if joint.solver.locked {
            return Err("the joint is locked".into());
        }
        let scale = self.regen.assembly_scale.max(1.0);
        let (speed, range) = if dof.is_angle() {
            (std::f64::consts::FRAC_PI_2, std::f64::consts::TAU)
        } else {
            (scale / 4.0, scale / 2.0)
        };
        self.stop_motion();
        self.motion = Some(Motion::new(
            Kind::Animate {
                joint: id,
                speed,
                travelled: 0.0,
                range,
            },
            self,
        ));
        Ok(())
    }

    /// Advance an animation by `dt` seconds. Returns a status line while it runs.
    pub fn tick_motion(&mut self, dt: f64) -> Option<String> {
        let motion = self.motion.as_mut()?;
        let Kind::Animate {
            joint,
            speed,
            travelled,
            range,
        } = motion.kind.clone()
        else {
            return None;
        };
        let dt = dt.clamp(0.0, 0.1);
        let step = speed * dt;
        let request = |t: f64| Request {
            drives: vec![Drive {
                joint,
                dof: 0,
                delta: step * t,
            }],
            ..Request::default()
        };
        let mut reverse = false;
        let mut value = None;
        match motion.advance(request) {
            Some((p, s)) => {
                let moved = p != motion.asm.placements;
                value = s.values.get(&joint).and_then(|v| v.first()).copied();
                // Turn back at a limit, a contact, or after a full stroke.
                if s.at_limit.contains(&(joint, 0)) || !moved {
                    reverse = true;
                }
                motion.set(p);
            }
            None => reverse = true,
        }
        let travelled = travelled + step.abs();
        if travelled >= range {
            reverse = true;
        }
        if let Kind::Animate {
            speed: sp,
            travelled: tr,
            ..
        } = &mut motion.kind
        {
            if reverse {
                *sp = -*sp;
                *tr = 0.0;
            } else {
                *tr = travelled;
            }
        }
        let angle = self
            .regen
            .joints
            .get(&joint)
            .and_then(|j| j.solver.kind.dofs().first())
            .is_some_and(|d| d.is_angle());
        let name = self
            .document
            .feature(joint)
            .map_or("Joint", |n| n.feature.name.as_str());
        let status = match value {
            Some(v) => format!("Animating {name}: {} (Esc stops)", describe(v, angle)),
            None => format!("Animating {name} (Esc stops)"),
        };
        if let Some(m) = &mut self.motion {
            m.status = Some(status.clone());
        }
        Some(status)
    }

    /// The status bar text while a joint animates.
    pub fn motion_status(&self) -> Option<String> {
        self.motion.as_ref()?.status.clone()
    }

    /// Whether a joint animation is running (the app keeps repainting).
    pub fn animating(&self) -> bool {
        self.motion
            .as_ref()
            .is_some_and(|m| matches!(m.kind, Kind::Animate { .. }))
    }

    /// Stop a drag or animation without changing the document.
    pub fn stop_motion(&mut self) {
        if self.motion.take().is_some() {
            // Redraw the bodies where the document has them.
            self.scene_epoch += 1;
        }
    }

    /// The world placement of every instance (in [`Regeneration::instances`] order)
    /// while something moves.
    pub fn motion_worlds(&self) -> Option<Vec<Rigid3>> {
        let motion = self.motion.as_ref()?;
        let placements = &motion.asm.placements;
        Some(
            self.document
                .components()
                .flatten_with(&|o| {
                    placements
                        .get(&o.id)
                        .copied()
                        .unwrap_or_else(|| o.placement.to_isometry())
                })
                .into_iter()
                .map(|(_, _, w)| w)
                .collect(),
        )
    }
}

fn scale_drives(drives: &[Drive], t: f64) -> Vec<Drive> {
    drives
        .iter()
        .map(|d| Drive {
            delta: d.delta * t,
            ..*d
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design;
    use crate::selection::EntityKind;
    use c360_core_math::Aabb3;
    use c360_model::Placement;
    use c360_model::joint::{DofLimits, JointFeature, JointGeometry, JointSide, JointType};

    fn body_pick(shell: &Shell, occ: OccurrenceId) -> EntityRef {
        let comp = shell.document.occurrence(occ).unwrap().component;
        let body = shell
            .regen
            .bodies
            .iter()
            .find(|b| b.component == comp)
            .unwrap();
        EntityRef::new(EntityKind::Body, design::body_node(body.id))
    }

    fn occurrences(shell: &Shell) -> (OccurrenceId, OccurrenceId) {
        let occs: Vec<OccurrenceId> = shell
            .document
            .components()
            .get(shell.document.root_component())
            .unwrap()
            .occurrences
            .iter()
            .map(|o| o.id)
            .collect();
        (occs[0], occs[1])
    }

    fn bounds(shell: &Shell, occ: OccurrenceId) -> Aabb3 {
        let comp = shell.document.occurrence(occ).unwrap().component;
        shell
            .regen
            .bodies
            .iter()
            .find(|b| b.component == comp)
            .unwrap()
            .solid
            .bounding_box()
    }

    /// How deep two boxes overlap (negative: the gap between them).
    fn overlap(a: &Aabb3, b: &Aabb3) -> f64 {
        (0..3)
            .map(|k| a.max[k].min(b.max[k]) - a.min[k].max(b.min[k]))
            .fold(f64::INFINITY, f64::min)
    }

    fn center(b: &Aabb3) -> Point3 {
        nalgebra_center(b.min, b.max)
    }

    fn nalgebra_center(a: Point3, b: Point3) -> Point3 {
        Point3::from((a.coords + b.coords) * 0.5)
    }

    #[test]
    fn a_free_component_slides_and_stops_at_a_contact() {
        let mut shell = Shell::new(super::super::tests::two_component_document(), "Drag");
        let (base, post) = occurrences(&shell);
        // Grounded components do not drag.
        assert!(!shell.draggable(body_pick(&shell, base)));
        let pick = body_pick(&shell, post);
        assert!(shell.draggable(pick));
        let b = bounds(&shell, base);
        let p0 = bounds(&shell, post);
        assert!(overlap(&b, &p0) < 0.0, "{b:?} {p0:?}");

        // Seen from above, drag the post's centre over the base's centre.
        let down = -Vector3::y();
        let grab = center(&p0);
        let over = center(&b) + Vector3::y() * 100.0;
        assert!(shell.begin_drag(pick, grab, down));
        shell.drag_to(over, down);
        shell.end_drag(None);
        let p1 = bounds(&shell, post);
        assert!(overlap(&b, &p1) > 1.0, "passes into the base: {p1:?}");
        assert!(
            (p1.min.y - p0.min.y).abs() < 1e-9,
            "stays in the drag plane"
        );
        assert!(shell.document.history().undo_len() > 0);

        // Put it back, add a contact set, and drag again: it stops at the base.
        shell.document.undo().unwrap();
        shell.sync();
        assert_eq!(bounds(&shell, post), p0);
        let root = shell.document.root_component();
        shell
            .document
            .add_feature(c360_model::Feature {
                name: String::new(),
                component: root,
                kind: c360_model::FeatureKind::ContactSet(c360_model::joint::ContactSetFeature {
                    occurrences: vec![vec![base], vec![post]],
                }),
            })
            .unwrap();
        shell.sync();
        assert_eq!(shell.regen.contacts.len(), 1);
        let pick = body_pick(&shell, post);
        assert!(shell.begin_drag(pick, grab, down));
        shell.drag_to(over, down);
        shell.end_drag(None);
        let p2 = bounds(&shell, post);
        let depth = overlap(&b, &p2);
        assert!(depth.abs() < 0.2, "touches the base: {depth} {p2:?}");
        assert!((center(&p2) - center(&p0)).norm() > 30.0, "{p2:?}");
    }

    #[test]
    fn a_jointed_component_follows_its_joint_and_animates() {
        let mut shell = Shell::new(super::super::tests::two_component_document(), "Drag");
        let (base, post) = occurrences(&shell);
        let b = bounds(&shell, base);
        let p0 = bounds(&shell, post);
        // Joint frames in each component's space (both occurrences are only moved):
        // the post's bottom centre slides along X on the base's top centre.
        let along_x = c360_core_math::nalgebra::UnitQuaternion::from_axis_angle(
            &Vector3::y_axis(),
            std::f64::consts::FRAC_PI_2,
        );
        let local = |occ: OccurrenceId, world: Point3| {
            let w = shell
                .document
                .occurrence(occ)
                .unwrap()
                .placement
                .to_isometry();
            let p = w.inverse() * world;
            Placement::from_isometry(&Rigid3::from_parts(p.coords.into(), along_x))
        };
        let base_top = Point3::new(center(&b).x, b.max.y, center(&b).z);
        let post_bottom = Point3::new(center(&p0).x, p0.min.y, center(&p0).z);
        let root = shell.document.root_component();
        let id = shell
            .document
            .add_feature(c360_model::Feature {
                name: String::new(),
                component: root,
                kind: c360_model::FeatureKind::Joint(JointFeature {
                    kind: JointType::Slider,
                    one: JointSide {
                        occurrence: vec![post],
                        geometry: JointGeometry::Frame(local(post, post_bottom)),
                    },
                    two: JointSide {
                        occurrence: vec![base],
                        geometry: JointGeometry::Frame(local(base, base_top)),
                    },
                    flip: true,
                    angle: None,
                    offset: None,
                    limits: vec![DofLimits {
                        min: Some(-15.0),
                        max: Some(15.0),
                        rest: None,
                    }],
                    locked: false,
                    as_built: false,
                }),
            })
            .unwrap();
        shell.sync();
        let solved = shell.regen.solved.clone();
        assert!(!solved.is_empty());
        shell
            .document
            .set_occurrence_placements("Joint", &solved)
            .unwrap();
        shell.sync();
        let p1 = bounds(&shell, post);
        assert!((p1.min.y - b.max.y).abs() < 1e-6, "{p1:?}");
        assert!((center(&p1).z - center(&b).z).abs() < 1e-6, "{p1:?}");

        // Dragging up and sideways only slides it along X, and stops at the limit.
        let pick = body_pick(&shell, post);
        let grab = center(&p1);
        assert!(shell.begin_drag(pick, grab, -Vector3::z()));
        shell.drag_to(grab + Vector3::new(60.0, 40.0, 50.0), -Vector3::z());
        assert!(shell.motion_worlds().is_some());
        shell.end_drag(None);
        let p2 = bounds(&shell, post);
        assert!((p2.min.y - b.max.y).abs() < 1e-6, "{p2:?}");
        assert!((center(&p2).z - center(&b).z).abs() < 1e-6, "{p2:?}");
        let travel = center(&p2).x - center(&b).x;
        assert!((travel.abs() - 15.0).abs() < 1e-3, "at the limit: {travel}");

        // With a rest position the joint springs back to it when the drag ends.
        let mut f = shell.document.feature(id).unwrap().feature.clone();
        if let c360_model::FeatureKind::Joint(j) = &mut f.kind {
            j.limits[0].rest = Some(5.0);
        }
        shell.document.update_feature(id, f).unwrap();
        shell.sync();
        let undo = shell.document.history().undo_len();
        let grab = center(&bounds(&shell, post));
        assert!(shell.begin_drag(pick, grab, -Vector3::z()));
        shell.drag_to(grab - Vector3::new(60.0, 0.0, 0.0), -Vector3::z());
        shell.end_drag(None);
        assert_eq!(
            shell.document.history().undo_len(),
            undo + 1,
            "one undo step"
        );
        let travel = center(&bounds(&shell, post)).x - center(&b).x;
        assert!((travel.abs() - 5.0).abs() < 1e-3, "back at rest: {travel}");

        // Animate the joint: it moves, and stopping leaves the document alone.
        let revision = shell.document.revision();
        shell.animate_joint(id).unwrap();
        let mut seen = Vec::new();
        for _ in 0..40 {
            let status = shell.tick_motion(0.05).unwrap();
            assert!(status.starts_with("Animating"), "{status}");
            seen.push(shell.motion_worlds().unwrap());
        }
        assert!(seen.windows(2).any(|w| w[0] != w[1]));
        shell.stop_motion();
        assert!(!shell.motion_active());
        assert_eq!(shell.document.revision(), revision);
    }
}
