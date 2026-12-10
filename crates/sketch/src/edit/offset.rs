//! Offset: a copy of a chain of curves at a constant distance.

use c360_core_math::{Point2, Vector2};
use c360_geometry::Curve2;

use super::{EditError, EditResult};
use crate::constraint::Constraint;
use crate::curve::SketchCurve;
use crate::entity::{EntityId, EntityKind};
use crate::sketch::{Sketch, SketchError};

/// One curve of an ordered chain, with the direction it is travelled in.
#[derive(Debug, Clone, Copy)]
struct Link {
    id: EntityId,
    forward: bool,
}

/// An offset piece before it becomes entities.
#[derive(Debug, Clone, Copy)]
enum Piece {
    Line {
        a: Point2,
        b: Point2,
    },
    /// An arc on centre `c` (the original's centre entity), travelled from `a` to `b`
    /// counter-clockwise when `ccw`.
    Arc {
        c: Point2,
        r: f64,
        a: Point2,
        b: Point2,
        ccw: bool,
    },
}

impl Piece {
    fn start(&self) -> Point2 {
        match *self {
            Piece::Line { a, .. } | Piece::Arc { a, .. } => a,
        }
    }

    fn end(&self) -> Point2 {
        match *self {
            Piece::Line { b, .. } | Piece::Arc { b, .. } => b,
        }
    }

    fn set_start(&mut self, p: Point2) {
        match self {
            Piece::Line { a, .. } | Piece::Arc { a, .. } => *a = p,
        }
    }

    fn set_end(&mut self, p: Point2) {
        match self {
            Piece::Line { b, .. } | Piece::Arc { b, .. } => *b = p,
        }
    }

    /// Crossings of the two pieces' carriers (infinite line or full circle).
    fn carrier_crossings(&self, other: &Piece) -> Vec<Point2> {
        let line = |p: &Piece| match *p {
            Piece::Line { a, b } => Some((a, b - a)),
            _ => None,
        };
        let circle = |p: &Piece| match *p {
            Piece::Arc { c, r, .. } => Some((c, r)),
            _ => None,
        };
        match (line(self), line(other), circle(self), circle(other)) {
            (Some((p, r)), Some((q, s)), _, _) => {
                let den = r.perp(&s);
                if den.abs() <= 1e-12 * r.norm() * s.norm() {
                    return vec![];
                }
                vec![p + r * ((q - p).perp(&s) / den)]
            }
            (Some((p, d)), None, _, Some((c, r))) | (None, Some((p, d)), Some((c, r)), _) => {
                let u = d / d.norm();
                let foot = p + u * (c - p).dot(&u);
                let h2 = r * r - (c - foot).norm_squared();
                if h2 < 0.0 {
                    return vec![];
                }
                let k = h2.sqrt();
                vec![foot - u * k, foot + u * k]
            }
            (None, None, Some((c1, r1)), Some((c2, r2))) => {
                let v = c2 - c1;
                let d = v.norm();
                if d == 0.0 || d > r1 + r2 || d < (r1 - r2).abs() {
                    return vec![];
                }
                let u = v / d;
                let x = (d * d + r1 * r1 - r2 * r2) / (2.0 * d);
                let h = (r1 * r1 - x * x).max(0.0).sqrt();
                let n = Vector2::new(-u.y, u.x);
                vec![c1 + u * x + n * h, c1 + u * x - n * h]
            }
            _ => vec![],
        }
    }
}

