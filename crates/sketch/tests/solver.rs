//! End-to-end solver tests: build a sketch, solve, check the geometry.

use c360_core_math::Point2;
use c360_sketch::{
    Constraint, ConstraintSolver, Dimension, EntityId, EntityKind, Sketch, SkipReason, SolveReport,
    SolveRequest, SolveStatus, Solver,
};

const EPS: f64 = 1e-8;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn solve(s: &mut Sketch) -> SolveReport {
    Solver::default().solve(s, &SolveRequest::default())
}

fn pt(s: &Sketch, id: EntityId) -> Point2 {
    s.point(id).expect("point")
}

fn line_pts(s: &Sketch, line: EntityId) -> (EntityId, EntityId) {
    match s.entity(line).unwrap().kind {
        EntityKind::Line { start, end } => (start, end),
        ref k => panic!("not a line: {k:?}"),
    }
}

fn line_vec(s: &Sketch, line: EntityId) -> (Point2, Point2) {
    let (a, b) = line_pts(s, line);
    (pt(s, a), pt(s, b))
}

fn len(s: &Sketch, line: EntityId) -> f64 {
    let (a, b) = line_vec(s, line);
    (b - a).norm()
}

fn add(s: &mut Sketch, c: Constraint) -> c360_sketch::ConstraintId {
    s.add_constraint(c).expect("valid constraint")
}

/// Rectangle with a fixed corner and two dimensions: exact size, fully constrained.
fn dimensioned_rectangle() -> (Sketch, [EntityId; 4]) {
    let mut s = Sketch::default();
    let lines = s.add_rectangle(p(0.3, -0.2), p(8.7, 4.4));
    let (corner, _) = line_pts(&s, lines[0]);
    s.set_fixed(corner, true).unwrap();
    add(
        &mut s,
        Constraint::Length {
            line: lines[0],
            value: 10.0.into(),
        },
    );
    add(
        &mut s,
        Constraint::Length {
            line: lines[1],
            value: 5.0.into(),
        },
    );
    (s, lines)
}

#[test]
fn rectangle_solves_to_exact_dimensions() {
    let (mut s, lines) = dimensioned_rectangle();
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved, "{r:?}");
    assert_eq!(r.dof, Some(0));
    assert!(r.redundant.is_empty() && r.conflicting.is_empty());
    assert!(r.under_constrained.is_empty(), "{:?}", r.under_constrained);
    let corners: Vec<Point2> = lines.iter().map(|l| pt(&s, line_pts(&s, *l).0)).collect();
    let expected = [p(0.3, -0.2), p(10.3, -0.2), p(10.3, 4.8), p(0.3, 4.8)];
    for (c, e) in corners.iter().zip(expected) {
        assert!((c - e).norm() < EPS, "{c} vs {e}");
    }
}

#[test]
fn unconstrained_rectangle_reports_dof_and_free_entities() {
    let mut s = Sketch::default();
    let lines = s.add_rectangle(p(0.0, 0.0), p(2.0, 1.0));
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved);
    // 8 coordinates - 4 horizontal/vertical constraints.
    assert_eq!(r.dof, Some(4));
    assert!(lines.iter().all(|l| !r.is_fully_constrained(*l)));
}

#[test]
fn drag_keeps_constraints_and_follows_the_cursor() {
    let mut s = Sketch::default();
    let lines = s.add_rectangle(p(0.0, 0.0), p(10.0, 5.0));
    add(
        &mut s,
        Constraint::Length {
            line: lines[0],
            value: 10.0.into(),
        },
    );
    add(
        &mut s,
        Constraint::Length {
            line: lines[1],
            value: 5.0.into(),
        },
    );
    let (corner, _) = line_pts(&s, lines[2]); // top-right corner
    let solver = Solver::default();
    let mut target = pt(&s, corner);
    for step in 0..20 {
        target += c360_core_math::Vector2::new(0.7, -0.3 + 0.05 * step as f64);
        let r = solver.solve(&mut s, &SolveRequest::drag(&[(corner, target)]));
        assert_eq!(r.status, SolveStatus::Solved, "{r:?}");
        assert!(
            r.iterations <= 10,
            "warm start should converge quickly: {}",
            r.iterations
        );
        // The rectangle can translate, so the dragged corner reaches the cursor exactly.
        assert!((pt(&s, corner) - target).norm() < 1e-4);
        assert!((len(&s, lines[0]) - 10.0).abs() < EPS);
        assert!((len(&s, lines[1]) - 5.0).abs() < EPS);
        let (a, b) = line_vec(&s, lines[0]);
        assert!((a.y - b.y).abs() < EPS, "bottom stays horizontal");
    }
}

