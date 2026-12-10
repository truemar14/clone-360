//! Benchmark sketches, shared by the criterion bench and the scenario tests.

use c360_core_math::Point2;
use c360_sketch::{Constraint, EntityId, EntityKind, Sketch};

/// Deterministic jitter in [-1, 1].
fn jitter(i: usize) -> f64 {
    let x = (i as f64 * 12.9898).sin() * 43_758.545_3;
    2.0 * (x - x.floor()) - 1.0
}

fn add(s: &mut Sketch, c: Constraint) {
    s.add_constraint(c).expect("valid benchmark constraint");
}

fn ends(s: &Sketch, line: EntityId) -> (EntityId, EntityId) {
    match s.entity(line).expect("line").kind {
        EntityKind::Line { start, end } => (start, end),
        _ => unreachable!("not a line"),
    }
}

/// A chain of `units` dimensioned rectangles, each with a circle and a tangent line, joined
/// corner to corner: 12 constraints per unit, a realistic mix of substitutions (coincident,
/// horizontal, vertical) and equations. Fully constrained when `fix_first` is set.
///
/// Returns the sketch and a draggable point near the end of the chain.
pub fn mixed_chain(units: usize, fix_first: bool) -> (Sketch, EntityId) {
    let mut s = Sketch::default();
    let mut prev_corner: Option<EntityId> = None;
    let mut last = None;
    for u in 0..units {
        let j = |k: usize| 0.3 * jitter(u * 16 + k);
        let x = u as f64 * 10.0;
        let y = u as f64 * 4.0;
        let [bottom, right, _, _] = s.add_rectangle(
            Point2::new(x + j(0), y + j(1)),
            Point2::new(x + 10.0 + j(2), y + 4.0 + j(3)),
        );
        let (bl, _) = ends(&s, bottom);
        let (_, tr) = ends(&s, right);
        if let Some(prev) = prev_corner {
            add(&mut s, Constraint::Coincident(prev, bl));
        } else if fix_first {
            s.set_fixed(bl, true).expect("exists");
        }
        add(
            &mut s,
            Constraint::Length {
                line: bottom,
                value: 10.0.into(),
            },
        );
        add(
            &mut s,
            Constraint::Length {
                line: right,
                value: 4.0.into(),
            },
        );

        let circle = s.add_circle(
            Point2::new(x + 3.0 + j(4), y + 2.0 + j(5)),
            1.2 + 0.1 * j(6),
        );
        let EntityKind::Circle { center, .. } = s.entity(circle).expect("circle").kind else {
            unreachable!()
        };
        add(
            &mut s,
            Constraint::Radius {
                curve: circle,
                value: 1.25.into(),
            },
        );
        add(
            &mut s,
            Constraint::HorizontalDistance {
                a: bl,
                b: center,
                value: 3.0.into(),
            },
        );
        add(
            &mut s,
            Constraint::VerticalDistance {
                a: bl,
                b: center,
                value: 2.0.into(),
            },
        );

        // A line of fixed length from the top-right corner, tangent to the circle.
        let end = s.add_point(Point2::new(x + 2.0 + j(7), y + 3.2 + j(8)));
        let tangent = s.add_line(tr, end).expect("points exist");
        add(&mut s, Constraint::Tangent(tangent, circle));
        add(
            &mut s,
            Constraint::Length {
                line: tangent,
                value: 8.0.into(),
            },
        );
        prev_corner = Some(tr);
        last = Some(end);
    }
    (s, last.expect("at least one unit"))
}

/// A staircase of `units` quadrilaterals held square by perpendicular constraints and
/// attached to their predecessor by angle, distance and point-on-line constraints: 8
/// constraints per unit, none of which substitute away, all in one connected component. Fully constrained
/// when `fix_first` is set. This is the solver's worst case: one large coupled system.
pub fn coupled_chain(units: usize, fix_first: bool) -> (Sketch, EntityId) {
    let mut s = Sketch::default();
    let mut prev: Option<[EntityId; 4]> = None;
    let mut last = None;
    for u in 0..units {
        let j = |k: usize| 0.2 * jitter(u * 16 + k + 7);
        let (x, y) = (u as f64 * 6.0, u as f64);
        let pts = [
            Point2::new(x + j(0), y + j(1)),
            Point2::new(x + 6.0 + j(2), y + j(3)),
            Point2::new(x + 6.0 + j(4), y + 3.0 + j(5)),
            Point2::new(x + j(6), y + 3.0 + j(7)),
        ];
        let l = s.add_polyline(&pts, true);
        let lines = [l[0], l[1], l[2], l[3]];
        add(&mut s, Constraint::Perpendicular(lines[0], lines[1]));
        add(&mut s, Constraint::Perpendicular(lines[1], lines[2]));
        add(&mut s, Constraint::Perpendicular(lines[2], lines[3]));
        if u > 0 || !fix_first {
            add(
                &mut s,
                Constraint::Length {
                    line: lines[0],
                    value: 6.0.into(),
                },
            );
        }
        add(
            &mut s,
            Constraint::Length {
                line: lines[1],
                value: 3.0.into(),
            },
        );
        let (corner, _) = ends(&s, lines[0]);
        match prev {
            Some(p) => {
                let (_, prev_corner) = ends(&s, p[0]);
                add(
                    &mut s,
                    Constraint::Angle {
                        a: p[0],
                        b: lines[0],
                        value: 0.0.into(),
                    },
                );
                add(
                    &mut s,
                    Constraint::Distance {
                        a: prev_corner,
                        b: corner,
                        value: 1.0.into(),
                    },
                );
                add(&mut s, Constraint::Coincident(corner, p[1]));
            }
            None if fix_first => {
                s.set_fixed(lines[0], true).expect("exists");
            }
            None => {}
        }
        prev = Some(lines);
        last = Some(ends(&s, lines[2]).0);
    }
    (s, last.expect("at least one unit"))
}
