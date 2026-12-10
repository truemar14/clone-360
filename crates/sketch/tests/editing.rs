//! The M1 acceptance check for sketch editing: every tool on the bracket reference sketch,
//! with the sketch still solving and still giving sensible profiles afterwards.
//!
//! The bracket is an L-shaped plate (60 × 40 outer, 20 thick legs) with a mounting hole in
//! each leg and a construction centreline along the foot — built in code here until the
//! native file format can store it under `tests/models/sketch_bracket`.

use std::f64::consts::{PI, TAU};

use c360_core_math::{Point2, Vector2};
use c360_sketch::{
    CircularPattern, Constraint, ConstraintSolver, EntityId, EntityKind, RectangularPattern,
    Sketch, SolveRequest, SolveStatus, Solver,
};

struct Bracket {
    sketch: Sketch,
    /// Outline, counter-clockwise from the origin: bottom, right, inner top, inner right
    /// (vertical), top, left.
    outline: Vec<EntityId>,
    holes: [EntityId; 2],
    centerline: EntityId,
}

fn bracket() -> Bracket {
    let mut s = Sketch::default();
    let outline = s.add_polyline(
        &[
            Point2::new(0.0, 0.0),
            Point2::new(60.0, 0.0),
            Point2::new(60.0, 20.0),
            Point2::new(20.0, 20.0),
            Point2::new(20.0, 40.0),
            Point2::new(0.0, 40.0),
        ],
        true,
    );
    for (i, l) in outline.iter().enumerate() {
        let c = if i % 2 == 0 {
            Constraint::Horizontal(*l)
        } else {
            Constraint::Vertical(*l)
        };
        s.add_constraint(c).unwrap();
    }
    let h1 = s.add_circle(Point2::new(45.0, 10.0), 4.0);
    let h2 = s.add_circle(Point2::new(10.0, 30.0), 4.0);
    s.add_constraint(Constraint::Equal(h1, h2)).unwrap();
    let centerline = s.add_line_between(Point2::new(-5.0, 10.0), Point2::new(65.0, 10.0));
    s.set_construction(centerline, true).unwrap();
    Bracket {
        sketch: s,
        outline,
        holes: [h1, h2],
        centerline,
    }
}

fn solves(s: &mut Sketch) {
    let report = Solver::default().solve(s, &SolveRequest::default());
    assert_eq!(report.status, SolveStatus::Solved, "{report:?}");
    assert!(report.conflicting.is_empty(), "{report:?}");
}

/// Area of the largest profile.
fn plate_area(s: &Sketch) -> f64 {
    s.profiles().iter().map(|p| p.area()).fold(0.0, f64::max)
}

const PLATE: f64 = 60.0 * 20.0 + 20.0 * 20.0;
fn hole() -> f64 {
    PI * 16.0
}

#[test]
fn bracket_starts_with_three_profiles() {
    let b = bracket();
    let profiles = b.sketch.profiles();
    assert_eq!(profiles.len(), 3);
    assert!((plate_area(&b.sketch) - (PLATE - 2.0 * hole())).abs() < 0.05);
}

#[test]
fn fillet_and_chamfer_the_outer_corners() {
    let mut b = bracket();
    let s = &mut b.sketch;
    // Round the inner corner (between the foot's top and the upright's inner side).
    s.fillet(b.outline[2], b.outline[3], 5.0).unwrap();
    // Chamfer the top-left corner.
    s.chamfer(b.outline[4], b.outline[5], 3.0, 3.0).unwrap();
    let expected = PLATE - 2.0 * hole() + (25.0 - PI * 25.0 / 4.0) - 4.5;
    assert!((plate_area(s) - expected).abs() < 0.05, "{}", plate_area(s));
    solves(s);
}

#[test]
fn a_fillet_adds_no_redundant_constraints() {
    // Tangency at a shared end point used to be a distance equation with a vanishing
    // gradient there, which the solver reported as redundant.
    let mut b = bracket();
    let s = &mut b.sketch;
    s.fillet(b.outline[0], b.outline[1], 4.0).unwrap();
    let report = Solver::default().solve(s, &SolveRequest::default());
    assert_eq!(report.status, SolveStatus::Solved, "{report:?}");
    assert!(report.redundant.is_empty(), "{report:?}");
}

