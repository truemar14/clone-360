//! Trim, extend and break.

use c360_core_math::Point2;
use c360_geometry::Curve2;

use super::{EditError, EditResult, End, Meeting};
use crate::constraint::Constraint;
use crate::curve::SketchCurve;
use crate::entity::{EntityId, EntityKind};
use crate::profile::Geom;
use crate::sketch::Sketch;

const TAU: f64 = std::f64::consts::TAU;

/// The piece of a curve between the cuts on either side of a picked parameter.
struct Segment {
    /// Cut below the pick (`None`: the curve's start; on a closed curve there is always one).
    lo: Option<Meeting>,
    /// Cut above the pick (`None`: the curve's end).
    hi: Option<Meeting>,
}

impl Sketch {
    /// The curve's cuts by other curves, and the segment between them containing the point
    /// of the curve nearest `pick`. On closed curves `hi.t` may exceed one turn past `lo.t`.
    fn picked_segment(
        &self,
        id: EntityId,
        pick: Point2,
    ) -> Result<(SketchCurve, Vec<Meeting>, Segment), EditError> {
        let curve = self.require_curve(id)?;
        let geom = Geom::of(self, id).expect("curve resolved");
        let tol = self.edit_tol();
        let dom = curve.domain();
        let tp = curve.normalize(curve.project(&pick).t);
        // Parameter tolerance: a cut within `tol` of an end is the end.
        let speed = curve.tangent_at(tp).norm().max(f64::MIN_POSITIVE);
        let ptol = 10.0 * tol / speed;
        let mut cuts: Vec<Meeting> = self
            .meetings(&geom, &[id])
            .into_iter()
            .map(|m| Meeting {
                t: curve.normalize(m.t),
                ..m
            })
            .collect();
        cuts.sort_by(|a, b| a.t.total_cmp(&b.t));
        cuts.dedup_by(|a, b| (a.t - b.t).abs() <= ptol);
        if curve.is_closed() {
            if cuts.is_empty() {
                return Ok((curve, cuts, Segment { lo: None, hi: None }));
            }
            // The cut at or below the pick (wrapping to the last one), and the next one up.
            let below = cuts.iter().rposition(|m| m.t <= tp);
            let (lo, hi) = match below {
                Some(i) => {
                    let lo = cuts[i];
                    let hi = cuts.get(i + 1).copied().unwrap_or(Meeting {
                        t: cuts[0].t + TAU,
                        ..cuts[0]
                    });
                    (lo, hi)
                }
                None => {
                    let last = *cuts.last().expect("non-empty");
                    (
                        Meeting {
                            t: last.t - TAU,
                            ..last
                        },
                        cuts[0],
                    )
                }
            };
            return Ok((
                curve,
                cuts,
                Segment {
                    lo: Some(lo),
                    hi: Some(hi),
                },
            ));
        }
        cuts.retain(|m| m.t > dom.min + ptol && m.t < dom.max - ptol);
        let lo = cuts.iter().rev().find(|m| m.t < tp).copied();
        let hi = cuts.iter().find(|m| m.t > tp).copied();
        Ok((curve, cuts, Segment { lo, hi }))
    }

