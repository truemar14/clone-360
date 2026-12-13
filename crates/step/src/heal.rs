//! Seam healing for faces on closed surfaces.
//!
//! The kernel needs every face boundary to be a closed polygon in parameter space, so a
//! face that wraps around a periodic surface must contain a seam edge, used once in each
//! direction. STEP does not require seams: Parasolid-based systems (Onshape, SOLIDWORKS,
//! NX) write a cylinder band as a face bounded by two circles, a cone or sphere cap as a
//! face bounded by one circle, and a full sphere or torus as a face with no edges at all.
//!
//! Before conversion, each such face gets a seam:
//!
//! - **band** (two boundary loops winding around in opposite directions): a seam along
//!   the surface's `u` iso-line between a vertex of each loop; where the second loop has
//!   no vertex on that line, its edge is split there (in every face that uses it);
//! - **cap** (one winding loop on a cone or sphere): a seam from a loop vertex to the apex
//!   or pole;
//! - **closed face** (no edges): a meridian seam from pole to pole on a sphere, an equator
//!   and a meridian on a torus, as the kernel's own primitives have.

use std::f64::consts::{FRAC_PI_2, TAU};

use c360_core_math::{Point2, Point3, Vector3};
use c360_topology::geom::FaceSurface;

use crate::StepError;
use crate::brep::*;
use crate::topo::{Surf, edge_geometry, face_surface, join_loop, periodicity, sample_loop, unwrap};

/// The faces of a solid.
fn solid_faces(b: &BrepExchange, sid: SolidId) -> Vec<FaceId> {
    let shells: Vec<ShellId> = match &b.solids[sid.index()].kind {
        SolidKind::Manifold { outer, voids } => std::iter::once(*outer)
            .chain(voids.iter().copied())
            .collect(),
        SolidKind::Surfaces { shells } => shells.clone(),
    };
    let mut out: Vec<FaceId> = shells
        .iter()
        .flat_map(|s| b.shells[s.index()].faces.iter().map(|(f, _)| *f))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// A face's edge loops in the face's own sense (bound orientation applied), with the
/// index of the bound each came from.
fn edge_loops(face: &Face) -> Vec<(usize, Vec<OrientedEdge>)> {
    face.bounds
        .iter()
        .enumerate()
        .filter_map(|(i, bd)| match &bd.r#loop {
            Loop::Edges(e) => Some((
                i,
                if bd.orientation {
                    e.clone()
                } else {
                    e.iter()
                        .rev()
                        .map(|oe| OrientedEdge {
                            edge: oe.edge,
                            forward: !oe.forward,
                        })
                        .collect()
                },
            )),
            Loop::Vertex(_) => None,
        })
        .collect()
}

/// How many times a loop winds around the surface in `u` (−1, 0 or 1 in practice).
fn u_winding(
    b: &BrepExchange,
    surface: &FaceSurface,
    lp: &[OrientedEdge],
) -> Result<i32, StepError> {
    let mut curves = Vec::with_capacity(lp.len());
    let mut fw = Vec::with_capacity(lp.len());
    for oe in lp {
        let (c, t0, t1) = edge_geometry(b, oe.edge)?;
        let e = &b.edges[oe.edge.index()];
        curves.push((
            c,
            t0,
            t1,
            b.vertices[e.start.index()],
            b.vertices[e.end.index()],
        ));
        fw.push(oe.forward);
    }
    let segs = sample_loop(&Surf::new(surface.clone()), &curves, &fw);
    // A loop through a pole or apex closes there (the jump in u along the singular line
    // is free), so it never needs a seam.
    if segs.iter().flatten().any(|s| s.2) {
        return Ok(0);
    }
    // Join with continuity everywhere and measure the net change of u.
    let mut total = 0.0;
    let mut prev_end: Option<f64> = None;
    for s in &segs {
        let (Some(first), Some(last)) = (s.first(), s.last()) else {
            continue;
        };
        let start = match prev_end {
            Some(p) => unwrap(first.1.x, p, TAU),
            None => first.1.x,
        };
        let shift = start - first.1.x;
        if prev_end.is_none() {
            total -= start;
        }
        prev_end = Some(last.1.x + shift);
    }
    if let Some(end) = prev_end {
        total += end;
    }
    Ok((total / TAU).round() as i32)
}

