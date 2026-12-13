//! Fillet and chamfer: blending edges with a rolling-ball round or a bevel.
//!
//! # Scope
//!
//! Every edge a sketch-based model gets from extrude and revolve is supported: straight
//! edges between planes and cylinders running along them (*prismatic* edges), and
//! circular edges between surfaces of revolution about the circle's axis — planes across
//! the axis, coaxial cylinders, cones, spheres and tori (*turned* edges). Their
//! cross-section is the same all along the edge, so the blend is solved once in 2D (a
//! circle tangent to both face profiles, or a bevel at the given setbacks) and swept:
//! fillets become cylinders and tori, chamfers planes, cones and cylinders.
//!
//! Selections grow along tangent chains (a slot's straight and round sides) so the blend
//! runs smoothly around them.
//!
//! # Corners
//!
//! Each vertex a blend reaches must have three edges. With
//! - one blended edge, the blend runs into the third face and is cut by it;
//! - two blended edges continuing each other tangentially, the blends meet along their
//!   common cross-section;
//! - two blended edges meeting at an angle, the blends meet along their intersection
//!   (a miter) that ends on the third edge;
//! - three blended edges, fillets end on a sphere (the rolling ball touching all three
//!   faces) and chamfers meet at a point.
//!
//! The result is assembled from exact pieces (see [`crate::rebuild`]); fillet faces are
//! tangent to their neighbours, which later booleans handle as ordinary edges.

#![allow(clippy::clone_on_copy)]

use std::collections::{BTreeSet, HashMap, VecDeque};

use c360_core_math::{Frame3, Interval, Point2, Point3, Tolerance, Vector2, Vector3};
use c360_geometry::{Circle3, Line3};
use c360_topology::geom::{Cone, Cylinder, EdgeCurve, FaceSurface, Sphere, Torus};
use c360_topology::{EdgeId, EntityRef, FaceId, Solid, VertexId};

use crate::boolean::curved::He;
use crate::rebuild::{
    Rebuild, meet_surfaces, meeting_curve, parallel, perpendicular, pierce, rebuild_history,
};
use crate::shell::offset_surface;
use crate::{InputRef, KernelError, OpOutput};

/// What to do to the edges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BlendSpec {
    /// Round with this radius.
    Fillet(f64),
    /// Bevel with these setbacks on the first and second face.
    Chamfer(f64, f64),
    /// Bevel with this setback on the first face, at this angle to it.
    ChamferAngle(f64, f64),
}

fn unsupported(what: &'static str) -> KernelError {
    KernelError::Unsupported(what)
}

fn invalid(what: impl Into<String>) -> KernelError {
    KernelError::InvalidInput(what.into())
}

/// A face's profile in an edge's cross-section.
#[derive(Debug, Clone, Copy)]
enum Prof {
    /// The line through `p` with unit normal `n` (the face's outward normal).
    Line { p: Point2, n: Vector2 },
    /// A circle.
    Circle { c: Point2, r: f64 },
}

impl Prof {
    /// The profile moved by `d` along the face's outward normal `n` at `at`.
    fn offset(&self, d: f64, at: &Point2, n: &Vector2) -> Prof {
        match *self {
            Prof::Line { p, n } => Prof::Line { p: p + n * d, n },
            Prof::Circle { c, .. } => Prof::Circle {
                c,
                r: (at + n * d - c).norm(),
            },
        }
    }

    fn foot(&self, q: &Point2) -> Point2 {
        match *self {
            Prof::Line { p, n } => q - n * n.dot(&(q - p)),
            Prof::Circle { c, r } => c + (q - c).normalize() * r,
        }
    }

    /// The normal direction of the profile at `q` (unsigned).
    fn normal_at(&self, q: &Point2) -> Vector2 {
        match *self {
            Prof::Line { n, .. } => n,
            Prof::Circle { c, .. } => (q - c).normalize(),
        }
    }

    /// The point a distance `s` along the profile from `start`, leaving it along `dir`.
    fn along(&self, start: &Point2, dir: &Vector2, s: f64) -> Point2 {
        match *self {
            Prof::Line { .. } => start + dir * s,
            Prof::Circle { c, r } => {
                let rel = start - c;
                let sign = if rel.perp(dir) >= 0.0 { 1.0 } else { -1.0 };
                let a = sign * s / r;
                let (sn, cs) = a.sin_cos();
                c + Vector2::new(rel.x * cs - rel.y * sn, rel.x * sn + rel.y * cs)
            }
        }
    }
}

/// Points where two profiles meet.
fn meet(a: &Prof, b: &Prof) -> Vec<Point2> {
    match (*a, *b) {
        (Prof::Line { p, n }, Prof::Line { p: q, n: m }) => {
            let det = n.x * m.y - n.y * m.x;
            if det.abs() < 1e-12 {
                return Vec::new();
            }
            let (c1, c2) = (n.dot(&p.coords), m.dot(&q.coords));
            vec![Point2::new(
                (c1 * m.y - c2 * n.y) / det,
                (n.x * c2 - m.x * c1) / det,
            )]
        }
        (Prof::Line { p, n }, Prof::Circle { c, r })
        | (Prof::Circle { c, r }, Prof::Line { p, n }) => {
            let d = n.dot(&(c - p));
            let foot = c - n * d;
            let h2 = r * r - d * d;
            if h2 < -1e-12 * r * r {
                return Vec::new();
            }
            let h = h2.max(0.0).sqrt();
            let t = Vector2::new(-n.y, n.x);
            vec![foot + t * h, foot - t * h]
        }
        (Prof::Circle { c: c1, r: r1 }, Prof::Circle { c: c2, r: r2 }) => {
            let dv = c2 - c1;
            let d = dv.norm();
            if d < 1e-12 {
                return Vec::new();
            }
            let a = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
            let h2 = r1 * r1 - a * a;
            if h2 < -1e-12 * r1 * r1 {
                return Vec::new();
            }
            let h = h2.max(0.0).sqrt();
            let u = dv / d;
            let m = c1 + u * a;
            let t = Vector2::new(-u.y, u.x);
            vec![m + t * h, m - t * h]
        }
    }
}

