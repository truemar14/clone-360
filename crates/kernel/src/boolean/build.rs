//! Turning the selected faces of a boolean into a valid [`Solid`] with history.

use std::collections::{HashMap, HashSet};

use c360_core_math::{Point2, Point3, Vector3};
use c360_topology::{EdgeId, EntityRef, FaceId, Solid, VertexId};

use super::{PFace, Pool, Side, area2, point_in_loops, same_plane};
use crate::primitives::add_polyhedron;
use crate::{InputRef, KernelError, Origin, ShapeHistory};

/// Whether `p` lies on the open segment `ab` within `tol` (and not at its ends).
fn on_segment(p: &Point3, a: &Point3, b: &Point3, tol: f64) -> Option<f64> {
    let ab = b - a;
    let l2 = ab.norm_squared();
    if l2 <= tol * tol || (p - a).norm() <= tol || (p - b).norm() <= tol {
        return None;
    }
    let t = (p - a).dot(&ab) / l2;
    (t > 0.0 && t < 1.0 && (a + ab * t - p).norm() <= tol).then_some(t)
}

/// Insert into every loop edge the vertices of other faces that lie on it, so that each
/// edge is used by exactly two faces with the same end points.
pub(crate) fn split_t_junctions(faces: &mut [PFace], pool: &Pool, tol: f64) {
    // An edge already used by two faces cannot have a T-junction (the face across it
    // would use the split pieces instead), so only unpaired edges are searched.
    let mut uses: HashMap<(usize, usize), usize> = HashMap::new();
    for f in faces.iter() {
        for lp in &f.loops {
            for k in 0..lp.len() {
                let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
                *uses.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
    }
    if uses.values().all(|&n| n == 2) {
        return;
    }
    // Vertices sorted by x, so each edge scans only those within its x range.
    let mut by_x: Vec<(f64, usize)> = faces
        .iter()
        .flat_map(|f| f.loops.iter().flatten().map(|&v| (pool.pts[v].x, v)))
        .collect();
    by_x.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    by_x.dedup();
    for f in faces.iter_mut() {
        for lp in f.loops.iter_mut() {
            let mut out = Vec::with_capacity(lp.len());
            for k in 0..lp.len() {
                let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
                out.push(a);
                if uses[&(a.min(b), a.max(b))] == 2 {
                    continue;
                }
                let (pa, pb) = (pool.pts[a], pool.pts[b]);
                let (lo, hi) = (pa.inf(&pb), pa.sup(&pb));
                let first = by_x.partition_point(|&(x, _)| x < lo.x - tol);
                let mut on: Vec<(f64, usize)> = by_x[first..]
                    .iter()
                    .take_while(|&&(x, _)| x <= hi.x + tol)
                    .map(|&(_, v)| v)
                    .filter(|&v| v != a && v != b)
                    .filter(|&v| {
                        let p = pool.pts[v];
                        (1..3).all(|i| p[i] >= lo[i] - tol && p[i] <= hi[i] + tol)
                    })
                    .filter_map(|v| on_segment(&pool.pts[v], &pa, &pb, tol).map(|t| (t, v)))
                    .collect();
                on.sort_by(|x, y| x.0.total_cmp(&y.0));
                out.extend(on.into_iter().map(|(_, v)| v));
            }
            out.dedup();
            *lp = out;
        }
    }
}

/// Faces on the same plane with the same orientation.
fn coplanar(f: &PFace, g: &PFace, pool: &Pool, tol: f64) -> bool {
    f.normal.dot(&g.normal) > 0.0 && same_plane(f, g, pool, tol)
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// Union-find groups of faces joined by a shared edge for which `join` holds.
fn groups(faces: &[PFace], mut join: impl FnMut(usize, usize) -> bool) -> Vec<Vec<usize>> {
    let mut by_edge: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, f) in faces.iter().enumerate() {
        for lp in &f.loops {
            for k in 0..lp.len() {
                let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
                by_edge.entry((a.min(b), a.max(b))).or_default().push(i);
            }
        }
    }
    let mut parent: Vec<usize> = (0..faces.len()).collect();
    let mut keys: Vec<_> = by_edge.keys().copied().collect();
    keys.sort_unstable();
    for k in keys {
        let fs = &by_edge[&k];
        for w in fs.windows(2) {
            if w[0] != w[1] && join(w[0], w[1]) {
                let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
                parent[a] = b;
            }
        }
    }
    let mut out: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..faces.len() {
        out.entry(find(&mut parent, i)).or_default().push(i);
    }
    let mut v: Vec<Vec<usize>> = out.into_values().collect();
    v.sort();
    v
}

/// Merge adjacent faces that lie on the same plane with the same orientation (for
/// example the two halves of a face split by a coplanar tool, both kept by a union).
pub(crate) fn merge_coplanar(faces: Vec<PFace>, pool: &Pool, tol: f64) -> Vec<PFace> {
    let gs = groups(&faces, |i, j| coplanar(&faces[i], &faces[j], pool, tol));
    let mut out = Vec::new();
    for g in gs {
        if g.len() == 1 {
            out.push(faces[g[0]].clone());
            continue;
        }
        match merge_group(&g.iter().map(|&i| &faces[i]).collect::<Vec<_>>(), pool) {
            Some(merged) => out.extend(merged),
            None => out.extend(g.iter().map(|&i| faces[i].clone())),
        }
    }
    out
}

/// The boundary of the union of coplanar faces: shared edges cancel, the rest is traced
/// into loops and sorted into outer loops and holes.
fn merge_group(faces: &[&PFace], pool: &Pool) -> Option<Vec<PFace>> {
    let base = faces[0];
    let mut count: HashMap<(usize, usize), i32> = HashMap::new();
    for f in faces {
        for lp in &f.loops {
            for k in 0..lp.len() {
                let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
                match count.get_mut(&(b, a)) {
                    Some(c) if *c > 0 => *c -= 1,
                    _ => *count.entry((a, b)).or_default() += 1,
                }
            }
        }
    }
    let mut out: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut remaining = 0;
    for (&(a, b), &c) in &count {
        for _ in 0..c {
            out.entry(a).or_default().push(b);
            remaining += 1;
        }
    }
    let pos = |i: usize| base.to2d(&pool.pts[i]);
    let mut loops: Vec<Vec<usize>> = Vec::new();
    let mut starts: Vec<usize> = out.keys().copied().collect();
    starts.sort_unstable();
    for s in starts {
        while out.get(&s).is_some_and(|v| !v.is_empty()) {
            let mut lp = vec![s];
            let mut prev = s;
            let mut cur = out.get_mut(&s)?.pop()?;
            remaining -= 1;
            while cur != s {
                lp.push(cur);
                let next = out.get_mut(&cur)?;
                if next.is_empty() {
                    return None;
                }
                // At a pinch vertex take the first edge clockwise from the way back, which
                // keeps the region on the left.
                let back = pos(prev) - pos(cur);
                let ang = |v: usize| {
                    let d = pos(v) - pos(cur);
                    let a = d.y.atan2(d.x) - back.y.atan2(back.x);
                    a.rem_euclid(std::f64::consts::TAU)
                };
                let k = (0..next.len()).max_by(|&x, &y| ang(next[x]).total_cmp(&ang(next[y])))?;
                prev = cur;
                cur = next.swap_remove(k);
                remaining -= 1;
            }
            loops.push(lp);
        }
    }
    if remaining != 0 {
        return None;
    }
    let polys: Vec<Vec<Point2>> = loops
        .iter()
        .map(|l| l.iter().map(|&i| pos(i)).collect())
        .collect();
    let mut outers: Vec<usize> = Vec::new();
    let mut holes: Vec<usize> = Vec::new();
    for (k, p) in polys.iter().enumerate() {
        if area2(p) > 0.0 {
            outers.push(k);
        } else {
            holes.push(k);
        }
    }
    let mut result: Vec<PFace> = outers
        .iter()
        .map(|&k| PFace {
            loops: vec![loops[k].clone()],
            ..base.clone()
        })
        .collect();
    let mut orig: Vec<InputRef> = faces.iter().flat_map(|f| f.orig.iter().copied()).collect();
    orig.sort();
    orig.dedup();
    for f in &mut result {
        f.orig = orig.clone();
    }
    // Probe each hole at a vertex it does not share with an outer loop.
    let outer_ids: HashSet<usize> = outers
        .iter()
        .flat_map(|&k| loops[k].iter().copied())
        .collect();
    for h in holes {
        let p = match loops[h].iter().position(|v| !outer_ids.contains(v)) {
            Some(i) => polys[h][i],
            None => Point2::from((polys[h][0].coords + polys[h][1].coords) / 2.0),
        };
        let best = outers
            .iter()
            .enumerate()
            .filter(|(_, k)| point_in_loops(&p, std::slice::from_ref(&polys[**k])))
            .min_by(|x, y| area2(&polys[*x.1]).total_cmp(&area2(&polys[*y.1])))
            .map(|(i, _)| i)?;
        result[best].loops.push(loops[h].clone());
    }
    Some(result)
}

/// Remove vertices that only join two collinear edges.
pub(crate) fn remove_collinear(mut faces: Vec<PFace>, pool: &Pool, tol: f64) -> Vec<PFace> {
    loop {
        let mut nbrs: HashMap<usize, HashSet<usize>> = HashMap::new();
        for f in &faces {
            for lp in &f.loops {
                for k in 0..lp.len() {
                    let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
                    nbrs.entry(a).or_default().insert(b);
                    nbrs.entry(b).or_default().insert(a);
                }
            }
        }
        let remove: HashSet<usize> = nbrs
            .iter()
            .filter(|(_, n)| n.len() == 2)
            .filter(|&(&v, n)| {
                let mut it = n.iter();
                let (a, b) = (*it.next().unwrap(), *it.next().unwrap());
                on_segment(&pool.pts[v], &pool.pts[a], &pool.pts[b], tol).is_some()
            })
            .map(|(&v, _)| v)
            .collect();
        // Never remove both ends of an edge in one round: the second test used the first
        // as a neighbour.
        let mut chosen: HashSet<usize> = HashSet::new();
        let mut ids: Vec<usize> = remove.iter().copied().collect();
        ids.sort_unstable();
        for v in ids {
            if nbrs[&v].iter().all(|n| !chosen.contains(n)) {
                chosen.insert(v);
            }
        }
        if chosen.is_empty() {
            return faces;
        }
        for f in &mut faces {
            for lp in &mut f.loops {
                lp.retain(|v| !chosen.contains(v));
            }
            f.loops.retain(|l| l.len() >= 3);
        }
        faces.retain(|f| !f.loops.is_empty());
    }
}

/// Six times the signed volume enclosed by faces (positive for an outward shell).
fn volume6(faces: &[&PFace], pool: &Pool) -> f64 {
    let mut v = 0.0;
    for f in faces {
        for lp in &f.loops {
            let p0 = pool.pts[lp[0]].coords;
            let mut newell = Vector3::zeros();
            for k in 0..lp.len() {
                let (a, b) = (
                    pool.pts[lp[k]].coords,
                    pool.pts[lp[(k + 1) % lp.len()]].coords,
                );
                newell += a.cross(&b);
            }
            v += p0.dot(&newell);
        }
    }
    v
}

/// Build the solid: shells are connected sets of faces; shells with positive volume
/// start lumps and negative ones become voids of the smallest lump containing them.
/// Returns the face id of every input face.
pub(crate) fn build_solid(
    faces: &[PFace],
    pool: &Pool,
    tol: f64,
) -> Result<(Solid, Vec<FaceId>), KernelError> {
    // Operands that touch only along an edge (or two faces meeting at an edge from
    // opposite sides) give an edge shared by four faces, which a manifold solid cannot
    // represent.
    let mut uses: HashMap<(usize, usize), usize> = HashMap::new();
    for f in faces {
        for lp in &f.loops {
            for k in 0..lp.len() {
                let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
                *uses.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
    }
    if let Some((&(a, _), _)) = uses.iter().find(|(_, n)| **n != 2) {
        return Err(KernelError::Failed {
            op: "boolean",
            stage: "build",
            reason: "the result is non-manifold (the operands touch along an edge)".into(),
            at: Some(pool.pts[a]),
        });
    }
    let shells = groups(faces, |_, _| true);
    let mut outer: Vec<(usize, f64)> = Vec::new();
    let mut voids: Vec<usize> = Vec::new();
    for (k, s) in shells.iter().enumerate() {
        let fs: Vec<&PFace> = s.iter().map(|&i| &faces[i]).collect();
        let v = volume6(&fs, pool);
        if v.abs() <= tol * tol * tol {
            continue;
        }
        if v > 0.0 {
            outer.push((k, v));
        } else {
            voids.push(k);
        }
    }
    let shell_faces =
        |k: usize| -> Vec<PFace> { shells[k].iter().map(|&i| faces[i].clone()).collect() };
    let mut lumps: Vec<(usize, Vec<usize>)> = outer.iter().map(|&(k, _)| (k, Vec::new())).collect();
    if !voids.is_empty() {
        let outer_faces: Vec<Vec<PFace>> = outer.iter().map(|&(k, _)| shell_faces(k)).collect();
        let sides: Vec<Side<'_>> = outer_faces.iter().map(|f| Side::new(f, pool)).collect();
        for v in voids {
            let p = pool.pts[faces[shells[v][0]].loops[0][0]];
            let best = outer
                .iter()
                .enumerate()
                .filter(|(i, _)| sides[*i].winding(&p) > 0.5)
                .min_by(|x, y| x.1.1.total_cmp(&y.1.1))
                .map(|(i, _)| i)
                .ok_or_else(|| KernelError::Failed {
                    op: "boolean",
                    stage: "build",
                    reason: "an inner shell is not inside any outer shell".into(),
                    at: Some(p),
                })?;
            lumps[best].1.push(v);
        }
    }

    let mut solid = Solid::default();
    let mut ids = vec![None; faces.len()];
    for (o, vs) in lumps {
        let lump = solid.add_lump();
        for k in std::iter::once(o).chain(vs) {
            let shell = solid.add_shell(lump);
            let mut local: HashMap<usize, usize> = HashMap::new();
            let mut points: Vec<Point3> = Vec::new();
            let polys: Vec<Vec<Vec<usize>>> = shells[k]
                .iter()
                .map(|&i| {
                    faces[i]
                        .loops
                        .iter()
                        .map(|l| {
                            l.iter()
                                .map(|&v| {
                                    *local.entry(v).or_insert_with(|| {
                                        points.push(pool.pts[v]);
                                        points.len() - 1
                                    })
                                })
                                .collect()
                        })
                        .collect()
                })
                .collect();
            let fids = add_polyhedron(&mut solid, shell, &points, &polys)?;
            for (&i, f) in shells[k].iter().zip(fids) {
                ids[i] = Some(f);
            }
        }
    }
    let out = ids
        .into_iter()
        .collect::<Option<Vec<FaceId>>>()
        .ok_or_else(|| KernelError::Failed {
            op: "boolean",
            stage: "build",
            reason: "the result has a shell that encloses no volume".into(),
            at: None,
        })?;
    Ok((solid, out))
}

/// Distance from `p` to segment `ab`.
fn segment_distance(p: &Point3, a: &Point3, b: &Point3) -> f64 {
    let ab = b - a;
    let l2 = ab.norm_squared();
    let t = if l2 > 0.0 {
        ((p - a).dot(&ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + ab * t - p).norm()
}

/// Shape history: faces from their recorded origins; edges and vertices by geometric
/// match with input edges and vertices, otherwise generated from the faces around them.
pub(crate) fn history(
    solid: &Solid,
    faces: &[PFace],
    face_ids: &[FaceId],
    inputs: &[&Solid],
    tol: f64,
) -> ShapeHistory {
    let mut h = ShapeHistory::default();
    let mut origins: HashMap<FaceId, &[InputRef]> = HashMap::new();
    for (f, &id) in faces.iter().zip(face_ids) {
        origins.insert(id, &f.orig);
        for &o in &f.orig {
            h.modified.push((o, EntityRef::Face(id)));
        }
    }
    let mut hit: HashSet<InputRef> = h.modified.iter().map(|(i, _)| *i).collect();
    let input = |operand: usize, entity| InputRef {
        operand: operand as u16,
        entity,
    };

    // Input edges sorted by their smallest x, so each query scans only a prefix.
    let mut in_edges: Vec<(f64, f64, InputRef, Point3, Point3)> = Vec::new();
    for (k, s) in inputs.iter().enumerate() {
        for (ie, iedge) in s.edges() {
            let (a, b) = (s.vertex(iedge.start).point, s.vertex(iedge.end).point);
            in_edges.push((
                a.x.min(b.x),
                a.x.max(b.x),
                input(k, EntityRef::Edge(ie)),
                a,
                b,
            ));
        }
    }
    in_edges.sort_by(|x, y| x.0.total_cmp(&y.0));
    // Input vertices hashed on a grid of cells larger than the tolerance.
    let cell = 4.0 * tol.max(f64::MIN_POSITIVE);
    let key = |p: &Point3| [p.x, p.y, p.z].map(|c| (c / cell).floor() as i64);
    let mut in_verts: HashMap<[i64; 3], Vec<(InputRef, Point3)>> = HashMap::new();
    for (k, s) in inputs.iter().enumerate() {
        for (iv, ivert) in s.vertices() {
            in_verts
                .entry(key(&ivert.point))
                .or_default()
                .push((input(k, EntityRef::Vertex(iv)), ivert.point));
        }
    }
    let mut vertex_edges: HashMap<VertexId, Vec<EdgeId>> = HashMap::new();
    let mut edge_origins: HashMap<EdgeId, Vec<InputRef>> = HashMap::new();
    for (e, edge) in solid.edges() {
        vertex_edges.entry(edge.start).or_default().push(e);
        vertex_edges.entry(edge.end).or_default().push(e);
        let mut from: Vec<InputRef> = solid
            .edge_faces(e)
            .iter()
            .flat_map(|f| origins.get(f).copied().unwrap_or_default().iter().copied())
            .collect();
        from.sort();
        from.dedup();
        edge_origins.insert(e, from);
    }

    for (e, edge) in solid.edges() {
        let (p, q) = (solid.vertex(edge.start).point, solid.vertex(edge.end).point);
        let (lo, hi) = (p.x.min(q.x), p.x.max(q.x));
        let end = in_edges.partition_point(|c| c.0 <= lo + tol);
        let mut matched = false;
        for &(_, max_x, r, a, b) in &in_edges[..end] {
            if max_x >= hi - tol
                && segment_distance(&p, &a, &b) <= tol
                && segment_distance(&q, &a, &b) <= tol
            {
                h.modified.push((r, EntityRef::Edge(e)));
                hit.insert(r);
                matched = true;
            }
        }
        if !matched {
            for &o in &edge_origins[&e] {
                h.generated.push((Origin::Input(o), EntityRef::Edge(e)));
            }
        }
    }
    for (v, vert) in solid.vertices() {
        let k = key(&vert.point);
        let mut matched = false;
        for d in 0..27 {
            let c = [k[0] + d % 3 - 1, k[1] + d / 3 % 3 - 1, k[2] + d / 9 - 1];
            for &(r, p) in in_verts.get(&c).map(Vec::as_slice).unwrap_or_default() {
                if (p - vert.point).norm() <= tol {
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
                .flat_map(|e| edge_origins[e].iter().copied())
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