impl Sketch {
    /// Order `ids` (lines and arcs) into one chain. Returns the links and whether the chain
    /// closes on itself.
    fn chain(&self, ids: &[EntityId]) -> Result<(Vec<Link>, bool), EditError> {
        let tol = 10.0 * self.edit_tol();
        let mut ends: Vec<(EntityId, Point2, Point2)> = Vec::new();
        for &id in ids {
            let e = self.entity(id).ok_or(SketchError::UnknownEntity(id))?;
            if !matches!(e.kind, EntityKind::Line { .. } | EntityKind::Arc { .. }) {
                return Err(EditError::UnsupportedCurve {
                    tool: "offset of a chain",
                    kind: e.kind.name(),
                });
            }
            let (a, b) = self.require_curve(id)?.end_points().expect("open");
            ends.push((id, a, b));
        }
        let n = ends.len();
        if n == 0 {
            return Err(EditError::InvalidInput("nothing to offset"));
        }
        let meets = |p: Point2, q: Point2| (p - q).norm() <= tol;
        // How many other curve ends touch each end.
        let degree = |p: Point2, skip: usize| {
            ends.iter()
                .enumerate()
                .filter(|(j, _)| *j != skip)
                .map(|(_, e)| usize::from(meets(p, e.1)) + usize::from(meets(p, e.2)))
                .sum::<usize>()
        };
        // Start at a free end if there is one.
        let mut first = (0, true);
        for (i, e) in ends.iter().enumerate() {
            if degree(e.1, i) == 0 {
                first = (i, true);
                break;
            }
            if degree(e.2, i) == 0 {
                first = (i, false);
                break;
            }
        }
        let mut used = vec![false; n];
        let mut links = vec![Link {
            id: ends[first.0].0,
            forward: first.1,
        }];
        used[first.0] = true;
        let mut tip = if first.1 {
            ends[first.0].2
        } else {
            ends[first.0].1
        };
        while links.len() < n {
            let next = ends.iter().enumerate().find_map(|(j, e)| {
                if used[j] {
                    None
                } else if meets(tip, e.1) {
                    Some((j, true))
                } else if meets(tip, e.2) {
                    Some((j, false))
                } else {
                    None
                }
            });
            let (j, forward) = next.ok_or(EditError::NotAChain)?;
            used[j] = true;
            links.push(Link {
                id: ends[j].0,
                forward,
            });
            tip = if forward { ends[j].2 } else { ends[j].1 };
        }
        let start = if first.1 {
            ends[first.0].1
        } else {
            ends[first.0].2
        };
        let closed = n > 1 && meets(tip, start);
        Ok((links, closed))
    }