/// How an edge's cross-section sits in space.
#[derive(Debug, Clone, Copy)]
enum Kind {
    /// A straight edge along unit `d`; sections are planes across it with axes `e1, e2`.
    Prismatic {
        d: Vector3,
        e1: Vector3,
        e2: Vector3,
    },
    /// A circular edge about the axis through `o` along unit `z`; sections are half-planes
    /// through the axis with coordinates (distance from the axis, height).
    Turned { o: Point3, z: Vector3 },
}

impl Kind {
    fn radial(&self, at: &Point3) -> Vector3 {
        match *self {
            Kind::Turned { o, z } => {
                let v = at - o;
                (v - z * z.dot(&v)).normalize()
            }
            Kind::Prismatic { e1, .. } => e1,
        }
    }

    fn to2(&self, at: &Point3, q: &Point3) -> Point2 {
        match *self {
            Kind::Prismatic { e1, e2, .. } => Point2::new((q - at).dot(&e1), (q - at).dot(&e2)),
            Kind::Turned { o, z } => {
                let r = self.radial(at);
                Point2::new((q - o).dot(&r), (q - o).dot(&z))
            }
        }
    }

    fn to3(&self, at: &Point3, q: &Point2) -> Point3 {
        match *self {
            Kind::Prismatic { e1, e2, .. } => at + e1 * q.x + e2 * q.y,
            Kind::Turned { o, z } => o + self.radial(at) * q.x + z * q.y,
        }
    }

    fn vec2(&self, at: &Point3, v: &Vector3) -> Vector2 {
        match *self {
            Kind::Prismatic { e1, e2, .. } => Vector2::new(v.dot(&e1), v.dot(&e2)),
            Kind::Turned { z, .. } => Vector2::new(v.dot(&self.radial(at)), v.dot(&z)),
        }
    }

    fn vec3(&self, at: &Point3, v: &Vector2) -> Vector3 {
        match *self {
            Kind::Prismatic { e1, e2, .. } => e1 * v.x + e2 * v.y,
            Kind::Turned { z, .. } => self.radial(at) * v.x + z * v.y,
        }
    }

    /// The normal of the section plane at `at`.
    fn across(&self, at: &Point3) -> Vector3 {
        match *self {
            Kind::Prismatic { d, .. } => d,
            Kind::Turned { z, .. } => z.cross(&self.radial(at)),
        }
    }
}

/// One blended edge.
#[derive(Debug, Clone)]
struct Blend {
    /// The faces using the edge forward (A) and backward (B).
    faces: [FaceId; 2],
    kind: Kind,
    /// Section contact points on A and B, and the fillet centre.
    t2: [Point2; 2],
    center2: Option<Point2>,
    /// Material side: +1 for a convex edge (material removed), −1 for concave.
    sigma: f64,
    surface: FaceSurface,
    same_sense: bool,
    /// The blend's boundary curves on A and B, running like the edge.
    spring: [EdgeCurve; 2],
    /// Surfaces crossing A and B along the springs.
    rail: [FaceSurface; 2],
    /// Fillet radius (0 for chamfers).
    radius: f64,
}

impl Blend {
    fn side(&self, f: FaceId) -> Option<usize> {
        self.faces.iter().position(|&g| g == f)
    }

    fn contact(&self, at: &Point3, side: usize) -> Point3 {
        self.kind.to3(at, &self.t2[side])
    }

    /// The blend's cross-section curve through the edge point `at`.
    fn section(&self, at: &Point3) -> Result<(EdgeCurve, Point3), KernelError> {
        let (a, b) = (self.contact(at, 0), self.contact(at, 1));
        match self.center2 {
            Some(c2) => {
                let c = self.kind.to3(at, &c2);
                let frame = Frame3::new(c, self.kind.across(at), a - c)
                    .ok_or_else(|| invalid("degenerate blend"))?;
                let circle =
                    Circle3::new(frame, self.radius).map_err(|e| invalid(e.to_string()))?;
                let mid = c + ((a - c) + (b - c)).normalize() * self.radius;
                Ok((EdgeCurve::Circle(circle), mid))
            }
            None => Ok((
                EdgeCurve::line_between(a, b),
                Point3::from((a.coords + b.coords) / 2.0),
            )),
        }
    }
}

fn tangent_at_end(body: &Solid, e: EdgeId, at_end: bool) -> Vector3 {
    let edge = body.edge(e);
    let t = if at_end { edge.t_end } else { edge.t_start };
    edge.curve.tangent_at(t).normalize()
}

/// Whether the faces on either side of edge `e` meet tangentially there (nothing to
/// fillet or chamfer). Edges with one face count as smooth.
pub fn is_smooth(body: &Solid, e: EdgeId) -> bool {
    let fs = body.edge_faces(e);
    if fs.len() < 2 {
        return true;
    }
    let edge = body.edge(e);
    let p = edge.curve.point_at(0.5 * (edge.t_start + edge.t_end));
    match (
        body.face_normal_near(fs[0], &p),
        body.face_normal_near(fs[1], &p),
    ) {
        (Some(a), Some(b)) => a.dot(&b) > 1.0 - 1e-9,
        _ => false,
    }
}

