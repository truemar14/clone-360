//! Turning the kept regions of a curved boolean into a valid [`Solid`] with history.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::f64::consts::TAU;
use std::sync::Arc;

use c360_core_math::{Aabb3, Interval, Point2, Point3, Vector2};
use c360_geometry::NurbsCurve2;
use c360_topology::geom::{EdgeCurve, FaceSurface, PCurve};
use c360_topology::{CoedgeSpec, EdgeId, EntityRef, FaceId, ShellId, Solid, VertexId};

use super::face::{is_singular, near_copy, outward_normal};
use super::graph::{self, Sheet};
use super::{He, Kept, PassResult, Piece, winding};
use crate::boolean::Pool;
use crate::{InputRef, KernelError, Origin, ShapeHistory, TessellationParams, tessellate};

fn failed(reason: impl Into<String>, at: Option<Point3>) -> KernelError {
    KernelError::Failed {
        op: "boolean",
        stage: "build",
        reason: reason.into(),
        at,
    }
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// Groups of `0..n` joined by `pairs` (union-find), each sorted, in order of their
/// smallest member.
fn components(n: usize, pairs: impl IntoIterator<Item = (usize, usize)>) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..n).collect();
    for (i, j) in pairs {
        let (a, b) = (find(&mut parent, i), find(&mut parent, j));
        if a != b {
            parent[a.max(b)] = a.min(b);
        }
    }
    let mut out: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        out.entry(find(&mut parent, i)).or_default().push(i);
    }
    let mut v: Vec<Vec<usize>> = out.into_values().collect();
    v.sort();
    v
}

/// A face ready to emit: loops of half-edges with their p-curves.
struct FaceOut {
    surface: FaceSurface,
    same_sense: bool,
    loops: Vec<Vec<(He, Option<PCurve>)>>,
    orig: Vec<InputRef>,
}

/// Assemble the kept regions of a pass into a solid.
pub(crate) fn assemble(
    kept: Vec<Kept>,
    pieces: &mut Vec<Piece>,
    pool: &Pool,
    tol: f64,
) -> Result<PassResult, KernelError> {
    let faces = merge_co_surface(kept, pieces, pool, tol);
    let faces = merge_vertices(faces, pieces, pool, tol);
    check_manifold(&faces, pieces)?;

    let mut grow: HashMap<usize, f64> = HashMap::new();
    let mut outs = Vec::with_capacity(faces.len());
    for f in &faces {
        outs.push(face_out(f, pieces, pool, tol, &mut grow)?);
    }

    // Shells: faces connected through shared pieces.
    let mut users: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, f) in outs.iter().enumerate() {
        for ((id, _), _) in f.loops.iter().flatten() {
            users.entry(*id).or_default().push(i);
        }
    }
    let shells = components(
        outs.len(),
        users
            .values()
            .flat_map(|us| us.windows(2).map(|w| (w[0], w[1])))
            .collect::<Vec<_>>(),
    );

    // Signed volume of each shell, from a tessellation of each shell on its own.
    let mut temp = Solid::default();
    let mut face_shell: HashMap<FaceId, usize> = HashMap::new();
    for (k, s) in shells.iter().enumerate() {
        let lump = temp.add_lump();
        let sh = temp.add_shell(lump);
        let fs: Vec<&FaceOut> = s.iter().map(|&i| &outs[i]).collect();
        for f in emit(&mut temp, sh, &fs, pieces, pool, &grow, tol)? {
            face_shell.insert(f, k);
        }
    }
    let mesh = tessellate(&temp, &TessellationParams::for_solid(&temp))?;
    let mut volume = vec![0.0; shells.len()];
    let mut tris: Vec<Vec<[Point3; 3]>> = vec![Vec::new(); shells.len()];
    for fm in &mesh.faces {
        let k = face_shell[&fm.face];
        for t in &fm.triangles {
            let [a, b, c] = t.map(|i| fm.positions[i as usize]);
            volume[k] += a.coords.dot(&b.coords.cross(&c.coords)) / 6.0;
            tris[k].push([a, b, c]);
        }
    }
    let tiny = tol * tol * tol;
    let outer: Vec<usize> = (0..shells.len()).filter(|&k| volume[k] > tiny).collect();
    let mut lumps: Vec<(usize, Vec<usize>)> = outer.iter().map(|&k| (k, Vec::new())).collect();
    for v in (0..shells.len()).filter(|&k| volume[k] < -tiny) {
        // Probe at the centroid of the void's largest triangle: on its surface, away from
        // where it might touch the outer shell.
        let probe = tris[v]
            .iter()
            .max_by(|x, y| {
                let ar = |t: &[Point3; 3]| (t[1] - t[0]).cross(&(t[2] - t[0])).norm();
                ar(x).total_cmp(&ar(y))
            })
            .map(|t| Point3::from((t[0].coords + t[1].coords + t[2].coords) / 3.0))
            .ok_or_else(|| failed("an inner shell has no surface", None))?;
        let host = lumps
            .iter()
            .enumerate()
            .filter(|(_, (o, _))| winding(&tris[*o], &probe) > 0.5)
            .min_by(|x, y| volume[x.1.0].total_cmp(&volume[y.1.0]))
            .map(|(i, _)| i)
            .ok_or_else(|| failed("an inner shell is not inside any outer shell", Some(probe)))?;
        lumps[host].1.push(v);
    }

    let mut solid = Solid::default();
    let mut origins: HashMap<FaceId, Vec<InputRef>> = HashMap::new();
    for (o, vs) in lumps {
        let lump = solid.add_lump();
        for k in std::iter::once(o).chain(vs) {
            let sh = solid.add_shell(lump);
            let fs: Vec<&FaceOut> = shells[k].iter().map(|&i| &outs[i]).collect();
            let ids = emit(&mut solid, sh, &fs, pieces, pool, &grow, tol)?;
            for (&i, id) in shells[k].iter().zip(ids) {
                origins.insert(id, outs[i].orig.clone());
            }
        }
    }
    Ok(PassResult { solid, origins })
}