    /// Trim: delete the piece of curve `id` nearest `pick` between the curves that cross it
    /// (Fusion's Trim). A curve that nothing crosses is deleted.
    ///
    /// Lines and arcs keep their id for the piece before the cut; when the picked piece is
    /// in the middle, the piece after it becomes a new entity, collinear with (line) or
    /// concentric and equal to (arc) the first. A trimmed circle becomes an arc. New ends
    /// are made coincident with the curve that cut them. Ellipses and splines can only be
    /// trimmed away entirely for now (the sketch has no elliptical arcs or knot insertion).
    pub fn trim(&mut self, id: EntityId, pick: Point2) -> Result<EditResult, EditError> {
        let (curve, cuts, seg) = self.picked_segment(id, pick)?;
        let mut result = EditResult::default();
        let whole = match &curve {
            SketchCurve::Circle(_) | SketchCurve::Ellipse(_) => cuts.len() < 2,
            _ => seg.lo.is_none() && seg.hi.is_none(),
        };
        if whole {
            self.remove_curve(id, &mut result);
            return Ok(result);
        }
        match curve {
            SketchCurve::Ellipse(_) | SketchCurve::Spline(_) => {
                return Err(EditError::UnsupportedCurve {
                    tool: "trimming part of a curve",
                    kind: self.entity(id).expect("live").kind.name(),
                });
            }
            SketchCurve::Circle(_) => {
                let (lo, hi) = (seg.lo.expect("closed"), seg.hi.expect("closed"));
                // Keep the arc from `hi` counter-clockwise round to `lo`.
                let EntityKind::Circle { center, .. } = self.entity(id).expect("live").kind else {
                    unreachable!()
                };
                let s = self.add_point(hi.pos);
                let e = self.add_point(lo.pos);
                result.created.extend([s, e]);
                self.entity_mut(id).expect("live").kind = EntityKind::Arc {
                    center,
                    start: s,
                    end: e,
                };
                result.modified_entity(id);
                self.attach_point(s, hi.other, hi.pos);
                self.attach_point(e, lo.other, lo.pos);
            }
            SketchCurve::Line(_) | SketchCurve::Arc(_) => {
                self.drop_end_constraints(id);
                match (seg.lo, seg.hi) {
                    (None, Some(hi)) => {
                        let p = self.detach_end(id, End::Start, hi.pos, &mut result);
                        self.attach_point(p, hi.other, hi.pos);
                    }
                    (Some(lo), None) => {
                        let p = self.detach_end(id, End::End, lo.pos, &mut result);
                        self.attach_point(p, lo.other, lo.pos);
                    }
                    (Some(lo), Some(hi)) => {
                        let second = self.split_off(id, hi.pos, &mut result);
                        let p = self.end_point(second, End::Start).expect("open");
                        self.attach_point(p, hi.other, hi.pos);
                        let q = self.detach_end(id, End::End, lo.pos, &mut result);
                        self.attach_point(q, lo.other, lo.pos);
                    }
                    (None, None) => unreachable!("handled as whole"),
                }
            }
        }
        Ok(result)
    }

    /// Copy the part of line/arc `id` from `pos` to its end into a new entity (sharing the
    /// end point, and the centre for arcs), tied to the original by collinear (lines) or
    /// equal radius (arcs). The original is left unchanged; returns the new entity.
    fn split_off(&mut self, id: EntityId, pos: Point2, result: &mut EditResult) -> EntityId {
        let start = self.add_point(pos);
        result.created.push(start);
        let kind = match self.entity(id).expect("live").kind {
            EntityKind::Line { end, .. } => EntityKind::Line { start, end },
            EntityKind::Arc { center, end, .. } => EntityKind::Arc { center, start, end },
            _ => unreachable!("split_off on a line or arc"),
        };
        let is_line = matches!(kind, EntityKind::Line { .. });
        let new = self.add_like(kind, id);
        result.created.push(new);
        let tie = if is_line {
            Constraint::Collinear(id, new)
        } else {
            Constraint::Equal(id, new)
        };
        let _ = self.add_constraint(tie);
        new
    }

