//! Splitting a face along curves: the edges on it form a graph embedded in the surface;
//! its cycles (traced with the face on their left) are grouped into regions.
//!
//! The rotation order at each node comes from the edges' model-space tangents projected
//! into the surface's tangent plane, so it needs no parameterisation and works across
//! seams and at poles. Parameter space is used only afterwards, to measure the cycles
//! (orientation, nesting) and to pick a point inside each region.

use std::collections::HashMap;
use std::f64::consts::TAU;

use c360_core_math::{Point2, Point3, Vector3};
use c360_topology::geom::FaceSurface;

use super::face::{area2, is_singular, near_copy, outward_normal, periods, point_in_polys};
use super::{He, Piece};
use crate::KernelError;
use crate::boolean::Pool;

/// A connected region of a face: its boundary cycles (outer first) and a point inside.
#[derive(Debug, Clone)]
pub(crate) struct Region {
    pub cycles: Vec<Vec<He>>,
    pub point: Point3,
}

fn failed(reason: impl Into<String>, at: Option<Point3>) -> KernelError {
    KernelError::Failed {
        op: "boolean",
        stage: "split",
        reason: reason.into(),
        at,
    }
}

/// The surface a set of half-edges lies on, with the face's outward orientation and the
/// parameter-space reference point used to pick among periodic copies.
pub(crate) struct Sheet<'a> {
    pub surface: &'a FaceSurface,
    pub same_sense: bool,
    pub center: Point2,
}

struct Tangents<'a> {
    sheet: &'a Sheet<'a>,
    pieces: &'a [Piece],
    pool: &'a Pool,
    tol: f64,
    cache: HashMap<He, (f64, f64)>,
}

impl Tangents<'_> {
    /// A frame `(e1, e2)` of the tangent plane at `p`, `e1 × e2` along the outward normal.
    fn frame(&self, p: &Point3) -> (Vector3, Vector3) {
        let n = outward_normal(self.sheet.surface, self.sheet.same_sense, p, self.tol);
        let t = if n.x.abs() < 0.6 {
            Vector3::x()
        } else {
            Vector3::y()
        };
        let e1 = (t - n * n.dot(&t)).normalize();
        (e1, n.cross(&e1))
    }

    /// The angle of `h`'s initial direction at its start node, and of the chord to a
    /// point a little way along it (to order curves that leave tangentially).
    fn angle(&mut self, h: He) -> (f64, f64) {
        if let Some(a) = self.cache.get(&h) {
            return *a;
        }
        let pc = &self.pieces[h.0];
        let node = self.pool.pts[pc.start(h.1)];
        let (e1, e2) = self.frame(&node);
        let d = pc.start_direction(h.1);
        let near = pc.point_along(h.1, 1e-3) - node;
        let ang = |v: Vector3| v.dot(&e2).atan2(v.dot(&e1));
        let a = (ang(d), ang(near));
        self.cache.insert(h, a);
        a
    }

    /// Clockwise angle from the direction of `r` to that of `o` (both leaving the same
    /// node), in `(0, 2π]`; `o == r` is a full turn.
    fn clockwise(&mut self, r: He, o: He) -> f64 {
        if r == o {
            return TAU;
        }
        let (ra, rb) = self.angle(r);
        let (oa, ob) = self.angle(o);
        let d = (ra - oa).rem_euclid(TAU);
        if d > 1e-7 && d < TAU - 1e-7 {
            return d;
        }
        let d2 = (rb - ob).rem_euclid(TAU);
        if d2 > 1e-10 && d2 < TAU - 1e-10 {
            d2
        } else {
            TAU
        }
    }
}

fn twin(h: He) -> He {
    (h.0, !h.1)
}

