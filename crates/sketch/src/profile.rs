//! Profile extraction: the closed regions bounded by a sketch's curves, which extrude,
//! revolve and the other profile features consume.
//!
//! Every non-construction curve is split wherever it meets another curve, and the pieces
//! form a planar graph. Dangling pieces and bridges are pruned, faces are traced by taking
//! the clockwise-next edge at every vertex, and each bounded face becomes a [`Profile`] whose
//! holes are the outer boundaries of separate geometry lying directly inside it. The crate
//! README describes the algorithm and its limits.

use c360_core_math::{Point2, Vector2};

use crate::entity::{EntityId, EntityKind};
use crate::sketch::Sketch;
use crate::spline;

const TAU: f64 = std::f64::consts::TAU;
/// Largest parameter step (radians) of one polyline segment on a circle, arc or ellipse.
const MAX_STEP: f64 = std::f64::consts::PI / 90.0;
/// Polyline segments per spline span.
const SPLINE_STEPS: f64 = 64.0;

/// A piece of a sketch curve on a profile boundary, running from parameter `start` to `end`
/// in the curve's own parameterisation (see [`Sketch::curve_point`]). `end < start` means
/// the loop runs against the curve's direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProfileCurve {
    /// The curve entity.
    pub entity: EntityId,
    /// Parameter where the piece starts.
    pub start: f64,
    /// Parameter where the piece ends.
    pub end: f64,
}

/// A closed boundary made of curve pieces, end to end.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileLoop {
    /// The pieces in loop order.
    pub curves: Vec<ProfileCurve>,
    /// A polyline through the pieces (closed implicitly; the first point is not repeated),
    /// fine enough for display, picking and containment tests.
    pub polyline: Vec<Point2>,
}

impl ProfileLoop {
    /// Signed area of the polyline: positive when the loop runs counter-clockwise.
    pub fn signed_area(&self) -> f64 {
        signed_area(&self.polyline)
    }

    /// Whether `p` lies inside the loop (even–odd rule on the polyline).
    pub fn contains(&self, p: Point2) -> bool {
        contains(&self.polyline, p)
    }
}

/// A closed region of the sketch: the inside of `outer` minus the inside of each hole.
///
/// The outer loop runs counter-clockwise and holes run clockwise, so the region is always
/// on the left of its boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// The outer boundary.
    pub outer: ProfileLoop,
    /// Boundaries of the islands cut out of the region.
    pub holes: Vec<ProfileLoop>,
}

impl Profile {
    /// Area of the region (from the polylines).
    pub fn area(&self) -> f64 {
        self.outer.signed_area() + self.holes.iter().map(ProfileLoop::signed_area).sum::<f64>()
    }

    /// Whether `p` lies inside the region.
    pub fn contains(&self, p: Point2) -> bool {
        self.outer.contains(p) && !self.holes.iter().any(|h| h.contains(p))
    }
}

impl Sketch {
    /// The point at parameter `t` on a curve entity, or `None` for points and missing or
    /// broken entities.
    ///
    /// Parameterisations: a line runs from its start (`0`) to its end (`1`); circles and arcs
    /// use the polar angle around the centre in radians (an arc from the start point's angle
    /// to that plus its counter-clockwise sweep); an ellipse uses the eccentric angle from its
    /// major axis; a spline runs over `[0, 1]`. Circles and ellipses are periodic, so profile
    /// pieces on them may extend past `2π`.
    pub fn curve_point(&self, id: EntityId, t: f64) -> Option<Point2> {
        Geom::of(self, id).map(|g| g.point(t))
    }

    /// The parameter range of a curve entity (see [`curve_point`](Self::curve_point)).
    pub fn curve_domain(&self, id: EntityId) -> Option<(f64, f64)> {
        Geom::of(self, id).map(|g| g.domain())
    }

    /// The closed regions bounded by the sketch's non-construction curves.
    ///
    /// Curves are split where they cross or touch, so overlapping shapes give one profile
    /// per region (two overlapping circles give three), and geometry nested inside a region
    /// becomes a hole of it as well as profiles of its own. Open chains and dangling ends
    /// are ignored.
    pub fn profiles(&self) -> Vec<Profile> {
        let curves: Vec<(EntityId, Geom)> = self
            .entities()
            .filter(|(_, e)| !e.construction && e.kind.is_curve())
            .filter_map(|(id, _)| Some((id, Geom::of(self, id)?)))
            .collect();
        Graph::build(&curves).profiles()
    }
}

/// Exact geometry of a curve entity.
#[derive(Debug, Clone)]
enum Geom {
    Line {
        a: Point2,
        b: Point2,
    },
    /// A circle (`closed`) or an arc over `[t0, t1]`.
    Round {
        c: Point2,
        r: f64,
        t0: f64,
        t1: f64,
        closed: bool,
    },
    Ellipse {
        c: Point2,
        a: f64,
        b: f64,
        rot: f64,
    },
    Spline {
        degree: u32,
        ctrl: Vec<[f64; 2]>,
    },
}