/// Merge adjacent kept regions on the same surface with the same orientation.
fn merge_co_surface(kept: Vec<Kept>, pieces: &[Piece], pool: &Pool, tol: f64) -> Vec<Kept> {
    let mut owner: HashMap<He, Vec<usize>> = HashMap::new();
    for (i, k) in kept.iter().enumerate() {
        for h in k.cycles.iter().flatten() {
            owner.entry(*h).or_default().push(i);
        }
    }
    let mut keys: Vec<He> = owner.keys().copied().filter(|h| h.1).collect();
    keys.sort_unstable();
    let mut pairs = Vec::new();
    for h in keys {
        let Some(ys) = owner.get(&(h.0, false)) else {
            continue;
        };
        for &i in &owner[&h] {
            for &j in ys {
                if i == j || !kept[i].surface.same_surface(&kept[j].surface, tol) {
                    continue;
                }
                // Compare orientations where the two regions meet.
                let p = pieces[h.0].mid();
                let na = outward_normal(&kept[i].surface, kept[i].same_sense, &p, tol);
                let nb = outward_normal(&kept[j].surface, kept[j].same_sense, &p, tol);
                let same = na.dot(&nb) > 0.0;
                if same {
                    pairs.push((i, j));
                }
            }
        }
    }
    let groups = components(kept.len(), pairs);
    let mut out = Vec::new();
    for g in groups {
        if g.len() > 1
            && let Some(merged) = merge_group(
                &g.iter().map(|&i| &kept[i]).collect::<Vec<_>>(),
                pieces,
                pool,
                tol,
            )
        {
            out.extend(merged);
            continue;
        }
        out.extend(g.iter().map(|&i| kept[i].clone()));
    }
    out
}