/// Trace the cycles formed by `half_edges` and group them into regions.
pub(crate) fn regions(
    sheet: &Sheet<'_>,
    half_edges: &[He],
    pieces: &[Piece],
    pool: &Pool,
    tol: f64,
) -> Result<Vec<Region>, KernelError> {
    let mut tangents = Tangents {
        sheet,
        pieces,
        pool,
        tol,
        cache: HashMap::new(),
    };
    let mut outgoing: HashMap<usize, Vec<He>> = HashMap::new();
    for &h in half_edges {
        outgoing.entry(pieces[h.0].start(h.1)).or_default().push(h);
    }
    let mut used: HashMap<He, bool> = half_edges.iter().map(|&h| (h, false)).collect();
    let mut cycles: Vec<Vec<He>> = Vec::new();
    // The turn taken at each node of each cycle, for walking through singular points.
    let mut turns: Vec<Vec<f64>> = Vec::new();
    for &h0 in half_edges {
        if used[&h0] {
            continue;
        }
        let mut cycle = vec![h0];
        let mut turn = Vec::new();
        used.insert(h0, true);
        let mut cur = h0;
        loop {
            let node = pieces[cur.0].end(cur.1);
            let r = twin(cur);
            let cands = outgoing.get(&node).ok_or_else(|| {
                failed(
                    "a curve on a face ends without continuing",
                    Some(pool.pts[node]),
                )
            })?;
            let mut best: Option<(f64, He)> = None;
            for &o in cands {
                let a = tangents.clockwise(r, o);
                if best.is_none_or(|(b, _)| a < b) {
                    best = Some((a, o));
                }
            }
            let (a, next) = best.expect("non-empty candidate list");
            turn.push(a);
            if next == h0 {
                break;
            }
            if used[&next] {
                return Err(failed(
                    "face splitting found inconsistent edge orientations",
                    Some(pool.pts[node]),
                ));
            }
            used.insert(next, true);
            cycle.push(next);
            cur = next;
            if cycle.len() > half_edges.len() {
                return Err(failed(
                    "face splitting did not close a cycle",
                    Some(pool.pts[node]),
                ));
            }
        }
        cycles.push(cycle);
        turns.push(turn);
    }

    // Measure cycles in parameter space.
    let mut uvs = Vec::with_capacity(cycles.len());
    for (c, t) in cycles.iter().zip(&turns) {
        uvs.push(cycle_uv(sheet, c, t, pieces, pool, tol)?);
    }
    let sign = if sheet.same_sense { 1.0 } else { -1.0 };
    let areas: Vec<f64> = uvs.iter().map(|p| sign * area2(p)).collect();
    let outers: Vec<usize> = (0..cycles.len()).filter(|&i| areas[i] > 0.0).collect();
    let mut groups: Vec<Vec<usize>> = outers.iter().map(|&i| vec![i]).collect();
    for i in 0..cycles.len() {
        if areas[i] > 0.0 {
            continue;
        }
        if areas[i] == 0.0 && uvs[i].len() < 3 {
            continue;
        }
        // Probe just to the region's side of the hole's longest segment: inside the
        // region the hole bounds, and away from points where it may touch other cycles.
        let probe = side_probe(&uvs[i], sheet.same_sense);
        let host = outers
            .iter()
            .enumerate()
            .filter(|(_, o)| point_in_polys(&probe, std::slice::from_ref(&uvs[**o])))
            .min_by(|a, b| areas[*a.1].total_cmp(&areas[*b.1]))
            .map(|(k, _)| k);
        match host {
            Some(k) => groups[k].push(i),
            None => {
                return Err(failed(
                    "a boundary cycle on a face is not inside any region",
                    Some(pool.pts[pieces[cycles[i][0].0].start(cycles[i][0].1)]),
                ));
            }
        }
    }
    let (su, sv) = sheet.surface.uv_scale();
    let mut out = Vec::with_capacity(groups.len());
    for g in groups {
        let loops: Vec<Vec<Point2>> = g
            .iter()
            .map(|&i| {
                uvs[i]
                    .iter()
                    .map(|q| Point2::new(q.x * su, q.y * sv))
                    .collect()
            })
            .collect();
        let inner = interior_point(&loops).ok_or_else(|| {
            failed(
                "could not find a point inside a face region",
                Some(pool.pts[pieces[cycles[g[0]][0].0].start(cycles[g[0]][0].1)]),
            )
        })?;
        let uv = Point2::new(inner.x / su, inner.y / sv);
        out.push(Region {
            cycles: g.iter().map(|&i| cycles[i].clone()).collect(),
            point: sheet.surface.point_at(uv),
        });
    }
    Ok(out)
}

