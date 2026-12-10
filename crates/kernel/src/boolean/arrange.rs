//! Splitting one planar face along cut segments into cells.
//!
//! The face's boundary edges and cuts are noded (split wherever they cross or touch),
//! dangling pieces are pruned, and the resulting planar graph is traced into cycles with
//! the face on their left. Counter-clockwise cycles bound cells; clockwise ones are holes,
//! each given to the smallest cell of another connected component that contains it.
//! Cells outside the original face (inside its holes) are dropped.

use std::collections::{HashMap, HashSet};

use c360_core_math::{Point2, Point3};

use super::{PFace, Pool, area2, cross2, point_in_loops};
use crate::KernelError;

/// A region of a split face.
#[derive(Debug, Clone)]
pub(crate) struct Cell {
    /// Outer loop (counter-clockwise about the face normal) then holes, as pool ids.
    pub loops: Vec<Vec<usize>>,
    /// A point strictly inside the cell, on the face's plane.
    pub point: Point3,
}

fn failed(reason: String) -> KernelError {
    KernelError::Failed {
        op: "boolean",
        stage: "split",
        reason,
        at: None,
    }
}

/// Split `face` along `cuts` (pairs of pool ids on its plane).
pub(crate) fn cells(
    face: &PFace,
    cuts: &[(usize, usize)],
    pool: &mut Pool,
    tol: f64,
) -> Result<Vec<Cell>, KernelError> {
    let mut segs: Vec<(usize, usize)> = Vec::new();
    for lp in &face.loops {
        for k in 0..lp.len() {
            segs.push((lp[k], lp[(k + 1) % lp.len()]));
        }
    }
    if cuts.is_empty() {
        let loops2d = face.loops2d(pool);
        let Some(q) = interior_point(&loops2d) else {
            return Ok(Vec::new());
        };
        return Ok(vec![Cell {
            loops: face.loops.clone(),
            point: face.to3d(&q),
        }]);
    }
    segs.extend(cuts.iter().copied());
    segs.retain(|(a, b)| a != b);

    let mut pos: HashMap<usize, Point2> = HashMap::new();
    for &(a, b) in &segs {
        for i in [a, b] {
            pos.entry(i).or_insert_with(|| face.to2d(&pool.pts[i]));
        }
    }

    // Node: every segment collects the ids lying on it.
    let mut splits: Vec<Vec<usize>> = vec![Vec::new(); segs.len()];
    for i in 0..segs.len() {
        for j in i + 1..segs.len() {
            let (a, b) = segs[i];
            let (c, d) = segs[j];
            let (pa, pb, pc, pd) = (pos[&a], pos[&b], pos[&c], pos[&d]);
            if pa.x.min(pb.x) > pc.x.max(pd.x) + tol
                || pc.x.min(pd.x) > pa.x.max(pb.x) + tol
                || pa.y.min(pb.y) > pc.y.max(pd.y) + tol
                || pc.y.min(pd.y) > pa.y.max(pb.y) + tol
            {
                continue;
            }
            let mut touched = false;
            for (id, p) in [(c, pc), (d, pd)] {
                if id != a && id != b && on_segment(&p, &pa, &pb, tol) {
                    splits[i].push(id);
                    touched = true;
                }
            }
            for (id, p) in [(a, pa), (b, pb)] {
                if id != c && id != d && on_segment(&p, &pc, &pd, tol) {
                    splits[j].push(id);
                    touched = true;
                }
            }
            if touched || a == c || a == d || b == c || b == d {
                continue;
            }
            let (ab, cd) = (pb - pa, pd - pc);
            let (d1, d2) = (cross2(&ab, &(pc - pa)), cross2(&ab, &(pd - pa)));
            let (d3, d4) = (cross2(&cd, &(pa - pc)), cross2(&cd, &(pb - pc)));
            if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
                let x = pc + cd * (d1 / (d1 - d2));
                let id = pool.add(face.to3d(&x));
                pos.entry(id).or_insert_with(|| face.to2d(&pool.pts[id]));
                for (k, (s0, s1)) in [(i, (a, b)), (j, (c, d))] {
                    if id != s0 && id != s1 {
                        splits[k].push(id);
                    }
                }
            }
        }
    }
    let mut edges: HashSet<(usize, usize)> = HashSet::new();
    for (k, &(a, b)) in segs.iter().enumerate() {
        let (pa, pb) = (pos[&a], pos[&b]);
        let ab = pb - pa;
        let mut ids = splits[k].clone();
        ids.sort_by(|x, y| (pos[x] - pa).dot(&ab).total_cmp(&(pos[y] - pa).dot(&ab)));
        ids.dedup();
        let chain: Vec<usize> = std::iter::once(a)
            .chain(ids)
            .chain(std::iter::once(b))
            .collect();
        for w in chain.windows(2) {
            if w[0] != w[1] {
                edges.insert((w[0].min(w[1]), w[0].max(w[1])));
            }
        }
    }

    // Planar graph.
    let mut adj: HashMap<usize, Vec<usize>> = HashMap::new();
    for &(a, b) in &edges {
        adj.entry(a).or_default().push(b);
        adj.entry(b).or_default().push(a);
    }
    for (v, ns) in adj.iter_mut() {
        let p = pos[v];
        ns.sort_by(|x, y| {
            let (dx, dy) = (pos[x] - p, pos[y] - p);
            dx.y.atan2(dx.x).total_cmp(&dy.y.atan2(dy.x))
        });
    }
    // A bridge (an edge on no cycle, such as a cut joining the boundary to an inner loop)
    // is walked both ways by one traced cycle. It bounds no region, so drop it and retrace.
    let cycles = loop {
        prune_dangling(&mut adj);
        let cycles = trace(&adj)
            .ok_or_else(|| failed(format!("could not trace the cells of {:?}", face.orig)))?;
        let mut bridges = Vec::new();
        for c in &cycles {
            let hs: HashSet<(usize, usize)> =
                (0..c.len()).map(|k| (c[k], c[(k + 1) % c.len()])).collect();
            bridges.extend(
                hs.iter()
                    .filter(|(u, v)| u < v && hs.contains(&(*v, *u)))
                    .copied(),
            );
        }
        if bridges.is_empty() {
            break cycles;
        }
        for (u, v) in bridges {
            for (x, y) in [(u, v), (v, u)] {
                if let Some(l) = adj.get_mut(&x) {
                    l.retain(|&n| n != y);
                }
            }
        }
    };

    // Connected components, to assign holes only to cells of other components.
    let mut comp: HashMap<usize, usize> = HashMap::new();
    let mut n_comp = 0;
    let mut vs: Vec<usize> = adj.keys().copied().collect();
    vs.sort_unstable();
    for v in vs {
        if comp.contains_key(&v) {
            continue;
        }
        let mut stack = vec![v];
        comp.insert(v, n_comp);
        while let Some(x) = stack.pop() {
            for &n in &adj[&x] {
                if comp.insert(n, n_comp).is_none() {
                    stack.push(n);
                }
            }
        }
        n_comp += 1;
    }

    let poly = |c: &[usize]| -> Vec<Point2> { c.iter().map(|i| pos[i]).collect() };
    let mut outers: Vec<(Vec<usize>, Vec<Point2>, f64)> = Vec::new();
    let mut holes: Vec<(Vec<usize>, Vec<Point2>)> = Vec::new();
    for c in cycles {
        let p = poly(&c);
        let a = area2(&p);
        if a > 0.0 {
            outers.push((c, p, a));
        } else if a < 0.0 {
            holes.push((c, p));
        }
    }
    let mut cell_holes: Vec<Vec<usize>> = vec![Vec::new(); outers.len()];
    for (h, (hc, hp)) in holes.iter().enumerate() {
        let hcomp = comp[&hc[0]];
        let best = outers
            .iter()
            .enumerate()
            .filter(|(_, (oc, op, _))| {
                comp[&oc[0]] != hcomp && point_in_loops(&hp[0], std::slice::from_ref(op))
            })
            .min_by(|x, y| x.1.2.total_cmp(&y.1.2))
            .map(|(k, _)| k);
        if let Some(k) = best {
            cell_holes[k].push(h);
        }
    }

    let face_loops = face.loops2d(pool);
    let mut out = Vec::new();
    for ((oc, op, _), hs) in outers.into_iter().zip(cell_holes) {
        let mut loops2d = vec![op];
        let mut loops = vec![oc];
        for h in hs {
            loops2d.push(holes[h].1.clone());
            loops.push(holes[h].0.clone());
        }
        let Some(q) = interior_point(&loops2d) else {
            continue;
        };
        if point_in_loops(&q, &face_loops) {
            out.push(Cell {
                loops,
                point: face.to3d(&q),
            });
        }
    }
    Ok(out)
}