/// The regions bounded by the union of `members`: half-edges shared between two members
/// cancel and the rest is traced again. `None` if the result cannot be a face (it would
/// wrap around a periodic surface without a seam).
fn merge_group(members: &[&Kept], pieces: &[Piece], pool: &Pool, tol: f64) -> Option<Vec<Kept>> {
    let base = members[0];
    // Uses of each piece: (member, direction, slot in `all`).
    let all: Vec<(usize, He)> = members
        .iter()
        .enumerate()
        .flat_map(|(m, k)| k.cycles.iter().flatten().map(move |&h| (m, h)))
        .collect();
    let mut uses: HashMap<usize, Vec<usize>> = HashMap::new();
    for (slot, (_, h)) in all.iter().enumerate() {
        uses.entry(h.0).or_default().push(slot);
    }
    let mut removed = vec![false; all.len()];
    for slots in uses.values() {
        for &s in slots {
            if removed[s] || !all[s].1.1 {
                continue;
            }
            if let Some(&t) = slots
                .iter()
                .find(|&&t| !removed[t] && !all[t].1.1 && all[t].0 != all[s].0)
            {
                removed[s] = true;
                removed[t] = true;
            }
        }
    }
    let hes: Vec<He> = all
        .iter()
        .zip(&removed)
        .filter(|(_, r)| !**r)
        .map(|((_, h), _)| *h)
        .collect();
    if hes.is_empty() {
        return None;
    }
    let sheet = Sheet {
        surface: &base.surface,
        same_sense: base.same_sense,
        center: base.center,
    };
    let regions = graph::regions(&sheet, &hes, pieces, pool, tol).ok()?;
    if regions.is_empty() {
        return None;
    }
    let mut orig: Vec<InputRef> = members
        .iter()
        .flat_map(|k| k.orig.iter().copied())
        .collect();
    orig.sort();
    orig.dedup();
    Some(
        regions
            .into_iter()
            .map(|r| Kept {
                surface: base.surface.clone(),
                same_sense: base.same_sense,
                cycles: r.cycles,
                center: base.center,
                orig: orig.clone(),
            })
            .collect(),
    )
}

/// Remove vertices that only join two pieces of one curve, replacing the pair with one
/// piece.
fn merge_vertices(
    mut faces: Vec<Kept>,
    pieces: &mut Vec<Piece>,
    pool: &Pool,
    tol: f64,
) -> Vec<Kept> {
    loop {
        let used: BTreeSet<usize> = faces
            .iter()
            .flat_map(|f| f.cycles.iter().flatten().map(|h| h.0))
            .collect();
        let mut ends: HashMap<usize, Vec<usize>> = HashMap::new();
        for &id in &used {
            let p = &pieces[id];
            ends.entry(p.a).or_default().push(id);
            ends.entry(p.b).or_default().push(id);
        }
        let mut nodes: Vec<usize> = ends.keys().copied().collect();
        nodes.sort_unstable();
        let mut touched: HashSet<usize> = HashSet::new();
        let mut replace: HashMap<usize, Option<usize>> = HashMap::new();
        for node in nodes {
            let e = &ends[&node];
            if e.len() != 2 || e[0] == e[1] || touched.contains(&e[0]) || touched.contains(&e[1]) {
                continue;
            }
            let Some(m) = joined(&pieces[e[0]], &pieces[e[1]], node, pool, tol) else {
                continue;
            };
            let id = pieces.len();
            pieces.push(m);
            touched.insert(e[0]);
            touched.insert(e[1]);
            replace.insert(e[0], Some(id));
            replace.insert(e[1], None);
        }
        if replace.is_empty() {
            return faces;
        }
        for f in &mut faces {
            for c in &mut f.cycles {
                *c = c
                    .iter()
                    .filter_map(|&(id, d)| match replace.get(&id) {
                        None => Some((id, d)),
                        Some(Some(m)) => Some((*m, d)),
                        Some(None) => None,
                    })
                    .collect();
            }
        }
    }
}