#[test]
fn drag_against_fixed_geometry_moves_the_free_part_only() {
    let mut s = Sketch::default();
    let a = s.add_point(p(0.0, 0.0));
    s.set_fixed(a, true).unwrap();
    let b = s.add_point(p(3.0, 0.0));
    let l = s.add_line(a, b).unwrap();
    add(
        &mut s,
        Constraint::Length {
            line: l,
            value: 3.0.into(),
        },
    );
    // Drag b toward (0, 10): it can only swing around a on the circle of radius 3.
    let r = Solver::default().solve(&mut s, &SolveRequest::drag(&[(b, p(0.0, 10.0))]));
    assert_eq!(r.status, SolveStatus::Solved);
    let q = pt(&s, b);
    assert!((q.coords.norm() - 3.0).abs() < EPS);
    assert!(q.y > 2.9, "b swung toward the cursor: {q}");
    assert_eq!(pt(&s, a), p(0.0, 0.0));
}

#[test]
fn conflicting_dimension_is_reported_and_sketch_untouched() {
    let (mut s, lines) = dimensioned_rectangle();
    assert_eq!(solve(&mut s).status, SolveStatus::Solved);
    let before = s.clone();
    let top = add(
        &mut s,
        Constraint::Length {
            line: lines[2],
            value: 12.0.into(),
        },
    );
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::OverConstrained, "{r:?}");
    assert_eq!(r.conflicting, vec![top]);
    assert_eq!(
        s.entities().collect::<Vec<_>>(),
        before.entities().collect::<Vec<_>>()
    );
}

#[test]
fn consistent_duplicate_dimension_is_redundant() {
    let (mut s, lines) = dimensioned_rectangle();
    let top = add(
        &mut s,
        Constraint::Length {
            line: lines[2],
            value: 10.0.into(),
        },
    );
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved, "{r:?}");
    assert_eq!(r.redundant, vec![top]);
    assert_eq!(r.dof, Some(0));
}

#[test]
fn redundant_substitution_is_reported() {
    let mut s = Sketch::default();
    let lines = s.add_rectangle(p(0.0, 0.0), p(2.0, 1.0));
    let (a, b) = line_pts(&s, lines[0]);
    // The bottom line is already horizontal.
    let extra = add(&mut s, Constraint::HorizontalPoints(a, b));
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved);
    assert_eq!(r.redundant, vec![extra]);
}

#[test]
fn conflicting_fixed_points_are_reported() {
    let mut s = Sketch::default();
    let a = s.add_point(p(0.0, 0.0));
    let b = s.add_point(p(1.0, 0.0));
    s.set_fixed(a, true).unwrap();
    s.set_fixed(b, true).unwrap();
    let c = add(&mut s, Constraint::Coincident(a, b));
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::OverConstrained);
    assert_eq!(r.conflicting, vec![c]);
}

#[test]
fn coincident_points_merge() {
    let mut s = Sketch::default();
    let l1 = s.add_line_between(p(0.0, 0.0), p(1.0, 0.0));
    let l2 = s.add_line_between(p(1.2, 0.1), p(2.0, 1.0));
    let (_, e1) = line_pts(&s, l1);
    let (s2, _) = line_pts(&s, l2);
    add(&mut s, Constraint::Coincident(e1, s2));
    assert_eq!(solve(&mut s).status, SolveStatus::Solved);
    assert!((pt(&s, e1) - pt(&s, s2)).norm() < EPS);
    assert!((pt(&s, e1) - p(1.1, 0.05)).norm() < EPS, "meets halfway");
}