    /// Offset: copy a chain of connected lines and arcs, or circles, at `distance` (Fusion's
    /// Offset). For a closed chain or a circle a positive distance offsets outwards; for an
    /// open chain it offsets to the left of the chain as it runs from its first free end.
    ///
    /// Offset pieces are joined where their extensions cross (sharp corners stay sharp) and
    /// share their joints. Offset lines get parallel and distance constraints to their
    /// originals; offset arcs and circles share their original's centre point.
    pub fn offset(&mut self, ids: &[EntityId], distance: f64) -> Result<EditResult, EditError> {
        if !distance.is_finite() || distance == 0.0 {
            return Err(EditError::InvalidInput("offset distance must be non-zero"));
        }
        let all_circles = !ids.is_empty()
            && ids.iter().all(|id| {
                matches!(
                    self.entity(*id).map(|e| &e.kind),
                    Some(EntityKind::Circle { .. })
                )
            });
        let mut result = EditResult::default();
        if all_circles {
            for &id in ids {
                let EntityKind::Circle { center, radius } = self.entity(id).expect("live").kind
                else {
                    unreachable!()
                };
                let r = radius + distance;
                if r <= 0.0 {
                    return Err(EditError::OffsetCollapses);
                }
                let c = self.add_like(EntityKind::Circle { center, radius: r }, id);
                result.created.push(c);
            }
            return Ok(result);
        }
        let (links, closed) = self.chain(ids)?;
        let curves: Vec<SketchCurve> = links
            .iter()
            .map(|l| self.curve(l.id).expect("curve"))
            .collect();
        // Which side is "outwards" for a closed chain: right of travel when it runs
        // counter-clockwise.
        let side = if closed {
            let mut area = 0.0;
            for (l, c) in links.iter().zip(&curves) {
                let d = c.domain();
                let n = 32;
                let pts: Vec<Point2> = (0..=n)
                    .map(|i| {
                        let s = i as f64 / n as f64;
                        let s = if l.forward { s } else { 1.0 - s };
                        c.point_at(d.min + s * d.length())
                    })
                    .collect();
                for w in pts.windows(2) {
                    area += w[0].coords.perp(&w[1].coords);
                }
            }
            if area > 0.0 { -1.0 } else { 1.0 }
        } else {
            1.0
        };
        let o = distance * side;
        let mut pieces: Vec<Piece> = Vec::with_capacity(links.len());
        for (l, c) in links.iter().zip(&curves) {
            let (s, e) = c.end_points().expect("open");
            let (a, b) = if l.forward { (s, e) } else { (e, s) };
            pieces.push(match c {
                SketchCurve::Line(_) => {
                    let d = b - a;
                    if d.norm() == 0.0 {
                        return Err(EditError::InvalidInput("zero-length line"));
                    }
                    let n = Vector2::new(-d.y, d.x) / d.norm();
                    Piece::Line {
                        a: a + n * o,
                        b: b + n * o,
                    }
                }
                SketchCurve::Arc(arc) => {
                    let (cen, r0) = (arc.basis.center, arc.basis.radius);
                    // Travelling counter-clockwise the centre is on the left.
                    let r = if l.forward { r0 - o } else { r0 + o };
                    if r <= 0.0 {
                        return Err(EditError::OffsetCollapses);
                    }
                    let k = r / r0;
                    Piece::Arc {
                        c: cen,
                        r,
                        a: cen + (a - cen) * k,
                        b: cen + (b - cen) * k,
                        ccw: l.forward,
                    }
                }
                _ => unreachable!("chain holds lines and arcs"),
            });
        }
        // Join consecutive pieces.
        let tol = 10.0 * self.edit_tol();
        let joints = if closed { links.len() } else { links.len() - 1 };
        let mut gaps = Vec::new();
        for i in 0..joints {
            let j = (i + 1) % pieces.len();
            let (e, s) = (pieces[i].end(), pieces[j].start());
            if (e - s).norm() <= tol {
                let m = Point2::from((e.coords + s.coords) / 2.0);
                pieces[i].set_end(m);
                pieces[j].set_start(m);
                continue;
            }
            // The original joint, where the offsets should meet near.
            let c = &curves[j];
            let (cs, ce) = c.end_points().expect("open");
            let v = if links[j].forward { cs } else { ce };
            let best = pieces[i]
                .carrier_crossings(&pieces[j])
                .into_iter()
                .filter(|x| (x - v).norm() <= 4.0 * distance.abs() + tol)
                .min_by(|x, y| (x - v).norm().total_cmp(&(y - v).norm()));
            match best {
                Some(x) => {
                    pieces[i].set_end(x);
                    pieces[j].set_start(x);
                }
                None => gaps.push(i),
            }
        }
        // Points: one per piece start, plus the last end of an open chain; joined ends
        // share them.
        let mut starts = Vec::with_capacity(pieces.len());
        for p in &pieces {
            let id = self.add_point(p.start());
            result.created.push(id);
            starts.push(id);
        }
        let mut ends = Vec::with_capacity(pieces.len());
        for i in 0..pieces.len() {
            let joined = (closed || i + 1 < pieces.len()) && !gaps.contains(&i);
            if joined {
                ends.push(starts[(i + 1) % pieces.len()]);
            } else {
                let id = self.add_point(pieces[i].end());
                result.created.push(id);
                ends.push(id);
            }
        }
        for (i, (p, l)) in pieces.iter().zip(&links).enumerate() {
            let (s, e) = (starts[i], ends[i]);
            match *p {
                Piece::Line { .. } => {
                    let new = self.add_like(EntityKind::Line { start: s, end: e }, l.id);
                    result.created.push(new);
                    let _ = self.add_constraint(Constraint::Parallel(l.id, new));
                    let _ = self.add_constraint(Constraint::Distance {
                        a: l.id,
                        b: new,
                        value: distance.abs().into(),
                    });
                }
                Piece::Arc { ccw, .. } => {
                    let EntityKind::Arc { center, .. } = self.entity(l.id).expect("live").kind
                    else {
                        unreachable!()
                    };
                    let (start, end) = if ccw { (s, e) } else { (e, s) };
                    let new = self.add_like(EntityKind::Arc { center, start, end }, l.id);
                    result.created.push(new);
                }
            }
        }
        // A gap the carriers cannot close (diverging arcs) is bridged by a line.
        for i in gaps {
            let j = (i + 1) % pieces.len();
            let bridge = self.add_like(
                EntityKind::Line {
                    start: ends[i],
                    end: starts[j],
                },
                links[i].id,
            );
            result.created.push(bridge);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::assert_close;
    use crate::{ConstraintSolver, SolveRequest, SolveStatus, Solver};

    #[test]
    fn offset_rectangle_outwards_and_inwards() {
        let mut s = Sketch::default();
        let lines = s.add_rectangle(Point2::origin(), Point2::new(10.0, 6.0));
        let r = s.offset(&lines, 1.0).unwrap();
        assert_eq!(r.created_curves(&s).count(), 4);
        let mut areas: Vec<f64> = s.profiles().iter().map(|p| p.area()).collect();
        areas.sort_by(f64::total_cmp);
        // The ring between the two rectangles, and the inner rectangle.
        assert_eq!(areas.len(), 2);
        assert!((areas[0] - (96.0 - 60.0)).abs() < 1e-9);
        assert!((areas[1] - 60.0).abs() < 1e-9);
        let report = Solver::default().solve(&mut s, &SolveRequest::default());
        assert_eq!(report.status, SolveStatus::Solved);
        assert!(report.redundant.is_empty() && report.conflicting.is_empty());

        let mut s = Sketch::default();
        let lines = s.add_rectangle(Point2::origin(), Point2::new(10.0, 6.0));
        let r = s.offset(&lines, -1.0).unwrap();
        let pts: Vec<Point2> = r.created.iter().filter_map(|id| s.point(*id)).collect();
        assert!(
            pts.iter()
                .any(|p| (p - Point2::new(1.0, 1.0)).norm() < 1e-9)
        );
        assert!(
            pts.iter()
                .any(|p| (p - Point2::new(9.0, 5.0)).norm() < 1e-9)
        );
    }

    #[test]
    fn offset_open_chain_with_tangent_arc() {
        let mut s = Sketch::default();
        // Line along +x to (5,0), then a counter-clockwise quarter arc up to (7,2).
        let l = s.add_line_between(Point2::new(0.0, 0.0), Point2::new(5.0, 0.0));
        let EntityKind::Line { end, .. } = s.entity(l).unwrap().kind else {
            unreachable!()
        };
        let c = s.add_point(Point2::new(5.0, 2.0));
        let top = s.add_point(Point2::new(7.0, 2.0));
        let a = s
            .add_entity(crate::Entity::new(EntityKind::Arc {
                center: c,
                start: end,
                end: top,
            }))
            .unwrap();
        // Left of travel is +y, towards the arc centre.
        let r = s.offset(&[l, a], 0.5).unwrap();
        let curves: Vec<_> = r.created_curves(&s).collect();
        assert_eq!(curves.len(), 2);
        let (p, q) = s.curve(curves[0]).unwrap().end_points().unwrap();
        assert_close(p, Point2::new(0.0, 0.5));
        assert_close(q, Point2::new(5.0, 0.5));
        let arc = s.curve(curves[1]).unwrap();
        let SketchCurve::Arc(g) = &arc else { panic!() };
        assert!((g.basis.radius - 1.5).abs() < 1e-12);
        assert_close(arc.end_points().unwrap().1, Point2::new(6.5, 2.0));
        // Too far collapses the arc.
        assert_eq!(s.offset(&[l, a], 3.0), Err(EditError::OffsetCollapses));
    }

    #[test]
    fn offset_circle_and_bad_input() {
        let mut s = Sketch::default();
        let c = s.add_circle(Point2::origin(), 2.0);
        let r = s.offset(&[c], 0.5).unwrap();
        let SketchCurve::Circle(g) = s.curve(r.created[0]).unwrap() else {
            panic!()
        };
        assert_eq!(g.radius, 2.5);
        assert_eq!(s.offset(&[c], -3.0), Err(EditError::OffsetCollapses));
        let l1 = s.add_line_between(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0));
        let l2 = s.add_line_between(Point2::new(5.0, 0.0), Point2::new(6.0, 0.0));
        assert_eq!(s.offset(&[l1, l2], 1.0), Err(EditError::NotAChain));
    }
}
