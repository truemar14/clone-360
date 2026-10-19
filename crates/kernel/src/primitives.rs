//! Primitive solids: box, cylinder, cone/frustum, sphere, torus.
//!
//! Curved primitives use one face per surface with a seam edge at parameter 0, matching
//! what [`revolve`](crate::ModelingKernel::revolve) produces, so downstream code sees one
//! representation.

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};

use c360_core_math::{Frame3, Point2, Point3, Tolerance, Vector2, Vector3};
use c360_geometry::Circle3;
use c360_topology::geom::{Cone, Cylinder, EdgeCurve, FaceSurface, PCurve, Sphere, Torus};
use c360_topology::{CoedgeSpec, EdgeId, EntityRef, FaceId, ShellId, Solid, VertexId};

use crate::{KernelError, Origin, Primitive, ShapeHistory};

/// A solid plus the history of how it was generated.
#[derive(Debug, Clone)]
pub(crate) struct Built {
    pub solid: Solid,
    pub history: ShapeHistory,
}

impl Built {
    fn new() -> Self {
        Self {
            solid: Solid::new(),
            history: ShapeHistory::default(),
        }
    }

    fn tag(&mut self, role: &'static str, entity: EntityRef) {
        self.history
            .generated
            .push((Origin::Primitive { role }, entity));
    }
}

fn positive(name: &str, v: f64, tol: &Tolerance) -> Result<f64, KernelError> {
    if v.is_finite() && v > tol.linear {
        Ok(v)
    } else {
        Err(KernelError::InvalidInput(format!(
            "{name} must be positive, got {v}"
        )))
    }
}

pub(crate) fn build(p: &Primitive, tol: &Tolerance) -> Result<Built, KernelError> {
    match *p {
        Primitive::Box { frame, size } => make_box(
            &frame,
            Vector3::new(
                positive("box width", size.x, tol)?,
                positive("box depth", size.y, tol)?,
                positive("box height", size.z, tol)?,
            ),
        ),
        Primitive::Cylinder {
            frame,
            radius,
            height,
        } => {
            let r = positive("cylinder radius", radius, tol)?;
            make_frustum(&frame, r, r, positive("cylinder height", height, tol)?)
        }
        Primitive::Cone {
            frame,
            bottom_radius,
            top_radius,
            height,
        } => {
            let ok = |r: f64| r.is_finite() && r >= 0.0;
            if !ok(bottom_radius) || !ok(top_radius) || bottom_radius.max(top_radius) <= tol.linear
            {
                return Err(KernelError::InvalidInput(
                    "cone radii must be non-negative and not both zero".into(),
                ));
            }
            let snap = |r: f64| if r <= tol.linear { 0.0 } else { r };
            make_frustum(
                &frame,
                snap(bottom_radius),
                snap(top_radius),
                positive("cone height", height, tol)?,
            )
        }
        Primitive::Sphere { frame, radius } => {
            make_sphere(&frame, positive("sphere radius", radius, tol)?)
        }
        Primitive::Torus {
            frame,
            major_radius,
            minor_radius,
        } => {
            let big = positive("torus major radius", major_radius, tol)?;
            let small = positive("torus minor radius", minor_radius, tol)?;
            if small >= big - tol.linear {
                return Err(KernelError::InvalidInput(
                    "torus minor radius must be less than its major radius".into(),
                ));
            }
            make_torus(&frame, big, small)
        }
    }
}

/// Add a closed polyhedron to `shell`: `faces[i]` lists loops (outer first) of indices
/// into `points`, each loop counter-clockwise about the face's outward normal. Edges are
/// shared between faces by vertex pair. Returns the face ids in input order.
pub(crate) fn add_polyhedron(
    solid: &mut Solid,
    shell: ShellId,
    points: &[Point3],
    faces: &[Vec<Vec<usize>>],
) -> Result<Vec<FaceId>, KernelError> {
    let verts: Vec<VertexId> = points.iter().map(|&p| solid.add_vertex(p)).collect();
    let mut edges: HashMap<(usize, usize), EdgeId> = HashMap::new();
    let mut face_ids = Vec::with_capacity(faces.len());
    for loops in faces {
        let outer = loops
            .first()
            .ok_or_else(|| KernelError::InvalidInput("polyhedron face without loops".into()))?;
        let frame = polygon_frame(outer.iter().map(|&i| points[i]))
            .ok_or_else(|| KernelError::InvalidInput("degenerate polyhedron face".into()))?;
        let mut specs = Vec::with_capacity(loops.len());
        for lp in loops {
            let mut coedges = Vec::with_capacity(lp.len());
            for k in 0..lp.len() {
                let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
                let key = (a.min(b), a.max(b));
                let e = match edges.get(&key) {
                    Some(&e) => e,
                    None => {
                        let e = solid.add_line_edge(verts[key.0], verts[key.1])?;
                        edges.insert(key, e);
                        e
                    }
                };
                coedges.push(CoedgeSpec::new(e, a < b));
            }
            specs.push(coedges);
        }
        face_ids.push(solid.add_face(shell, FaceSurface::plane(frame), true, &specs)?);
    }
    Ok(face_ids)
}