#[test]
fn horizontal_and_vertical_distance_keep_their_side() {
    let mut s = Sketch::default();
    let a = s.add_point(p(5.0, 5.0));
    let b = s.add_point(p(1.0, 9.0));
    add(
        &mut s,
        Constraint::HorizontalDistance {
            a,
            b,
            value: 2.0.into(),
        },
    );
    add(
        &mut s,
        Constraint::VerticalDistance {
            a,
            b,
            value: 3.0.into(),
        },
    );
    assert_eq!(solve(&mut s).status, SolveStatus::Solved);
    let (pa, pb) = (pt(&s, a), pt(&s, b));
    assert!((pa.x - pb.x - 2.0).abs() < EPS);
    assert!((pb.y - pa.y - 3.0).abs() < EPS);
}

#[test]
fn point_distances() {
    let mut s = Sketch::default();
    let a = s.add_point(p(0.0, 0.0));
    let b = s.add_point(p(1.0, 1.0));
    s.set_fixed(a, true).unwrap();
    add(
        &mut s,
        Constraint::Distance {
            a,
            b,
            value: 5.0.into(),
        },
    );
    let l = s.add_line_between(p(-1.0, 3.0), p(4.0, 3.5));
    let c = s.add_point(p(2.0, 0.5));
    add(
        &mut s,
        Constraint::Distance {
            a: c,
            b: l,
            value: 1.0.into(),
        },
    );
    assert_eq!(solve(&mut s).status, SolveStatus::Solved);
    assert!((pt(&s, b).coords.norm() - 5.0).abs() < EPS);
    let (l0, l1) = line_vec(&s, l);
    let d = l1 - l0;
    let dist = (d.x * (pt(&s, c).y - l0.y) - d.y * (pt(&s, c).x - l0.x)) / d.norm();
    assert!(
        (dist - (-1.0)).abs() < EPS,
        "c stays below the line: {dist}"
    );
}

#[test]
fn parameter_expressions_resolve_through_callback() {
    let mut s = Sketch::default();
    let lines = s.add_rectangle(p(0.0, 0.0), p(3.0, 2.0));
    add(
        &mut s,
        Constraint::Length {
            line: lines[0],
            value: "width".into(),
        },
    );
    let h = add(
        &mut s,
        Constraint::Length {
            line: lines[1],
            value: "width / 2".into(),
        },
    );
    let params = |e: &str| match e {
        "width" => Some(40.0),
        "width / 2" => Some(20.0),
        _ => None,
    };
    let r = Solver::default().solve(&mut s, &SolveRequest::with_parameters(&params));
    assert_eq!(r.status, SolveStatus::Solved);
    assert!((len(&s, lines[0]) - 40.0).abs() < EPS);
    assert!((len(&s, lines[1]) - 20.0).abs() < EPS);

    s.set_dimension(h, Dimension::Expression("depth".into()))
        .unwrap();
    let r = Solver::default().solve(&mut s, &SolveRequest::with_parameters(&params));
    assert_eq!(
        r.skipped,
        vec![(h, SkipReason::UnresolvedParameter("depth".into()))]
    );
}

#[test]
fn independent_components_solve_separately() {
    let mut s = Sketch::default();
    for i in 0..5 {
        let x = f64::from(i) * 20.0;
        let lines = s.add_rectangle(p(x, 0.0), p(x + 3.0, 2.0));
        add(
            &mut s,
            Constraint::Length {
                line: lines[0],
                value: (4.0 + f64::from(i)).into(),
            },
        );
    }
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved);
    assert_eq!(r.dof, Some(5 * 3));
}