impl Geom {
    fn of(sketch: &Sketch, id: EntityId) -> Option<Geom> {
        let pt = |p: EntityId| sketch.point(p);
        Some(match &sketch.entity(id)?.kind {
            EntityKind::Point { .. } => return None,
            &EntityKind::Line { start, end } => Geom::Line {
                a: pt(start)?,
                b: pt(end)?,
            },
            &EntityKind::Circle { center, radius } => Geom::Round {
                c: pt(center)?,
                r: radius,
                t0: 0.0,
                t1: TAU,
                closed: true,
            },
            &EntityKind::Arc { center, start, end } => {
                let (c, s, e) = (pt(center)?, pt(start)?, pt(end)?);
                let t0 = (s.y - c.y).atan2(s.x - c.x);
                let sweep = ((e.y - c.y).atan2(e.x - c.x) - t0).rem_euclid(TAU);
                Geom::Round {
                    c,
                    r: (s - c).norm(),
                    t0,
                    t1: t0 + if sweep > 0.0 { sweep } else { TAU },
                    closed: false,
                }
            }
            &EntityKind::Ellipse {
                center,
                major_radius,
                minor_radius,
                rotation,
            } => Geom::Ellipse {
                c: pt(center)?,
                a: major_radius,
                b: minor_radius,
                rot: rotation,
            },
            EntityKind::Spline {
                control_points,
                degree,
            } => {
                let ctrl = control_points
                    .iter()
                    .map(|&p| pt(p).map(|p| [p.x, p.y]))
                    .collect::<Option<Vec<_>>>()?;
                if ctrl.len() < 2 {
                    return None;
                }
                Geom::Spline {
                    degree: *degree,
                    ctrl,
                }
            }
        })
    }

    fn domain(&self) -> (f64, f64) {
        match *self {
            Geom::Round { t0, t1, .. } => (t0, t1),
            Geom::Ellipse { .. } => (0.0, TAU),
            Geom::Line { .. } | Geom::Spline { .. } => (0.0, 1.0),
        }
    }

    fn closed(&self) -> bool {
        matches!(
            self,
            Geom::Round { closed: true, .. } | Geom::Ellipse { .. }
        )
    }

    /// Point and first derivative at `t`.
    fn eval(&self, t: f64) -> (Point2, [f64; 2]) {
        match self {
            Geom::Line { a, b } => (a + (b - a) * t, [b.x - a.x, b.y - a.y]),
            Geom::Round { c, r, .. } => {
                let (s, co) = t.sin_cos();
                (Point2::new(c.x + r * co, c.y + r * s), [-r * s, r * co])
            }
            Geom::Ellipse { c, a, b, rot } => {
                let (s, co) = t.sin_cos();
                let (rs, rc) = rot.sin_cos();
                let (x, y) = (a * co, b * s);
                let (dx, dy) = (-a * s, b * co);
                (
                    Point2::new(c.x + rc * x - rs * y, c.y + rs * x + rc * y),
                    [rc * dx - rs * dy, rs * dx + rc * dy],
                )
            }
            Geom::Spline { degree, ctrl } => {
                let [p, d, _] = spline::eval2(*degree, ctrl, t.clamp(0.0, 1.0));
                (Point2::new(p[0], p[1]), d)
            }
        }
    }

    fn point(&self, t: f64) -> Point2 {
        self.eval(t).0
    }

    /// End points of an open curve: the defining points, not the evaluated ends, so pieces
    /// that share a point entity meet exactly.
    fn ends(&self) -> Option<(Point2, Point2)> {
        match self {
            Geom::Line { a, b } => Some((*a, *b)),
            Geom::Round {
                closed: false,
                t0,
                t1,
                ..
            } => Some((self.point(*t0), self.point(*t1))),
            Geom::Spline { ctrl, .. } => {
                let (f, l) = (ctrl[0], ctrl[ctrl.len() - 1]);
                Some((Point2::new(f[0], f[1]), Point2::new(l[0], l[1])))
            }
            _ => None,
        }
    }

    /// Bring a parameter into the domain: wrap on closed curves, clamp on open ones.
    fn normalize(&self, t: f64) -> f64 {
        let (t0, t1) = self.domain();
        if self.closed() {
            t0 + (t - t0).rem_euclid(TAU)
        } else {
            t.clamp(t0, t1)
        }
    }

    /// The parameter of the point at polar angle `theta` on a circle or arc, if the arc
    /// covers it (within `angle_tol`).
    fn round_param(&self, theta: f64, angle_tol: f64) -> Option<f64> {
        let Geom::Round { t0, t1, closed, .. } = *self else {
            unreachable!("round_param on a non-round curve")
        };
        let t = t0 + (theta - t0).rem_euclid(TAU);
        if closed || t <= t1 + angle_tol {
            Some(t.min(t1))
        } else if t >= t0 + TAU - angle_tol {
            Some(t0)
        } else {
            None
        }
    }