/// The selection grown along tangent chains.
fn chains(body: &Solid, edges: &[EdgeId]) -> Result<BTreeSet<EdgeId>, KernelError> {
    let mut ends: HashMap<VertexId, Vec<(EdgeId, bool)>> = HashMap::new();
    for (e, edge) in body.edges() {
        ends.entry(edge.start).or_default().push((e, false));
        ends.entry(edge.end).or_default().push((e, true));
    }
    let mut set = BTreeSet::new();
    let mut queue: VecDeque<EdgeId> = VecDeque::new();
    for &e in edges {
        if !body.edges().any(|(g, _)| g == e) {
            return Err(invalid(format!("{e:?} is not an edge of the body")));
        }
        if is_smooth(body, e) {
            return Err(invalid(
                "a selected edge is smooth (its faces are tangent); there is nothing to round",
            ));
        }
        if set.insert(e) {
            queue.push_back(e);
        }
    }
    while let Some(e) = queue.pop_front() {
        let edge = body.edge(e);
        for (v, at_end) in [(edge.start, false), (edge.end, true)] {
            let t = tangent_at_end(body, e, at_end);
            for &(g, g_end) in &ends[&v] {
                if g == e || set.contains(&g) || is_smooth(body, g) {
                    continue;
                }
                if parallel(&t, &tangent_at_end(body, g, g_end)) {
                    set.insert(g);
                    queue.push_back(g);
                }
            }
        }
    }
    Ok(set)
}

/// Whether surface `s` is a surface of revolution about the line through `o` along `z`
/// (or a plane across it).
fn about_axis(s: &FaceSurface, o: &Point3, z: &Vector3) -> bool {
    let f = s.frame();
    let fz = f.z.into_inner();
    let on_line = |p: &Point3| {
        let v = p - o;
        (v - z * z.dot(&v)).norm() <= 1e-7 * (1.0 + v.norm())
    };
    match s {
        FaceSurface::Plane(_) => parallel(&fz, z),
        FaceSurface::Sphere(_) => on_line(&f.origin),
        _ => parallel(&fz, z) && on_line(&f.origin),
    }
}