#[test]
fn running_out_of_iterations_is_a_failure_not_a_conflict() {
    let mut s = Sketch::default();
    let l = s.add_line_between(p(0.0, 0.0), p(1.0, 0.3));
    let m = s.add_line_between(p(0.0, 2.0), p(3.0, 2.5));
    add(
        &mut s,
        Constraint::Length {
            line: l,
            value: 5.0.into(),
        },
    );
    let dup = add(
        &mut s,
        Constraint::Length {
            line: l,
            value: 5.0.into(),
        },
    );
    add(
        &mut s,
        Constraint::Angle {
            a: l,
            b: m,
            value: 1.0.into(),
        },
    );
    let solver = Solver::new(c360_sketch::SolverConfig {
        max_iterations: 1,
        ..Default::default()
    });
    let r = solver.solve(&mut s, &SolveRequest::default());
    assert_eq!(r.status, SolveStatus::Failed, "{r:?}");
    assert!(r.conflicting.is_empty());
    // With enough iterations the duplicate is merely redundant.
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved);
    assert_eq!(r.redundant, vec![dup]);
}

#[test]
fn zero_distance_pins_both_coordinates() {
    let mut s = Sketch::default();
    let a = s.add_point(p(0.0, 0.0));
    s.set_fixed(a, true).unwrap();
    let b = s.add_point(p(1.0, 2.0));
    add(
        &mut s,
        Constraint::Distance {
            a,
            b,
            value: 0.0.into(),
        },
    );
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved);
    assert_eq!(r.dof, Some(0));
    assert!(r.is_fully_constrained(b));
    assert!((pt(&s, b) - p(0.0, 0.0)).norm() < EPS);
}

#[test]
fn partially_new_substitution_is_not_redundant() {
    let mut s = Sketch::default();
    let a = s.add_point(p(0.0, 0.0));
    let b = s.add_point(p(1.0, 0.0));
    add(&mut s, Constraint::HorizontalPoints(a, b));
    add(&mut s, Constraint::Coincident(a, b));
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved);
    assert!(r.redundant.is_empty(), "{r:?}");
    assert_eq!(pt(&s, a), pt(&s, b));
}

#[test]
fn unsupported_tangent_combinations_are_rejected_up_front() {
    let mut s = Sketch::default();
    let e = s.add_ellipse(p(0.0, 0.0), 3.0, 1.0, 0.0);
    let c = s.add_circle(p(5.0, 0.0), 1.0);
    let l1 = s.add_line_between(p(0.0, 0.0), p(1.0, 0.0));
    let l2 = s.add_line_between(p(1.0, 0.0), p(2.0, 1.0));
    let arc = s.add_arc(p(0.0, 5.0), p(1.0, 5.0), p(0.0, 6.0));
    assert!(s.add_constraint(Constraint::Tangent(e, c)).is_err());
    assert!(s.add_constraint(Constraint::Tangent(l1, l2)).is_err());
    assert!(s.add_constraint(Constraint::Curvature(l1, arc)).is_err());
    assert!(s.add_constraint(Constraint::Tangent(l1, e)).is_ok());
}

#[test]
fn broken_references_are_skipped_not_panics() {
    let mut s = Sketch::default();
    let l = s.add_line_between(p(0.0, 0.0), p(1.0, 0.3));
    let h = add(&mut s, Constraint::Horizontal(l));
    let len = add(
        &mut s,
        Constraint::Length {
            line: l,
            value: 2.0.into(),
        },
    );
    // Repoint the line at an id that does not exist.
    if let EntityKind::Line { end, .. } = &mut s.entity_mut(l).unwrap().kind {
        *end = EntityId(999);
    }
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved);
    assert_eq!(
        r.skipped,
        vec![
            (h, SkipReason::InvalidReference),
            (len, SkipReason::InvalidReference)
        ]
    );
}