/// `p` and `q`, which meet at `node`, as one piece on `p`'s curve (oriented like `p`), if
/// they lie on one line, circle, ellipse or NURBS curve.
fn joined(p: &Piece, q: &Piece, node: usize, pool: &Pool, tol: f64) -> Option<Piece> {
    let at_end = p.b == node;
    if !at_end && p.a != node {
        return None;
    }
    let far = if q.a == node { q.b } else { q.a };
    let c = pool.pts[far];
    let p_far = if at_end { p.a } else { p.b };
    let (t0, t1) = match (&p.curve, &q.curve) {
        (EdgeCurve::Line(l), EdgeCurve::Line(_)) => {
            let t = (c - l.origin).dot(&l.direction) / l.direction.norm_squared();
            if at_end { (p.t0, t) } else { (t, p.t1) }
        }
        (EdgeCurve::Circle(_), EdgeCurve::Circle(_))
        | (EdgeCurve::Ellipse(_), EdgeCurve::Ellipse(_)) => {
            let closed = far == p_far;
            if at_end {
                let t = if closed {
                    p.t0 + TAU
                } else {
                    p.curve.param_in(&c, p.t1, p.t1 + TAU)
                };
                (p.t0, t)
            } else {
                let t = if closed {
                    p.t1 - TAU
                } else {
                    p.curve.param_in(&c, p.t0 - TAU, p.t0)
                };
                (t, p.t1)
            }
        }
        (EdgeCurve::Nurbs(x), EdgeCurve::Nurbs(y)) if Arc::ptr_eq(x, y) => {
            let eq = |s: f64, t: f64| (s - t).abs() <= 1e-12 * (1.0 + s.abs());
            if at_end && q.a == node && eq(q.t0, p.t1) {
                (p.t0, q.t1)
            } else if !at_end && q.b == node && eq(q.t1, p.t0) {
                (q.t0, p.t1)
            } else {
                return None;
            }
        }
        _ => return None,
    };
    let grows = if at_end { t1 > p.t1 } else { t0 < p.t0 };
    if t1.is_nan()
        || t0.is_nan()
        || t1 <= t0
        || !grows
        || (p.curve.is_periodic() && t1 - t0 > TAU + 1e-9)
    {
        return None;
    }
    let (a, b) = if at_end { (p.a, far) } else { (far, p.b) };
    let m = Piece {
        curve: p.curve.clone(),
        t0,
        t1,
        a,
        b,
        pa: pool.pts[a],
        pb: pool.pts[b],
        tol: p.tol.max(q.tol),
    };
    let on = 10.0 * tol.max(m.tol);
    let end = m.curve.point_at(if at_end { t1 } else { t0 });
    if (end - c).norm() > on || m.distance(&q.mid()) > on {
        return None;
    }
    Some(m)
}

/// Every piece must be used exactly once in each direction.
fn check_manifold(faces: &[Kept], pieces: &[Piece]) -> Result<(), KernelError> {
    let mut count: HashMap<usize, [usize; 2]> = HashMap::new();
    for h in faces.iter().flat_map(|f| f.cycles.iter().flatten()) {
        count.entry(h.0).or_default()[usize::from(h.1)] += 1;
    }
    let mut ids: Vec<usize> = count.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        if count[&id] != [1, 1] {
            return Err(failed(
                "the result is non-manifold (the operands touch along an edge or at a point)",
                Some(pieces[id].pa),
            ));
        }
    }
    Ok(())
}

/// Fit p-curves for a face's half-edges (none on planes), recording in `grow` how far
/// each piece's p-curve strays from it.
fn face_out(
    f: &Kept,
    pieces: &[Piece],
    pool: &Pool,
    tol: f64,
    grow: &mut HashMap<usize, f64>,
) -> Result<FaceOut, KernelError> {
    let mut loops = Vec::with_capacity(f.cycles.len());
    if f.surface.is_planar() {
        for c in &f.cycles {
            loops.push(c.iter().map(|&h| (h, None)).collect());
        }
    } else {
        let sheet = Sheet {
            surface: &f.surface,
            same_sense: f.same_sense,
            center: f.center,
        };
        for c in &f.cycles {
            let turns = graph::cycle_turns(&sheet, c, pieces, pool, tol);
            let per = graph::cycle_params(&sheet, c, &turns, pieces, pool, tol)?;
            let mut lp = Vec::with_capacity(c.len());
            for (&h, samples) in c.iter().zip(per) {
                let (pc, err) = fit_pcurve(&f.surface, &pieces[h.0], samples, tol)?;
                let g = grow.entry(h.0).or_insert(0.0);
                *g = g.max(err);
                lp.push((h, Some(pc)));
            }
            loops.push(lp);
        }
    }
    Ok(FaceOut {
        surface: f.surface.clone(),
        same_sense: f.same_sense,
        loops,
        orig: f.orig.clone(),
    })
}