fn make_blend(body: &Solid, e: EdgeId, spec: &BlendSpec, tol: f64) -> Result<Blend, KernelError> {
    let edge = body.edge(e);
    let mut faces = [None, None];
    for &c in &edge.coedges {
        let co = body.coedge(c);
        faces[usize::from(!co.forward)] = Some(body.coedge_face(c));
    }
    let (Some(fa), Some(fb)) = (faces[0], faces[1]) else {
        return Err(invalid("a selected edge does not have two faces"));
    };
    if fa == fb {
        return Err(invalid("a selected edge is a seam"));
    }
    let sa = body
        .face_surface(fa)
        .ok_or_else(|| invalid("face without surface"))?;
    let sb = body
        .face_surface(fb)
        .ok_or_else(|| invalid("face without surface"))?;
    let p0 = edge.curve.point_at(edge.t_start);
    let d0 = edge.curve.tangent_at(edge.t_start).normalize();
    let kind = match &edge.curve {
        EdgeCurve::Line(_) => {
            let ok = |s: &FaceSurface| match s {
                FaceSurface::Plane(p) => p.frame.z.dot(&d0).abs() < 1e-9,
                FaceSurface::Cylinder(c) => parallel(&c.frame.z.into_inner(), &d0),
                _ => false,
            };
            if !ok(&sa) || !ok(&sb) {
                return Err(unsupported(
                    "fillets and chamfers on straight edges are limited to edges between planes and cylinders running along them",
                ));
            }
            let e1 = perpendicular(&d0);
            Kind::Prismatic {
                d: d0,
                e1,
                e2: d0.cross(&e1),
            }
        }
        EdgeCurve::Circle(c) => {
            let (o, z) = (c.frame.origin, c.frame.z.into_inner());
            if !about_axis(&sa, &o, &z) || !about_axis(&sb, &o, &z) {
                return Err(unsupported(
                    "fillets and chamfers on circular edges are limited to edges between surfaces sharing the circle's axis",
                ));
            }
            Kind::Turned { o, z }
        }
        _ => {
            return Err(unsupported(
                "fillets and chamfers on elliptical and free-form edges",
            ));
        }
    };
    let na = body
        .face_normal_near(fa, &p0)
        .ok_or_else(|| invalid("face without surface"))?;
    let nb = body
        .face_normal_near(fb, &p0)
        .ok_or_else(|| invalid("face without surface"))?;
    // Directions from the edge into each face (faces lie left of their loops).
    let ta3 = na.cross(&d0);
    let tb3 = nb.cross(&-d0);
    let s = na.dot(&tb3);
    if s.abs() < 1e-9 {
        return Err(invalid(
            "a selected edge is smooth (its faces are tangent); there is nothing to round",
        ));
    }
    let sigma = if s < 0.0 { 1.0 } else { -1.0 };
    let o2 = kind.to2(&p0, &p0);
    let (na2, nb2) = (
        kind.vec2(&p0, &na).normalize(),
        kind.vec2(&p0, &nb).normalize(),
    );
    let (ta2, tb2) = (
        kind.vec2(&p0, &ta3).normalize(),
        kind.vec2(&p0, &tb3).normalize(),
    );
    let prof = |s: &FaceSurface, n2: Vector2| -> Prof {
        let f = s.frame();
        match (s, &kind) {
            (FaceSurface::Cylinder(c), Kind::Prismatic { .. }) => {
                let axis_pt = f.origin + f.z.into_inner() * f.z.dot(&(p0 - f.origin));
                Prof::Circle {
                    c: kind.to2(&p0, &axis_pt),
                    r: c.radius,
                }
            }
            (FaceSurface::Sphere(sp), Kind::Turned { .. }) => Prof::Circle {
                c: kind.to2(&p0, &f.origin),
                r: sp.radius,
            },
            (FaceSurface::Torus(t), Kind::Turned { .. }) => {
                let center = f.origin + kind.radial(&p0) * t.major_radius;
                Prof::Circle {
                    c: kind.to2(&p0, &center),
                    r: t.minor_radius,
                }
            }
            _ => Prof::Line { p: o2, n: n2 },
        }
    };
    let (pa, pb) = (prof(&sa, na2), prof(&sb, nb2));
    let mut radius = 0.0;
    let (t2, center2) = match *spec {
        BlendSpec::Fillet(r) => {
            if r.is_nan() || r <= tol || !r.is_finite() {
                return Err(invalid("fillet radius must be positive"));
            }
            radius = r;
            let (oa, ob) = (
                pa.offset(-sigma * r, &o2, &na2),
                pb.offset(-sigma * r, &o2, &nb2),
            );
            let c = meet(&oa, &ob)
                .into_iter()
                .filter(|c| {
                    (c - o2).dot(&(-na2 * sigma)) > 0.0 && (c - o2).dot(&(-nb2 * sigma)) > 0.0
                })
                .min_by(|x, y| (x - o2).norm().total_cmp(&(y - o2).norm()))
                .ok_or_else(|| {
                    invalid("the fillet radius does not fit between the faces of an edge")
                })?;
            ([pa.foot(&c), pb.foot(&c)], Some(c))
        }
        BlendSpec::Chamfer(da, db) => {
            if da.is_nan()
                || db.is_nan()
                || da <= tol
                || db <= tol
                || !da.is_finite()
                || !db.is_finite()
            {
                return Err(invalid("chamfer distances must be positive"));
            }
            ([pa.along(&o2, &ta2, da), pb.along(&o2, &tb2, db)], None)
        }
        BlendSpec::ChamferAngle(d, angle) => {
            if d.is_nan()
                || d <= tol
                || !d.is_finite()
                || angle.is_nan()
                || angle <= 1e-6
                || angle >= std::f64::consts::PI - 1e-6
            {
                return Err(invalid(
                    "chamfer distance must be positive and the angle between 0° and 180°",
                ));
            }
            let ta = pa.along(&o2, &ta2, d);
            // From the setback, back toward the edge and turned into the material (or,
            // on a concave edge, away from it) by the angle.
            let (sn, cs) = angle.sin_cos();
            let u = -ta2 * cs - na2 * (sigma * sn);
            let ray = Prof::Line {
                p: ta,
                n: Vector2::new(-u.y, u.x),
            };
            let tb = meet(&ray, &pb)
                .into_iter()
                .filter(|q| (q - ta).dot(&u) > tol)
                .min_by(|x, y| (x - ta).norm().total_cmp(&(y - ta).norm()))
                .ok_or_else(|| invalid("the chamfer angle does not reach the other face"))?;
            ([ta, tb], None)
        }
    };
    for (t, dir) in [(t2[0], ta2), (t2[1], tb2)] {
        if (t - o2).dot(&dir) <= tol {
            return Err(invalid("the blend is too large for the faces of an edge"));
        }
    }
    let to3 = |q: &Point2| kind.to3(&p0, q);
    let (ta, tb) = (to3(&t2[0]), to3(&t2[1]));
    let frame_err = || invalid("degenerate blend geometry");
    let surface = match (&kind, center2) {
        (Kind::Prismatic { d, e1, .. }, Some(c)) => FaceSurface::Cylinder(Cylinder {
            frame: Frame3::new(to3(&c), *d, *e1).ok_or_else(frame_err)?,
            radius,
        }),
        (Kind::Turned { o, z }, Some(c)) => {
            if c.x <= radius + tol {
                return Err(unsupported(
                    "fillets that would reach the axis of a circular edge",
                ));
            }
            FaceSurface::Torus(Torus {
                frame: Frame3::new(o + z * c.y, *z, kind.radial(&p0)).ok_or_else(frame_err)?,
                major_radius: c.x,
                minor_radius: radius,
            })
        }
        (Kind::Prismatic { d, .. }, None) => {
            FaceSurface::plane(Frame3::new(ta, d.cross(&(tb - ta)), tb - ta).ok_or_else(frame_err)?)
        }
        (Kind::Turned { o, z }, None) => {
            let (a, b) = (t2[0], t2[1]);
            let scale = 1.0 + a.coords.norm();
            let r = kind.radial(&p0);
            if (a.y - b.y).abs() <= 1e-12 * scale {
                FaceSurface::plane(Frame3::new(o + z * a.y, *z, r).ok_or_else(frame_err)?)
            } else if (a.x - b.x).abs() <= 1e-12 * scale {
                FaceSurface::Cylinder(Cylinder {
                    frame: Frame3::new(*o, *z, r).ok_or_else(frame_err)?,
                    radius: a.x,
                })
            } else {
                let up = if b.y > a.y { 1.0 } else { -1.0 };
                FaceSurface::Cone(Cone {
                    frame: Frame3::new(o + z * a.y, z * up, r).ok_or_else(frame_err)?,
                    radius: a.x,
                    half_angle: (b.x - a.x).atan2((b.y - a.y).abs()),
                })
            }
        }
    };
    let mid2 = match center2 {
        Some(c) => c + ((t2[0] - c) + (t2[1] - c)).normalize() * radius,
        None => Point2::from((t2[0].coords + t2[1].coords) / 2.0),
    };
    let mid = to3(&mid2);
    let outward = (p0 - mid) * sigma;
    let natural = surface.normal_at(surface.param_of(&mid));
    let same_sense = natural.dot(&outward) > 0.0;

    // Springs and rails.
    let mut spring = Vec::new();
    let mut rail = Vec::new();
    for (k, t) in [ta, tb].into_iter().enumerate() {
        let prof = [pa, pb][k];
        let n2 = prof.normal_at(&t2[k]);
        match kind {
            Kind::Prismatic { d, .. } => {
                spring.push(EdgeCurve::Line(Line3 {
                    origin: t,
                    direction: d,
                }));
                let n3 = kind.vec3(&p0, &n2);
                rail.push(FaceSurface::plane(
                    Frame3::new(t, d.cross(&n3), n3).ok_or_else(frame_err)?,
                ));
            }
            Kind::Turned { o, z } => {
                let q = t2[k];
                if q.x <= tol {
                    return Err(unsupported("blends that reach the axis of a circular edge"));
                }
                let EdgeCurve::Circle(ec) = &edge.curve else {
                    unreachable!()
                };
                let frame = Frame3 {
                    origin: o + z * q.y,
                    ..ec.frame
                };
                spring.push(EdgeCurve::Circle(
                    Circle3::new(frame, q.x).map_err(|e| invalid(e.to_string()))?,
                ));
                let r = kind.radial(&p0);
                let m = if n2.y < 0.0 { -n2 } else { n2 };
                rail.push(if m.y.abs() <= 1e-12 {
                    FaceSurface::plane(Frame3::new(o + z * q.y, z, r).ok_or_else(frame_err)?)
                } else if m.x.abs() <= 1e-12 {
                    FaceSurface::Cylinder(Cylinder {
                        frame: Frame3::new(o, z, r).ok_or_else(frame_err)?,
                        radius: q.x,
                    })
                } else {
                    FaceSurface::Cone(Cone {
                        frame: Frame3::new(o + z * q.y, z, r).ok_or_else(frame_err)?,
                        radius: q.x,
                        half_angle: m.x.atan2(m.y),
                    })
                });
            }
        }
    }
    Ok(Blend {
        faces: [fa, fb],
        kind,
        t2,
        center2,
        sigma,
        surface,
        same_sense,
        spring: [spring[0].clone(), spring[1].clone()],
        rail: [rail[0].clone(), rail[1].clone()],
        radius,
    })
}

