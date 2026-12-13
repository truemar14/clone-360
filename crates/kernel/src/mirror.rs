//! Mirror: reflect a solid in a plane.
//!
//! A reflection turns right-handed frames left-handed, so every curve and surface is
//! re-placed on a right-handed frame that describes the same reflected point set, and
//! p-curves follow the change of parameters that implies:
//!
//! - lines and NURBS map point by point (parameters unchanged);
//! - circles and ellipses take the frame `(Rx, Ry, −Rz)`, which keeps their angle;
//! - planes take `(Rx, Ry, −Rz)` too: `(u, v)` is unchanged but the natural normal flips;
//! - cylinders, cones, spheres and tori take `(Rx, Ry, −Rz)`, which keeps `u` and negates
//!   `v` (a cone's half-angle changes sign, a torus's `v` becomes `2π − v`); their natural
//!   normal maps to the reflected normal;
//! - NURBS surfaces map their control points, which flips the natural normal.
//!
//! Loops are reversed, since a reflection reverses the winding seen from outside.

use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::Arc;

use c360_core_math::{Frame3, Point2, Point3, UnitVector3, Vector2, Vector3};
use c360_geometry::{Circle3, Ellipse3, Line3};
use c360_topology::geom::{Cone, Cylinder, EdgeCurve, FaceSurface, PCurve, Plane, Sphere, Torus};
use c360_topology::{CoedgeSpec, EntityRef, Solid};

use crate::primitives::Built;
use crate::{InputRef, KernelError, ShapeHistory};

/// Reflection in the plane through `origin` with unit normal `n`.
#[derive(Debug, Clone, Copy)]
struct Reflection {
    origin: Point3,
    n: Vector3,
}

impl Reflection {
    fn vector(&self, v: Vector3) -> Vector3 {
        v - self.n * (2.0 * v.dot(&self.n))
    }

    fn point(&self, p: Point3) -> Point3 {
        p - self.n * (2.0 * (p - self.origin).dot(&self.n))
    }

    /// `(Rx, Ry, −Rz)`: right-handed again.
    fn frame(&self, f: &Frame3) -> Frame3 {
        let u = |v: Vector3| UnitVector3::new_normalize(v);
        Frame3 {
            origin: self.point(f.origin),
            x: u(self.vector(f.x.into_inner())),
            y: u(self.vector(f.y.into_inner())),
            z: u(-self.vector(f.z.into_inner())),
        }
    }

    fn curve(&self, c: &EdgeCurve) -> EdgeCurve {
        match c {
            EdgeCurve::Line(l) => EdgeCurve::Line(Line3 {
                origin: self.point(l.origin),
                direction: self.vector(l.direction),
            }),
            EdgeCurve::Circle(c) => EdgeCurve::Circle(Circle3 {
                frame: self.frame(&c.frame),
                radius: c.radius,
            }),
            EdgeCurve::Ellipse(e) => EdgeCurve::Ellipse(Ellipse3 {
                frame: self.frame(&e.frame),
                ..*e
            }),
            EdgeCurve::Nurbs(c) => EdgeCurve::Nurbs(Arc::new(
                c.map_points(|p| self.point(Point3::from(*p)).coords),
            )),
        }
    }

    /// The reflected surface, the map of its parameters, and whether the natural normal
    /// flipped relative to the reflected one.
    fn surface(&self, s: &FaceSurface) -> (FaceSurface, UvMap, bool) {
        let keep = UvMap { c: None };
        let negate_v = |c: f64| UvMap { c: Some(c) };
        match s {
            FaceSurface::Plane(p) => (
                FaceSurface::Plane(Plane {
                    frame: self.frame(&p.frame),
                }),
                keep,
                true,
            ),
            FaceSurface::Cylinder(c) => (
                FaceSurface::Cylinder(Cylinder {
                    frame: self.frame(&c.frame),
                    ..*c
                }),
                negate_v(0.0),
                false,
            ),
            FaceSurface::Cone(c) => (
                FaceSurface::Cone(Cone {
                    frame: self.frame(&c.frame),
                    radius: c.radius,
                    half_angle: -c.half_angle,
                }),
                negate_v(0.0),
                false,
            ),
            FaceSurface::Sphere(c) => (
                FaceSurface::Sphere(Sphere {
                    frame: self.frame(&c.frame),
                    ..*c
                }),
                negate_v(0.0),
                false,
            ),
            FaceSurface::Torus(c) => (
                FaceSurface::Torus(Torus {
                    frame: self.frame(&c.frame),
                    ..*c
                }),
                negate_v(TAU),
                false,
            ),
            FaceSurface::Nurbs(n) => (
                FaceSurface::Nurbs(Arc::new(n.map_points(|p| self.point(*p)))),
                keep,
                true,
            ),
        }
    }
}