    /// Polyline segments for the parameter range `[a, b]`.
    fn steps(&self, a: f64, b: f64) -> usize {
        let span = (b - a).abs();
        let n = match self {
            Geom::Line { .. } => 1.0,
            Geom::Round { .. } | Geom::Ellipse { .. } => (span / MAX_STEP).ceil(),
            Geom::Spline { degree, ctrl } => {
                let spans = (ctrl.len() - spline::effective_degree(ctrl.len(), *degree)) as f64;
                (span * spans * SPLINE_STEPS).ceil()
            }
        };
        (n as usize).max(1)
    }

    /// Parameters and points of a polyline over `[a, b]`.
    fn sample(&self, a: f64, b: f64) -> Vec<(f64, Point2)> {
        let n = self.steps(a, b);
        (0..=n)
            .map(|i| {
                let t = a + (b - a) * i as f64 / n as f64;
                (t, self.point(t))
            })
            .collect()
    }

    /// The parameter of the point on the curve closest to `p`, starting from `seed`.
    fn project(&self, p: Point2, seed: f64) -> f64 {
        match *self {
            Geom::Line { a, b } => {
                let d = b - a;
                let dd = d.norm_squared();
                if dd == 0.0 {
                    0.0
                } else {
                    ((p - a).dot(&d) / dd).clamp(0.0, 1.0)
                }
            }
            Geom::Round { c, t0, t1, .. } => {
                let theta = (p.y - c.y).atan2(p.x - c.x);
                self.round_param(theta, 0.0).unwrap_or_else(|| {
                    // Outside the arc: the nearer end.
                    if (self.point(t0) - p).norm() <= (self.point(t1) - p).norm() {
                        t0
                    } else {
                        t1
                    }
                })
            }
            Geom::Ellipse { .. } | Geom::Spline { .. } => {
                let mut t = seed;
                for _ in 0..50 {
                    let (q, d) = self.eval(t);
                    let dd = d[0] * d[0] + d[1] * d[1];
                    if dd == 0.0 {
                        break;
                    }
                    let step = ((q.x - p.x) * d[0] + (q.y - p.y) * d[1]) / dd;
                    t = self.normalize(t - step);
                    if step.abs() < 1e-15 {
                        break;
                    }
                }
                t
            }
        }
    }
}

/// Where a curve is cut: parameter and position.
#[derive(Debug, Clone, Copy)]
struct Split {
    curve: usize,
    t: f64,
    pos: Point2,
}

/// A piece of a curve between two vertices.
#[derive(Debug, Clone)]
struct Edge {
    curve: usize,
    t0: f64,
    t1: f64,
    v0: usize,
    v1: usize,
    polyline: Vec<Point2>,
}

/// The planar graph of curve pieces.
struct Graph<'a> {
    curves: &'a [(EntityId, Geom)],
    vertices: Vec<Point2>,
    edges: Vec<Edge>,
    tol: f64,
    extent: f64,
}

