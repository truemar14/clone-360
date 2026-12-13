//! Construction planes, axes and points.
//!
//! Each construction feature resolves its references (origin geometry, earlier
//! construction features and sketch geometry) and stores a frame, an axis or a point in
//! the [`Regeneration`](super::Regeneration). References to body faces, edges and
//! vertices need persistent names and report that they are not supported yet.

use c360_core_math::nalgebra::{Matrix3, Rotation3};
use c360_core_math::{Frame3, Point3, UnitVector3, Vector3};
use c360_kernel::Axis;

use super::{Outcome, Regen, origin_axis_direction};
use crate::feature::{AxisDefinition, PlaneDefinition, PointDefinition};
use crate::ids::FeatureId;
use crate::naming::PointRef;
use crate::sketch::SketchData;

const EPS: f64 = 1e-9;

fn unit(v: Vector3, what: &str) -> Result<UnitVector3, String> {
    UnitVector3::try_new(v, EPS).ok_or_else(|| what.to_owned())
}

/// The line where two planes meet, if they are not parallel.
pub fn plane_intersection(a: &Frame3, b: &Frame3) -> Option<Axis> {
    let dir = a.z.cross(&b.z);
    let direction = UnitVector3::try_new(dir, EPS)?;
    // The point on the line nearest the world origin: it satisfies both plane equations
    // and lies in the plane through the origin normal to the line.
    let m = Matrix3::from_rows(&[a.z.transpose(), b.z.transpose(), direction.transpose()]);
    let rhs = Vector3::new(a.z.dot(&a.origin.coords), b.z.dot(&b.origin.coords), 0.0);
    let p = m.lu().solve(&rhs)?;
    Some(Axis {
        origin: Point3::from(p),
        direction,
    })
}

/// Where a line pierces a plane, if it is not parallel to it.
pub fn line_plane_intersection(axis: &Axis, plane: &Frame3) -> Option<Point3> {
    let along = axis.direction.dot(&plane.z);
    if along.abs() < EPS {
        return None;
    }
    let t = (plane.origin - axis.origin).dot(&plane.z) / along;
    Some(axis.origin + axis.direction.into_inner() * t)
}