/// Whether any face of the solid needs a seam.
pub(crate) fn needs_healing(b: &BrepExchange, sid: SolidId) -> Result<bool, StepError> {
    for f in solid_faces(b, sid) {
        let face = &b.faces[f.index()];
        let Ok((surface, _)) = face_surface(b, face) else {
            continue;
        };
        if !surface.is_analytic() || periodicity(&surface).0.is_none() {
            continue;
        }
        let loops = edge_loops(face);
        if loops.is_empty() {
            return Ok(true);
        }
        for (_, lp) in &loops {
            if u_winding(b, &surface, lp)? != 0 {
                return Ok(true);
            }
        }
        if holes_only(b, face, &surface, &loops)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// For a sphere face whose loops are all holes (the sphere minus some discs, as when a
/// hole is drilled through a ball), the `u` ranges the holes cover; `None` otherwise.
fn holes_only(
    b: &BrepExchange,
    face: &Face,
    surface: &FaceSurface,
    loops: &[(usize, Vec<OrientedEdge>)],
) -> Result<Option<Vec<(f64, f64)>>, StepError> {
    if !matches!(surface, FaceSurface::Sphere(_)) || loops.is_empty() {
        return Ok(None);
    }
    let surf = Surf::new(surface.clone());
    let mut ranges = Vec::with_capacity(loops.len());
    for (_, lp) in loops {
        let mut curves = Vec::with_capacity(lp.len());
        let mut fw = Vec::with_capacity(lp.len());
        for oe in lp {
            let (c, t0, t1) = edge_geometry(b, oe.edge)?;
            let e = &b.edges[oe.edge.index()];
            curves.push((
                c,
                t0,
                t1,
                b.vertices[e.start.index()],
                b.vertices[e.end.index()],
            ));
            fw.push(oe.forward);
        }
        let mut segs = sample_loop(&surf, &curves, &fw);
        if segs.iter().flatten().any(|s| s.2) || join_loop(&surf, &mut segs, None).is_none() {
            return Ok(None);
        }
        let poly: Vec<Point2> = segs.iter().flatten().map(|s| s.1).collect();
        let area = c360_topology::signed_area2(&poly);
        // An outer loop winds counter-clockwise in (u, v) about the face's normal.
        if (area > 0.0) == face.same_sense {
            return Ok(None);
        }
        let (lo, hi) = poly
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p.x), hi.max(p.x))
            });
        ranges.push((lo, hi));
    }
    Ok(Some(ranges))
}

/// An angle outside every range in `ranges` (taken modulo 2π), as far from them as the
/// candidates allow.
fn free_angle(ranges: &[(f64, f64)]) -> Option<f64> {
    (0..256)
        .map(|i| f64::from(i) * TAU / 256.0)
        .map(|u| {
            let clearance = ranges
                .iter()
                .map(|&(lo, hi)| {
                    let mid = (lo + hi) / 2.0;
                    let half = (hi - lo) / 2.0;
                    (unwrap(u, mid, TAU) - mid).abs() - half
                })
                .fold(f64::INFINITY, f64::min);
            (u, clearance)
        })
        .filter(|(_, c)| *c > 1e-3)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(u, _)| u)
}

/// Give every face of the solid that wraps around its surface a seam (see the module
/// docs). Edges are split in place, so other faces using them stay consistent.
pub(crate) fn heal_solid(b: &mut BrepExchange, sid: SolidId) -> Result<(), StepError> {
    for f in solid_faces(b, sid) {
        heal_face(b, f)?;
    }
    Ok(())
}

