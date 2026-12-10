//! Sketch fillet and chamfer.

use c360_core_math::{Point2, Vector2};
use c360_geometry::Curve2;

use super::{EditError, EditResult, End};
use crate::constraint::Constraint;
use crate::curve::SketchCurve;
use crate::entity::{EntityId, EntityKind};
use crate::sketch::Sketch;

/// One curve at a corner: which of its ends is at the corner, its geometry, and its unit
/// tangent leaving the corner.
struct Leg {
    id: EntityId,
    end: End,
    curve: SketchCurve,
    dir: Vector2,
}

/// The carrier of a leg (its infinite line or full circle), offset to the left of the
/// direction of travel away from the corner.
#[derive(Debug, Clone, Copy)]
enum Carrier {
    Line { p: Point2, d: Vector2 },
    Circle { c: Point2, r: f64 },
}

impl Leg {
    fn param_at_corner(&self) -> f64 {
        let d = self.curve.domain();
        if self.end == End::Start { d.min } else { d.max }
    }

    fn corner(&self) -> Point2 {
        self.curve.point_at(self.param_at_corner())
    }

    /// The carrier offset by `o` to the left of the direction leaving the corner.
    fn offset(&self, o: f64) -> Carrier {
        let p = self.corner();
        let left = Vector2::new(-self.dir.y, self.dir.x);
        match &self.curve {
            SketchCurve::Line(_) => Carrier::Line {
                p: p + left * o,
                d: self.dir,
            },
            SketchCurve::Arc(a) => {
                let c = a.basis.center;
                let toward = (c - p).dot(&left).signum();
                Carrier::Circle {
                    c,
                    r: a.basis.radius - o * toward,
                }
            }
            _ => unreachable!("legs are lines or arcs"),
        }
    }

    /// Foot of `q` on the (un-offset) carrier, and whether it lies on the curve itself.
    fn foot(&self, q: Point2) -> (Point2, bool) {
        let tol = 1e-9 * (1.0 + (q - self.corner()).norm());
        match &self.curve {
            SketchCurve::Line(l) => {
                let a = l.basis.origin;
                let d = l.basis.direction;
                let t = (q - a).dot(&d) / d.norm_squared();
                let len = d.norm();
                (a + d * t, t * len >= -tol && t * len <= len + tol)
            }
            SketchCurve::Arc(arc) => {
                let c = arc.basis.center;
                let v = q - c;
                if v.norm() == 0.0 {
                    return (self.corner(), false);
                }
                let f = c + v / v.norm() * arc.basis.radius;
                let on = (self.curve.project(&f).point - f).norm() <= tol * arc.basis.radius;
                (f, on)
            }
            _ => unreachable!(),
        }
    }
}

impl Sketch {
    /// Find the corner where curves `a` and `b` meet: a shared end point, or for two lines
    /// that do not touch, the crossing of their extensions (their nearest ends are moved
    /// there first, as Fusion does).
    fn corner_legs(
        &mut self,
        a: EntityId,
        b: EntityId,
        tool: &'static str,
        result: &mut EditResult,
    ) -> Result<(Leg, Leg), EditError> {
        for id in [a, b] {
            let c = self.require_curve(id)?;
            if !matches!(c, SketchCurve::Line(_) | SketchCurve::Arc(_)) {
                return Err(EditError::UnsupportedCurve {
                    tool,
                    kind: self.entity(id).expect("live").kind.name(),
                });
            }
        }
        if a == b {
            return Err(EditError::NoCorner);
        }
        let ends = [End::Start, End::End];
        let mut shared = None;
        for ea in ends {
            for eb in ends {
                if self.end_point(a, ea) == self.end_point(b, eb) {
                    shared = Some((ea, eb));
                }
            }
        }
        // Ends at the same position but different point entities count as shared too.
        if shared.is_none() {
            let tol = 10.0 * self.edit_tol();
            let (ca, cb) = (self.curve(a).expect("curve"), self.curve(b).expect("curve"));
            let (pa, pb) = (
                ca.end_points().expect("open"),
                cb.end_points().expect("open"),
            );
            for (ea, qa) in [(End::Start, pa.0), (End::End, pa.1)] {
                for (eb, qb) in [(End::Start, pb.0), (End::End, pb.1)] {
                    if (qa - qb).norm() <= tol {
                        shared = Some((ea, eb));
                    }
                }
            }
        }
        if shared.is_none() {
            // Two lines: meet at the crossing of their carriers.
            let (Some(SketchCurve::Line(la)), Some(SketchCurve::Line(lb))) =
                (self.curve(a), self.curve(b))
            else {
                return Err(EditError::NoCorner);
            };
            let (p, r) = (la.basis.origin, la.basis.direction);
            let (q, s) = (lb.basis.origin, lb.basis.direction);
            let den = r.perp(&s);
            if den.abs() <= 1e-12 * r.norm() * s.norm() {
                return Err(EditError::NoCorner);
            }
            let x = p + r * ((q - p).perp(&s) / den);
            let near = |line: &c360_geometry::Line2| {
                let t = (x - line.origin).dot(&line.direction) / line.direction.norm_squared();
                if t < 0.5 { End::Start } else { End::End }
            };
            let (ea, eb) = (near(&la.basis), near(&lb.basis));
            let pa = self.detach_end(a, ea, x, result);
            let old_b = self.end_point(b, eb).expect("open");
            self.set_end_point(b, eb, pa);
            result.modified_entity(b);
            self.remove_if_orphan(old_b, result);
            shared = Some((ea, eb));
        }
        let (ea, eb) = shared.expect("found");
        let leg = |s: &Sketch, id: EntityId, end: End| {
            let curve = s.curve(id).expect("curve");
            let d = curve.domain();
            let (t, sign) = if end == End::Start {
                (d.min, 1.0)
            } else {
                (d.max, -1.0)
            };
            let dir = curve.tangent_at(t) * sign;
            let n = dir.norm();
            (n > 0.0).then(|| Leg {
                id,
                end,
                curve,
                dir: dir / n,
            })
        };
        let la = leg(self, a, ea).ok_or(EditError::InvalidInput("zero-length curve"))?;
        let lb = leg(self, b, eb).ok_or(EditError::InvalidInput("zero-length curve"))?;
        Ok((la, lb))
    }