/// `(u, v) ↦ (u, c − v)` when `c` is set, identity otherwise.
#[derive(Debug, Clone, Copy)]
struct UvMap {
    c: Option<f64>,
}

impl UvMap {
    fn pcurve(&self, p: &PCurve) -> PCurve {
        let Some(c) = self.c else {
            return p.clone();
        };
        match p {
            PCurve::Linear { origin, dir } => PCurve::Linear {
                origin: Point2::new(origin.x, c - origin.y),
                dir: Vector2::new(dir.x, -dir.y),
            },
            PCurve::Spline(s) => {
                PCurve::Spline(Arc::new(s.map_points(|q| {
                    c360_core_math::nalgebra::SVector::<f64, 2>::new(q.x, c - q.y)
                })))
            }
        }
    }
}

/// `body` reflected in the plane through `plane.origin` normal to `plane.z`.
pub(crate) fn mirror(body: &Solid, plane: &Frame3) -> Result<Built, KernelError> {
    let r = Reflection {
        origin: plane.origin,
        n: plane.z.into_inner(),
    };
    let mut out = Solid::new();
    let mut history = ShapeHistory::default();
    let input = |entity| InputRef { operand: 0, entity };
    let mut verts = HashMap::new();
    for (id, v) in body.vertices() {
        let nv = out.add_vertex(r.point(v.point));
        out.vertex_mut(nv).tolerance = v.tolerance;
        verts.insert(id, nv);
        history
            .modified
            .push((input(EntityRef::Vertex(id)), EntityRef::Vertex(nv)));
    }
    let mut edges = HashMap::new();
    for (id, e) in body.edges() {
        let ne = out.add_edge(
            r.curve(&e.curve),
            e.t_start,
            e.t_end,
            verts[&e.start],
            verts[&e.end],
        )?;
        out.edge_mut(ne).tolerance = e.tolerance;
        edges.insert(id, ne);
        history
            .modified
            .push((input(EntityRef::Edge(id)), EntityRef::Edge(ne)));
    }
    for (_, lump) in body.lumps() {
        let nl = out.add_lump();
        for &sh in &lump.shells {
            let ns = out.add_shell(nl);
            for &f in &body.shell(sh).faces {
                let face = body.face(f);
                let surface = body
                    .face_surface(f)
                    .ok_or_else(|| KernelError::InvalidInput("a face has no surface".into()))?;
                let (surface, map, flipped) = r.surface(&surface);
                let mut loops = Vec::with_capacity(face.loops.len());
                for &l in &face.loops {
                    let lp: Vec<CoedgeSpec> = body
                        .loop_coedges(l)
                        .into_iter()
                        .rev()
                        .map(|c| {
                            let co = body.coedge(c);
                            CoedgeSpec {
                                edge: edges[&co.edge],
                                forward: !co.forward,
                                pcurve: co.pcurve.as_ref().map(|p| map.pcurve(p)),
                            }
                        })
                        .collect();
                    if !lp.is_empty() {
                        loops.push(lp);
                    }
                }
                let nf = out.add_face(ns, surface, face.same_sense != flipped, &loops)?;
                out.face_mut(nf).tolerance = face.tolerance;
                history
                    .modified
                    .push((input(EntityRef::Face(f)), EntityRef::Face(nf)));
            }
        }
    }
    Ok(Built {
        solid: out,
        history,
    })
}