fn radial(frame: &Frame, u: f64) -> Vector3 {
    frame.x * u.cos() + frame.y() * u.sin()
}

/// The `u` of a point on a surface.
fn u_of(surface: &FaceSurface, p: &Point3) -> f64 {
    surface.param_of(p).x
}

fn heal_face(b: &mut BrepExchange, f: FaceId) -> Result<(), StepError> {
    let face = b.faces[f.index()].clone();
    let Ok((surface, _)) = face_surface(b, &face) else {
        return Ok(());
    };
    if !surface.is_analytic() || periodicity(&surface).0.is_none() {
        return Ok(());
    }
    let frame = surface_frame(b, face.surface);
    let loops = edge_loops(&face);
    if loops.is_empty() {
        return close_face(b, f, &surface, &frame);
    }
    let mut winding = Vec::with_capacity(loops.len());
    for (_, lp) in &loops {
        winding.push(u_winding(b, &surface, lp)?);
    }
    let wound: Vec<usize> = (0..loops.len()).filter(|&i| winding[i] != 0).collect();
    match wound.as_slice() {
        [] => match holes_only(b, &face, &surface, &loops)? {
            Some(ranges) => {
                let u0 = free_angle(&ranges).ok_or_else(|| {
                    StepError::Unsupported(
                        "a sphere face whose holes leave no room for a seam".into(),
                    )
                })?;
                close_sphere(b, f, &surface, &frame, u0)
            }
            None => Ok(()),
        },
        [a, c] if winding[*a] + winding[*c] == 0 => band(
            b,
            f,
            &surface,
            &frame,
            loops[*a].0,
            loops[*c].0,
            winding[*a],
        ),
        [a] if matches!(surface, FaceSurface::Sphere(_) | FaceSurface::Cone(_)) => {
            cap(b, f, &surface, &frame, loops[*a].0, winding[*a])
        }
        _ => Err(StepError::Unsupported(
            "a face whose boundaries wind around its surface in this arrangement".into(),
        )),
    }
}

fn surface_frame(b: &BrepExchange, s: SurfaceId) -> Frame {
    match &b.surfaces[s.index()] {
        Surface::Plane { frame }
        | Surface::Cylinder { frame, .. }
        | Surface::Cone { frame, .. }
        | Surface::Sphere { frame, .. }
        | Surface::Torus { frame, .. } => *frame,
        _ => Frame::world(),
    }
}

/// The edge loop of bound `bound` of face `f`, in the face's own sense, rotated to start
/// at vertex `v` (which must be on it).
fn loop_from(b: &BrepExchange, f: FaceId, bound: usize, v: VertexId) -> Option<Vec<OrientedEdge>> {
    let (_, lp) = edge_loops(&b.faces[f.index()])
        .into_iter()
        .find(|(i, _)| *i == bound)?;
    let start_of = |oe: &OrientedEdge| {
        let e = &b.edges[oe.edge.index()];
        if oe.forward { e.start } else { e.end }
    };
    let k = lp.iter().position(|oe| start_of(oe) == v)?;
    let mut out = lp[k..].to_vec();
    out.extend_from_slice(&lp[..k]);
    Some(out)
}

fn first_vertex(b: &BrepExchange, f: FaceId, bound: usize) -> Option<VertexId> {
    let (_, lp) = edge_loops(&b.faces[f.index()])
        .into_iter()
        .find(|(i, _)| *i == bound)?;
    let oe = lp.first()?;
    let e = &b.edges[oe.edge.index()];
    Some(if oe.forward { e.start } else { e.end })
}