/// An end of an edge: the edge and whether it is the end (rather than the start).
type End = (EdgeId, bool);

/// What the corners decided.
#[derive(Default)]
struct Corners {
    /// Where an unblended edge now ends.
    trim: HashMap<End, usize>,
    /// Where a blend's spring on side 0/1 ends.
    spring_end: HashMap<(EdgeId, bool, usize), usize>,
    /// The blend face's boundary across an end, from side A to side B.
    end_path: HashMap<End, Vec<He>>,
    /// Extra boundary in an old face at a vertex: from one point to another.
    corner_path: HashMap<(VertexId, FaceId), (usize, usize, Vec<He>)>,
    /// New faces at corners: surface, sense, the pieces bounding them, and the vertex.
    corner_faces: Vec<(FaceSurface, bool, Vec<usize>, VertexId)>,
}

fn rev(path: &[He]) -> Vec<He> {
    path.iter().rev().map(|&(id, f)| (id, !f)).collect()
}

/// Blend `edges` of `body`.
pub(crate) fn blend(
    body: &Solid,
    edges: &[EdgeId],
    spec: &BlendSpec,
    tol: &Tolerance,
) -> Result<OpOutput, KernelError> {
    if edges.is_empty() {
        return Err(invalid("no edges selected"));
    }
    let op = match spec {
        BlendSpec::Fillet(_) => "fillet",
        BlendSpec::Chamfer(..) | BlendSpec::ChamferAngle(..) => "chamfer",
    };
    let t = tol.linear;
    let set = chains(body, edges)?;
    let mut blends: HashMap<EdgeId, Blend> = HashMap::new();
    for &e in &set {
        blends.insert(e, make_blend(body, e, spec, t)?);
    }
    let mut rb = Rebuild::new(op, t);
    let mut vid: HashMap<VertexId, usize> = HashMap::new();
    for (v, vert) in body.vertices() {
        vid.insert(v, rb.point(vert.point));
    }
    let mut ends: HashMap<VertexId, Vec<End>> = HashMap::new();
    for (e, edge) in body.edges() {
        ends.entry(edge.start).or_default().push((e, false));
        ends.entry(edge.end).or_default().push((e, true));
    }
    let mut cs = Corners::default();
    let mut touched: BTreeSet<VertexId> = BTreeSet::new();
    for e in blends.keys() {
        let edge = body.edge(*e);
        touched.insert(edge.start);
        touched.insert(edge.end);
    }
    for &v in &touched {
        corner(body, v, &ends[&v], &blends, spec, &mut rb, &mut cs, t)?;
    }

    // Pieces for edges and springs, as half-edges running like the old edge.
    let mut edge_he: HashMap<EdgeId, He> = HashMap::new();
    let mut spring_he: HashMap<(EdgeId, usize), He> = HashMap::new();
    for (e, edge) in body.edges() {
        let mid_t = 0.5 * (edge.t_start + edge.t_end);
        if let Some(b) = blends.get(&e) {
            let mid_edge = edge.curve.point_at(mid_t);
            for side in 0..2 {
                let a = cs.spring_end[&(e, false, side)];
                let z = cs.spring_end[&(e, true, side)];
                let he = rb.piece(
                    b.spring[side].clone(),
                    a,
                    z,
                    Some(b.contact(&mid_edge, side)),
                )?;
                if !he.1 && a != z {
                    return Err(rb.fail(
                        "the blend is longer than the faces along an edge allow",
                        Some(mid_edge),
                    ));
                }
                spring_he.insert((e, side), he);
            }
        } else {
            let a = cs
                .trim
                .get(&(e, false))
                .copied()
                .unwrap_or(vid[&edge.start]);
            let z = cs.trim.get(&(e, true)).copied().unwrap_or(vid[&edge.end]);
            let he = if a == vid[&edge.start] && z == vid[&edge.end] {
                (
                    rb.piece_params(edge.curve.clone(), edge.t_start, edge.t_end, a, z),
                    true,
                )
            } else {
                let he = rb.piece(edge.curve.clone(), a, z, Some(edge.curve.point_at(mid_t)))?;
                if !he.1 && a != z {
                    return Err(rb.fail(
                        "the blend is too large: it runs past the end of a neighbouring edge",
                        Some(edge.curve.point_at(mid_t)),
                    ));
                }
                he
            };
            edge_he.insert(e, he);
        }
    }

    // Old faces.
    for (f, face) in body.faces() {
        let mut cycles = Vec::new();
        for &l in &face.loops {
            if body.loop_(l).first.is_none() {
                return Err(unsupported("faces bounded by a single vertex"));
            }
            let mut cycle: Vec<He> = Vec::new();
            for c in body.loop_coedges(l) {
                let co = body.coedge(c);
                let he = match blends.get(&co.edge) {
                    Some(b) => {
                        let side = b
                            .side(f)
                            .ok_or_else(|| rb.fail("blend face mismatch", None))?;
                        spring_he[&(co.edge, side)]
                    }
                    None => edge_he[&co.edge],
                };
                let he = (he.0, he.1 == co.forward);
                cycle.push(he);
                let v = body.coedge_end(c);
                if let Some((from, to, path)) = cs.corner_path.get(&(v, f)) {
                    let at = rb.pieces[he.0].end(he.1);
                    if at == *from {
                        cycle.extend(path.iter().copied());
                    } else if at == *to {
                        cycle.extend(rev(path));
                    } else {
                        return Err(rb.fail(
                            "a corner does not connect to its face",
                            Some(body.vertex(v).point),
                        ));
                    }
                }
            }
            cycles.push(cycle);
        }
        rb.face(
            body.face_surface(f)
                .ok_or_else(|| invalid("face without surface"))?,
            face.same_sense,
            cycles,
            vec![InputRef {
                operand: 0,
                entity: EntityRef::Face(f),
            }],
        );
    }

    // Blend faces.
    let mut uses: HashMap<usize, bool> = HashMap::new();
    let mut keys: Vec<&EdgeId> = blends.keys().collect();
    keys.sort();
    for e in keys {
        let b = &blends[e];
        let (sa, sb) = (spring_he[&(*e, 0)], spring_he[&(*e, 1)]);
        let mut cycle = vec![(sa.0, !sa.1)];
        cycle.extend(cs.end_path[&(*e, false)].iter().copied());
        cycle.push(sb);
        cycle.extend(rev(&cs.end_path[&(*e, true)]));
        for h in &cycle {
            uses.insert(h.0, h.1);
        }
        rb.face(
            b.surface.clone(),
            b.same_sense,
            vec![cycle],
            vec![InputRef {
                operand: 0,
                entity: EntityRef::Edge(*e),
            }],
        );
    }

    // Corner faces: the twins of the blend faces' uses, chained.
    for (surface, same_sense, ids, v) in std::mem::take(&mut cs.corner_faces) {
        let mut hes: Vec<He> = ids
            .iter()
            .map(|id| (*id, !uses.get(id).copied().unwrap_or(true)))
            .collect();
        let mut cycle = vec![hes.remove(0)];
        while !hes.is_empty() {
            let last = cycle[cycle.len() - 1];
            let at = rb.pieces[last.0].end(last.1);
            let k = hes
                .iter()
                .position(|h| rb.pieces[h.0].start(h.1) == at)
                .ok_or_else(|| {
                    rb.fail("a corner patch does not close", Some(body.vertex(v).point))
                })?;
            cycle.push(hes.remove(k));
        }
        rb.face(
            surface,
            same_sense,
            vec![cycle],
            vec![InputRef {
                operand: 0,
                entity: EntityRef::Vertex(v),
            }],
        );
    }

    let (solid, origins) = rb.finish(tol).map_err(|e| match e {
        KernelError::InvalidResult(_) => KernelError::Failed {
            op,
            stage: "build",
            reason: "the result is not a valid solid; the blend may be too large for the faces around it".into(),
            at: None,
        },
        e => e,
    })?;
    let history = rebuild_history(&solid, &origins, body, t);
    Ok(OpOutput {
        solid,
        history,
        warnings: Vec::new(),
    })
}

