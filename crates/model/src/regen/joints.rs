//! Joints in regeneration: resolve joint origins on the bodies, solve the assembly, and
//! report where every occurrence lands.

use std::collections::BTreeMap;

use c360_core_math::nalgebra::{Translation3, UnitQuaternion};
use c360_core_math::{Frame3, Point3, Rigid3, Vector3};
use c360_topology::geom::{EdgeCurve, FaceSurface, SamplingTolerance};
use c360_topology::{EdgeId, FaceId, Solid};

use super::{Regen, Regeneration};
use crate::assembly::{self, Assembly, SolverGroup, SolverJoint, SolverLink};
use crate::ids::{ComponentId, FeatureId, OccurrenceId};
use crate::joint::{
    JointFeature, JointGeometry, JointOriginFeature, MotionLinkFeature, RigidGroupFeature, Snap,
};
use crate::naming::PointRef;

/// A joint as regeneration resolved it.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedJoint {
    /// The joint feature.
    pub id: FeatureId,
    /// What the solver uses.
    pub solver: SolverJoint,
    /// Component one's joint origin, before flip, angle and offset, in its component's
    /// space.
    pub one_origin: Rigid3,
    /// The components of the two sides.
    pub components: [ComponentId; 2],
}

fn sampling() -> SamplingTolerance {
    SamplingTolerance::new(f64::INFINITY, 0.1)
}

/// A frame with Z along `z` and X as close to `x_hint` as it can be.
fn frame(origin: Point3, z: Vector3, x_hint: Option<Vector3>) -> Result<Rigid3, String> {
    let f = match x_hint {
        Some(x) => Frame3::new(origin, z, x).or_else(|| Frame3::from_normal(origin, z)),
        None => Frame3::from_normal(origin, z),
    }
    .ok_or("the joint origin has no direction")?;
    Ok(f.to_rigid())
}