impl<'a> Graph<'a> {
    fn build(curves: &'a [(EntityId, Geom)]) -> Self {
        let fine: Vec<Vec<(f64, Point2)>> = curves
            .iter()
            .map(|(_, g)| {
                let (a, b) = g.domain();
                g.sample(a, b)
            })
            .collect();
        let boxes: Vec<[f64; 4]> = fine.iter().map(|f| bbox(f.iter().map(|s| &s.1))).collect();
        let all = boxes.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            },
        );
        let extent = if curves.is_empty() {
            1.0
        } else {
            (all[2] - all[0]).hypot(all[3] - all[1]).max(1.0)
        };
        let tol = 1e-8 * extent;
        // Polylines cut corners by up to their sagitta; widen boxes to cover the curve.
        let boxes: Vec<[f64; 4]> = boxes
            .iter()
            .map(|b| {
                let m = 1e-3 * (b[2] - b[0]).hypot(b[3] - b[1]) + 2.0 * tol;
                [b[0] - m, b[1] - m, b[2] + m, b[3] + m]
            })
            .collect();

        // Splits: curve ends (and a seam on closed curves) first, so they become the
        // representative positions of their vertices; then intersections.
        let mut splits = Vec::new();
        for (i, (_, g)) in curves.iter().enumerate() {
            let (t0, t1) = g.domain();
            match g.ends() {
                Some((a, b)) => {
                    splits.push(Split {
                        curve: i,
                        t: t0,
                        pos: a,
                    });
                    splits.push(Split {
                        curve: i,
                        t: t1,
                        pos: b,
                    });
                }
                None => splits.push(Split {
                    curve: i,
                    t: t0,
                    pos: g.point(t0),
                }),
            }
        }
        for i in 0..curves.len() {
            for j in i + 1..curves.len() {
                if overlaps(&boxes[i], &boxes[j]) {
                    intersect(curves, &fine, i, j, tol, &mut splits);
                }
            }
        }

        // Snap split positions into vertices.
        let mut order: Vec<usize> = (0..splits.len()).collect();
        order.sort_by(|&a, &b| splits[a].pos.x.total_cmp(&splits[b].pos.x));
        let mut parent: Vec<usize> = (0..splits.len()).collect();
        for (k, &a) in order.iter().enumerate() {
            for &b in &order[k + 1..] {
                if splits[b].pos.x - splits[a].pos.x > tol {
                    break;
                }
                if (splits[b].pos - splits[a].pos).norm() <= tol {
                    let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                    // The smaller index (curve ends come first) represents the vertex.
                    let (lo, hi) = (ra.min(rb), ra.max(rb));
                    parent[hi] = lo;
                }
            }
        }
        let mut vertex_of = vec![usize::MAX; splits.len()];
        let mut vertices = Vec::new();
        let split_vertex: Vec<usize> = (0..splits.len())
            .map(|s| {
                let root = find(&mut parent, s);
                if vertex_of[root] == usize::MAX {
                    vertex_of[root] = vertices.len();
                    vertices.push(splits[root].pos);
                }
                vertex_of[root]
            })
            .collect();

        // Cut each curve at its splits.
        let mut per_curve: Vec<Vec<(f64, usize)>> = vec![Vec::new(); curves.len()];
        for (s, split) in splits.iter().enumerate() {
            let g = &curves[split.curve].1;
            per_curve[split.curve].push((g.normalize(split.t), split_vertex[s]));
        }
        let mut edges = Vec::new();
        for (i, cuts) in per_curve.iter_mut().enumerate() {
            let g = &curves[i].1;
            cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
            cuts.dedup_by(|b, a| a.1 == b.1 && (b.0 - a.0).abs() <= 1e-12);
            let mut pieces: Vec<((f64, usize), (f64, usize))> =
                cuts.windows(2).map(|w| (w[0], w[1])).collect();
            if g.closed() {
                let (first, last) = (cuts[0], cuts[cuts.len() - 1]);
                pieces.push((last, (first.0 + TAU, first.1)));
            }
            for ((t0, v0), (t1, v1)) in pieces {
                let mut polyline: Vec<Point2> = g.sample(t0, t1).into_iter().map(|s| s.1).collect();
                let n = polyline.len();
                polyline[0] = vertices[v0];
                polyline[n - 1] = vertices[v1];
                if v0 == v1 && length(&polyline) <= 2.0 * tol {
                    continue;
                }
                edges.push(Edge {
                    curve: i,
                    t0,
                    t1,
                    v0,
                    v1,
                    polyline,
                });
            }
        }
        let mut graph = Graph {
            curves,
            vertices,
            edges,
            tol,
            extent,
        };
        graph.merge_duplicates();
        graph.prune();
        graph
    }

    /// Keep one of each set of edges that run between the same vertices along the same
    /// path: a shared side of two rectangles, a line drawn over another, a curve drawn
    /// twice. Overlapping pieces were already cut at each other's ends.
    fn merge_duplicates(&mut self) {
        let mut by_ends: std::collections::HashMap<(usize, usize), Vec<usize>> =
            std::collections::HashMap::new();
        for (e, edge) in self.edges.iter().enumerate() {
            by_ends
                .entry((edge.v0.min(edge.v1), edge.v0.max(edge.v1)))
                .or_default()
                .push(e);
        }
        let mut keep = vec![true; self.edges.len()];
        for group in by_ends.values().filter(|g| g.len() > 1) {
            for (k, &a) in group.iter().enumerate() {
                if !keep[a] {
                    continue;
                }
                for &b in &group[k + 1..] {
                    if keep[b] && self.same_path(a, b) {
                        keep[b] = false;
                    }
                }
            }
        }
        let mut k = 0;
        self.edges.retain(|_| {
            k += 1;
            keep[k - 1]
        });
    }

    /// Whether edge `b` runs along edge `a`: points a quarter, half and three quarters of
    /// the way along `a` lie on `b`'s curve, within the piece.
    fn same_path(&self, a: usize, b: usize) -> bool {
        let (ea, eb) = (&self.edges[a], &self.edges[b]);
        let (ga, gb) = (&self.curves[ea.curve].1, &self.curves[eb.curve].1);
        let (lo, hi) = (eb.t0.min(eb.t1), eb.t0.max(eb.t1));
        [0.25, 0.5, 0.75].iter().all(|&f| {
            let p = ga.point(ea.t0 + f * (ea.t1 - ea.t0));
            let seed = (eb.t0 + eb.t1) / 2.0;
            let mut u = gb.project(p, seed);
            if gb.closed() {
                // Bring the parameter into this piece's range if it wraps.
                u = lo + (u - lo).rem_euclid(TAU);
            }
            u >= lo - 1e-9 && u <= hi + 1e-9 && (gb.point(u) - p).norm() <= 10.0 * self.tol
        })
    }

    /// Remove edges that cannot bound a region: dangling chains and bridges.
    fn prune(&mut self) {
        let nv = self.vertices.len();
        let mut alive = vec![true; self.edges.len()];
        loop {
            // Dangling ends.
            let mut degree = vec![0usize; nv];
            for (e, edge) in self.edges.iter().enumerate() {
                if alive[e] {
                    degree[edge.v0] += 1;
                    degree[edge.v1] += 1;
                }
            }
            let mut changed = true;
            while changed {
                changed = false;
                for (e, edge) in self.edges.iter().enumerate() {
                    if alive[e] && (degree[edge.v0] == 1 || degree[edge.v1] == 1) {
                        alive[e] = false;
                        degree[edge.v0] -= 1;
                        degree[edge.v1] -= 1;
                        changed = true;
                    }
                }
            }
            let bridges = bridges(nv, &self.edges, &alive);
            if bridges.is_empty() {
                break;
            }
            for e in bridges {
                alive[e] = false;
            }
        }
        let mut k = 0;
        self.edges.retain(|_| {
            k += 1;
            alive[k - 1]
        });
    }

    /// The direction a half-edge leaves its origin, as an angle. It is measured a short arc
    /// length along the curve, so curves that leave a vertex tangent to each other are told
    /// apart by their curvature.
    fn departure(&self, h: usize) -> f64 {
        let edge = &self.edges[h / 2];
        let forward = h.is_multiple_of(2);
        let g = &self.curves[edge.curve].1;
        let (start, end, origin) = if forward {
            (edge.t0, edge.t1, edge.v0)
        } else {
            (edge.t1, edge.t0, edge.v1)
        };
        let o = self.vertices[origin];
        let delta = (1e-4 * self.extent).min(length(&edge.polyline) / 4.0);
        let speed = {
            let d = g.eval(start).1;
            d[0].hypot(d[1])
        };
        let q = if speed > 0.0 {
            let dt = (delta / speed).min((end - start).abs() / 4.0);
            g.point(start + dt.copysign(end - start))
        } else if forward {
            edge.polyline[1]
        } else {
            edge.polyline[edge.polyline.len() - 2]
        };
        (q.y - o.y).atan2(q.x - o.x)
    }

    fn profiles(&self) -> Vec<Profile> {
        let nh = 2 * self.edges.len();
        let origin = |h: usize| {
            let e = &self.edges[h / 2];
            if h.is_multiple_of(2) { e.v0 } else { e.v1 }
        };
        // Outgoing half-edges of each vertex, counter-clockwise.
        let mut outgoing: Vec<Vec<(f64, usize)>> = vec![Vec::new(); self.vertices.len()];
        for h in 0..nh {
            outgoing[origin(h)].push((self.departure(h), h));
        }
        let mut rank = vec![0; nh];
        for out in &mut outgoing {
            out.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (k, &(_, h)) in out.iter().enumerate() {
                rank[h] = k;
            }
        }
        // Arriving along `h`, continue with the edge just clockwise of the way back, which
        // keeps the face on the left.
        let next = |h: usize| {
            let twin = h ^ 1;
            let out = &outgoing[origin(twin)];
            out[(rank[twin] + out.len() - 1) % out.len()].1
        };

        let mut seen = vec![false; nh];
        let mut faces = Vec::new();
        let mut boundaries = Vec::new();
        for start in 0..nh {
            if seen[start] {
                continue;
            }
            let mut halves = Vec::new();
            let mut h = start;
            while !seen[h] {
                seen[h] = true;
                halves.push(h);
                h = next(h);
            }
            if h != start {
                continue; // not a closed walk; cannot happen in a consistent graph
            }
            let l = self.make_loop(&halves);
            // A walk that only runs out and back along edges encloses (nearly) nothing.
            let area = l.signed_area();
            let cutoff = self.tol * length(&l.polyline);
            if area > cutoff {
                faces.push((l, origin(start)));
            } else if area < -cutoff {
                boundaries.push((l, origin(start)));
            }
        }

        // Connected components, to tell nested geometry from a face's own boundary.
        let mut comp: Vec<usize> = (0..self.vertices.len()).collect();
        for e in &self.edges {
            let (a, b) = (find(&mut comp, e.v0), find(&mut comp, e.v1));
            comp[a] = b;
        }
        let face_comp: Vec<usize> = faces.iter().map(|f| find(&mut comp, f.1)).collect();
        let face_area: Vec<f64> = faces.iter().map(|f| f.0.signed_area()).collect();
        let mut profiles: Vec<Profile> = faces
            .into_iter()
            .map(|(outer, _)| Profile {
                outer,
                holes: Vec::new(),
            })
            .collect();
        // A component's outer boundary is a hole of the smallest face of another component
        // that contains it. Components never cross (crossings were split), so one point of
        // the boundary decides.
        for (l, v) in boundaries {
            let c = find(&mut comp, v);
            let p = l.polyline[0];
            let container = (0..profiles.len())
                .filter(|&k| face_comp[k] != c && profiles[k].outer.contains(p))
                .min_by(|&a, &b| face_area[a].total_cmp(&face_area[b]));
            if let Some(k) = container {
                profiles[k].holes.push(l);
            }
        }
        profiles
    }

    fn make_loop(&self, halves: &[usize]) -> ProfileLoop {
        let mut curves = Vec::with_capacity(halves.len());
        let mut polyline = Vec::new();
        for &h in halves {
            let e = &self.edges[h / 2];
            let entity = self.curves[e.curve].0;
            if h.is_multiple_of(2) {
                curves.push(ProfileCurve {
                    entity,
                    start: e.t0,
                    end: e.t1,
                });
                polyline.extend_from_slice(&e.polyline[..e.polyline.len() - 1]);
            } else {
                curves.push(ProfileCurve {
                    entity,
                    start: e.t1,
                    end: e.t0,
                });
                polyline.extend(e.polyline[1..].iter().rev());
            }
        }
        ProfileLoop { curves, polyline }
    }
}