    /// Break: split curve `id` at the curves crossing it on either side of `pick`, keeping
    /// every piece (Fusion's Break). Pieces share their end points; lines stay collinear and
    /// arcs keep one centre and radius. A circle needs two crossings and becomes two arcs.
    /// Returns an empty result when nothing crosses the curve.
    pub fn break_curve(&mut self, id: EntityId, pick: Point2) -> Result<EditResult, EditError> {
        let (curve, cuts, seg) = self.picked_segment(id, pick)?;
        let mut result = EditResult::default();
        match curve {
            SketchCurve::Ellipse(_) | SketchCurve::Spline(_) => {
                return Err(EditError::UnsupportedCurve {
                    tool: "break",
                    kind: self.entity(id).expect("live").kind.name(),
                });
            }
            SketchCurve::Circle(_) => {
                if cuts.len() < 2 {
                    return Ok(result);
                }
                let (lo, hi) = (seg.lo.expect("closed"), seg.hi.expect("closed"));
                let EntityKind::Circle { center, .. } = self.entity(id).expect("live").kind else {
                    unreachable!()
                };
                let a = self.add_point(lo.pos);
                let b = self.add_point(hi.pos);
                result.created.extend([a, b]);
                // The picked piece keeps the id; the rest is a second arc.
                self.entity_mut(id).expect("live").kind = EntityKind::Arc {
                    center,
                    start: a,
                    end: b,
                };
                result.modified_entity(id);
                let rest = self.add_like(
                    EntityKind::Arc {
                        center,
                        start: b,
                        end: a,
                    },
                    id,
                );
                result.created.push(rest);
                let _ = self.add_constraint(Constraint::Equal(id, rest));
            }
            SketchCurve::Line(_) | SketchCurve::Arc(_) => {
                if seg.lo.is_none() && seg.hi.is_none() {
                    return Ok(result);
                }
                self.drop_end_constraints(id);
                // Split the far end off first so the original keeps the start.
                let mut from_hi = None;
                if let Some(hi) = seg.hi {
                    from_hi = Some(self.split_off(id, hi.pos, &mut result));
                }
                if let Some(lo) = seg.lo {
                    let middle = self.split_off(id, lo.pos, &mut result);
                    let p = self.end_point(middle, End::Start).expect("open");
                    // The original now ends where the middle piece starts.
                    let old_end = self.end_point(id, End::End).expect("open");
                    self.set_end_point(id, End::End, p);
                    if let Some(h) = from_hi {
                        let q = self.end_point(h, End::Start).expect("open");
                        self.set_end_point(middle, End::End, q);
                    }
                    self.remove_if_orphan(old_end, &mut result);
                } else if let Some(h) = from_hi {
                    let q = self.end_point(h, End::Start).expect("open");
                    let old_end = self.end_point(id, End::End).expect("open");
                    self.set_end_point(id, End::End, q);
                    self.remove_if_orphan(old_end, &mut result);
                }
                result.modified_entity(id);
            }
        }
        Ok(result)
    }

    /// Extend: lengthen the end of line or arc `id` nearest `pick` until it meets another
    /// curve (Fusion's Extend). The extended end becomes a new point coincident with that
    /// curve; the old end point is deleted if nothing else uses it.
    pub fn extend(&mut self, id: EntityId, pick: Point2) -> Result<EditResult, EditError> {
        let curve = self.require_curve(id)?;
        let (a, b) = curve.end_points().ok_or(EditError::UnsupportedCurve {
            tool: "extend",
            kind: "closed curve",
        })?;
        let end = if (pick - a).norm() <= (pick - b).norm() {
            End::Start
        } else {
            End::End
        };
        let from = if end == End::Start { a } else { b };
        let tol = self.edit_tol();
        // The continuation of the curve beyond `end`, parameterised away from it.
        let (ray, origin) = match &curve {
            SketchCurve::Line(l) => {
                let d = l.basis.direction;
                if d.norm() <= tol {
                    return Err(EditError::InvalidInput("zero-length line"));
                }
                let out = if end == End::Start { -d } else { d };
                let reach = 4.0 * self.extent() / d.norm() + 1.0;
                (SketchCurve::line(from, from + out * reach), 0.0)
            }
            SketchCurve::Arc(arc) => {
                let c = arc.basis.center;
                // The complementary arc runs counter-clockwise from the end round to the
                // start; extending the start walks it backwards.
                let comp = SketchCurve::arc(c, b, a);
                let o = if end == End::Start {
                    comp.domain().max
                } else {
                    comp.domain().min
                };
                (comp, o)
            }
            _ => {
                return Err(EditError::UnsupportedCurve {
                    tool: "extend",
                    kind: self.entity(id).expect("live").kind.name(),
                });
            }
        };
        let speed = ray
            .tangent_at(ray.domain().mid())
            .norm()
            .max(f64::MIN_POSITIVE);
        let ptol = 10.0 * tol / speed;
        let mut hits: Vec<Meeting> = self
            .meetings(&Geom::new(ray.clone()), &[id])
            .into_iter()
            .filter(|m| (m.t - origin).abs() > ptol)
            .collect();
        hits.sort_by(|x, y| (x.t - origin).abs().total_cmp(&(y.t - origin).abs()));
        let target = *hits.first().ok_or(EditError::NothingToExtend)?;
        let mut result = EditResult::default();
        self.drop_end_constraints(id);
        let p = self.detach_end(id, end, target.pos, &mut result);
        self.attach_point(p, target.other, target.pos);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::assert_close;

    fn line_ends(s: &Sketch, id: EntityId) -> (Point2, Point2) {
        s.curve(id).unwrap().end_points().unwrap()
    }

    /// A horizontal line crossed by two vertical lines at x = 3 and x = 7.
    fn crossed() -> (Sketch, EntityId, EntityId, EntityId) {
        let mut s = Sketch::default();
        let h = s.add_line_between(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0));
        let v1 = s.add_line_between(Point2::new(3.0, -2.0), Point2::new(3.0, 2.0));
        let v2 = s.add_line_between(Point2::new(7.0, -2.0), Point2::new(7.0, 2.0));
        (s, h, v1, v2)
    }