impl Regen<'_> {
    pub(super) fn point(&self, r: &PointRef) -> Result<Point3, String> {
        match r {
            PointRef::Origin(_) => Ok(Point3::origin()),
            PointRef::Construction(f) => self
                .out
                .points
                .get(f)
                .copied()
                .ok_or_else(|| "its construction point failed".to_string()),
            PointRef::SketchPoint { sketch, point } => {
                let g = self
                    .out
                    .sketches
                    .get(sketch)
                    .ok_or("the sketch with the point did not compute")?;
                match g.point(*point) {
                    Some(p) => Ok(g.to_world(p)),
                    None if *point == SketchData::ORIGIN => Ok(g.frame.origin),
                    None => Err("the sketch point no longer exists".into()),
                }
            }
            PointRef::Vertex(_) => Err("points on body vertices are not supported yet".into()),
        }
    }

    pub(super) fn construction_plane(&mut self, id: FeatureId, def: &PlaneDefinition) -> Outcome {
        let frame = match def {
            PlaneDefinition::Offset { plane, distance } => {
                let mut frame = self.plane(plane)?;
                frame.origin += frame.z.into_inner() * self.value(*distance)?;
                frame
            }
            PlaneDefinition::AtAngle { plane, axis, angle } => {
                let base = self.plane(plane)?;
                let hinge = self.axis(axis)?;
                // The base plane only sets where the angle is measured from: the axis
                // must run parallel to it, and the new plane passes through the axis.
                if hinge.direction.dot(&base.z).abs() > 1e-6 {
                    return Err("the axis is not parallel to the plane".into());
                }
                let turn = Rotation3::from_axis_angle(&hinge.direction, self.value(*angle)?);
                let z = turn * base.z.into_inner();
                Frame3::new(hinge.origin, z, hinge.direction.into_inner())
                    .ok_or("the plane could not be oriented")?
            }
            PlaneDefinition::Midplane { a, b } => {
                let (a, b) = (self.plane(a)?, self.plane(b)?);
                match plane_intersection(&a, &b) {
                    None => {
                        let d = (b.origin - a.origin).dot(&a.z);
                        let mut frame = a;
                        frame.origin += a.z.into_inner() * (d / 2.0);
                        frame
                    }
                    Some(line) => {
                        // The bisector of the acute angle between the planes: the normals
                        // added when they lean the same way, subtracted when they oppose.
                        let s = if a.z.dot(&b.z) >= 0.0 { 1.0 } else { -1.0 };
                        let z = unit(
                            a.z.into_inner() + b.z.into_inner() * s,
                            "the planes coincide",
                        )?;
                        Frame3::new(line.origin, z.into_inner(), line.direction.into_inner())
                            .ok_or("the plane could not be oriented")?
                    }
                }
            }
            PlaneDefinition::ThreePoints { a, b, c } => {
                let (a, b, c) = (self.point(a)?, self.point(b)?, self.point(c)?);
                let z = (b - a).cross(&(c - a));
                if z.norm() < EPS * (b - a).norm().max(1.0) {
                    return Err("the three points lie on one line".into());
                }
                Frame3::new(a, z, b - a).ok_or("the three points lie on one line")?
            }
            PlaneDefinition::NormalToAxis { axis, point } => {
                let axis = self.axis(axis)?;
                let p = self.point(point)?;
                Frame3::from_normal(p, axis.direction.into_inner())
                    .ok_or("the plane could not be oriented")?
            }
        };
        self.out.planes.insert(id, frame);
        Ok(Vec::new())
    }

    pub(super) fn construction_axis(&mut self, id: FeatureId, def: &AxisDefinition) -> Outcome {
        let axis = match def {
            AxisDefinition::TwoPoints { a, b } => {
                let (a, b) = (self.point(a)?, self.point(b)?);
                Axis {
                    origin: a,
                    direction: unit(b - a, "the two points coincide")?,
                }
            }
            AxisDefinition::TwoPlanes { a, b } => {
                let (a, b) = (self.plane(a)?, self.plane(b)?);
                plane_intersection(&a, &b).ok_or("the planes are parallel")?
            }
            AxisDefinition::Along(r) => self.axis(r)?,
            AxisDefinition::NormalToPlane { plane, point } => {
                let plane = self.plane(plane)?;
                Axis {
                    origin: self.point(point)?,
                    direction: plane.z,
                }
            }
        };
        self.out.axes.insert(id, axis);
        Ok(Vec::new())
    }

    pub(super) fn construction_point(&mut self, id: FeatureId, def: &PointDefinition) -> Outcome {
        let p = match def {
            PointDefinition::At(r) => self.point(r)?,
            PointDefinition::ThreePlanes { a, b, c } => {
                let (a, b, c) = (self.plane(a)?, self.plane(b)?, self.plane(c)?);
                let m = Matrix3::from_rows(&[a.z.transpose(), b.z.transpose(), c.z.transpose()]);
                if m.determinant().abs() < 1e-9 {
                    return Err("the three planes do not meet in one point".into());
                }
                let rhs = Vector3::new(
                    a.z.dot(&a.origin.coords),
                    b.z.dot(&b.origin.coords),
                    c.z.dot(&c.origin.coords),
                );
                Point3::from(
                    m.lu()
                        .solve(&rhs)
                        .ok_or("the three planes do not meet in one point")?,
                )
            }
            PointDefinition::AxisPlane { axis, plane } => {
                let (axis, plane) = (self.axis(axis)?, self.plane(plane)?);
                line_plane_intersection(&axis, &plane).ok_or("the axis is parallel to the plane")?
            }
        };
        self.out.points.insert(id, p);
        Ok(Vec::new())
    }

    /// The axis a body entity stands for: a straight edge, the axis of a circular edge,
    /// or the axis of a cylindrical, conical or toroidal face.
    pub(super) fn entity_axis(&self, r: &crate::naming::TopoRef) -> Result<Axis, String> {
        use c360_topology::geom::{EdgeCurve, FaceSurface};
        if let Some((body, edge, _)) = self.out.resolve_edge(r) {
            let solid = &self.out.body(body).ok_or("its body is gone")?.solid;
            let e = solid.edge(edge);
            return match &e.curve {
                EdgeCurve::Line(line) => Ok(Axis {
                    origin: solid.vertex(e.start).point,
                    direction: unit(line.direction, "the edge has no length")?,
                }),
                EdgeCurve::Circle(c) => Ok(Axis {
                    origin: c.frame.origin,
                    direction: c.frame.z,
                }),
                _ => Err("the edge is neither straight nor circular".into()),
            };
        }
        let (body, face, _) = self
            .out
            .resolve_face(r)
            .ok_or("its edge or face no longer exists")?;
        let solid = &self.out.body(body).ok_or("its body is gone")?.solid;
        match solid.face_surface(face) {
            Some(s @ (FaceSurface::Cylinder(_) | FaceSurface::Cone(_) | FaceSurface::Torus(_))) => {
                let f = *s.frame();
                Ok(Axis {
                    origin: f.origin,
                    direction: f.z,
                })
            }
            _ => Err("the face has no axis".into()),
        }
    }

    /// The axis of a construction-axis feature.
    pub(super) fn construction_axis_of(&self, f: FeatureId) -> Result<Axis, String> {
        self.out
            .axes
            .get(&f)
            .copied()
            .ok_or_else(|| "its construction axis failed".to_string())
    }
}

/// The direction of an origin axis as a unit vector.
pub(super) fn origin_axis(axis: crate::naming::OriginAxis) -> Axis {
    Axis {
        origin: Point3::origin(),
        direction: UnitVector3::new_unchecked(origin_axis_direction(axis)),
    }
}