/// Intersections of curves `i` and `j`, plus ends of either lying on the other.
fn intersect(
    curves: &[(EntityId, Geom)],
    fine: &[Vec<(f64, Point2)>],
    i: usize,
    j: usize,
    tol: f64,
    out: &mut Vec<Split>,
) {
    let (gi, gj) = (&curves[i].1, &curves[j].1);
    let mut hits: Vec<(f64, f64)> = Vec::new();
    match (gi, gj) {
        (Geom::Line { .. }, Geom::Line { .. }) => line_line(gi, gj, tol, &mut hits),
        (Geom::Line { .. }, Geom::Round { .. }) => line_round(gi, gj, tol, &mut hits),
        (Geom::Round { .. }, Geom::Line { .. }) => {
            let mut swapped = Vec::new();
            line_round(gj, gi, tol, &mut swapped);
            hits.extend(swapped.into_iter().map(|(a, b)| (b, a)));
        }
        (Geom::Round { .. }, Geom::Round { .. }) => round_round(gi, gj, tol, &mut hits),
        _ => generic(gi, gj, &fine[i], &fine[j], tol, &mut hits),
    }
    for (ti, tj) in hits {
        let (pi, pj) = (gi.point(ti), gj.point(tj));
        let pos = Point2::from((pi.coords + pj.coords) / 2.0);
        out.push(Split {
            curve: i,
            t: ti,
            pos,
        });
        out.push(Split {
            curve: j,
            t: tj,
            pos,
        });
    }
    // An end touching the other curve (a T junction, or a tangent end) cuts it there.
    for (ga, b, gb) in [(gi, j, gj), (gj, i, gi)] {
        if let Some((s, e)) = ga.ends() {
            for p in [s, e] {
                let seed = nearest(&fine[b], p);
                let t = gb.project(p, seed);
                if (gb.point(t) - p).norm() <= tol {
                    out.push(Split {
                        curve: b,
                        t,
                        pos: p,
                    });
                }
            }
        }
    }
}