#[test]
fn trim_extend_and_break_the_centreline() {
    let mut b = bracket();
    let s = &mut b.sketch;
    // The centreline crosses the left side at x = 0, the right side at x = 60 and the hole
    // at 41 and 49. Trim off the overhang on the right.
    s.trim(b.centerline, Point2::new(63.0, 10.0)).unwrap();
    let (a, e) = s.curve(b.centerline).unwrap().end_points().unwrap();
    assert!((a - Point2::new(-5.0, 10.0)).norm() < 1e-9);
    assert!((e - Point2::new(60.0, 10.0)).norm() < 1e-9);
    // Break it at the left side and the first hole crossing.
    let r = s
        .break_curve(b.centerline, Point2::new(20.0, 10.0))
        .unwrap();
    assert_eq!(r.created_curves(s).count(), 2);
    // A short line inside the foot, extended up to the foot's top edge.
    let stub = s.add_line_between(Point2::new(30.0, 5.0), Point2::new(30.0, 8.0));
    s.extend(stub, Point2::new(30.0, 8.0)).unwrap();
    let (_, top) = s.curve(stub).unwrap().end_points().unwrap();
    // It stops at the centreline first.
    assert!((top - Point2::new(30.0, 10.0)).norm() < 1e-9);
    // Construction geometry does not change the profiles.
    assert_eq!(s.profiles().len(), 3);
    solves(s);
}

#[test]
fn trim_a_slot_into_the_foot() {
    let mut b = bracket();
    let s = &mut b.sketch;
    // Two vertical lines across the foot's bottom edge, then trim the edge between them
    // and the lines' outer overhangs: an open notch.
    let l1 = s.add_line_between(Point2::new(30.0, -5.0), Point2::new(30.0, 6.0));
    let l2 = s.add_line_between(Point2::new(36.0, -5.0), Point2::new(36.0, 6.0));
    let cap = s.add_line_between(Point2::new(28.0, 6.0), Point2::new(38.0, 6.0));
    s.trim(b.outline[0], Point2::new(33.0, 0.0)).unwrap();
    s.trim(l1, Point2::new(30.0, -3.0)).unwrap();
    s.trim(l2, Point2::new(36.0, -3.0)).unwrap();
    s.trim(cap, Point2::new(29.0, 6.0)).unwrap();
    s.trim(cap, Point2::new(37.0, 6.0)).unwrap();
    let expected = PLATE - 2.0 * hole() - 36.0;
    assert!((plate_area(s) - expected).abs() < 0.05, "{}", plate_area(s));
    solves(s);
}

#[test]
fn offset_the_outline() {
    let mut b = bracket();
    let s = &mut b.sketch;
    let r = s.offset(&b.outline, 2.0).unwrap();
    assert_eq!(r.created_curves(s).count(), 6);
    // Sharp corners stay sharp: the foot's outer corner moves to (62, -2) and the inner
    // (concave) corner to (22, 22).
    let corners: Vec<Point2> = r.created.iter().filter_map(|id| s.point(*id)).collect();
    assert!(
        corners
            .iter()
            .any(|p| (p - Point2::new(62.0, -2.0)).norm() < 1e-9)
    );
    assert!(
        corners
            .iter()
            .any(|p| (p - Point2::new(22.0, 22.0)).norm() < 1e-9)
    );
    solves(s);
    let holes_offset = s.offset(&b.holes, -1.0).unwrap();
    assert_eq!(holes_offset.created_curves(s).count(), 2);
}

#[test]
fn mirror_and_pattern_the_holes() {
    let mut b = bracket();
    let s = &mut b.sketch;
    // Mirror the lower hole about a vertical construction line at x = 30.
    let axis = s.add_line_between(Point2::new(30.0, -5.0), Point2::new(30.0, 45.0));
    s.set_construction(axis, true).unwrap();
    s.set_fixed(axis, true).unwrap();
    let r = s.mirror(&[b.holes[0]], axis).unwrap();
    let mirrored = r.created_curves(s).next().unwrap();
    let EntityKind::Circle { center, radius } = s.entity(mirrored).unwrap().kind else {
        panic!()
    };
    assert!((s.point(center).unwrap() - Point2::new(15.0, 10.0)).norm() < 1e-9);
    assert_eq!(radius, 4.0);

    // A row of four 3 mm holes along the bottom of the foot.
    let small = s.add_circle(Point2::new(28.0, 3.0), 1.5);
    let row = s
        .rectangular_pattern(&[small], &RectangularPattern::linear(Vector2::x(), 4, 6.0))
        .unwrap();
    assert_eq!(row.created_curves(s).count(), 3);
    // A bolt circle of six around the upper hole.
    let bolt = s.add_circle(Point2::new(10.0, 36.0), 0.8);
    let ring = s
        .circular_pattern(
            &[bolt],
            &CircularPattern {
                center: Point2::new(10.0, 30.0),
                count: 6,
                total_angle: TAU,
            },
        )
        .unwrap();
    assert_eq!(ring.created_curves(s).count(), 5);
    // The bolt circle at 180° sits at (10, 24).
    let found = ring
        .created_curves(s)
        .any(|id| match s.entity(id).unwrap().kind {
            EntityKind::Circle { center, .. } => {
                (s.point(center).unwrap() - Point2::new(10.0, 24.0)).norm() < 1e-9
            }
            _ => false,
        });
    assert!(found);
    // 3 original profiles + mirrored hole + 4 small + 6 bolt holes.
    assert_eq!(s.profiles().len(), 3 + 1 + 4 + 6);
    solves(s);
}