/// The area centroid of a planar face, from its boundary loops projected on its plane.
fn planar_centroid(s: &Solid, f: FaceId, plane: &Frame3) -> Point3 {
    let opts = sampling();
    let (mut area, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for &l in &s.face(f).loops {
        let mut pts: Vec<Point3> = Vec::new();
        for c in s.loop_coedges(l) {
            let co = s.coedge(c);
            let mut p = s.edge_polyline(co.edge, &opts);
            if !co.forward {
                p.reverse();
            }
            pts.extend(p);
        }
        let uv: Vec<(f64, f64)> = pts
            .iter()
            .map(|p| {
                let d = p - plane.origin;
                (d.dot(&plane.x), d.dot(&plane.y))
            })
            .collect();
        for i in 0..uv.len() {
            let (x0, y0) = uv[i];
            let (x1, y1) = uv[(i + 1) % uv.len()];
            let cross = x0 * y1 - x1 * y0;
            area += cross;
            cx += (x0 + x1) * cross;
            cy += (y0 + y1) * cross;
        }
    }
    if area.abs() < 1e-12 {
        return plane.origin;
    }
    let (u, v) = (cx / (3.0 * area), cy / (3.0 * area));
    plane.origin + plane.x.into_inner() * u + plane.y.into_inner() * v
}

/// Every point on the boundary of a face.
fn boundary_points(s: &Solid, f: FaceId) -> Vec<Point3> {
    s.face_edges(f)
        .into_iter()
        .flat_map(|e| s.edge_polyline(e, &sampling()))
        .collect()
}

/// The outward normal of `f` if it is planar.
fn planar_normal(s: &Solid, f: FaceId) -> Option<(Frame3, Vector3)> {
    match s.face_surface(f)? {
        FaceSurface::Plane(p) => {
            let z = if s.face(f).same_sense {
                p.frame.z.into_inner()
            } else {
                -p.frame.z.into_inner()
            };
            Some((p.frame, z))
        }
        _ => None,
    }
}

/// The joint frame a face gives.
/// (In the face's solid's space.)
pub fn face_frame(s: &Solid, f: FaceId, snap: Snap) -> Result<Rigid3, String> {
    let surface = s.face_surface(f).ok_or("the face has no surface")?;
    match &surface {
        FaceSurface::Plane(_) => {
            let (plane, z) = planar_normal(s, f).ok_or("the face is not planar")?;
            let c = planar_centroid(s, f, &plane);
            frame(c, z, Some(plane.x.into_inner()))
        }
        FaceSurface::Cylinder(_) | FaceSurface::Cone(_) => {
            let axis = *surface.frame();
            let ts: Vec<f64> = boundary_points(s, f)
                .iter()
                .map(|p| (p - axis.origin).dot(&axis.z))
                .collect();
            let lo = ts.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = ts.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if !lo.is_finite() {
                return Err("the face has no boundary".into());
            }
            let t = match snap {
                Snap::Center => 0.5 * (lo + hi),
                Snap::Start => lo,
                Snap::End => hi,
            };
            frame(
                axis.origin + axis.z.into_inner() * t,
                axis.z.into_inner(),
                Some(axis.x.into_inner()),
            )
        }
        FaceSurface::Sphere(_) | FaceSurface::Torus(_) => {
            let f = *surface.frame();
            frame(f.origin, f.z.into_inner(), Some(f.x.into_inner()))
        }
        FaceSurface::Nurbs(_) => Err("joint origins on freeform faces are not supported".into()),
    }
}

/// The joint frame an edge gives.
/// (In the edge's solid's space.)
pub fn edge_frame(s: &Solid, e: EdgeId, snap: Snap) -> Result<Rigid3, String> {
    let edge = s.edge(e);
    let at = |t: f64| edge.curve.point_at(t);
    let end_point = |start: bool| {
        if start {
            s.vertex(edge.start).point
        } else {
            s.vertex(edge.end).point
        }
    };
    match &edge.curve {
        EdgeCurve::Circle(c) => {
            // Point Z out of the planar face the circle bounds, as Fusion does.
            let mut z = c.frame.z.into_inner();
            for f in s.edge_faces(e) {
                if let Some((_, n)) = planar_normal(s, f)
                    && n.cross(&z).norm() < 1e-6
                {
                    z = n;
                    break;
                }
            }
            let p = match snap {
                Snap::Center => c.frame.origin,
                Snap::Start => end_point(true),
                Snap::End => end_point(false),
            };
            frame(p, z, Some(c.frame.x.into_inner()))
        }
        EdgeCurve::Line(line) => {
            let p = match snap {
                Snap::Center => at(0.5 * (edge.t_start + edge.t_end)),
                Snap::Start => end_point(true),
                Snap::End => end_point(false),
            };
            frame(p, line.direction, None)
        }
        _ => {
            let t = match snap {
                Snap::Center => 0.5 * (edge.t_start + edge.t_end),
                Snap::Start => edge.t_start,
                Snap::End => edge.t_end,
            };
            frame(at(t), edge.curve.tangent_at(t), None)
        }
    }
}

impl Regen<'_> {
    /// The component an occurrence path places (the root for an empty path), if the
    /// path is placed in the design.
    fn path_component(&self, path: &[OccurrenceId]) -> Result<ComponentId, String> {
        self.out
            .instances
            .iter()
            .find(|i| i.path == path)
            .map(|i| i.component)
            .ok_or_else(|| "one of its components is no longer placed in the design".into())
    }

    /// A feature's output may be used only in its own component.
    fn check_component(&self, feature: FeatureId, component: ComponentId) -> Result<(), String> {
        match self.doc.feature(feature) {
            Some(node) if node.feature.component != component => {
                Err("the joint origin is not on the component it joins".into())
            }
            _ => Ok(()),
        }
    }

    /// The frame of a joint geometry in `component`'s space.
    fn joint_geometry(&self, component: ComponentId, g: &JointGeometry) -> Result<Rigid3, String> {
        match g {
            JointGeometry::Origin => Ok(Rigid3::identity()),
            JointGeometry::Frame(p) => Ok(p.to_isometry()),
            JointGeometry::JointOrigin(f) => {
                self.check_component(*f, component)?;
                self.out
                    .joint_origins
                    .get(f)
                    .copied()
                    .ok_or_else(|| "its joint origin failed".into())
            }
            JointGeometry::Point(p) => {
                if let PointRef::SketchPoint { sketch, .. } | PointRef::Construction(sketch) = p {
                    self.check_component(*sketch, component)?;
                }
                let at = self.point(p)?;
                let z = match p {
                    PointRef::SketchPoint { sketch, .. } => self
                        .out
                        .sketches
                        .get(sketch)
                        .map_or_else(Vector3::z, |g| g.frame.z.into_inner()),
                    _ => Vector3::z(),
                };
                frame(at, z, None)
            }
            JointGeometry::Face { face, snap } => {
                let (body, f, _) = self
                    .out
                    .resolve_face(face)
                    .ok_or("its face no longer exists")?;
                let b = self.out.body(body).ok_or("its body is gone")?;
                if b.component != component {
                    return Err("the joint origin is not on the component it joins".into());
                }
                face_frame(&b.solid, f, *snap)
            }
            JointGeometry::Edge { edge, snap } => {
                let (body, e, _) = self
                    .out
                    .resolve_edge(edge)
                    .ok_or("its edge no longer exists")?;
                let b = self.out.body(body).ok_or("its body is gone")?;
                if b.component != component {
                    return Err("the joint origin is not on the component it joins".into());
                }
                edge_frame(&b.solid, e, *snap)
            }
        }
    }

    pub(super) fn joint_origin(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        o: &JointOriginFeature,
    ) -> super::Outcome {
        let base = self.joint_geometry(component, &o.geometry)?;
        let angle = o.angle.map(|p| self.value(p)).transpose()?.unwrap_or(0.0);
        let offset = o.offset.map(|p| self.value(p)).transpose()?.unwrap_or(0.0);
        let mut adjust = Rigid3::from_parts(
            Translation3::new(0.0, 0.0, offset),
            UnitQuaternion::from_axis_angle(&Vector3::z_axis(), angle),
        );
        if o.flip {
            adjust *= assembly::flip_rotation();
        }
        self.out.joint_origins.insert(id, base * adjust);
        Ok(Vec::new())
    }

    pub(super) fn joint(&mut self, id: FeatureId, j: &JointFeature) -> super::Outcome {
        if j.one.occurrence == j.two.occurrence {
            return Err("a joint needs two different components".into());
        }
        let c1 = self.path_component(&j.one.occurrence)?;
        let c2 = self.path_component(&j.two.occurrence)?;
        let one = self.joint_geometry(c1, &j.one.geometry)?;
        let two = self.joint_geometry(c2, &j.two.geometry)?;
        let angle = j.angle.map(|p| self.value(p)).transpose()?.unwrap_or(0.0);
        let offset = j.offset.map(|p| self.value(p)).transpose()?.unwrap_or(0.0);
        let adjust = assembly::joint_adjustment(j.flip, angle, offset);
        self.out.joints.insert(
            id,
            ResolvedJoint {
                id,
                solver: SolverJoint {
                    id,
                    kind: j.kind,
                    one: j.one.occurrence.clone(),
                    one_frame: one * adjust.inverse(),
                    two: j.two.occurrence.clone(),
                    two_frame: two,
                    limits: j.limits.clone(),
                    locked: j.locked,
                },
                one_origin: one,
                components: [c1, c2],
            },
        );
        Ok(Vec::new())
    }

    pub(super) fn rigid_group(&mut self, id: FeatureId, g: &RigidGroupFeature) -> super::Outcome {
        if g.occurrences.len() < 2 {
            return Err("a rigid group needs two or more components".into());
        }
        for p in &g.occurrences {
            self.path_component(p)?;
        }
        self.out.groups.insert(
            id,
            SolverGroup {
                id,
                members: g.occurrences.clone(),
            },
        );
        Ok(Vec::new())
    }

    pub(super) fn contact_set(
        &mut self,
        id: FeatureId,
        c: &crate::joint::ContactSetFeature,
    ) -> super::Outcome {
        if c.occurrences.len() < 2 {
            return Err("a contact set needs two or more components".into());
        }
        for p in &c.occurrences {
            self.path_component(p)?;
        }
        self.out.contacts.insert(id, c.occurrences.clone());
        Ok(Vec::new())
    }

    pub(super) fn motion_link(&mut self, id: FeatureId, l: &MotionLinkFeature) -> super::Outcome {
        for side in [l.first, l.second] {
            let j = self
                .out
                .joints
                .get(&side.joint)
                .ok_or("one of its joints failed")?;
            if side.dof >= j.solver.kind.dofs().len() {
                return Err("the joint no longer has that motion".into());
            }
        }
        if l.first.joint == l.second.joint && l.first.dof == l.second.dof {
            return Err("a motion link needs two different motions".into());
        }
        if l.first_value.abs() < 1e-12 {
            return Err("the first value cannot be zero".into());
        }
        let ratio = l.second_value / l.first_value * if l.reverse { -1.0 } else { 1.0 };
        self.out.links.insert(
            id,
            SolverLink {
                id,
                first: (l.first.joint, l.first.dof),
                second: (l.second.joint, l.second.dof),
                ratio,
            },
        );
        Ok(Vec::new())
    }

    /// Solve the joints and move every instance to where they put it.
    pub(super) fn solve_assembly(&mut self) {
        if self.out.joints.is_empty() && self.out.groups.is_empty() {
            return;
        }
        self.out.assembly_scale = self.assembly_scale();
        let asm = self.out.assembly(self.doc);
        let solution = assembly::solve(&asm, &assembly::Request::default());
        for (id, why) in &solution.failed {
            self.out
                .status
                .insert(*id, crate::regen::FeatureStatus::Error(why.clone()));
        }
        self.out.solved = solution
            .moved(&asm, 1e-9)
            .into_iter()
            .map(|o| (o, solution.placements[&o]))
            .collect();
        self.out.joint_values = solution.values;
        self.out.instances = super::instances_with(self.doc, &solution.placements);
    }

    /// A typical size of the design: the diagonal of all bodies in their components.
    fn assembly_scale(&self) -> f64 {
        let b = self
            .out
            .bodies
            .iter()
            .fold(c360_core_math::Aabb3::EMPTY, |acc, b| {
                acc.union(&b.solid.bounding_box())
            });
        if b.is_empty() {
            100.0
        } else {
            b.diagonal().max(1.0)
        }
    }
}

impl Regeneration {
    /// The assembly as the solver sees it: occurrence placements from `doc` (as solved,
    /// once regeneration is done), and every joint, group and link that computed.
    pub fn assembly(&self, doc: &crate::Document) -> Assembly {
        let mut placements = BTreeMap::new();
        let mut grounded = std::collections::BTreeSet::new();
        for c in doc.components().iter() {
            for o in &c.occurrences {
                placements.insert(o.id, o.placement.to_isometry());
                if o.grounded {
                    grounded.insert(o.id);
                }
            }
        }
        for (o, p) in &self.solved {
            placements.insert(*o, *p);
        }
        Assembly {
            placements,
            grounded,
            joints: self.joints.values().map(|j| j.solver.clone()).collect(),
            groups: self.groups.values().cloned().collect(),
            links: self.links.values().cloned().collect(),
            scale: self.assembly_scale,
            pulls: Vec::new(),
        }
    }
}