fn line_line(a: &Geom, b: &Geom, tol: f64, hits: &mut Vec<(f64, f64)>) {
    let (Geom::Line { a: p, b: p1 }, Geom::Line { a: q, b: q1 }) = (a, b) else {
        unreachable!()
    };
    let (r, s) = (p1 - p, q1 - q);
    let denom = r.perp(&s);
    if denom.abs() <= 1e-14 * r.norm() * s.norm() {
        return; // parallel; touching ends are found by projection
    }
    let w = q - p;
    let t = w.perp(&s) / denom;
    let u = w.perp(&r) / denom;
    let (et, eu) = (tol / r.norm(), tol / s.norm());
    if (-et..=1.0 + et).contains(&t) && (-eu..=1.0 + eu).contains(&u) {
        hits.push((t.clamp(0.0, 1.0), u.clamp(0.0, 1.0)));
    }
}

fn line_round(line: &Geom, round: &Geom, tol: f64, hits: &mut Vec<(f64, f64)>) {
    let (&Geom::Line { a, b }, &Geom::Round { c, r, .. }) = (line, round) else {
        unreachable!()
    };
    let d = b - a;
    let len = d.norm();
    if len == 0.0 {
        return;
    }
    let u = d / len;
    // Foot of the perpendicular from the centre, and the centre's distance from the line.
    let s_foot = (c - a).dot(&u);
    let h = u.perp(&(c - a)).abs();
    let offsets: Vec<f64> = if (h - r).abs() <= tol {
        vec![0.0]
    } else if h < r {
        let k = (r * r - h * h).sqrt();
        vec![-k, k]
    } else {
        return;
    };
    for off in offsets {
        let s = s_foot + off;
        if s < -tol || s > len + tol {
            continue;
        }
        let p = a + u * s;
        let theta = (p.y - c.y).atan2(p.x - c.x);
        if let Some(t) = round.round_param(theta, tol / r.max(tol)) {
            hits.push(((s / len).clamp(0.0, 1.0), t));
        }
    }
}