/// A point just to the face's side (left in parameter space for a face with
/// `same_sense`, right otherwise) of the midpoint of the longest segment of `poly`.
fn side_probe(poly: &[Point2], same_sense: bool) -> Point2 {
    let n = poly.len();
    let k = (0..n)
        .max_by(|&x, &y| {
            let l = |i: usize| (poly[(i + 1) % n] - poly[i]).norm();
            l(x).total_cmp(&l(y))
        })
        .unwrap_or(0);
    let (a, b) = (poly[k], poly[(k + 1) % n]);
    let d = b - a;
    let len = d.norm();
    if len == 0.0 {
        return a;
    }
    let left = c360_core_math::Vector2::new(-d.y, d.x) / len;
    let sign = if same_sense { 1.0 } else { -1.0 };
    Point2::from((a.coords + b.coords) / 2.0) + left * (sign * 1e-6 * len)
}

/// A point well inside the polygon-with-holes `loops`: the incentre of the triangle of
/// its constrained triangulation with the largest inscribed circle.
fn interior_point(loops: &[Vec<Point2>]) -> Option<Point2> {
    let tris = crate::boolean::triangulate(loops);
    let mut best: Option<(f64, Point2)> = None;
    for [a, b, c] in tris {
        let (la, lb, lc) = ((b - c).norm(), (c - a).norm(), (a - b).norm());
        let per = la + lb + lc;
        if per <= 0.0 {
            continue;
        }
        let area = ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() / 2.0;
        let r = 2.0 * area / per;
        let inc = Point2::from((a.coords * la + b.coords * lb + c.coords * lc) / per);
        if best.is_none_or(|(br, _)| r > br) {
            best = Some((r, inc));
        }
    }
    best.map(|b| b.1)
}

/// How `u` grows around a singular point of the surface, seen from the outward side:
/// `+1` if counter-clockwise.
fn singular_sense(sheet: &Sheet<'_>, node: &Point3, tol: f64) -> f64 {
    let s = sheet.surface;
    let v = s.param_of(node).y;
    let side = if sheet.center.y >= v { 1.0 } else { -1.0 };
    let eps = 1e-3;
    let n = outward_normal(s, sheet.same_sense, node, tol);
    let d = |u: f64| {
        let q = s.point_at(Point2::new(u, v + side * eps)) - node;
        q - n * n.dot(&q)
    };
    let (a, b) = (d(0.0), d(0.1));
    if n.dot(&a.cross(&b)) >= 0.0 {
        1.0
    } else {
        -1.0
    }
}

/// The clockwise turn at the end of each half-edge of `cycle` into the next one.
pub(crate) fn cycle_turns(
    sheet: &Sheet<'_>,
    cycle: &[He],
    pieces: &[Piece],
    pool: &Pool,
    tol: f64,
) -> Vec<f64> {
    let mut tangents = Tangents {
        sheet,
        pieces,
        pool,
        tol,
        cache: HashMap::new(),
    };
    let n = cycle.len();
    (0..n)
        .map(|k| tangents.clockwise(twin(cycle[k]), cycle[(k + 1) % n]))
        .collect()
}