/// Remove vertices with fewer than two neighbours until none are left.
fn prune_dangling(adj: &mut HashMap<usize, Vec<usize>>) {
    loop {
        let dangling: Vec<usize> = adj
            .iter()
            .filter(|(_, n)| n.len() < 2)
            .map(|(&v, _)| v)
            .collect();
        if dangling.is_empty() {
            return;
        }
        for v in dangling {
            if let Some(ns) = adj.remove(&v) {
                for n in ns {
                    if let Some(l) = adj.get_mut(&n) {
                        l.retain(|&x| x != v);
                    }
                }
            }
        }
    }
}

/// Trace every cycle of a planar graph whose neighbour lists are sorted by angle, with
/// the region on the left: from `u → v`, continue along the first edge clockwise from
/// `v → u`. `None` if the walk does not close (inconsistent geometry).
fn trace(adj: &HashMap<usize, Vec<usize>>) -> Option<Vec<Vec<usize>>> {
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut cycles = Vec::new();
    let half_edges = adj.values().map(Vec::len).sum::<usize>();
    let mut starts: Vec<(usize, usize)> = adj
        .iter()
        .flat_map(|(&u, ns)| ns.iter().map(move |&v| (u, v)))
        .collect();
    starts.sort_unstable();
    for start in starts {
        if seen.contains(&start) {
            continue;
        }
        let mut cycle = Vec::new();
        let mut cur = start;
        loop {
            if !seen.insert(cur) || cycle.len() > half_edges {
                return None;
            }
            cycle.push(cur.0);
            let (u, v) = cur;
            let ns = adj.get(&v)?;
            let k = ns.iter().position(|&x| x == u)?;
            cur = (v, ns[(k + ns.len() - 1) % ns.len()]);
            if cur == start {
                break;
            }
        }
        cycles.push(cycle);
    }
    Some(cycles)
}

