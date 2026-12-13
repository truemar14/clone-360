//! Replacing face surfaces while keeping a solid's topology.
//!
//! Shell offsets every face; draft tilts some. Both keep the faces, edges and vertices of
//! the input and only move them: each changed vertex goes to the point nearest its old
//! position where the (new) surfaces of its faces meet, and each edge between a changed
//! face and another becomes the intersection curve of their surfaces through its new
//! end points. Edges between unchanged faces keep their curve and are re-trimmed. This is
//! valid as long as the change is small enough not to collapse an edge or face.

#![allow(clippy::clone_on_copy)]

use std::collections::{BTreeSet, HashMap};

use c360_core_math::{Aabb3, Frame3, Point3, Tolerance, Vector3};
use c360_geometry::Circle3;
use c360_topology::geom::{EdgeCurve, FaceSurface};
use c360_topology::{EdgeId, EntityRef, FaceId, Solid, VertexId};

use crate::boolean::curved::He;
use crate::rebuild::{Rebuild, curve_on_surface, meet_surfaces, meeting_curve};
use crate::{InputRef, KernelError};

/// The solid with the faces in `new` moved onto the given surfaces, and the input face
/// each output face came from.
pub(crate) fn replace_surfaces(
    op: &'static str,
    body: &Solid,
    new: &HashMap<FaceId, FaceSurface>,
    tol: &Tolerance,
) -> Result<(Solid, HashMap<FaceId, Vec<InputRef>>), KernelError> {
    let t = tol.linear;
    let mut rb = Rebuild::new(op, t);
    let surface = |f: FaceId| -> Result<FaceSurface, KernelError> {
        match new.get(&f) {
            Some(s) => Ok(s.clone()),
            None => body
                .face_surface(f)
                .ok_or_else(|| KernelError::InvalidInput(format!("{f:?} has no surface"))),
        }
    };

    // Faces around each vertex.
    let mut around: HashMap<VertexId, BTreeSet<FaceId>> = HashMap::new();
    for (e, edge) in body.edges() {
        for f in body.edge_faces(e) {
            around.entry(edge.start).or_default().insert(f);
            around.entry(edge.end).or_default().insert(f);
        }
    }

    // 1. Vertices.
    let mut moved: HashMap<VertexId, bool> = HashMap::new();
    let mut vid: HashMap<VertexId, usize> = HashMap::new();
    for (v, vert) in body.vertices() {
        let faces = around.get(&v).cloned().unwrap_or_default();
        let changed = faces.iter().any(|f| new.contains_key(f));
        let p = if changed {
            let surfs: Vec<FaceSurface> = faces
                .iter()
                .map(|&f| surface(f))
                .collect::<Result<_, _>>()?;
            let refs: Vec<&FaceSurface> = surfs.iter().collect();
            meet_surfaces(&refs, &[], vert.point, 100.0 * t).ok_or_else(|| {
                rb.fail(
                    "the faces around a vertex no longer meet; the change is too large",
                    Some(vert.point),
                )
            })?
        } else {
            vert.point
        };
        moved.insert(v, changed);
        vid.insert(v, rb.point(p));
    }

    // 2. Edges.
    let mut edge_he: HashMap<EdgeId, He> = HashMap::new();
    for (e, edge) in body.edges() {
        let fs = body.edge_faces(e);
        let (f1, f2) = (fs[0], *fs.get(1).unwrap_or(&fs[0]));
        let (a, b) = (vid[&edge.start], vid[&edge.end]);
        let changed = new.contains_key(&f1) || new.contains_key(&f2);
        let old_mid = edge.curve.point_at(0.5 * (edge.t_start + edge.t_end));
        let he = if !changed {
            if !moved[&edge.start] && !moved[&edge.end] {
                (
                    rb.piece_params(edge.curve.clone(), edge.t_start, edge.t_end, a, b),
                    true,
                )
            } else {
                rb.piece(edge.curve.clone(), a, b, Some(old_mid))?
            }
        } else {
            let (s1, s2) = (surface(f1)?, surface(f2)?);
            let (pa, pb) = (rb.pool.pts[a], rb.pool.pts[b]);
            // Where the edge's middle went: on both surfaces, in the plane across the old
            // edge there.
            let tm = 0.5 * (edge.t_start + edge.t_end);
            let across = edge.curve.tangent_at(tm).normalize();
            let mid = meet_surfaces(&[&s1, &s2], &[(old_mid, across)], old_mid, 100.0 * t)
                .ok_or_else(|| rb.fail("an edge's faces no longer meet", Some(old_mid)))?;
            let curve = if f1 == f2 {
                seam_curve(&s1, &edge.curve, &pa, &pb, &mid)
            } else {
                let bb = edge
                    .curve
                    .bounding_box(edge.t_start, edge.t_end)
                    .union(&Aabb3::from_points(&[pa, pb, mid]));
                meeting_curve(&s1, &s2, &pa, &pb, Some(&mid), &bb, t)
                    .or_else(|| like_old(&edge.curve, &pa, &pb, &mid, &s1, &s2, t))
            }
            .ok_or_else(|| {
                rb.fail(
                    "could not intersect the moved faces along an edge",
                    Some(mid),
                )
            })?;
            rb.piece(curve, a, b, Some(mid))?
        };
        edge_he.insert(e, he);
    }

    // 3. Faces.
    for (f, face) in body.faces() {
        let mut cycles = Vec::with_capacity(face.loops.len());
        for &l in &face.loops {
            if body.loop_(l).first.is_none() {
                return Err(KernelError::Unsupported("faces bounded by a single vertex"));
            }
            cycles.push(
                body.loop_coedges(l)
                    .into_iter()
                    .map(|c| {
                        let co = body.coedge(c);
                        let (id, fwd) = edge_he[&co.edge];
                        (id, fwd == co.forward)
                    })
                    .collect(),
            );
        }
        rb.face(
            surface(f)?,
            face.same_sense,
            cycles,
            vec![InputRef {
                operand: 0,
                entity: EntityRef::Face(f),
            }],
        );
    }
    rb.finish(tol)
}