    /// Re-point both legs' corner ends at fresh points `ta`, `tb` and delete the old corner
    /// point(s) if nothing else uses them. Returns the new point ids.
    fn cut_corner(
        &mut self,
        la: &Leg,
        lb: &Leg,
        ta: Point2,
        tb: Point2,
        result: &mut EditResult,
    ) -> (EntityId, EntityId) {
        self.drop_end_constraints(la.id);
        self.drop_end_constraints(lb.id);
        let pa = self.detach_end(la.id, la.end, ta, result);
        let pb = self.detach_end(lb.id, lb.end, tb, result);
        (pa, pb)
    }

    /// Sketch fillet: round the corner where curves `a` and `b` (lines or arcs) meet with an
    /// arc of `radius` tangent to both, trimming them back to the tangent points (Fusion's
    /// Fillet). The fillet arc gets tangent constraints to both curves and a radius
    /// dimension. Returns the new arc as the last created entity.
    pub fn fillet(
        &mut self,
        a: EntityId,
        b: EntityId,
        radius: f64,
    ) -> Result<EditResult, EditError> {
        if !(radius > 0.0 && radius.is_finite()) {
            return Err(EditError::InvalidInput("fillet radius must be positive"));
        }
        let backup = self.clone();
        let mut result = EditResult::default();
        let out = self.fillet_inner(a, b, radius, &mut result);
        if out.is_err() {
            *self = backup;
        }
        out.map(|()| result)
    }