#[test]
fn inconsistent_fixed_arc_is_reported() {
    let mut s = Sketch::default();
    let arc = s.add_arc(p(0.0, 0.0), p(2.0, 0.0), p(0.0, 3.0));
    s.set_fixed(arc, true).unwrap();
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::OverConstrained);
    assert_eq!(r.inconsistent, vec![arc]);
}

#[test]
fn arc_midpoint_has_no_antipodal_branch() {
    for (start, end) in [(p(2.0, 0.0), p(0.0, 2.0)), (p(0.0, 2.0), p(2.0, 0.0))] {
        let mut s = Sketch::default();
        let arc = s.add_arc(p(0.0, 0.0), start, end);
        s.set_fixed(arc, true).unwrap();
        // Drawn on the far side of the circle from the arc's midpoint (for the short arc).
        let m = s.add_point(p(-1.6, -1.2));
        add(
            &mut s,
            Constraint::Midpoint {
                point: m,
                curve: arc,
            },
        );
        assert_eq!(solve(&mut s).status, SolveStatus::Solved);
        let q = pt(&s, m);
        let expected = if start.x > 0.0 {
            p(2f64.sqrt(), 2f64.sqrt()) // quarter arc: midpoint at 45 degrees
        } else {
            p(-(2f64.sqrt()), -(2f64.sqrt())) // three-quarter arc: midpoint at 225 degrees
        };
        assert!((q - expected).norm() < EPS, "{q} vs {expected}");
    }
}

#[test]
fn constraint_with_one_trivial_row_is_not_redundant() {
    let mut s = Sketch::default();
    let l = s.add_polyline(&[p(0.0, 0.0), p(2.0, 0.1), p(4.0, 0.5)], false);
    let r0 = solve(&mut s);
    assert_eq!(r0.dof, Some(6));
    // The shared endpoint's row is trivially satisfied; the other removes a DOF.
    add(&mut s, Constraint::Collinear(l[0], l[1]));
    let r = solve(&mut s);
    assert_eq!(r.dof, Some(5));
    assert!(r.redundant.is_empty(), "{r:?}");
}

#[test]
fn the_newest_constraint_is_blamed_even_for_substitutions() {
    let mut s = Sketch::default();
    let l1 = s.add_line_between(p(0.0, 0.0), p(3.0, 0.2));
    let l2 = s.add_line_between(p(0.0, 2.0), p(3.0, 2.3));
    add(&mut s, Constraint::Horizontal(l1));
    add(&mut s, Constraint::Parallel(l1, l2));
    let newest = add(&mut s, Constraint::Horizontal(l2));
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved);
    assert_eq!(r.redundant, vec![newest]);
}

#[test]
fn tangent_at_a_shared_endpoint_does_not_fold_into_a_cusp() {
    let mut s = Sketch::default();
    let spline = s
        .add_spline(&[p(0.0, 0.0), p(2.0, 1.0), p(4.0, 1.0), p(6.0, 0.0)], 3)
        .unwrap();
    let EntityKind::Spline {
        ref control_points, ..
    } = s.entity(spline).unwrap().kind
    else {
        unreachable!()
    };
    let (c0, c1) = (control_points[0], control_points[1]);
    // The line leaves the joint at a small angle to the spline's first leg: the nearest
    // "parallel" configuration is a cusp, the smooth one is on the other side.
    let a = s.add_point(p(3.0, 1.0));
    let line = s.add_line(a, c0).unwrap();
    s.set_fixed(c0, true).unwrap();
    s.set_fixed(c1, true).unwrap();
    add(&mut s, Constraint::Tangent(line, spline));
    assert_eq!(solve(&mut s).status, SolveStatus::Solved);
    let into_joint = pt(&s, c0) - pt(&s, a); // line direction arriving at the joint
    let leg = pt(&s, c1) - pt(&s, c0); // spline direction leaving it
    assert!(into_joint.normalize().dot(&leg.normalize()) > 1.0 - 1e-9);
}