/// Whether `p` lies on segment `ab` within `tol`, away from its end points.
fn on_segment(p: &Point2, a: &Point2, b: &Point2, tol: f64) -> bool {
    let ab = b - a;
    let l2 = ab.norm_squared();
    if l2 <= tol * tol || (p - a).norm() <= tol || (p - b).norm() <= tol {
        return false;
    }
    let t = (p - a).dot(&ab) / l2;
    t > 0.0 && t < 1.0 && (a + ab * t - p).norm() <= tol
}

/// A point strictly inside a polygon with holes: the middle of the widest span of a
/// horizontal line placed halfway across the largest gap between vertex heights.
pub(crate) fn interior_point(loops: &[Vec<Point2>]) -> Option<Point2> {
    let mut ys: Vec<f64> = loops.iter().flatten().map(|p| p.y).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup();
    let (y0, y1) = ys
        .windows(2)
        .map(|w| (w[0], w[1]))
        .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))?;
    let y = 0.5 * (y0 + y1);
    let mut xs = Vec::new();
    for lp in loops {
        for k in 0..lp.len() {
            let (a, b) = (lp[k], lp[(k + 1) % lp.len()]);
            if (a.y > y) != (b.y > y) {
                xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
            }
        }
    }
    xs.sort_by(f64::total_cmp);
    xs.chunks_exact(2)
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
        .filter(|c| c[1] > c[0])
        .map(|c| Point2::new(0.5 * (c[0] + c[1]), y))
}

#[cfg(test)]
mod tests {
    use c360_core_math::Vector3;

    use super::*;

    fn square_face(pool: &mut Pool) -> PFace {
        let ids = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)]
            .map(|(x, y)| pool.add(Point3::new(x, y, 0.0)));
        PFace::new(
            Vec::new(),
            Vector3::z(),
            pool.pts[ids[0]],
            vec![ids.to_vec()],
            pool,
        )
    }

    fn area(face: &PFace, cell: &Cell, pool: &Pool) -> f64 {
        cell.loops
            .iter()
            .map(|l| {
                area2(
                    &l.iter()
                        .map(|&i| face.to2d(&pool.pts[i]))
                        .collect::<Vec<_>>(),
                ) / 2.0
            })
            .sum()
    }

    #[test]
    fn crossing_cuts_make_four_cells() {
        let mut pool = Pool::new(1e-9);
        let face = square_face(&mut pool);
        let p = |pool: &mut Pool, x, y| pool.add(Point3::new(x, y, 0.0));
        let cuts = [
            (p(&mut pool, 2.0, 0.0), p(&mut pool, 2.0, 4.0)),
            (p(&mut pool, 0.0, 1.0), p(&mut pool, 4.0, 1.0)),
        ];
        let cells = cells(&face, &cuts, &mut pool, 1e-9).unwrap();
        let mut areas: Vec<f64> = cells.iter().map(|c| area(&face, c, &pool)).collect();
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas, vec![2.0, 2.0, 6.0, 6.0]);
    }

    #[test]
    fn bridged_inner_loop_becomes_a_hole() {
        let mut pool = Pool::new(1e-9);
        let face = square_face(&mut pool);
        let q = [(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)]
            .map(|(x, y)| pool.add(Point3::new(x, y, 0.0)));
        let left = pool.add(Point3::new(0.0, 2.0, 0.0));
        let mid = pool.add(Point3::new(1.0, 2.0, 0.0));
        let mut cuts: Vec<(usize, usize)> = (0..4).map(|k| (q[k], q[(k + 1) % 4])).collect();
        // A bridge from the boundary to the inner square.
        cuts.push((left, mid));
        let cells = cells(&face, &cuts, &mut pool, 1e-9).unwrap();
        assert_eq!(cells.len(), 2);
        let ring = cells
            .iter()
            .find(|c| c.loops.len() == 2)
            .expect("a cell with a hole");
        assert!((area(&face, ring, &pool) - 12.0).abs() < 1e-12);
        let inner = cells.iter().find(|c| c.loops.len() == 1).unwrap();
        assert!((area(&face, inner, &pool) - 4.0).abs() < 1e-12);
    }

    #[test]
    fn interior_point_avoids_holes() {
        let outer = vec![
            Point2::new(0.0, 0.0),
            Point2::new(4.0, 0.0),
            Point2::new(4.0, 4.0),
            Point2::new(0.0, 4.0),
        ];
        let hole = vec![
            Point2::new(1.0, 1.0),
            Point2::new(1.0, 3.0),
            Point2::new(3.0, 3.0),
            Point2::new(3.0, 1.0),
        ];
        let loops = [outer, hole];
        let p = interior_point(&loops).unwrap();
        assert!(point_in_loops(&p, &loops));
    }
}
