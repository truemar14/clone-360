//! Extrude up to a face: extrude past the face, split the result by the face's surface
//! (extended beyond the face's boundary) and keep the pieces that touch the profile.

use std::collections::{HashMap, HashSet};

use c360_core_math::{Aabb3, Frame3, Point3, Tolerance, UnitVector3, Vector3};
use c360_topology::geom::FaceSurface;
use c360_topology::{CoedgeSpec, EntityRef, FaceId, LumpId, Solid};

use crate::boolean;
use crate::primitives::{self, Built};
use crate::{BooleanOp, Extent, KernelError, Origin, Primitive, Profile, ShapeHistory};

fn invalid(msg: &str) -> KernelError {
    KernelError::InvalidInput(msg.into())
}

/// Extrude `profile` along `dir` until it meets `face` of `body`.
pub(crate) fn extrude_up_to_face(
    profile: &Profile,
    dir: UnitVector3,
    body: &Solid,
    face: FaceId,
    tol: &Tolerance,
) -> Result<Built, KernelError> {
    if body.faces().all(|(f, _)| f != face) {
        return Err(invalid(
            "the face to extrude up to is not in the given body",
        ));
    }
    let surface = body
        .face_surface(face)
        .ok_or_else(|| invalid("the face to extrude up to has no surface"))?;
    let d = dir.into_inner();
    if let FaceSurface::Plane(p) = &surface
        && p.frame.z.dot(&d).abs() < 1e-9
    {
        return Err(invalid("the extrude direction is parallel to the face"));
    }

    // How far to go: past every corner of the face's box, measured from every corner of
    // the profile's box.
    let probe = crate::sweep::extrude(profile, &Extent::Distance { dir, distance: 1.0 }, tol)?;
    let pbox = probe.solid.bounding_box();
    let fbox = face_box(body, face);
    let corners = |b: Aabb3| {
        (0..8).map(move |i| {
            Point3::new(
                if i & 1 == 0 { b.min.x } else { b.max.x },
                if i & 2 == 0 { b.min.y } else { b.max.y },
                if i & 4 == 0 { b.min.z } else { b.max.z },
            )
        })
    };
    let reach = corners(fbox)
        .flat_map(|c| corners(pbox).map(move |p| (c - p).dot(&d)))
        .fold(f64::NEG_INFINITY, f64::max);
    if reach.is_nan() || reach <= tol.linear {
        return Err(invalid(
            "the face is not ahead of the profile in the extrude direction",
        ));
    }
    let size = pbox.union(&fbox).diagonal().max(1.0);
    let length = reach + 0.1 * size;
    let long = crate::sweep::extrude(
        profile,
        &Extent::Distance {
            dir,
            distance: length,
        },
        tol,
    )?;

    // The two sides of the surface, as booleans with a solid bounded by it.
    let all = long.solid.bounding_box().union(&fbox);
    let cutter = half_space(&surface, &all)?;
    let inside = boolean::boolean(
        BooleanOp::Intersect,
        &long.solid,
        std::slice::from_ref(&cutter),
        tol,
    )?;
    let outside = boolean::boolean(BooleanOp::Subtract, &long.solid, &[cutter], tol)?;

    // Keep the lumps that touch the start cap. None of them may reach the far cap: that
    // part of the profile was not stopped by the face.
    let caps = |start: bool| -> HashSet<EntityRef> {
        long.history
            .generated
            .iter()
            .filter(|(o, _)| *o == Origin::Cap { start })
            .map(|(_, e)| *e)
            .collect()
    };
    let (start_caps, far_caps) = (caps(true), caps(false));
    let mut out = Built {
        solid: Solid::new(),
        history: ShapeHistory::default(),
    };
    for part in [&inside, &outside] {
        let lumps_from = |set: &HashSet<EntityRef>| -> HashSet<LumpId> {
            part.history
                .modified
                .iter()
                .filter(|(i, _)| i.operand == 0 && set.contains(&i.entity))
                .filter_map(|(_, o)| match o {
                    EntityRef::Face(f) => Some(lump_of(&part.solid, *f)),
                    _ => None,
                })
                .collect()
        };
        let keep = lumps_from(&start_caps);
        if !keep.is_disjoint(&lumps_from(&far_caps)) {
            return Err(invalid("the face does not cover the whole profile"));
        }
        let map = copy_lumps(&part.solid, &keep, &mut out.solid)?;
        compose(&long.history, &part.history, &map, &mut out.history);
    }
    if out.solid.face_count() == 0 {
        return Err(invalid("the extrusion does not reach the face"));
    }
    Ok(out)
}