#[test]
fn degenerate_geometry_does_not_poison_the_solve() {
    let mut s = Sketch::default();
    let l1 = s.add_line_between(p(0.0, 0.0), p(1.0, 0.0));
    let l2 = s.add_line_between(p(0.0, 2.0), p(3.0, 2.5));
    let (a, b) = line_pts(&s, l1);
    add(&mut s, Constraint::Coincident(a, b));
    add(&mut s, Constraint::Parallel(l1, l2));
    let c = s.add_circle(p(10.0, 0.0), 1.0);
    add(
        &mut s,
        Constraint::Radius {
            curve: c,
            value: 2.0.into(),
        },
    );
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved, "{r:?}");
    assert!(
        matches!(s.entity(c).unwrap().kind, EntityKind::Circle { radius, .. } if (radius - 2.0).abs() < EPS)
    );
}

#[test]
fn coincidence_between_fixed_points_still_connects_curves() {
    let mut s = Sketch::default();
    let line = s.add_line_between(p(-3.0, 0.0), p(0.0, 0.0));
    s.set_fixed(line, true).unwrap();
    let spline = s
        .add_spline(&[p(0.0, 0.0), p(1.0, 0.0), p(2.0, 1.0), p(3.0, 1.0)], 3)
        .unwrap();
    let EntityKind::Spline {
        ref control_points, ..
    } = s.entity(spline).unwrap().kind
    else {
        unreachable!()
    };
    let first = control_points[0];
    s.set_fixed(first, true).unwrap();
    let (_, end) = line_pts(&s, line);
    add(&mut s, Constraint::Coincident(end, first));
    add(&mut s, Constraint::Tangent(line, spline));
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved);
    assert!(r.skipped.is_empty(), "{r:?}");
}

#[test]
fn fixed_geometry_tolerance_is_consistent() {
    for coincident in [true, false] {
        let mut s = Sketch::default();
        let a = s.add_point(p(0.0, 0.0));
        let b = s.add_point(p(5e-10, 0.0));
        s.set_fixed(a, true).unwrap();
        s.set_fixed(b, true).unwrap();
        let c = if coincident {
            add(&mut s, Constraint::Coincident(a, b))
        } else {
            add(
                &mut s,
                Constraint::Distance {
                    a,
                    b,
                    value: 0.0.into(),
                },
            )
        };
        let r = solve(&mut s);
        assert_eq!(r.status, SolveStatus::Solved, "{r:?}");
        assert_eq!(r.redundant, vec![c]);
    }
}

#[test]
fn conflict_through_a_merged_fixed_point_blames_the_newest_constraint() {
    for distance_first in [false, true] {
        let mut s = Sketch::default();
        let f = s.add_point(p(0.0, 0.0));
        let g = s.add_point(p(5.0, 0.0));
        s.set_fixed(f, true).unwrap();
        s.set_fixed(g, true).unwrap();
        let q = s.add_point(p(1.0, 1.0));
        let (first, second) = if distance_first {
            let d = add(
                &mut s,
                Constraint::Distance {
                    a: q,
                    b: g,
                    value: 10.0.into(),
                },
            );
            (d, add(&mut s, Constraint::Coincident(q, f)))
        } else {
            let c = add(&mut s, Constraint::Coincident(q, f));
            (
                c,
                add(
                    &mut s,
                    Constraint::Distance {
                        a: q,
                        b: g,
                        value: 10.0.into(),
                    },
                ),
            )
        };
        let r = solve(&mut s);
        assert_eq!(r.status, SolveStatus::OverConstrained, "{r:?}");
        assert_eq!(r.conflicting, vec![second], "first was {first:?}");
    }
}

#[test]
fn conflicting_substitution_is_blamed_not_marked_redundant() {
    let mut s = Sketch::default();
    let l1 = s.add_line_between(p(0.0, 0.0), p(3.0, 0.2));
    let l2 = s.add_line_between(p(0.0, 2.0), p(3.0, 3.0));
    add(
        &mut s,
        Constraint::Angle {
            a: l1,
            b: l2,
            value: 0.5.into(),
        },
    );
    add(&mut s, Constraint::Horizontal(l1));
    let newest = add(&mut s, Constraint::Horizontal(l2));
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::OverConstrained, "{r:?}");
    assert_eq!(r.conflicting, vec![newest]);
    assert!(r.redundant.is_empty());
}