fn round_round(g1: &Geom, g2: &Geom, tol: f64, hits: &mut Vec<(f64, f64)>) {
    let (&Geom::Round { c: c1, r: r1, .. }, &Geom::Round { c: c2, r: r2, .. }) = (g1, g2) else {
        unreachable!()
    };
    let d = (c2 - c1).norm();
    if d <= tol {
        return; // concentric: no crossings (identical circles overlap; not supported)
    }
    let u = (c2 - c1) / d;
    let points: Vec<Point2> = if (d - (r1 + r2)).abs() <= tol {
        vec![c1 + u * r1]
    } else if (d - (r1 - r2).abs()).abs() <= tol {
        vec![if r1 >= r2 { c1 + u * r1 } else { c1 - u * r1 }]
    } else if d > r1 + r2 || d < (r1 - r2).abs() {
        return;
    } else {
        let a = (d * d + r1 * r1 - r2 * r2) / (2.0 * d);
        let h = (r1 * r1 - a * a).max(0.0).sqrt();
        let n = Vector2::new(-u.y, u.x);
        vec![c1 + u * a + n * h, c1 + u * a - n * h]
    };
    for p in points {
        let t1 = g1.round_param((p.y - c1.y).atan2(p.x - c1.x), tol / r1.max(tol));
        let t2 = g2.round_param((p.y - c2.y).atan2(p.x - c2.x), tol / r2.max(tol));
        if let (Some(t1), Some(t2)) = (t1, t2) {
            hits.push((t1, t2));
        }
    }
}

/// Crossings and touching points of two curves, found on their polylines and refined on
/// the exact curves: Newton's method on `A(t) = B(u)` where the polylines cross, and
/// alternating closest-point projection where they only come close (a tangent touch, or a
/// shallow cut hidden by the polylines' chord sag).
fn generic(
    ga: &Geom,
    gb: &Geom,
    fa: &[(f64, Point2)],
    fb: &[(f64, Point2)],
    tol: f64,
    hits: &mut Vec<(f64, f64)>,
) {
    for wa in fa.windows(2) {
        let (p, r) = (wa[0].1, wa[1].1 - wa[0].1);
        for wb in fb.windows(2) {
            let (q, s) = (wb[0].1, wb[1].1 - wb[0].1);
            // Chords sit within a few percent of their length of the curve.
            let margin = 0.02 * (r.norm() + s.norm()) + tol;
            let (ba, bb) = (bbox([&wa[0].1, &wa[1].1]), bbox([&wb[0].1, &wb[1].1]));
            if ba[0] > bb[2] + margin
                || bb[0] > ba[2] + margin
                || ba[1] > bb[3] + margin
                || bb[1] > ba[3] + margin
            {
                continue;
            }
            let (x, y, dist) = segment_closest(p, r, q, s);
            if dist > margin {
                continue;
            }
            let mut t = wa[0].0 + x * (wa[1].0 - wa[0].0);
            let mut u = wb[0].0 + y * (wb[1].0 - wb[0].0);
            if dist == 0.0 {
                newton(ga, gb, &mut t, &mut u, tol);
            }
            if (ga.point(t) - gb.point(u)).norm() > tol {
                // Search along the curve with the shorter chord, around this chord.
                (t, u) = if r.norm() <= s.norm() {
                    touch(ga, gb, (wa[0].0, wa[1].0), u)
                } else {
                    let (u, t) = touch(gb, ga, (wb[0].0, wb[1].0), t);
                    (t, u)
                };
            }
            if (ga.point(t) - gb.point(u)).norm() <= tol {
                hits.push((ga.normalize(t), gb.normalize(u)));
            }
        }
    }
}

/// The point of `ga` closest to `gb` near the parameter range `range` (widened by its own
/// length on both sides), and the parameter of its foot on `gb`. Golden-section search on
/// the distance to `gb`: unlike Newton's method it stays well conditioned at a tangent touch,
/// where the distance only grows quadratically.
fn touch(ga: &Geom, gb: &Geom, range: (f64, f64), u_seed: f64) -> (f64, f64) {
    let span = (range.1 - range.0).abs();
    let (mut lo, mut hi) = (range.0.min(range.1) - span, range.0.max(range.1) + span);
    if !ga.closed() {
        let (d0, d1) = ga.domain();
        (lo, hi) = (lo.max(d0), hi.min(d1));
    }
    let mut u = u_seed;
    let dist = |t: f64, u: &mut f64| {
        let p = ga.point(t);
        *u = gb.project(p, *u);
        (gb.point(*u) - p).norm()
    };
    const G: f64 = 0.618_033_988_749_895;
    let (mut x1, mut x2) = (hi - G * (hi - lo), lo + G * (hi - lo));
    let (mut f1, mut f2) = (dist(x1, &mut u), dist(x2, &mut u));
    for _ in 0..80 {
        if f1 <= f2 {
            hi = x2;
            (x2, f2) = (x1, f1);
            x1 = hi - G * (hi - lo);
            f1 = dist(x1, &mut u);
        } else {
            lo = x1;
            (x1, f1) = (x2, f2);
            x2 = lo + G * (hi - lo);
            f2 = dist(x2, &mut u);
        }
        if hi - lo <= 1e-15 * (1.0 + hi.abs()) {
            break;
        }
    }
    let t = (lo + hi) / 2.0;
    dist(t, &mut u);
    (t, u)
}