fn lump_of(s: &Solid, f: FaceId) -> LumpId {
    s.shell(s.face(f).shell).lump
}

/// The model-space box of a face, from its edges and, for curved faces, a sampling of
/// the surface inside them.
fn face_box(body: &Solid, face: FaceId) -> Aabb3 {
    let mut b = Aabb3::EMPTY;
    for e in body.face_edges(face) {
        let edge = body.edge(e);
        b = b.union(&edge.curve.bounding_box(edge.t_start, edge.t_end));
    }
    if let Ok(mesh) = crate::tessellate(
        &single_face(body, face),
        &crate::TessellationParams::for_solid(body),
    ) {
        for t in mesh.triangles() {
            for p in t {
                b.include(&p);
            }
        }
    }
    b
}

/// A solid holding a copy of one face (enough to tessellate it).
fn single_face(body: &Solid, face: FaceId) -> Solid {
    let mut s = Solid::new();
    let lump = s.add_lump();
    let shell = s.add_shell(lump);
    let mut verts = HashMap::new();
    let mut edges = HashMap::new();
    let _ = copy_face(body, face, &mut s, shell, &mut verts, &mut edges);
    s
}

/// A solid whose boundary is `surface`, large enough to contain `bbox`: a box on the
/// positive side of a plane, otherwise the solid enclosed by the curved surface.
fn half_space(surface: &FaceSurface, bbox: &Aabb3) -> Result<Solid, KernelError> {
    let tol = Tolerance::DEFAULT;
    let f = *surface.frame();
    let (x, y, z) = (f.x.into_inner(), f.y.into_inner(), f.z.into_inner());
    let _ = &y;
    let reach = bbox.diagonal() + (bbox.center() - f.origin).norm() + 1.0;
    let primitive = match surface {
        FaceSurface::Plane(_) => Primitive::Box {
            frame: Frame3 {
                origin: f.origin - (x + y) * reach,
                ..f
            },
            size: Vector3::new(2.0 * reach, 2.0 * reach, reach),
        },
        FaceSurface::Cylinder(c) => Primitive::Cylinder {
            frame: Frame3 {
                origin: f.origin - z * reach,
                ..f
            },
            radius: c.radius,
            height: 2.0 * reach,
        },
        FaceSurface::Cone(c) => {
            // Axial heights covering the box, cut off at the apex.
            let (sa, ca) = c.half_angle.sin_cos();
            let tan = sa / ca;
            let radius = |h: f64| c.radius + h * tan;
            let (mut h0, mut h1) = (-reach, reach);
            if tan.abs() > 1e-12 {
                let apex = -c.radius / tan;
                if tan > 0.0 {
                    h0 = h0.max(apex);
                } else {
                    h1 = h1.min(apex);
                }
            }
            Primitive::Cone {
                frame: Frame3 {
                    origin: f.origin + z * h0,
                    ..f
                },
                bottom_radius: radius(h0).max(0.0),
                top_radius: radius(h1).max(0.0),
                height: h1 - h0,
            }
        }
        FaceSurface::Sphere(s) => Primitive::Sphere {
            frame: f,
            radius: s.radius,
        },
        FaceSurface::Torus(t) => Primitive::Torus {
            frame: f,
            major_radius: t.major_radius,
            minor_radius: t.minor_radius,
        },
        FaceSurface::Nurbs(_) => {
            return Err(KernelError::Unsupported("extruding up to a NURBS face"));
        }
    };
    Ok(primitives::build(&primitive, &tol)?.solid)
}

/// Copy the lumps `keep` of `from` into `to`; returns the id map of every copied entity.
fn copy_lumps(
    from: &Solid,
    keep: &HashSet<LumpId>,
    to: &mut Solid,
) -> Result<HashMap<EntityRef, EntityRef>, KernelError> {
    let mut map = HashMap::new();
    let mut verts = HashMap::new();
    let mut edges = HashMap::new();
    let mut lumps: Vec<LumpId> = keep.iter().copied().collect();
    lumps.sort_unstable();
    for l in lumps {
        let nl = to.add_lump();
        for &sh in &from.lump(l).shells {
            let ns = to.add_shell(nl);
            for &f in &from.shell(sh).faces {
                let nf = copy_face(from, f, to, ns, &mut verts, &mut edges)?;
                map.insert(EntityRef::Face(f), EntityRef::Face(nf));
            }
        }
    }
    for (v, nv) in verts {
        map.insert(EntityRef::Vertex(v), EntityRef::Vertex(nv));
    }
    for (e, ne) in edges {
        map.insert(EntityRef::Edge(e), EntityRef::Edge(ne));
    }
    Ok(map)
}