#[test]
fn tolerance_close_fixed_points_are_not_moved() {
    let mut s = Sketch::default();
    let a = s.add_point(p(0.0, 0.0));
    let b = s.add_point(p(5e-10, 0.0));
    s.set_fixed(a, true).unwrap();
    s.set_fixed(b, true).unwrap();
    add(&mut s, Constraint::Coincident(a, b));
    assert_eq!(solve(&mut s).status, SolveStatus::Solved);
    assert_eq!(pt(&s, b), p(5e-10, 0.0));
}

#[test]
fn failed_drag_frame_is_rejected_without_analysis() {
    let mut s = Sketch::default();
    let a = s.add_point(p(0.0, 0.0));
    let b = s.add_point(p(3.0, 0.0));
    s.set_fixed(a, true).unwrap();
    s.set_fixed(b, true).unwrap();
    let q = s.add_point(p(1.0, 1.0));
    add(
        &mut s,
        Constraint::Distance {
            a: q,
            b: a,
            value: 1.0.into(),
        },
    );
    add(
        &mut s,
        Constraint::Distance {
            a: q,
            b,
            value: 1.0.into(),
        },
    ); // unreachable
    let r = Solver::default().solve(&mut s, &SolveRequest::drag(&[(q, p(1.5, 0.5))]));
    assert_ne!(r.status, SolveStatus::Solved);
    assert_eq!(r.dof, None);
    assert_eq!(pt(&s, q), p(1.0, 1.0));
}

#[test]
fn unreachable_distances_conflict_at_a_degenerate_minimum() {
    let mut s = Sketch::default();
    let a = s.add_point(p(0.0, 0.0));
    let b = s.add_point(p(3.0, 0.0));
    s.set_fixed(a, true).unwrap();
    s.set_fixed(b, true).unwrap();
    let q = s.add_point(p(1.0, 1.0));
    add(
        &mut s,
        Constraint::Distance {
            a: q,
            b: a,
            value: 1.0.into(),
        },
    );
    let newest = add(
        &mut s,
        Constraint::Distance {
            a: q,
            b,
            value: 1.0.into(),
        },
    );
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::OverConstrained, "{r:?}");
    assert_eq!(r.conflicting, vec![newest]);
    assert_eq!(pt(&s, q), p(1.0, 1.0));
}

#[test]
fn triangle_inequality_violation_conflicts() {
    let mut s = Sketch::default();
    let lines = s.add_polyline(&[p(0.0, 0.0), p(4.0, 0.0), p(1.0, 2.0)], true);
    let (corner, _) = line_pts(&s, lines[0]);
    s.set_fixed(corner, true).unwrap();
    add(
        &mut s,
        Constraint::Length {
            line: lines[0],
            value: 5.0.into(),
        },
    );
    add(
        &mut s,
        Constraint::Length {
            line: lines[1],
            value: 1.0.into(),
        },
    );
    let newest = add(
        &mut s,
        Constraint::Length {
            line: lines[2],
            value: 1.0.into(),
        },
    );
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::OverConstrained, "{r:?}");
    assert_eq!(r.conflicting, vec![newest]);
}

#[test]
fn dimension_on_degenerate_geometry_solves() {
    let mut s = Sketch::default();
    let a = s.add_point(p(1.0, 1.0));
    let b = s.add_point(p(1.0, 1.0));
    add(
        &mut s,
        Constraint::Distance {
            a,
            b,
            value: 5.0.into(),
        },
    );
    let line = s.add_line_between(p(2.0, 2.0), p(2.0, 2.0));
    add(
        &mut s,
        Constraint::Length {
            line,
            value: 3.0.into(),
        },
    );
    let r = solve(&mut s);
    assert_eq!(r.status, SolveStatus::Solved, "{r:?}");
    assert!(((pt(&s, b) - pt(&s, a)).norm() - 5.0).abs() < EPS);
    assert!((len(&s, line) - 3.0).abs() < EPS);
    assert!(r.conflicting.is_empty());
}