/// The seam of `s` through `pa` and `pb` (and `mid`), shaped like the old seam.
fn seam_curve(
    s: &FaceSurface,
    old: &EdgeCurve,
    pa: &Point3,
    pb: &Point3,
    mid: &Point3,
) -> Option<EdgeCurve> {
    let f = s.frame();
    let z = f.z.into_inner();
    let oriented = |frame: Frame3, r: f64| -> Option<EdgeCurve> {
        let mut c = Circle3::new(frame, r).ok()?;
        if let EdgeCurve::Circle(o) = old
            && o.frame.z.dot(&c.frame.z) < 0.0
        {
            c.frame = Frame3::new(
                c.frame.origin,
                -c.frame.z.into_inner(),
                c.frame.x.into_inner(),
            )?;
        }
        Some(EdgeCurve::Circle(c))
    };
    match s {
        FaceSurface::Cylinder(_) | FaceSurface::Cone(_) => {
            ((pa - pb).norm() > 0.0).then(|| EdgeCurve::line_between(*pa, *pb))
        }
        FaceSurface::Sphere(sp) => {
            let c = f.origin;
            let n = z.cross(&(mid - c)).try_normalize(1e-12)?;
            oriented(Frame3::new(c, n, pa - c)?, sp.radius)
        }
        FaceSurface::Torus(to) => {
            let parallel = matches!(old, EdgeCurve::Circle(o) if o.frame.z.cross(&z).norm() < 1e-6);
            let l = f.to_local(pa);
            if parallel {
                let c = f.origin + z * l.z;
                oriented(Frame3::new(c, z, pa - c)?, l.x.hypot(l.y))
            } else {
                let radial = f
                    .vector_to_world(&Vector3::new(l.x, l.y, 0.0))
                    .try_normalize(1e-12)?;
                let c = f.origin + radial * to.major_radius;
                oriented(Frame3::new(c, z.cross(&radial), pa - c)?, to.minor_radius)
            }
        }
        FaceSurface::Plane(_) => None,
    }
}

/// A curve shaped like `old` through the new points, if it lies on both surfaces: a
/// line for a line; for a circle, the circle about the same axis. Covers edges between
/// faces that touch tangentially, where intersecting them is ill-conditioned.
fn like_old(
    old: &EdgeCurve,
    pa: &Point3,
    pb: &Point3,
    mid: &Point3,
    s1: &FaceSurface,
    s2: &FaceSurface,
    t: f64,
) -> Option<EdgeCurve> {
    let c = match old {
        EdgeCurve::Line(_) => EdgeCurve::line_between(*pa, *pb),
        EdgeCurve::Circle(o) => {
            let z = o.frame.z.into_inner();
            let on_axis = o.frame.origin + z * z.dot(&(mid - o.frame.origin));
            let r = (mid - on_axis).norm();
            EdgeCurve::Circle(Circle3::new(Frame3::new(on_axis, z, mid - on_axis)?, r).ok()?)
        }
        _ => return None,
    };
    let (t0, t1) = match &c {
        EdgeCurve::Line(_) => (0.0, 1.0),
        _ => (0.0, std::f64::consts::TAU),
    };
    let ok =
        curve_on_surface(&c, t0, t1, s1, 100.0 * t) && curve_on_surface(&c, t0, t1, s2, 100.0 * t);
    ok.then_some(c)
}