    #[test]
    fn trim_middle_of_line_leaves_two_collinear_pieces() {
        let (mut s, h, v1, v2) = crossed();
        let r = s.trim(h, Point2::new(5.0, 0.1)).unwrap();
        let (a, b) = line_ends(&s, h);
        assert_close(a, Point2::new(0.0, 0.0));
        assert_close(b, Point2::new(3.0, 0.0));
        let second: Vec<_> = r.created_curves(&s).collect();
        assert_eq!(second.len(), 1);
        let (c, d) = line_ends(&s, second[0]);
        assert_close(c, Point2::new(7.0, 0.0));
        assert_close(d, Point2::new(10.0, 0.0));
        let cs: Vec<_> = s.constraints().map(|(_, c)| c.clone()).collect();
        assert!(cs.contains(&Constraint::Collinear(h, second[0])));
        assert!(
            cs.iter()
                .any(|c| matches!(c, Constraint::Coincident(_, o) if *o == v1))
        );
        assert!(
            cs.iter()
                .any(|c| matches!(c, Constraint::Coincident(_, o) if *o == v2))
        );
    }

    #[test]
    fn trim_end_of_line_and_whole_line() {
        let (mut s, h, v1, _) = crossed();
        s.trim(h, Point2::new(1.0, 0.0)).unwrap();
        let (a, b) = line_ends(&s, h);
        assert_close(a, Point2::new(3.0, 0.0));
        assert_close(b, Point2::new(10.0, 0.0));
        // The vertical line's upper part: nothing beyond the crossing, so it is cut there.
        s.trim(v1, Point2::new(3.0, 1.5)).unwrap();
        let (a, b) = line_ends(&s, v1);
        assert_close(a, Point2::new(3.0, -2.0));
        assert_close(b, Point2::new(3.0, 0.0));
        // A free line is deleted outright, with its points.
        let free = s.add_line_between(Point2::new(20.0, 20.0), Point2::new(21.0, 20.0));
        let before = s.entity_count();
        let r = s.trim(free, Point2::new(20.5, 20.0)).unwrap();
        assert_eq!(r.removed.len(), 3);
        assert_eq!(s.entity_count(), before - 3);
    }

    #[test]
    fn trim_circle_makes_arc() {
        let mut s = Sketch::default();
        let c = s.add_circle(Point2::origin(), 5.0);
        let _l = s.add_line_between(Point2::new(-10.0, 0.0), Point2::new(10.0, 0.0));
        s.trim(c, Point2::new(0.0, 5.0)).unwrap();
        let EntityKind::Arc { .. } = s.entity(c).unwrap().kind else {
            panic!("circle should have become an arc")
        };
        let arc = s.curve(c).unwrap();
        // The lower half remains.
        assert_close(arc.point_at(arc.domain().mid()), Point2::new(0.0, -5.0));
    }