fn copy_face(
    from: &Solid,
    f: FaceId,
    to: &mut Solid,
    shell: c360_topology::ShellId,
    verts: &mut HashMap<c360_topology::VertexId, c360_topology::VertexId>,
    edges: &mut HashMap<c360_topology::EdgeId, c360_topology::EdgeId>,
) -> Result<FaceId, KernelError> {
    let face = from.face(f);
    let surface = from
        .face_surface(f)
        .ok_or_else(|| invalid("a face has no surface"))?;
    let mut vertex = |to: &mut Solid, v| {
        *verts.entry(v).or_insert_with(|| {
            let src = from.vertex(v);
            let nv = to.add_vertex(src.point);
            to.vertex_mut(nv).tolerance = src.tolerance;
            nv
        })
    };
    let mut loops = Vec::with_capacity(face.loops.len());
    for &l in &face.loops {
        let mut specs = Vec::new();
        for c in from.loop_coedges(l) {
            let co = from.coedge(c);
            let ne = match edges.get(&co.edge) {
                Some(&e) => e,
                None => {
                    let e = from.edge(co.edge);
                    let (a, b) = (vertex(to, e.start), vertex(to, e.end));
                    let ne = to.add_edge(e.curve.clone(), e.t_start, e.t_end, a, b)?;
                    to.edge_mut(ne).tolerance = e.tolerance;
                    edges.insert(co.edge, ne);
                    ne
                }
            };
            specs.push(CoedgeSpec {
                edge: ne,
                forward: co.forward,
                pcurve: co.pcurve.clone(),
            });
        }
        if !specs.is_empty() {
            loops.push(specs);
        }
    }
    let nf = to.add_face(shell, surface, face.same_sense, &loops)?;
    to.face_mut(nf).tolerance = face.tolerance;
    Ok(nf)
}

/// Shape history of the final solid: entities that came through the boolean from the
/// long extrusion keep the extrusion's origins; those from the cutting surface are the
/// end cap (or, for edges along a lateral face, that face's end cap edge).
fn compose(
    extrusion: &ShapeHistory,
    cut: &ShapeHistory,
    map: &HashMap<EntityRef, EntityRef>,
    out: &mut ShapeHistory,
) {
    let mut origins: HashMap<EntityRef, Vec<Origin>> = HashMap::new();
    for (o, e) in &extrusion.generated {
        origins.entry(*e).or_default().push(*o);
    }
    let mut from_cut: HashMap<EntityRef, Vec<Origin>> = HashMap::new();
    let via = |input: &crate::InputRef,
               entity: &EntityRef,
               from_cut: &mut HashMap<EntityRef, Vec<Origin>>| {
        // Extrusions name faces and edges only.
        let Some(&e) = map
            .get(entity)
            .filter(|e| !matches!(e, EntityRef::Vertex(_)))
        else {
            return;
        };
        let list = from_cut.entry(e).or_default();
        if input.operand == 0 {
            list.extend(origins.get(&input.entity).into_iter().flatten().copied());
        } else {
            list.push(Origin::Cap { start: false });
        }
    };
    for (i, e) in &cut.modified {
        via(i, e, &mut from_cut);
    }
    for (o, e) in &cut.generated {
        if let Origin::Input(i) = o {
            via(i, e, &mut from_cut);
        }
    }
    let mut keys: Vec<EntityRef> = from_cut.keys().copied().collect();
    keys.sort();
    for e in keys {
        let mut list = from_cut.remove(&e).unwrap_or_default();
        // An edge between a lateral face and the cutting surface is that face's end cap
        // edge.
        if matches!(e, EntityRef::Edge(_)) && list.contains(&Origin::Cap { start: false }) {
            let lateral: Vec<Origin> = list
                .iter()
                .filter_map(|o| match o {
                    Origin::Profile { source } => Some(Origin::ProfileCapEdge {
                        source: *source,
                        start: false,
                    }),
                    _ => None,
                })
                .collect();
            if !lateral.is_empty() {
                list = lateral;
            }
        }
        list.sort_by_key(|o| format!("{o:?}"));
        list.dedup();
        for o in list {
            out.generated.push((o, e));
        }
    }
}