    fn fillet_inner(
        &mut self,
        a: EntityId,
        b: EntityId,
        radius: f64,
        result: &mut EditResult,
    ) -> Result<(), EditError> {
        let (la, lb) = self.corner_legs(a, b, "fillet", result)?;
        let corner = la.corner();
        let cross = la.dir.perp(&lb.dir);
        if cross.abs() <= 1e-9 {
            return Err(EditError::NoCorner);
        }
        // The fillet centre lies between the legs: left of A and right of B when B turns
        // left from A, and the mirror image otherwise.
        let oa = radius * cross.signum();
        let candidates = intersect(la.offset(oa), lb.offset(-oa));
        let mut best: Option<(f64, Point2, Point2, Point2)> = None;
        for c in candidates {
            let (ta, on_a) = la.foot(c);
            let (tb, on_b) = lb.foot(c);
            if !(on_a && on_b) {
                continue;
            }
            let d = (c - corner).norm();
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, c, ta, tb));
            }
        }
        let (_, c, ta, tb) = best.ok_or(EditError::TooLarge("the fillet radius"))?;
        let (pa, pb) = self.cut_corner(&la, &lb, ta, tb, result);
        let center = self.add_point(c);
        result.created.push(center);
        // Counter-clockwise the short way round.
        let (start, end) = if (ta - c).perp(&(tb - c)) > 0.0 {
            (pa, pb)
        } else {
            (pb, pa)
        };
        let arc = self.add_like(EntityKind::Arc { center, start, end }, a);
        result.created.push(arc);
        for c in [
            Constraint::Tangent(arc, a),
            Constraint::Tangent(arc, b),
            Constraint::Radius {
                curve: arc,
                value: radius.into(),
            },
        ] {
            let _ = self.add_constraint(c);
        }
        Ok(())
    }

    /// Sketch chamfer: cut the corner where lines `a` and `b` meet with a line from
    /// `distance_a` along `a` to `distance_b` along `b` (Fusion's Chamfer, distance–distance).
    /// Returns the new line as the last created entity.
    pub fn chamfer(
        &mut self,
        a: EntityId,
        b: EntityId,
        distance_a: f64,
        distance_b: f64,
    ) -> Result<EditResult, EditError> {
        if !(distance_a > 0.0
            && distance_b > 0.0
            && distance_a.is_finite()
            && distance_b.is_finite())
        {
            return Err(EditError::InvalidInput(
                "chamfer distances must be positive",
            ));
        }
        for id in [a, b] {
            let e = self
                .entity(id)
                .ok_or(crate::sketch::SketchError::UnknownEntity(id))?;
            if !matches!(e.kind, EntityKind::Line { .. }) {
                return Err(EditError::UnsupportedCurve {
                    tool: "chamfer",
                    kind: e.kind.name(),
                });
            }
        }
        let backup = self.clone();
        let mut result = EditResult::default();
        let out = (|| {
            let (la, lb) = self.corner_legs(a, b, "chamfer", &mut result)?;
            let corner = la.corner();
            let len = |l: &Leg| l.curve.length(l.curve.domain());
            if distance_a > len(&la) + 1e-12 || distance_b > len(&lb) + 1e-12 {
                return Err(EditError::TooLarge("the chamfer distance"));
            }
            if la.dir.perp(&lb.dir).abs() <= 1e-9 {
                return Err(EditError::NoCorner);
            }
            let ta = corner + la.dir * distance_a;
            let tb = corner + lb.dir * distance_b;
            let (pa, pb) = self.cut_corner(&la, &lb, ta, tb, &mut result);
            let line = self.add_like(EntityKind::Line { start: pa, end: pb }, a);
            result.created.push(line);
            Ok(())
        })();
        if out.is_err() {
            *self = backup;
        }
        out.map(|()| result)
    }
}