#[test]
fn sketch_far_from_the_origin_solves() {
    for offset in [1e6, 1e7] {
        let mut s = Sketch::default();
        let lines = s.add_rectangle(p(offset, offset), p(offset + 8.7, offset + 4.4));
        add(
            &mut s,
            Constraint::Length {
                line: lines[0],
                value: 10.0.into(),
            },
        );
        add(
            &mut s,
            Constraint::Length {
                line: lines[1],
                value: 5.0.into(),
            },
        );
        let r = solve(&mut s);
        assert_eq!(r.status, SolveStatus::Solved, "offset {offset}: {r:?}");
        assert_eq!(r.dof, Some(2));
        assert!(r.redundant.is_empty(), "{r:?}");
        assert!((len(&s, lines[0]) - 10.0).abs() < 1e-6);
    }
}

#[test]
fn scale_tests_ignore_distance_from_origin_and_unrelated_geometry() {
    for (offset, big_circle) in [(1e5, false), (0.0, true), (1e6, true)] {
        let mut s = Sketch::default();
        if big_circle {
            s.add_circle(p(-5e6, 0.0), 1e6);
        }
        let a = s.add_point(p(offset, 0.0));
        let b = s.add_point(p(offset + 3.0, 0.0));
        s.set_fixed(a, true).unwrap();
        s.set_fixed(b, true).unwrap();
        let q = s.add_point(p(offset + 1.0, 1.0));
        add(
            &mut s,
            Constraint::Distance {
                a: q,
                b: a,
                value: 1.0.into(),
            },
        );
        let newest = add(
            &mut s,
            Constraint::Distance {
                a: q,
                b,
                value: 1.0.into(),
            },
        );
        let r = solve(&mut s);
        assert_eq!(
            r.status,
            SolveStatus::OverConstrained,
            "{offset} {big_circle}: {r:?}"
        );
        assert_eq!(r.conflicting, vec![newest]);
    }
}

#[test]
fn unrelated_huge_values_keep_angles_precise() {
    let mut s = Sketch::default();
    s.add_circle(p(0.0, 0.0), 1e8);
    let l1 = s.add_line_between(p(0.0, 0.0), p(3.0, 0.1));
    let l2 = s.add_line_between(p(0.0, 1.0), p(2.0, 3.0));
    add(
        &mut s,
        Constraint::Angle {
            a: l1,
            b: l2,
            value: 0.7.into(),
        },
    );
    assert_eq!(solve(&mut s).status, SolveStatus::Solved);
    let ((a0, a1), (b0, b1)) = (line_vec(&s, l1), line_vec(&s, l2));
    let (u, v) = (a1 - a0, b1 - b0);
    let angle = (u.x * v.y - u.y * v.x).atan2(u.dot(&v));
    assert!((angle - 0.7).abs() < 1e-9, "{angle}");
}

#[test]
fn degenerate_drag_far_from_origin_stays_on_the_cursor() {
    let mut s = Sketch::default();
    let a = s.add_point(p(1e5, 0.0));
    let b = s.add_point(p(1e5 + 5.0, 0.0));
    add(
        &mut s,
        Constraint::Distance {
            a,
            b,
            value: 5.0.into(),
        },
    );
    let target = p(1e5 + 5.0, 0.0);
    let r = Solver::default().solve(&mut s, &SolveRequest::drag(&[(a, target)]));
    assert_eq!(r.status, SolveStatus::Solved, "{r:?}");
    assert!((pt(&s, a) - target).norm() < 1e-4);
    assert!(((pt(&s, b) - pt(&s, a)).norm() - 5.0).abs() < EPS);
}