/// A frame on the plane of a polygon, with `z` along its Newell normal (so the polygon is
/// counter-clockwise about `z`) and `x` along its first edge.
pub(crate) fn polygon_frame(points: impl Iterator<Item = Point3>) -> Option<Frame3> {
    let pts: Vec<Point3> = points.collect();
    let mut n = Vector3::zeros();
    for (i, a) in pts.iter().enumerate() {
        let b = pts[(i + 1) % pts.len()];
        n.x += (a.y - b.y) * (a.z + b.z);
        n.y += (a.z - b.z) * (a.x + b.x);
        n.z += (a.x - b.x) * (a.y + b.y);
    }
    let origin = *pts.first()?;
    let x_hint = pts
        .iter()
        .map(|p| p - origin)
        .find(|d| d.norm() > 0.0)
        .unwrap_or_else(Vector3::x);
    Frame3::new(origin, n, x_hint).or_else(|| Frame3::from_normal(origin, n))
}

fn make_box(frame: &Frame3, size: Vector3) -> Result<Built, KernelError> {
    let mut b = Built::new();
    let lump = b.solid.add_lump();
    let shell = b.solid.add_shell(lump);
    let axes = [
        frame.x.into_inner() * size.x,
        frame.y.into_inner() * size.y,
        frame.z.into_inner() * size.z,
    ];
    // Corner index bits: 1 = +x, 2 = +y, 4 = +z.
    let points: Vec<Point3> = (0..8)
        .map(|i| {
            frame.origin
                + (0..3)
                    .filter(|k| i & (1 << k) != 0)
                    .map(|k| axes[k])
                    .sum::<Vector3>()
        })
        .collect();
    let mut faces = Vec::new();
    let mut roles = Vec::new();
    for a in 0..3 {
        let (bb, cc) = ((a + 1) % 3, (a + 2) % 3);
        for side in [0, 1] {
            let corner = |i: usize, j: usize| (side << a) | (i << bb) | (j << cc);
            let mut quad = vec![corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
            if side == 0 {
                quad.reverse();
            }
            faces.push(vec![quad]);
            roles.push(["-x", "+x", "-y", "+y", "-z", "+z"][2 * a + side]);
        }
    }
    let face_ids = add_polyhedron(&mut b.solid, shell, &points, &faces)?;
    for (f, role) in face_ids.into_iter().zip(roles) {
        b.tag(role, EntityRef::Face(f));
    }
    Ok(b)
}

fn circle(origin: Point3, frame: &Frame3, radius: f64) -> EdgeCurve {
    EdgeCurve::Circle(Circle3 {
        frame: Frame3 { origin, ..*frame },
        radius,
    })
}

fn pc(u0: f64, v0: f64, du: f64, dv: f64) -> PCurve {
    PCurve::new(Point2::new(u0, v0), Vector2::new(du, dv))
}

fn make_frustum(frame: &Frame3, r1: f64, r2: f64, h: f64) -> Result<Built, KernelError> {
    let mut b = Built::new();
    let s = &mut b.solid;
    let lump = s.add_lump();
    let shell = s.add_shell(lump);
    let (o, x, z) = (frame.origin, frame.x.into_inner(), frame.z.into_inner());
    let top_center = o + z * h;
    let (surface, v_top) = if r1 == r2 {
        (
            FaceSurface::Cylinder(Cylinder {
                frame: *frame,
                radius: r1,
            }),
            h,
        )
    } else {
        (
            FaceSurface::Cone(Cone {
                frame: *frame,
                radius: r1,
                half_angle: (r2 - r1).atan2(h),
            }),
            h.hypot(r2 - r1),
        )
    };
    let vb = s.add_vertex(o + x * r1);
    let vt = s.add_vertex(top_center + x * r2);
    let seam = s.add_line_edge(vb, vt)?;
    let bottom = (r1 > 0.0)
        .then(|| s.add_edge(circle(o, frame, r1), 0.0, TAU, vb, vb))
        .transpose()?;
    let top = (r2 > 0.0)
        .then(|| s.add_edge(circle(top_center, frame, r2), 0.0, TAU, vt, vt))
        .transpose()?;

    let mut side = Vec::new();
    if let Some(e) = bottom {
        side.push(CoedgeSpec::with_pcurve(e, true, pc(0.0, 0.0, 1.0, 0.0)));
    }
    side.push(CoedgeSpec::with_pcurve(
        seam,
        true,
        pc(TAU, 0.0, 0.0, v_top),
    ));
    if let Some(e) = top {
        side.push(CoedgeSpec::with_pcurve(e, false, pc(0.0, v_top, 1.0, 0.0)));
    }
    side.push(CoedgeSpec::with_pcurve(
        seam,
        false,
        pc(0.0, 0.0, 0.0, v_top),
    ));
    let side_face = s.add_face(shell, surface, true, &[side])?;
    b.tag("side", EntityRef::Face(side_face));
    b.tag("seam", EntityRef::Edge(seam));
    if let Some(e) = bottom {
        let cap = Frame3 {
            origin: o,
            x: frame.x,
            y: -frame.y,
            z: -frame.z,
        };
        let f = b.solid.add_face(
            shell,
            FaceSurface::plane(cap),
            true,
            &[vec![CoedgeSpec::new(e, false)]],
        )?;
        b.tag("bottom", EntityRef::Face(f));
        b.tag("bottom-edge", EntityRef::Edge(e));
    }
    if let Some(e) = top {
        let cap = Frame3 {
            origin: top_center,
            ..*frame
        };
        let f = b.solid.add_face(
            shell,
            FaceSurface::plane(cap),
            true,
            &[vec![CoedgeSpec::new(e, true)]],
        )?;
        b.tag("top", EntityRef::Face(f));
        b.tag("top-edge", EntityRef::Edge(e));
    }
    Ok(b)
}

fn make_sphere(frame: &Frame3, r: f64) -> Result<Built, KernelError> {
    let mut b = Built::new();
    let s = &mut b.solid;
    let lump = s.add_lump();
    let shell = s.add_shell(lump);
    let (c, z) = (frame.origin, frame.z.into_inner());
    let south = s.add_vertex(c - z * r);
    let north = s.add_vertex(c + z * r);
    // Meridian at u = 0 in the frame's xz plane, parameterised by latitude.
    let meridian = Frame3 {
        origin: c,
        x: frame.x,
        y: frame.z,
        z: -frame.y,
    };
    let seam = s.add_edge(
        EdgeCurve::Circle(Circle3 {
            frame: meridian,
            radius: r,
        }),
        -FRAC_PI_2,
        FRAC_PI_2,
        south,
        north,
    )?;
    let face = s.add_face(
        shell,
        FaceSurface::Sphere(Sphere {
            frame: *frame,
            radius: r,
        }),
        true,
        &[vec![
            CoedgeSpec::with_pcurve(seam, true, pc(TAU, 0.0, 0.0, 1.0)),
            CoedgeSpec::with_pcurve(seam, false, pc(0.0, 0.0, 0.0, 1.0)),
        ]],
    )?;
    b.tag("surface", EntityRef::Face(face));
    b.tag("seam", EntityRef::Edge(seam));
    Ok(b)
}

fn make_torus(frame: &Frame3, big: f64, small: f64) -> Result<Built, KernelError> {
    let mut b = Built::new();
    let s = &mut b.solid;
    let lump = s.add_lump();
    let shell = s.add_shell(lump);
    let (c, x) = (frame.origin, frame.x.into_inner());
    let v = s.add_vertex(c + x * (big + small));
    let meridian_frame = Frame3 {
        origin: c + x * big,
        x: frame.x,
        y: frame.z,
        z: -frame.y,
    };
    let meridian = s.add_edge(
        EdgeCurve::Circle(Circle3 {
            frame: meridian_frame,
            radius: small,
        }),
        0.0,
        TAU,
        v,
        v,
    )?;
    let equator = s.add_edge(circle(c, frame, big + small), 0.0, TAU, v, v)?;
    let face = s.add_face(
        shell,
        FaceSurface::Torus(Torus {
            frame: *frame,
            major_radius: big,
            minor_radius: small,
        }),
        true,
        &[vec![
            CoedgeSpec::with_pcurve(equator, true, pc(0.0, 0.0, 1.0, 0.0)),
            CoedgeSpec::with_pcurve(meridian, true, pc(TAU, 0.0, 0.0, 1.0)),
            CoedgeSpec::with_pcurve(equator, false, pc(0.0, TAU, 1.0, 0.0)),
            CoedgeSpec::with_pcurve(meridian, false, pc(0.0, 0.0, 0.0, 1.0)),
        ]],
    )?;
    b.tag("surface", EntityRef::Face(face));
    b.tag("meridian", EntityRef::Edge(meridian));
    b.tag("equator", EntityRef::Edge(equator));
    Ok(b)
}