/// Intersections of two carriers.
fn intersect(a: Carrier, b: Carrier) -> Vec<Point2> {
    match (a, b) {
        (Carrier::Line { p, d: r }, Carrier::Line { p: q, d: s }) => {
            let den = r.perp(&s);
            if den.abs() <= 1e-14 {
                return vec![];
            }
            vec![p + r * ((q - p).perp(&s) / den)]
        }
        (Carrier::Line { p, d }, Carrier::Circle { c, r })
        | (Carrier::Circle { c, r }, Carrier::Line { p, d }) => {
            if r <= 0.0 {
                return vec![];
            }
            let u = d / d.norm();
            let s = (c - p).dot(&u);
            let foot = p + u * s;
            let h2 = r * r - (c - foot).norm_squared();
            if h2 < -1e-12 * r * r {
                return vec![];
            }
            let k = h2.max(0.0).sqrt();
            vec![foot - u * k, foot + u * k]
        }
        (Carrier::Circle { c: c1, r: r1 }, Carrier::Circle { c: c2, r: r2 }) => {
            if r1 <= 0.0 || r2 <= 0.0 {
                return vec![];
            }
            let v = c2 - c1;
            let d = v.norm();
            if d == 0.0 || d > r1 + r2 + 1e-12 || d < (r1 - r2).abs() - 1e-12 {
                return vec![];
            }
            let u = v / d;
            let x = (d * d + r1 * r1 - r2 * r2) / (2.0 * d);
            let h = (r1 * r1 - x * x).max(0.0).sqrt();
            let n = Vector2::new(-u.y, u.x);
            vec![c1 + u * x + n * h, c1 + u * x - n * h]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::assert_close;
    use crate::{ConstraintSolver, SolveRequest, SolveStatus, Solver};

    #[test]
    fn fillet_rectangle_corner() {
        let mut s = Sketch::default();
        let [bottom, right, ..] = s.add_rectangle(Point2::origin(), Point2::new(10.0, 6.0));
        let r = s.fillet(bottom, right, 2.0).unwrap();
        let arc = *r.created.last().unwrap();
        let c = s.curve(arc).unwrap();
        let SketchCurve::Arc(g) = &c else { panic!() };
        assert_close(g.basis.center, Point2::new(8.0, 2.0));
        assert!((g.basis.radius - 2.0).abs() < 1e-12);
        let (p, q) = c.end_points().unwrap();
        assert_close(p, Point2::new(8.0, 0.0));
        assert_close(q, Point2::new(10.0, 2.0));
        let (_, b_end) = s.curve(bottom).unwrap().end_points().unwrap();
        assert_close(b_end, Point2::new(8.0, 0.0));
        // Still one closed profile with the rounded corner, and the sketch solves.
        let profiles = s.profiles();
        assert_eq!(profiles.len(), 1);
        let expected = 60.0 - (4.0 - std::f64::consts::PI);
        assert!((profiles[0].area() - expected).abs() < 1e-2);
        let report = Solver::default().solve(&mut s, &SolveRequest::default());
        assert_eq!(report.status, SolveStatus::Solved);
        assert_close(
            s.curve(arc).unwrap().end_points().unwrap().0,
            Point2::new(8.0, 0.0),
        );
    }

    #[test]
    fn fillet_line_and_arc() {
        let mut s = Sketch::default();
        // A line into a quarter arc meeting at (5, 0) at a right-angle-ish corner.
        let l = s.add_line_between(Point2::new(0.0, 0.0), Point2::new(5.0, 0.0));
        let EntityKind::Line { end, .. } = s.entity(l).unwrap().kind else {
            unreachable!()
        };
        let c = s.add_point(Point2::new(5.0, 5.0));
        let top = s.add_point(Point2::new(10.0, 5.0));
        let arc = s
            .add_entity(crate::Entity::new(EntityKind::Arc {
                center: c,
                start: end,
                end: top,
            }))
            .unwrap();
        // That arc leaves (5,0) tangentially (+x), so the corner is smooth: no fillet.
        assert!(s.clone().fillet(l, arc, 1.0).is_err());
        // A line going up into the arc start makes a real corner.
        let l2 = s.add_line_between(Point2::new(5.0, -5.0), Point2::new(5.0, 0.0));
        s.remove_entity(l).unwrap();
        let EntityKind::Line { end: e2, .. } = s.entity(l2).unwrap().kind else {
            unreachable!()
        };
        s.entity_mut(arc).unwrap().kind = EntityKind::Arc {
            center: c,
            start: e2,
            end: top,
        };
        let r = s.fillet(l2, arc, 1.0).unwrap();
        let f = s.curve(*r.created.last().unwrap()).unwrap();
        let SketchCurve::Arc(g) = &f else { panic!() };
        // The corner opens outside the circle (down the line, along +x round the arc), so
        // the fillet is tangent to the line x = 5 and externally tangent to the circle.
        assert!((g.basis.center.x - 6.0).abs() < 1e-9);
        assert!(((g.basis.center - Point2::new(5.0, 5.0)).norm() - 6.0).abs() < 1e-9);
        let report = Solver::default().solve(&mut s, &SolveRequest::default());
        assert_eq!(report.status, SolveStatus::Solved);
    }

    #[test]
    fn fillet_too_large_leaves_sketch_unchanged() {
        let mut s = Sketch::default();
        let [bottom, right, ..] = s.add_rectangle(Point2::origin(), Point2::new(2.0, 1.0));
        let before = s.clone();
        assert_eq!(
            s.fillet(bottom, right, 5.0),
            Err(EditError::TooLarge("the fillet radius"))
        );
        assert_eq!(s, before);
    }

    #[test]
    fn fillet_crossing_lines_without_shared_end() {
        let mut s = Sketch::default();
        let a = s.add_line_between(Point2::new(0.0, 0.0), Point2::new(4.0, 0.0));
        let b = s.add_line_between(Point2::new(6.0, 1.0), Point2::new(6.0, 5.0));
        let r = s.fillet(a, b, 1.0).unwrap();
        let f = s.curve(*r.created.last().unwrap()).unwrap();
        let SketchCurve::Arc(g) = &f else { panic!() };
        assert_close(g.basis.center, Point2::new(5.0, 1.0));
    }

    #[test]
    fn chamfer_rectangle_corner() {
        let mut s = Sketch::default();
        let [bottom, right, ..] = s.add_rectangle(Point2::origin(), Point2::new(10.0, 6.0));
        let r = s.chamfer(bottom, right, 1.0, 2.0).unwrap();
        let line = *r.created.last().unwrap();
        let (p, q) = s.curve(line).unwrap().end_points().unwrap();
        assert_close(p, Point2::new(9.0, 0.0));
        assert_close(q, Point2::new(10.0, 2.0));
        let profiles = s.profiles();
        assert_eq!(profiles.len(), 1);
        assert!((profiles[0].area() - (60.0 - 1.0)).abs() < 1e-9);
    }
}