/// A cycle's half-edges in parameter space: for each, its samples as `(edge parameter,
/// (u, v))` in the order of travel, both ends included. Parameters are continuous across
/// seams; at singular points (a pole, an apex) the path runs along the singular line by
/// the turn the cycle takes there. The whole cycle is shifted by whole periods to sit
/// nearest the sheet's reference point. Fails if the cycle wraps around a periodic
/// direction (it would need a seam edge).
///
/// `turns[k]` is the clockwise turn from half-edge `k` into half-edge `k + 1` (cyclic).
pub(crate) fn cycle_params(
    sheet: &Sheet<'_>,
    cycle: &[He],
    turns: &[f64],
    pieces: &[Piece],
    pool: &Pool,
    tol: f64,
) -> Result<Vec<Vec<(f64, Point2)>>, KernelError> {
    let s = sheet.surface;
    let n = cycle.len();
    let node_of = |k: usize| pool.pts[pieces[cycle[k % n].0].start(cycle[k % n].1)];
    // Start at a regular node when there is one.
    let first = (0..n)
        .find(|&k| !is_singular(s, &node_of(k), tol))
        .unwrap_or(0);
    let mut out: Vec<Vec<(f64, Point2)>> = vec![Vec::new(); n];
    let mut last: Option<Point2> = None;
    for step in 0..n {
        let k = (first + step) % n;
        let h = cycle[k];
        let pc = &pieces[h.0];
        let mut ts = pc.params();
        let mut pts = pc.sample(true);
        if !h.1 {
            ts.reverse();
            pts.reverse();
        }
        let start_p = node_of(k);
        let singular_start = is_singular(s, &start_p, tol);
        let start_uv = match (singular_start, last) {
            (true, Some(p)) => {
                let turn = turns[(k + n - 1) % n];
                Some(Point2::new(
                    p.x - singular_sense(sheet, &start_p, tol) * turn,
                    p.y,
                ))
            }
            (false, Some(p)) => Some(p),
            (_, None) => None,
        };
        let mut uv: Vec<Point2> = Vec::with_capacity(pts.len());
        for (i, q) in pts.iter().enumerate() {
            let w = match (i, start_uv) {
                (0, Some(st)) if singular_start => st,
                _ => {
                    let raw = s.param_of(q);
                    match uv.last().copied().or(start_uv) {
                        Some(r) => near_copy(raw, r, s),
                        None => raw,
                    }
                }
            };
            uv.push(w);
        }
        // Singular samples take u from their neighbour on this half-edge (the limit along
        // the curve), except a start already placed by the turn.
        let m = uv.len();
        for i in 0..m {
            if (i == 0 && singular_start && start_uv.is_some()) || !is_singular(s, &pts[i], tol) {
                continue;
            }
            let j = if i + 1 < m && !is_singular(s, &pts[i + 1], tol) {
                i + 1
            } else if i > 0 {
                i - 1
            } else {
                continue;
            };
            uv[i].x = uv[j].x;
        }
        last = uv.last().copied();
        out[k] = ts.into_iter().zip(uv).collect();
    }
    // Close at the first node.
    let end = last.ok_or_else(|| failed("empty cycle", None))?;
    let start_p = node_of(first);
    let close = if is_singular(s, &start_p, tol) {
        let turn = turns[(first + n - 1) % n];
        Point2::new(end.x - singular_sense(sheet, &start_p, tol) * turn, end.y)
    } else {
        end
    };
    let begin = out[first][0].1;
    if (close - begin).norm() > 1e-6 * (1.0 + begin.coords.norm()) {
        let (pu, pv) = periods(s);
        let wrapped = pu.is_some_and(|p| ((close.x - begin.x).abs() - p).abs() < 1e-3)
            || pv.is_some_and(|p| ((close.y - begin.y).abs() - p).abs() < 1e-3);
        return Err(failed(
            if wrapped {
                "a boundary cycle wraps around a periodic surface without a seam"
            } else {
                "a boundary cycle does not close in parameter space"
            },
            Some(start_p),
        ));
    }
    // Shift to sit nearest the reference point.
    let all: Vec<Point2> = out.iter().flatten().map(|x| x.1).collect();
    let sum = all
        .iter()
        .fold(c360_core_math::Vector2::zeros(), |a, q| a + q.coords);
    let mean = Point2::from(sum / all.len() as f64);
    let d = near_copy(mean, sheet.center, s) - mean;
    for he in &mut out {
        for x in he.iter_mut() {
            x.1 += d;
        }
    }
    Ok(out)
}

/// A cycle as a closed parameter-space polygon (see [`cycle_params`]).
pub(crate) fn cycle_uv(
    sheet: &Sheet<'_>,
    cycle: &[He],
    turns: &[f64],
    pieces: &[Piece],
    pool: &Pool,
    tol: f64,
) -> Result<Vec<Point2>, KernelError> {
    let per = cycle_params(sheet, cycle, turns, pieces, pool, tol)?;
    let mut poly: Vec<Point2> = Vec::new();
    for he in per {
        for (_, q) in he {
            if poly.last().is_none_or(|l| (l - q).norm() > 1e-12) {
                poly.push(q);
            }
        }
    }
    if poly.len() > 1 && (poly[0] - poly[poly.len() - 1]).norm() <= 1e-12 {
        poly.pop();
    }
    Ok(poly)
}