/// Newton's method on `A(t) − B(u) = 0`.
fn newton(ga: &Geom, gb: &Geom, t: &mut f64, u: &mut f64, tol: f64) {
    for _ in 0..30 {
        let ((pa, da), (pb, db)) = (ga.eval(*t), gb.eval(*u));
        let (ex, ey) = (pa.x - pb.x, pa.y - pb.y);
        if ex.hypot(ey) <= 1e-3 * tol {
            break;
        }
        // [da, -db] [dt, du]ᵀ = -e
        let det = -da[0] * db[1] + db[0] * da[1];
        if det == 0.0 {
            break;
        }
        let dt = (-ex * -db[1] + db[0] * -ey) / det;
        let du = (da[0] * -ey - da[1] * -ex) / det;
        *t = ga.normalize(*t + dt);
        *u = gb.normalize(*u + du);
    }
}

/// Closest points of segments `p + x r` and `q + y s` (`x, y ∈ [0, 1]`) and their distance
/// (zero when they cross).
fn segment_closest(p: Point2, r: Vector2, q: Point2, s: Vector2) -> (f64, f64, f64) {
    let denom = r.perp(&s);
    if denom != 0.0 {
        let w = q - p;
        let (x, y) = (w.perp(&s) / denom, w.perp(&r) / denom);
        if (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) {
            return (x, y, 0.0);
        }
    }
    let on = |a: Point2, d: Vector2, pt: Point2| {
        let dd = d.norm_squared();
        if dd == 0.0 {
            0.0
        } else {
            ((pt - a).dot(&d) / dd).clamp(0.0, 1.0)
        }
    };
    let candidates = [
        (0.0, on(q, s, p)),
        (1.0, on(q, s, p + r)),
        (on(p, r, q), 0.0),
        (on(p, r, q + s), 1.0),
    ];
    candidates
        .into_iter()
        .map(|(x, y)| (x, y, ((p + r * x) - (q + s * y)).norm()))
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .expect("four candidates")
}

/// The parameter of the polyline vertex nearest `p`.
fn nearest(fine: &[(f64, Point2)], p: Point2) -> f64 {
    fine.iter()
        .min_by(|a, b| {
            (a.1 - p)
                .norm_squared()
                .total_cmp(&(b.1 - p).norm_squared())
        })
        .map_or(0.0, |s| s.0)
}

/// Bridges of the multigraph of live edges (Tarjan's lowlink, iteratively).
fn bridges(nv: usize, edges: &[Edge], alive: &[bool]) -> Vec<usize> {
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); nv];
    for (e, edge) in edges.iter().enumerate() {
        if alive[e] && edge.v0 != edge.v1 {
            adj[edge.v0].push((edge.v1, e));
            adj[edge.v1].push((edge.v0, e));
        }
    }
    let mut disc = vec![usize::MAX; nv];
    let mut low = vec![0; nv];
    let mut time = 0;
    let mut out = Vec::new();
    // Frames: (vertex, edge it was reached by, next neighbour index).
    let mut stack: Vec<(usize, usize, usize)> = Vec::new();
    for root in 0..nv {
        if disc[root] != usize::MAX {
            continue;
        }
        disc[root] = time;
        low[root] = time;
        time += 1;
        stack.push((root, usize::MAX, 0));
        while let Some(&mut (v, via, ref mut k)) = stack.last_mut() {
            if let Some(&(w, e)) = adj[v].get(*k) {
                *k += 1;
                if e == via {
                    continue;
                }
                if disc[w] == usize::MAX {
                    disc[w] = time;
                    low[w] = time;
                    time += 1;
                    stack.push((w, e, 0));
                } else {
                    low[v] = low[v].min(disc[w]);
                }
            } else {
                stack.pop();
                if let Some(&(parent, _, _)) = stack.last() {
                    low[parent] = low[parent].min(low[v]);
                    if low[v] > disc[parent] {
                        out.push(via);
                    }
                }
            }
        }
    }
    out
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

fn bbox<'p>(points: impl IntoIterator<Item = &'p Point2>) -> [f64; 4] {
    points.into_iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)],
    )
}

fn overlaps(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

fn length(polyline: &[Point2]) -> f64 {
    polyline.windows(2).map(|w| (w[1] - w[0]).norm()).sum()
}

fn signed_area(polyline: &[Point2]) -> f64 {
    let n = polyline.len();
    (0..n)
        .map(|i| {
            let (a, b) = (polyline[i], polyline[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        / 2.0
}

fn contains(polyline: &[Point2], p: Point2) -> bool {
    let n = polyline.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (polyline[i], polyline[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}