    #[test]
    fn trim_arc_end() {
        let mut s = Sketch::default();
        let a = s.add_arc(
            Point2::origin(),
            Point2::new(5.0, 0.0),
            Point2::new(-5.0, 0.0),
        );
        s.add_line_between(Point2::new(0.0, -1.0), Point2::new(0.0, 10.0));
        s.trim(a, Point2::new(-4.0, 3.0)).unwrap();
        let (p, q) = s.curve(a).unwrap().end_points().unwrap();
        assert_close(p, Point2::new(5.0, 0.0));
        assert_close(q, Point2::new(0.0, 5.0));
    }

    #[test]
    fn break_line_keeps_three_pieces() {
        let (mut s, h, _, _) = crossed();
        let r = s.break_curve(h, Point2::new(5.0, 0.0)).unwrap();
        let curves: Vec<_> = r.created_curves(&s).collect();
        assert_eq!(curves.len(), 2);
        let (a, b) = line_ends(&s, h);
        assert_close(a, Point2::new(0.0, 0.0));
        assert_close(b, Point2::new(3.0, 0.0));
        let mut ends: Vec<_> = curves.iter().map(|c| line_ends(&s, *c)).collect();
        ends.sort_by(|x, y| x.0.x.total_cmp(&y.0.x));
        assert_close(ends[0].0, Point2::new(3.0, 0.0));
        assert_close(ends[0].1, Point2::new(7.0, 0.0));
        assert_close(ends[1].0, Point2::new(7.0, 0.0));
        assert_close(ends[1].1, Point2::new(10.0, 0.0));
        // Consecutive pieces share their point entities.
        assert_eq!(s.end_point(h, End::End), s.end_point(curves[1], End::Start));
    }

    #[test]
    fn break_circle_into_two_arcs() {
        let mut s = Sketch::default();
        let c = s.add_circle(Point2::origin(), 2.0);
        s.add_line_between(Point2::new(-3.0, 0.0), Point2::new(3.0, 0.0));
        let r = s.break_curve(c, Point2::new(0.0, 2.0)).unwrap();
        let arcs: Vec<_> = r.created_curves(&s).collect();
        assert_eq!(arcs.len(), 1);
        let upper = s.curve(c).unwrap();
        assert_close(upper.point_at(upper.domain().mid()), Point2::new(0.0, 2.0));
        let lower = s.curve(arcs[0]).unwrap();
        assert_close(lower.point_at(lower.domain().mid()), Point2::new(0.0, -2.0));
        assert!(s.profiles().len() == 2);
    }

    #[test]
    fn extend_line_to_next_curve() {
        let mut s = Sketch::default();
        let l = s.add_line_between(Point2::new(0.0, 0.0), Point2::new(2.0, 0.0));
        let wall = s.add_line_between(Point2::new(5.0, -3.0), Point2::new(5.0, 3.0));
        s.add_line_between(Point2::new(8.0, -3.0), Point2::new(8.0, 3.0));
        s.extend(l, Point2::new(1.9, 0.0)).unwrap();
        let (a, b) = line_ends(&s, l);
        assert_close(a, Point2::new(0.0, 0.0));
        assert_close(b, Point2::new(5.0, 0.0));
        let end = s.end_point(l, End::End).unwrap();
        assert!(
            s.constraints()
                .any(|(_, c)| *c == Constraint::Coincident(end, wall))
        );
        // Nothing to the left.
        assert_eq!(
            s.extend(l, Point2::new(0.0, 0.0)),
            Err(EditError::NothingToExtend)
        );
    }

    #[test]
    fn extend_arc_start_backwards() {
        let mut s = Sketch::default();
        let a = s.add_arc(
            Point2::origin(),
            Point2::new(0.0, 5.0),
            Point2::new(-5.0, 0.0),
        );
        s.add_line_between(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0));
        s.extend(a, Point2::new(0.0, 5.0)).unwrap();
        let (p, q) = s.curve(a).unwrap().end_points().unwrap();
        assert_close(p, Point2::new(5.0, 0.0));
        assert_close(q, Point2::new(-5.0, 0.0));
    }
}