/// The point of an edge-end's blend section on face `f`.
fn surf(body: &Solid, f: FaceId) -> Result<FaceSurface, KernelError> {
    body.face_surface(f)
        .ok_or_else(|| invalid("face without surface"))
}

#[allow(clippy::too_many_arguments)]
fn corner(
    body: &Solid,
    v: VertexId,
    ends: &[End],
    blends: &HashMap<EdgeId, Blend>,
    spec: &BlendSpec,
    rb: &mut Rebuild,
    cs: &mut Corners,
    t: f64,
) -> Result<(), KernelError> {
    let p = body.vertex(v).point;
    let fail = |rb: &Rebuild, m: &str| rb.fail(m.to_string(), Some(p));
    if ends.len() != 3 {
        return Err(unsupported(
            "blends reaching a vertex where more than three edges meet",
        ));
    }
    let blended: Vec<End> = ends
        .iter()
        .copied()
        .filter(|x| blends.contains_key(&x.0))
        .collect();
    let plain: Vec<End> = ends
        .iter()
        .copied()
        .filter(|x| !blends.contains_key(&x.0))
        .collect();
    let faces_of = |e: EdgeId| body.edge_faces(e);
    let near = 100.0 * t;

    match blended.len() {
        1 => {
            // The blend runs into the face across the vertex.
            let (e, at_end) = blended[0];
            let b = &blends[&e];
            let (e1, e2) = (plain[0], plain[1]);
            let f1 = faces_of(e1.0);
            let f_end = *f1
                .iter()
                .find(|f| faces_of(e2.0).contains(f) && !b.faces.contains(f))
                .ok_or_else(|| fail(rb, "cannot find the face a blend ends on"))?;
            let s_end = surf(body, f_end)?;
            let mut pts = [0usize; 2];
            #[allow(clippy::needless_range_loop)]
            for side in 0..2 {
                let fs = b.faces[side];
                let other = if faces_of(e1.0).contains(&fs) { e1 } else { e2 };
                let spring = &b.spring[side];
                let range = match spring {
                    EdgeCurve::Line(l) => {
                        let s0 = l.direction.dot(&(p - l.origin)) / l.direction.norm_squared();
                        let edge = body.edge(e);
                        let len =
                            (body.vertex(edge.end).point - body.vertex(edge.start).point).norm();
                        let m = len
                            + 10.0 * b.radius.max(1.0)
                            + 10.0 * (b.contact(&p, side) - p).norm();
                        Interval::new(s0 - m, s0 + m)
                    }
                    _ => Interval::new(0.0, std::f64::consts::TAU),
                };
                let q = pierce(spring, range, &s_end, &p, t)
                    .ok_or_else(|| fail(rb, "a blend does not reach the face at its end"))?;
                let id = rb.point(q);
                pts[side] = id;
                cs.trim.insert(other, id);
                cs.spring_end.insert((e, at_end, side), id);
            }
            let (pa, pb) = (rb.pool.pts[pts[0]], rb.pool.pts[pts[1]]);
            let (sec, sec_mid) = b.section(&p)?;
            let via = meet_surfaces(
                &[&b.surface, &s_end],
                &[(sec_mid, (pb - pa).normalize())],
                sec_mid,
                near,
            )
            .ok_or_else(|| fail(rb, "a blend does not meet the face at its end"))?;
            let bb = sec
                .bounding_box(0.0, std::f64::consts::TAU)
                .union(&c360_core_math::Aabb3::from_points(&[pa, pb, p]));
            let curve = meeting_curve(&b.surface, &s_end, &pa, &pb, Some(&via), &bb, t)
                .ok_or_else(|| fail(rb, "could not intersect a blend with the face at its end"))?;
            let he = rb.piece(curve, pts[0], pts[1], Some(via))?;
            cs.end_path.insert((e, at_end), vec![he]);
            cs.corner_path
                .insert((v, f_end), (pts[0], pts[1], vec![he]));
        }
        2 => {
            let (x0, x1) = (blended[0], blended[1]);
            let (b0, b1) = (&blends[&x0.0], &blends[&x1.0]);
            let x2 = plain[0];
            let f2s = faces_of(x2.0);
            let shared: Vec<FaceId> = b0
                .faces
                .iter()
                .copied()
                .filter(|f| b1.faces.contains(f))
                .collect();
            let f0 = *shared
                .iter()
                .find(|f| !f2s.contains(f))
                .ok_or_else(|| fail(rb, "unexpected corner topology"))?;
            let tangent = parallel(
                &tangent_at_end(body, x0.0, x0.1),
                &tangent_at_end(body, x1.0, x1.1),
            );
            if tangent {
                // The blends continue each other: they meet along the common section.
                let s0 = b0
                    .side(f0)
                    .ok_or_else(|| fail(rb, "unexpected corner topology"))?;
                let s1 = b1
                    .side(f0)
                    .ok_or_else(|| fail(rb, "unexpected corner topology"))?;
                let q0 = b0.contact(&p, s0);
                let r0 = b0.contact(&p, 1 - s0);
                let q1 = b1.contact(&p, s1);
                let r1 = b1.contact(&p, 1 - s1);
                if (q0 - q1).norm() > near || (r0 - r1).norm() > near {
                    return Err(unsupported(
                        "blends along a tangent chain whose faces do not continue each other smoothly",
                    ));
                }
                let (q, r) = (rb.point(q0), rb.point(r0));
                cs.trim.insert(x2, r);
                cs.spring_end.insert((x0.0, x0.1, s0), q);
                cs.spring_end.insert((x0.0, x0.1, 1 - s0), r);
                cs.spring_end.insert((x1.0, x1.1, s1), q);
                cs.spring_end.insert((x1.0, x1.1, 1 - s1), r);
                let (sec, mid) = b0.section(&p)?;
                // From b0's side A to side B.
                let (a, z) = if s0 == 0 { (q, r) } else { (r, q) };
                let he = rb.piece(sec, a, z, Some(mid))?;
                cs.end_path.insert(x0, vec![he]);
                let he1 = if (s1 == 0) == (s0 == 0) {
                    he
                } else {
                    (he.0, !he.1)
                };
                cs.end_path.insert(x1, vec![he1]);
            } else {
                // A miter between the two blends, ending on the third edge.
                let s0 = b0
                    .side(f0)
                    .ok_or_else(|| fail(rb, "unexpected corner topology"))?;
                let s1 = b1
                    .side(f0)
                    .ok_or_else(|| fail(rb, "unexpected corner topology"))?;
                let sf0 = surf(body, f0)?;
                let t0 = meet_surfaces(&[&sf0, &b0.rail[s0], &b1.rail[s1]], &[], p, near)
                    .ok_or_else(|| {
                        fail(
                            rb,
                            "the blends of two edges do not meet on their common face",
                        )
                    })?;
                let (g0, g1) = (b0.faces[1 - s0], b1.faces[1 - s1]);
                let (sg0, sg1) = (surf(body, g0)?, surf(body, g1)?);
                let m = meet_surfaces(&[&sg0, &sg1, &b0.rail[1 - s0]], &[], p, near).ok_or_else(
                    || {
                        fail(
                            rb,
                            "a blend does not reach the edge between the other faces",
                        )
                    },
                )?;
                let m1 = meet_surfaces(&[&sg0, &sg1, &b1.rail[1 - s1]], &[], p, near).ok_or_else(
                    || {
                        fail(
                            rb,
                            "a blend does not reach the edge between the other faces",
                        )
                    },
                )?;
                if (m - m1).norm() > near {
                    return Err(unsupported(
                        "blended corners where the two blends reach the third edge at different points",
                    ));
                }
                let (tid, mid_id) = (rb.point(t0), rb.point(m));
                cs.trim.insert(x2, mid_id);
                cs.spring_end.insert((x0.0, x0.1, s0), tid);
                cs.spring_end.insert((x0.0, x0.1, 1 - s0), mid_id);
                cs.spring_end.insert((x1.0, x1.1, s1), tid);
                cs.spring_end.insert((x1.0, x1.1, 1 - s1), mid_id);
                let half = Point3::from((t0.coords + m.coords) / 2.0);
                let via = meet_surfaces(
                    &[&b0.surface, &b1.surface],
                    &[(half, (m - t0).normalize())],
                    half,
                    near,
                )
                .ok_or_else(|| fail(rb, "two blends do not meet"))?;
                let bb = c360_core_math::Aabb3::from_points(&[t0, m, p, via]);
                let curve = meeting_curve(&b0.surface, &b1.surface, &t0, &m, Some(&via), &bb, t)
                    .ok_or_else(|| fail(rb, "could not intersect two blends at a corner"))?;
                let he = rb.piece(curve, tid, mid_id, Some(via))?;
                let toward = |s: usize| {
                    if s == 0 {
                        vec![he]
                    } else {
                        vec![(he.0, !he.1)]
                    }
                };
                cs.end_path.insert(x0, toward(s0));
                cs.end_path.insert(x1, toward(s1));
            }
        }
        3 => {
            for i in 0..3 {
                for j in i + 1..3 {
                    if parallel(
                        &tangent_at_end(body, blended[i].0, blended[i].1),
                        &tangent_at_end(body, blended[j].0, blended[j].1),
                    ) {
                        return Err(unsupported(
                            "three blended edges at a vertex where two are tangent",
                        ));
                    }
                }
            }
            let bs: Vec<&Blend> = blended.iter().map(|x| &blends[&x.0]).collect();
            let mut faces: Vec<FaceId> = bs.iter().flat_map(|b| b.faces).collect();
            faces.sort();
            faces.dedup();
            if faces.len() != 3 {
                return Err(fail(rb, "unexpected corner topology"));
            }
            let sigma = bs[0].sigma;
            let ball = matches!(spec, BlendSpec::Fillet(_)) && bs.iter().all(|b| b.sigma == sigma);
            if ball {
                let r = bs[0].radius;
                let offs: Vec<FaceSurface> = faces
                    .iter()
                    .map(|&f| {
                        let s = surf(body, f)?;
                        let sense = if body.face(f).same_sense { 1.0 } else { -1.0 };
                        offset_surface(&s, -sigma * r * sense)
                            .ok_or_else(|| fail(rb, "the fillet radius is too large"))
                    })
                    .collect::<Result<_, _>>()?;
                let o = meet_surfaces(&offs.iter().collect::<Vec<_>>(), &[], p, near)
                    .ok_or_else(|| fail(rb, "no ball touches all three faces at a corner"))?;
                let mut foot: HashMap<FaceId, usize> = HashMap::new();
                for &f in &faces {
                    let s = surf(body, f)?;
                    let q = meet_surfaces(&[&s], &[], o, near)
                        .ok_or_else(|| fail(rb, "corner ball"))?;
                    foot.insert(f, rb.point(q));
                }
                let mut ids = Vec::new();
                for (x, b) in blended.iter().zip(&bs) {
                    let (a, z) = (foot[&b.faces[0]], foot[&b.faces[1]]);
                    cs.spring_end.insert((x.0, x.1, 0), a);
                    cs.spring_end.insert((x.0, x.1, 1), z);
                    let (pa, pz) = (rb.pool.pts[a], rb.pool.pts[z]);
                    let n = (pa - o).cross(&(pz - o));
                    let frame =
                        Frame3::new(o, n, pa - o).ok_or_else(|| fail(rb, "degenerate corner"))?;
                    let circle = Circle3::new(frame, r).map_err(|e| invalid(e.to_string()))?;
                    let via = o + ((pa - o) + (pz - o)).normalize() * r;
                    let he = rb.piece(EdgeCurve::Circle(circle), a, z, Some(via))?;
                    cs.end_path.insert(*x, vec![he]);
                    ids.push(he.0);
                }
                let sphere = FaceSurface::Sphere(Sphere {
                    frame: Frame3 {
                        origin: o,
                        ..Frame3::world()
                    },
                    radius: r,
                });
                cs.corner_faces.push((sphere, sigma > 0.0, ids, v));
            } else {
                // Chamfers (and fillets of mixed convexity) meet at a point.
                let surfaces: Vec<&FaceSurface> = bs.iter().map(|b| &b.surface).collect();
                let m = meet_surfaces(&surfaces, &[], p, near)
                    .ok_or_else(|| fail(rb, "the blends at a corner do not meet"))?;
                let mid_id = rb.point(m);
                // Corner point on each face: where the two springs on it cross.
                let mut on_face: HashMap<FaceId, usize> = HashMap::new();
                for &f in &faces {
                    let s = surf(body, f)?;
                    let rails: Vec<&FaceSurface> = bs
                        .iter()
                        .filter_map(|b| b.side(f).map(|k| &b.rail[k]))
                        .collect();
                    let mut all = vec![&s];
                    all.extend(rails);
                    let q = meet_surfaces(&all, &[], p, near)
                        .ok_or_else(|| fail(rb, "two blends do not meet on a face"))?;
                    on_face.insert(f, rb.point(q));
                }
                // Miter curves from each face's corner point to the middle.
                let mut miter: HashMap<FaceId, He> = HashMap::new();
                for &f in &faces {
                    let pair: Vec<&Blend> =
                        bs.iter().copied().filter(|b| b.side(f).is_some()).collect();
                    let q = rb.pool.pts[on_face[&f]];
                    let half = Point3::from((q.coords + m.coords) / 2.0);
                    let via = meet_surfaces(
                        &[&pair[0].surface, &pair[1].surface],
                        &[(half, (m - q).normalize())],
                        half,
                        near,
                    )
                    .ok_or_else(|| fail(rb, "two blends do not meet"))?;
                    let bb = c360_core_math::Aabb3::from_points(&[q, m, p, via]);
                    let curve = meeting_curve(
                        &pair[0].surface,
                        &pair[1].surface,
                        &q,
                        &m,
                        Some(&via),
                        &bb,
                        t,
                    )
                    .ok_or_else(|| fail(rb, "could not intersect two blends at a corner"))?;
                    miter.insert(f, rb.piece(curve, on_face[&f], mid_id, Some(via))?);
                }
                for (x, b) in blended.iter().zip(&bs) {
                    let (fa, fb) = (b.faces[0], b.faces[1]);
                    cs.spring_end.insert((x.0, x.1, 0), on_face[&fa]);
                    cs.spring_end.insert((x.0, x.1, 1), on_face[&fb]);
                    let to_mid = miter[&fa];
                    let from_mid = miter[&fb];
                    cs.end_path
                        .insert(*x, vec![to_mid, (from_mid.0, !from_mid.1)]);
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