/// The vertex of loop `bound` of face `f` at angle `u0`, splitting an edge if there is
/// none.
fn vertex_at_u(
    b: &mut BrepExchange,
    f: FaceId,
    bound: usize,
    surface: &FaceSurface,
    u0: f64,
) -> Result<VertexId, StepError> {
    let (_, lp) = edge_loops(&b.faces[f.index()])
        .into_iter()
        .find(|(i, _)| *i == bound)
        .ok_or_else(|| StepError::Invalid("lost a face bound while healing".into()))?;
    let off = |u: f64| unwrap(u - u0, 0.0, TAU);
    for oe in &lp {
        let e = &b.edges[oe.edge.index()];
        for v in [e.start, e.end] {
            if off(u_of(surface, &b.vertices[v.index()])).abs() < 1e-9 {
                return Ok(v);
            }
        }
    }
    for oe in &lp {
        let (curve, t0, t1) = edge_geometry(b, oe.edge)?;
        let n = 64;
        let d = |t: f64| off(u_of(surface, &curve.point_at(t)));
        let mut prev = (t0, d(t0));
        for i in 1..=n {
            let t = t0 + (t1 - t0) * i as f64 / n as f64;
            let cur = (t, d(t));
            if prev.1.signum() != cur.1.signum()
                && prev.1.abs() < FRAC_PI_2
                && cur.1.abs() < FRAC_PI_2
            {
                let (mut lo, mut hi) = (prev, cur);
                for _ in 0..80 {
                    let mid = (lo.0 + hi.0) / 2.0;
                    let dm = d(mid);
                    if dm.signum() == lo.1.signum() {
                        lo = (mid, dm);
                    } else {
                        hi = (mid, dm);
                    }
                }
                let p = curve.point_at((lo.0 + hi.0) / 2.0);
                return Ok(split_edge(b, oe.edge, p));
            }
            prev = cur;
        }
    }
    Err(StepError::Invalid(
        "no point of a face boundary lies on the seam line".into(),
    ))
}

/// Split edge `e` at `p` (on it): `e` keeps its start and ends at `p`; a new edge runs
/// from `p` to the old end. Every loop using `e` uses both, in order.
fn split_edge(b: &mut BrepExchange, e: EdgeId, p: Point3) -> VertexId {
    let v = b.add_vertex(p);
    let old = b.edges[e.index()].clone();
    b.edges[e.index()].end = v;
    let tail = b.add_edge(Edge {
        start: v,
        end: old.end,
        curve: old.curve,
        same_sense: old.same_sense,
    });
    for face in &mut b.faces {
        for bound in &mut face.bounds {
            let Loop::Edges(edges) = &mut bound.r#loop else {
                continue;
            };
            let mut out = Vec::with_capacity(edges.len() + 1);
            for oe in edges.iter() {
                if oe.edge == e {
                    if oe.forward {
                        out.push(*oe);
                        out.push(OrientedEdge {
                            edge: tail,
                            forward: true,
                        });
                    } else {
                        out.push(OrientedEdge {
                            edge: tail,
                            forward: false,
                        });
                        out.push(*oe);
                    }
                } else {
                    out.push(*oe);
                }
            }
            *edges = out;
        }
    }
    v
}

/// An edge from `a` to `b` along the surface's `u = u0` iso-line, going towards
/// increasing `v` when `up`.
fn seam_edge(
    br: &mut BrepExchange,
    surface: &FaceSurface,
    frame: &Frame,
    a: VertexId,
    b: VertexId,
    u0: f64,
    up: bool,
) -> EdgeId {
    let (pa, pb) = (br.vertices[a.index()], br.vertices[b.index()]);
    let curve = match surface {
        FaceSurface::Sphere(_) | FaceSurface::Torus(_) => {
            let center = match surface {
                FaceSurface::Torus(t) => frame.origin + radial(frame, u0) * t.major_radius,
                _ => frame.origin,
            };
            let radius = match surface {
                FaceSurface::Torus(t) => t.minor_radius,
                FaceSurface::Sphere(s) => s.radius,
                _ => 0.0,
            };
            // Angle zero along the radial direction, increasing towards the axis `z`:
            // the circle's parameter is the surface's `v`.
            let x = radial(frame, u0);
            let z = x.cross(&frame.z);
            Curve::Circle {
                frame: Frame {
                    origin: center,
                    z,
                    x,
                },
                radius,
            }
        }
        _ => Curve::Line {
            origin: pa,
            direction: (pb - pa).try_normalize(0.0).unwrap_or(frame.z),
        },
    };
    let curve = br.add_curve(curve);
    let same_sense = match surface {
        FaceSurface::Sphere(_) | FaceSurface::Torus(_) => up,
        _ => true,
    };
    br.add_edge(Edge {
        start: a,
        end: b,
        curve,
        same_sense,
    })
}