/// A p-curve through `samples` (edge parameter, `(u, v)`): affine when the samples are,
/// otherwise a cubic interpolating spline. Returns it with its largest model-space
/// deviation from the piece.
fn fit_pcurve(
    surface: &FaceSurface,
    piece: &Piece,
    mut samples: Vec<(f64, Point2)>,
    tol: f64,
) -> Result<(PCurve, f64), KernelError> {
    samples.sort_by(|x, y| x.0.total_cmp(&y.0));
    samples.dedup_by(|x, y| x.0 <= y.0);
    if samples.len() < 2 {
        return Err(failed(
            "an edge is too short to map onto its face",
            Some(piece.pa),
        ));
    }
    let (ta, ua) = samples[0];
    let (tb, ub) = samples[samples.len() - 1];
    let dir: Vector2 = (ub - ua) / (tb - ta);
    let lin = PCurve::new(ua - dir * ta, dir);
    let linear = samples
        .iter()
        .all(|(t, uv)| (lin.uv_at(*t) - uv).norm() <= 1e-9 * (1.0 + uv.coords.norm()));
    let (pc, ts) = if linear {
        (lin, samples.iter().map(|s| s.0).collect::<Vec<_>>())
    } else {
        // Densify with mid-parameter samples before interpolating.
        let mut ts = Vec::with_capacity(2 * samples.len());
        let mut pts: Vec<Vector2> = Vec::with_capacity(2 * samples.len());
        for w in samples.windows(2) {
            ts.push(w[0].0);
            pts.push(w[0].1.coords);
            let tm = 0.5 * (w[0].0 + w[1].0);
            let pm = piece.curve.point_at(tm);
            if !is_singular(surface, &pm, tol) {
                let guess = Point2::from((w[0].1.coords + w[1].1.coords) / 2.0);
                ts.push(tm);
                pts.push(near_copy(surface.param_of(&pm), guess, surface).coords);
            }
        }
        ts.push(tb);
        pts.push(ub.coords);
        let spline = NurbsCurve2::interpolate(&pts, 3, Some(&ts)).map_err(|e| {
            failed(
                format!("could not fit a parameter-space curve: {e}"),
                Some(piece.pa),
            )
        })?;
        (PCurve::Spline(Arc::new(spline)), ts)
    };
    let mut err: f64 = 0.0;
    for w in ts.windows(2) {
        for s in 0..4 {
            let t = w[0] + (w[1] - w[0]) * s as f64 / 4.0;
            err = err.max((surface.point_at(pc.uv_at(t)) - piece.curve.point_at(t)).norm());
        }
    }
    Ok((pc, err))
}

/// Add the faces of one shell to `solid`, creating their edges and vertices.
fn emit(
    solid: &mut Solid,
    shell: ShellId,
    faces: &[&FaceOut],
    pieces: &[Piece],
    pool: &Pool,
    grow: &HashMap<usize, f64>,
    tol: f64,
) -> Result<Vec<FaceId>, KernelError> {
    let mut verts: HashMap<usize, VertexId> = HashMap::new();
    let mut edges: HashMap<usize, EdgeId> = HashMap::new();
    let mut vertex = |solid: &mut Solid, id: usize| {
        *verts
            .entry(id)
            .or_insert_with(|| solid.add_vertex(pool.pts[id]))
    };
    let mut out = Vec::with_capacity(faces.len());
    for f in faces {
        let mut loops = Vec::with_capacity(f.loops.len());
        for lp in &f.loops {
            let mut specs = Vec::with_capacity(lp.len());
            for ((id, fwd), pc) in lp {
                let e = match edges.get(id) {
                    Some(&e) => e,
                    None => {
                        let p = &pieces[*id];
                        let (va, vb) = (vertex(solid, p.a), vertex(solid, p.b));
                        let e = solid.add_edge(p.curve.clone(), p.t0, p.t1, va, vb)?;
                        let (da, db) = (
                            (p.curve.point_at(p.t0) - p.pa).norm(),
                            (p.curve.point_at(p.t1) - p.pb).norm(),
                        );
                        let g = grow.get(id).copied().unwrap_or(0.0);
                        solid.edge_mut(e).tolerance = tol.max(p.tol).max(2.0 * g).max(da).max(db);
                        for (v, d) in [(va, da), (vb, db)] {
                            let vt = &mut solid.vertex_mut(v).tolerance;
                            *vt = vt.max(d);
                        }
                        edges.insert(*id, e);
                        e
                    }
                };
                specs.push(CoedgeSpec {
                    edge: e,
                    forward: *fwd,
                    pcurve: pc.clone(),
                });
            }
            loops.push(specs);
        }
        out.push(solid.add_face(shell, f.surface.clone(), f.same_sense, &loops)?);
    }
    Ok(out)
}