/// Replace the given bounds of face `f` with one outer bound holding `lp`.
fn replace_bounds(b: &mut BrepExchange, f: FaceId, remove: &[usize], lp: Vec<OrientedEdge>) {
    let face = &mut b.faces[f.index()];
    let mut bounds: Vec<FaceBound> = face
        .bounds
        .iter()
        .enumerate()
        .filter(|(i, bd)| !remove.contains(i) && !matches!(bd.r#loop, Loop::Vertex(_)))
        .map(|(_, bd)| FaceBound {
            outer: false,
            ..bd.clone()
        })
        .collect();
    bounds.insert(
        0,
        FaceBound {
            r#loop: Loop::Edges(lp),
            orientation: true,
            outer: true,
        },
    );
    face.bounds = bounds;
}

/// Whether the face's interior lies towards increasing `v` from a loop running in `u` with
/// winding `k`.
fn interior_up(face: &Face, k: i32) -> bool {
    (k > 0) == face.same_sense
}

fn band(
    b: &mut BrepExchange,
    f: FaceId,
    surface: &FaceSurface,
    frame: &Frame,
    bound_a: usize,
    bound_b: usize,
    k_a: i32,
) -> Result<(), StepError> {
    let va =
        first_vertex(b, f, bound_a).ok_or_else(|| StepError::Invalid("empty face bound".into()))?;
    let pa = b.vertices[va.index()];
    let u0 = u_of(surface, &pa);
    let vb = vertex_at_u(b, f, bound_b, surface, u0)?;
    let la = loop_from(b, f, bound_a, va)
        .ok_or_else(|| StepError::Invalid("lost a face bound while healing".into()))?;
    let lb = loop_from(b, f, bound_b, vb)
        .ok_or_else(|| StepError::Invalid("lost a face bound while healing".into()))?;
    let up = match surface {
        FaceSurface::Sphere(_) => {
            surface.param_of(&b.vertices[vb.index()]).y > surface.param_of(&pa).y
        }
        _ => interior_up(&b.faces[f.index()], k_a),
    };
    let seam = seam_edge(b, surface, frame, va, vb, u0, up);
    let mut lp = la;
    lp.push(OrientedEdge {
        edge: seam,
        forward: true,
    });
    lp.extend(lb);
    lp.push(OrientedEdge {
        edge: seam,
        forward: false,
    });
    replace_bounds(b, f, &[bound_a, bound_b], lp);
    Ok(())
}

fn cap(
    b: &mut BrepExchange,
    f: FaceId,
    surface: &FaceSurface,
    frame: &Frame,
    bound_a: usize,
    k_a: i32,
) -> Result<(), StepError> {
    let va =
        first_vertex(b, f, bound_a).ok_or_else(|| StepError::Invalid("empty face bound".into()))?;
    let pa = b.vertices[va.index()];
    let u0 = u_of(surface, &pa);
    let up = interior_up(&b.faces[f.index()], k_a);
    let pole = match (surface, &b.surfaces[b.faces[f.index()].surface.index()]) {
        (
            _,
            Surface::Cone {
                frame,
                radius,
                semi_angle,
            },
        ) => frame.origin - frame.z * (radius / semi_angle.tan()),
        (FaceSurface::Sphere(s), _) => {
            frame.origin + frame.z * if up { s.radius } else { -s.radius }
        }
        _ => return Err(StepError::Unsupported("a cap face on this surface".into())),
    };
    // Reuse a vertex loop at the pole if the file has one.
    let existing = b.faces[f.index()]
        .bounds
        .iter()
        .find_map(|bd| match bd.r#loop {
            Loop::Vertex(v)
                if (b.vertices[v.index()] - pole).norm() < 1e-6 * (1.0 + pole.coords.norm()) =>
            {
                Some(v)
            }
            _ => None,
        });
    let vp = existing.unwrap_or_else(|| b.add_vertex(pole));
    let la = loop_from(b, f, bound_a, va)
        .ok_or_else(|| StepError::Invalid("lost a face bound while healing".into()))?;
    let seam = seam_edge(b, surface, frame, va, vp, u0, up);
    let mut lp = la;
    lp.push(OrientedEdge {
        edge: seam,
        forward: true,
    });
    lp.push(OrientedEdge {
        edge: seam,
        forward: false,
    });
    replace_bounds(b, f, &[bound_a], lp);
    Ok(())
}

/// Seams for a face with no edges: a full sphere or torus.
/// Give a sphere face a seam meridian at angle `u0` from pole to pole as its outer
/// boundary; its existing loops stay as holes.
fn close_sphere(
    b: &mut BrepExchange,
    f: FaceId,
    surface: &FaceSurface,
    frame: &Frame,
    u0: f64,
) -> Result<(), StepError> {
    let FaceSurface::Sphere(s) = surface else {
        return Err(StepError::Invalid("close_sphere on another surface".into()));
    };
    let near = |b: &BrepExchange, p: Point3| {
        b.faces[f.index()]
            .bounds
            .iter()
            .find_map(|bd| match bd.r#loop {
                Loop::Vertex(v)
                    if (b.vertices[v.index()] - p).norm() < 1e-6 * (1.0 + p.coords.norm()) =>
                {
                    Some(v)
                }
                _ => None,
            })
    };
    let (south, north) = (
        frame.origin - frame.z * s.radius,
        frame.origin + frame.z * s.radius,
    );
    let vs = near(b, south).unwrap_or_else(|| b.add_vertex(south));
    let vn = near(b, north).unwrap_or_else(|| b.add_vertex(north));
    let seam = seam_edge(b, surface, frame, vs, vn, u0, true);
    let lp = vec![
        OrientedEdge {
            edge: seam,
            forward: true,
        },
        OrientedEdge {
            edge: seam,
            forward: false,
        },
    ];
    replace_bounds(b, f, &[], lp);
    Ok(())
}

fn close_face(
    b: &mut BrepExchange,
    f: FaceId,
    surface: &FaceSurface,
    frame: &Frame,
) -> Result<(), StepError> {
    match surface {
        FaceSurface::Sphere(_) => close_sphere(b, f, surface, frame, 0.0),
        FaceSurface::Torus(t) => {
            let p = frame.origin + frame.x * (t.major_radius + t.minor_radius);
            let v = b.add_vertex(p);
            let equator = b.add_curve(Curve::Circle {
                frame: *frame,
                radius: t.major_radius + t.minor_radius,
            });
            let equator = b.add_edge(Edge {
                start: v,
                end: v,
                curve: equator,
                same_sense: true,
            });
            let meridian = seam_edge(b, surface, frame, v, v, 0.0, true);
            let oe = |edge, forward| OrientedEdge { edge, forward };
            let mut lp = vec![
                oe(equator, true),
                oe(meridian, true),
                oe(equator, false),
                oe(meridian, false),
            ];
            if !b.faces[f.index()].same_sense {
                lp = vec![
                    oe(meridian, true),
                    oe(equator, true),
                    oe(meridian, false),
                    oe(equator, false),
                ];
            }
            replace_bounds(b, f, &[], lp);
            Ok(())
        }
        _ => Err(StepError::Unsupported(
            "a face without edges on a surface that is not closed".into(),
        )),
    }
}