/// Shape history: faces from their recorded origins; edges matched to input edges they
/// lie along, vertices to input vertices at the same place; anything else is generated
/// from the faces around it; unmatched inputs are deleted.
pub(crate) fn history(
    solid: &Solid,
    origins: &HashMap<FaceId, Vec<InputRef>>,
    inputs: &[&Solid],
    tol: f64,
) -> ShapeHistory {
    let mut h = ShapeHistory::default();
    let mut faces: Vec<FaceId> = origins.keys().copied().collect();
    faces.sort_unstable();
    for f in &faces {
        for &o in &origins[f] {
            h.modified.push((o, EntityRef::Face(*f)));
        }
    }
    let mut hit: HashSet<InputRef> = h.modified.iter().map(|(i, _)| *i).collect();
    let on = 10.0 * tol;
    let input = |operand: usize, entity| InputRef {
        operand: operand as u16,
        entity,
    };
    let mut in_edges: Vec<(Aabb3, InputRef, &EdgeCurve, Interval, f64)> = Vec::new();
    for (k, s) in inputs.iter().enumerate() {
        for (ie, e) in s.edges() {
            let range = Interval::new(e.t_start, e.t_end);
            in_edges.push((
                e.curve
                    .bounding_box(e.t_start, e.t_end)
                    .expanded(on.max(e.tolerance)),
                input(k, EntityRef::Edge(ie)),
                &e.curve,
                range,
                on.max(e.tolerance),
            ));
        }
    }
    let edge_origins = |e: EdgeId| -> Vec<InputRef> {
        let mut from: Vec<InputRef> = solid
            .edge_faces(e)
            .iter()
            .flat_map(|f| {
                origins
                    .get(f)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .copied()
            })
            .collect();
        from.sort();
        from.dedup();
        from
    };
    let mut vertex_edges: HashMap<VertexId, Vec<EdgeId>> = HashMap::new();
    for (e, edge) in solid.edges() {
        vertex_edges.entry(edge.start).or_default().push(e);
        vertex_edges.entry(edge.end).or_default().push(e);
        let probes = [
            solid.vertex(edge.start).point,
            edge.curve.point_at(0.5 * (edge.t_start + edge.t_end)),
            solid.vertex(edge.end).point,
        ];
        let mut matched = false;
        for (bb, r, curve, range, limit) in &in_edges {
            if probes.iter().all(|p| bb.contains(p))
                && probes.iter().all(|p| {
                    curve.curve().closest_point(p, *range).distance <= limit.max(edge.tolerance)
                })
            {
                h.modified.push((*r, EntityRef::Edge(e)));
                hit.insert(*r);
                matched = true;
            }
        }
        if !matched {
            for o in edge_origins(e) {
                h.generated.push((Origin::Input(o), EntityRef::Edge(e)));
            }
        }
    }
    for (v, vert) in solid.vertices() {
        let mut matched = false;
        for (k, s) in inputs.iter().enumerate() {
            for (iv, ivert) in s.vertices() {
                if (ivert.point - vert.point).norm() <= on.max(vert.tolerance) {
                    let r = input(k, EntityRef::Vertex(iv));
                    h.modified.push((r, EntityRef::Vertex(v)));
                    hit.insert(r);
                    matched = true;
                }
            }
        }
        if !matched {
            let mut from: Vec<InputRef> = vertex_edges
                .get(&v)
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .flat_map(|&e| edge_origins(e))
                .collect();
            from.sort();
            from.dedup();
            for o in from {
                h.generated.push((Origin::Input(o), EntityRef::Vertex(v)));
            }
        }
    }
    for (k, s) in inputs.iter().enumerate() {
        let all = s
            .faces()
            .map(|(f, _)| EntityRef::Face(f))
            .chain(s.edges().map(|(e, _)| EntityRef::Edge(e)))
            .chain(s.vertices().map(|(v, _)| EntityRef::Vertex(v)));
        for entity in all {
            let r = input(k, entity);
            if !hit.contains(&r) {
                h.deleted.push(r);
            }
        }
    }
    h
}
