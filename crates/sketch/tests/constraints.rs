//! One scenario per constraint kind: start from geometry that violates the constraint,
//! solve, and check the geometric meaning (not the residual).

use std::f64::consts::{FRAC_PI_6, PI};

use c360_core_math::{Point2, Vector2};
use c360_sketch::{
    Constraint, ConstraintSolver, EntityId, EntityKind, Sketch, SolveReport, SolveRequest,
    SolveStatus, Solver,
};

const EPS: f64 = 1e-8;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn solved(s: &mut Sketch) -> SolveReport {
    let r = Solver::default().solve(s, &SolveRequest::default());
    assert_eq!(r.status, SolveStatus::Solved, "{r:?}");
    assert!(r.skipped.is_empty(), "{r:?}");
    r
}

fn add(s: &mut Sketch, c: Constraint) {
    s.add_constraint(c).expect("valid constraint");
}

fn pt(s: &Sketch, id: EntityId) -> Point2 {
    s.point(id).unwrap()
}

fn ends(s: &Sketch, line: EntityId) -> (Point2, Point2) {
    match s.entity(line).unwrap().kind {
        EntityKind::Line { start, end } => (pt(s, start), pt(s, end)),
        ref k => panic!("{k:?}"),
    }
}

fn line_ids(s: &Sketch, line: EntityId) -> (EntityId, EntityId) {
    match s.entity(line).unwrap().kind {
        EntityKind::Line { start, end } => (start, end),
        ref k => panic!("{k:?}"),
    }
}

fn dir(s: &Sketch, line: EntityId) -> Vector2 {
    let (a, b) = ends(s, line);
    (b - a).normalize()
}

fn cross(a: Vector2, b: Vector2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// Signed distance of `q` from the infinite line.
fn line_dist(s: &Sketch, line: EntityId, q: Point2) -> f64 {
    let (a, _) = ends(s, line);
    cross(dir(s, line), q - a)
}

/// Centre and radius of a circle or arc.
fn round(s: &Sketch, id: EntityId) -> (Point2, f64) {
    match s.entity(id).unwrap().kind {
        EntityKind::Circle { center, radius } => (pt(s, center), radius),
        EntityKind::Arc { center, start, .. } => {
            let c = pt(s, center);
            (c, (pt(s, start) - c).norm())
        }
        ref k => panic!("{k:?}"),
    }
}

fn arc_ids(s: &Sketch, arc: EntityId) -> (EntityId, EntityId, EntityId) {
    match s.entity(arc).unwrap().kind {
        EntityKind::Arc { center, start, end } => (center, start, end),
        ref k => panic!("{k:?}"),
    }
}

#[test]
fn arc_end_stays_on_its_circle() {
    let mut s = Sketch::default();
    let arc = s.add_arc(p(0.0, 0.0), p(2.0, 0.0), p(0.0, 2.5));
    solved(&mut s);
    let (c, st, e) = arc_ids(&s, arc);
    let r = (pt(&s, st) - pt(&s, c)).norm();
    assert!(((pt(&s, e) - pt(&s, c)).norm() - r).abs() < EPS);
}

#[test]
fn point_on_line_circle_arc_ellipse() {
    let mut s = Sketch::default();
    let l = s.add_line_between(p(0.0, 0.0), p(10.0, 1.0));
    let c = s.add_circle(p(20.0, 0.0), 3.0);
    let a = s.add_arc(p(40.0, 0.0), p(44.0, 0.0), p(40.0, 4.0));
    let e = s.add_ellipse(p(60.0, 0.0), 5.0, 2.0, 0.4);
    let pts: Vec<EntityId> = [p(5.0, 3.0), p(25.0, 1.0), p(41.0, 1.0), p(66.0, 1.0)]
        .into_iter()
        .map(|q| s.add_point(q))
        .collect();
    for (q, curve) in pts.iter().zip([l, c, a, e]) {
        add(&mut s, Constraint::Coincident(*q, curve));
    }
    solved(&mut s);
    assert!(line_dist(&s, l, pt(&s, pts[0])).abs() < EPS);
    let (cc, cr) = round(&s, c);
    assert!(((pt(&s, pts[1]) - cc).norm() - cr).abs() < EPS);
    let (ac, ar) = round(&s, a);
    assert!(((pt(&s, pts[2]) - ac).norm() - ar).abs() < EPS);
    let EntityKind::Ellipse {
        center,
        major_radius,
        minor_radius,
        rotation,
    } = s.entity(e).unwrap().kind
    else {
        unreachable!()
    };
    let d = pt(&s, pts[3]) - pt(&s, center);
    let (cs, sn) = (rotation.cos(), rotation.sin());
    let (u, v) = (d.x * cs + d.y * sn, -d.x * sn + d.y * cs);
    assert!(((u / major_radius).powi(2) + (v / minor_radius).powi(2) - 1.0).abs() < 1e-7);
}

#[test]
fn collinear_parallel_perpendicular() {
    let mut s = Sketch::default();
    let a = s.add_line_between(p(0.0, 0.0), p(5.0, 1.0));
    let b = s.add_line_between(p(6.0, 1.5), p(9.0, 1.0));
    let c = s.add_line_between(p(0.0, 3.0), p(5.0, 3.5));
    let d = s.add_line_between(p(0.0, 5.0), p(0.5, 9.0));
    add(&mut s, Constraint::Collinear(a, b));
    add(&mut s, Constraint::Parallel(a, c));
    add(&mut s, Constraint::Perpendicular(a, d));
    solved(&mut s);
    let (b0, b1) = ends(&s, b);
    assert!(line_dist(&s, a, b0).abs() < EPS && line_dist(&s, a, b1).abs() < EPS);
    assert!(cross(dir(&s, a), dir(&s, c)).abs() < EPS);
    assert!(dir(&s, a).dot(&dir(&s, d)).abs() < EPS);
}

#[test]
fn horizontal_vertical_lines_and_points() {
    let mut s = Sketch::default();
    let h = s.add_line_between(p(0.0, 0.0), p(5.0, 1.0));
    let v = s.add_line_between(p(0.0, 0.0), p(1.0, 5.0));
    let a = s.add_point(p(3.0, 3.0));
    let b = s.add_point(p(7.0, 4.0));
    add(&mut s, Constraint::Horizontal(h));
    add(&mut s, Constraint::Vertical(v));
    add(&mut s, Constraint::HorizontalPoints(a, b));
    let r = solved(&mut s);
    // Two lines with 4 free coordinates each, minus 2; two points minus 1.
    assert_eq!(r.dof, Some(6 + 3));
    assert!(dir(&s, h).y.abs() < EPS);
    assert!(dir(&s, v).x.abs() < EPS);
    assert!((pt(&s, a).y - pt(&s, b).y).abs() < EPS);
}

#[test]
fn concentric_and_midpoints() {
    let mut s = Sketch::default();
    let c = s.add_circle(p(0.0, 0.0), 2.0);
    let a = s.add_arc(p(0.5, 0.3), p(4.0, 0.3), p(0.5, 3.8));
    add(&mut s, Constraint::Concentric(c, a));
    let l = s.add_line_between(p(10.0, 0.0), p(14.0, 2.0));
    let m = s.add_point(p(11.0, 3.0));
    add(&mut s, Constraint::Midpoint { point: m, curve: l });
    let am = s.add_point(p(3.0, 3.0));
    add(
        &mut s,
        Constraint::Midpoint {
            point: am,
            curve: a,
        },
    );
    solved(&mut s);
    assert!((round(&s, c).0 - round(&s, a).0).norm() < EPS);
    let (l0, l1) = ends(&s, l);
    assert!((pt(&s, m) - Point2::from((l0.coords + l1.coords) / 2.0)).norm() < EPS);
    let (_, st, e) = arc_ids(&s, a);
    let q = pt(&s, am);
    assert!(((q - pt(&s, st)).norm() - (q - pt(&s, e)).norm()).abs() < EPS);
    assert!(((q - round(&s, a).0).norm() - round(&s, a).1).abs() < EPS);
}

#[test]
fn tangent_line_to_circle_and_arc_keeps_side() {
    let mut s = Sketch::default();
    let l = s.add_line_between(p(-5.0, 2.5), p(5.0, 2.7));
    let c = s.add_circle(p(0.0, 0.0), 2.0);
    let l2 = s.add_line_between(p(10.0, -1.0), p(20.0, -1.5));
    let a = s.add_arc(p(15.0, 0.5), p(17.0, 0.5), p(13.0, 0.5));
    add(&mut s, Constraint::Tangent(l, c));
    add(&mut s, Constraint::Tangent(a, l2));
    solved(&mut s);
    let (cc, r) = round(&s, c);
    // Centre was below the line; it stays below.
    assert!((line_dist(&s, l, cc) + r).abs() < EPS);
    let (ac, ar) = round(&s, a);
    assert!((line_dist(&s, l2, ac) - ar).abs() < EPS);
}

#[test]
fn tangent_circles_external_and_internal() {
    let mut s = Sketch::default();
    let a = s.add_circle(p(0.0, 0.0), 2.0);
    let b = s.add_circle(p(4.5, 0.5), 2.0);
    let big = s.add_circle(p(20.0, 0.0), 5.0);
    let small = s.add_circle(p(22.0, 0.5), 2.0);
    add(&mut s, Constraint::Tangent(a, b));
    add(&mut s, Constraint::Tangent(big, small));
    solved(&mut s);
    let ((ca, ra), (cb, rb)) = (round(&s, a), round(&s, b));
    assert!(((ca - cb).norm() - (ra + rb)).abs() < EPS);
    let ((c1, r1), (c2, r2)) = (round(&s, big), round(&s, small));
    assert!(((c1 - c2).norm() - (r1 - r2)).abs() < EPS);
}

#[test]
fn tangent_line_to_ellipse() {
    let mut s = Sketch::default();
    let e = s.add_ellipse(p(0.0, 0.0), 4.0, 2.0, 0.3);
    let l = s.add_line_between(p(-6.0, 3.5), p(6.0, 3.0));
    add(&mut s, Constraint::Tangent(l, e));
    solved(&mut s);
    // The line touches the ellipse: the nearest sampled ellipse point is on the line, and
    // the ellipse never crosses it.
    let (a, d) = (ends(&s, l).0, dir(&s, l));
    let EntityKind::Ellipse {
        center,
        major_radius,
        minor_radius,
        rotation,
    } = s.entity(e).unwrap().kind
    else {
        unreachable!()
    };
    let c = pt(&s, center);
    let dists: Vec<f64> = (0..20_000)
        .map(|i| {
            let t = f64::from(i) / 20_000.0 * 2.0 * PI;
            let (x, y) = (major_radius * t.cos(), minor_radius * t.sin());
            let q = c + Vector2::new(
                x * rotation.cos() - y * rotation.sin(),
                x * rotation.sin() + y * rotation.cos(),
            );
            cross(d, q - a)
        })
        .collect();
    let max = dists.iter().copied().fold(f64::MIN, f64::max);
    let min = dists.iter().copied().fold(f64::MAX, f64::min);
    assert!(max.abs() < 1e-6 || min.abs() < 1e-6, "min {min} max {max}");
    assert!(max <= 1e-6 || min >= -1e-6, "ellipse crosses the line");
}

#[test]
fn tangent_and_curvature_at_shared_endpoint() {
    let mut s = Sketch::default();
    // Line into a spline: G1. Arc into a spline: G2.
    let spline = s
        .add_spline(&[p(0.0, 0.0), p(2.0, 0.5), p(4.0, 2.0), p(5.0, 4.0)], 3)
        .unwrap();
    let EntityKind::Spline {
        ref control_points, ..
    } = s.entity(spline).unwrap().kind
    else {
        unreachable!()
    };
    let (cp0, cp_last) = (control_points[0], *control_points.last().unwrap());
    let a = s.add_point(p(-4.0, 1.0));
    let line = s.add_line(a, cp0).unwrap();
    add(&mut s, Constraint::Tangent(line, spline));
    // Arc starting at the spline's last point, curving left.
    let c = s.add_point(p(3.0, 5.0));
    let ae = s.add_point(p(3.0, 7.0));
    let arc = s
        .add_entity(c360_sketch::Entity::new(EntityKind::Arc {
            center: c,
            start: cp_last,
            end: ae,
        }))
        .unwrap();
    add(&mut s, Constraint::Curvature(spline, arc));
    solved(&mut s);

    // G1 at the start: the line direction is along the first control leg.
    let EntityKind::Spline {
        ref control_points, ..
    } = s.entity(spline).unwrap().kind
    else {
        unreachable!()
    };
    let cps: Vec<Point2> = control_points.iter().map(|id| pt(&s, *id)).collect();
    assert!(cross(dir(&s, line), (cps[1] - cps[0]).normalize()).abs() < EPS);
    // G1 at the end: the arc's radius is perpendicular to the last control leg.
    let leg = (cps[3] - cps[2]).normalize();
    let radial = (cps[3] - pt(&s, c)).normalize();
    assert!(leg.dot(&radial).abs() < EPS);
    // G2: Bézier end curvature (n-1)/n |leg_{n-1} × leg_n| / |leg_n|^3 equals 1/r.
    let (l2, l3) = (cps[2] - cps[1], cps[3] - cps[2]);
    let k = 2.0 / 3.0 * cross(l2, l3).abs() / l3.norm().powi(3);
    let r = (cps[3] - pt(&s, c)).norm();
    assert!((k - 1.0 / r).abs() < 1e-7, "{k} vs {}", 1.0 / r);
}

#[test]
fn tangent_without_shared_endpoint_is_skipped() {
    let mut s = Sketch::default();
    let spline = s
        .add_spline(&[p(0.0, 0.0), p(1.0, 1.0), p(2.0, 0.0)], 2)
        .unwrap();
    let l = s.add_line_between(p(5.0, 0.0), p(6.0, 0.0));
    let t = s.add_constraint(Constraint::Tangent(spline, l)).unwrap();
    let r = Solver::default().solve(&mut s, &SolveRequest::default());
    assert_eq!(r.status, SolveStatus::Solved);
    assert_eq!(
        r.skipped,
        vec![(t, c360_sketch::SkipReason::NeedsSharedEndpoint)]
    );
}

#[test]
fn equal_lines_radii_and_ellipses() {
    let mut s = Sketch::default();
    let a = s.add_line_between(p(0.0, 0.0), p(3.0, 0.0));
    let b = s.add_line_between(p(0.0, 2.0), p(5.0, 3.0));
    let c = s.add_circle(p(10.0, 0.0), 1.0);
    let d = s.add_circle(p(15.0, 0.0), 2.0);
    let arc = s.add_arc(p(20.0, 0.0), p(23.0, 0.0), p(20.0, 3.0));
    let e1 = s.add_ellipse(p(30.0, 0.0), 3.0, 1.0, 0.0);
    let e2 = s.add_ellipse(p(40.0, 0.0), 4.0, 2.0, 1.0);
    add(&mut s, Constraint::Equal(a, b));
    add(&mut s, Constraint::Equal(c, d));
    add(&mut s, Constraint::Equal(d, arc));
    add(&mut s, Constraint::Equal(e1, e2));
    solved(&mut s);
    let l = |id| {
        let (x, y) = ends(&s, id);
        (y - x).norm()
    };
    assert!((l(a) - l(b)).abs() < EPS);
    assert!((round(&s, c).1 - round(&s, d).1).abs() < EPS);
    assert!((round(&s, arc).1 - round(&s, d).1).abs() < EPS);
    let axes = |id| match s.entity(id).unwrap().kind {
        EntityKind::Ellipse {
            major_radius,
            minor_radius,
            ..
        } => (major_radius, minor_radius),
        _ => unreachable!(),
    };
    assert_eq!(axes(e1), axes(e2));
}

#[test]
fn symmetric_points_lines_and_circles() {
    let mut s = Sketch::default();
    let axis = s.add_line_between(p(0.0, -10.0), p(0.3, 10.0));
    let a = s.add_point(p(-3.0, 1.0));
    let b = s.add_point(p(2.5, 1.4));
    add(&mut s, Constraint::Symmetric { a, b, axis });
    let la = s.add_line_between(p(-5.0, 4.0), p(-2.0, 6.0));
    let lb = s.add_line_between(p(4.8, 4.2), p(2.1, 6.3));
    add(&mut s, Constraint::Symmetric { a: la, b: lb, axis });
    let ca = s.add_circle(p(-4.0, -4.0), 1.0);
    let cb = s.add_circle(p(4.5, -3.5), 1.3);
    add(&mut s, Constraint::Symmetric { a: ca, b: cb, axis });
    solved(&mut s);
    let mirrored = |q: Point2, r: Point2| {
        let m = Point2::from((q.coords + r.coords) / 2.0);
        line_dist(&s, axis, m).abs() < EPS && (r - q).dot(&dir(&s, axis)).abs() < EPS
    };
    assert!(mirrored(pt(&s, a), pt(&s, b)));
    let ((a0, a1), (b0, b1)) = (ends(&s, la), ends(&s, lb));
    assert!(mirrored(a0, b0) && mirrored(a1, b1));
    let ((c1, r1), (c2, r2)) = (round(&s, ca), round(&s, cb));
    assert!(mirrored(c1, c2) && (r1 - r2).abs() < EPS);
}

#[test]
fn radius_diameter_angle_and_line_distance() {
    let mut s = Sketch::default();
    let c = s.add_circle(p(0.0, 0.0), 2.0);
    let a = s.add_arc(p(10.0, 0.0), p(12.0, 0.0), p(10.0, 2.0));
    add(
        &mut s,
        Constraint::Radius {
            curve: c,
            value: 3.5.into(),
        },
    );
    add(
        &mut s,
        Constraint::Diameter {
            curve: a,
            value: 5.0.into(),
        },
    );
    let l1 = s.add_line_between(p(0.0, 10.0), p(5.0, 10.0));
    let l2 = s.add_line_between(p(0.0, 10.0), p(4.0, 13.0));
    add(
        &mut s,
        Constraint::Angle {
            a: l1,
            b: l2,
            value: FRAC_PI_6.into(),
        },
    );
    let l3 = s.add_line_between(p(0.0, 20.0), p(5.0, 20.0));
    let l4 = s.add_line_between(p(0.0, 23.0), p(5.0, 23.5));
    add(&mut s, Constraint::Parallel(l3, l4));
    add(
        &mut s,
        Constraint::Distance {
            a: l3,
            b: l4,
            value: 2.0.into(),
        },
    );
    solved(&mut s);
    assert!((round(&s, c).1 - 3.5).abs() < EPS);
    assert!((round(&s, a).1 - 2.5).abs() < EPS);
    let ang = cross(dir(&s, l1), dir(&s, l2)).atan2(dir(&s, l1).dot(&dir(&s, l2)));
    assert!((ang - FRAC_PI_6).abs() < EPS, "{ang}");
    assert!((line_dist(&s, l3, ends(&s, l4).0) - 2.0).abs() < EPS);
    assert!((line_dist(&s, l3, ends(&s, l4).1) - 2.0).abs() < EPS);
}

#[test]
fn angle_keeps_the_nearest_quadrant() {
    let mut s = Sketch::default();
    let l1 = s.add_line_between(p(0.0, 0.0), p(5.0, 0.0));
    // Drawn at about 120 degrees: a 60 degree dimension measures the supplementary angle.
    let l2 = s.add_line_between(p(0.0, 0.0), p(-2.0, 3.6));
    s.set_fixed(l1, true).unwrap();
    add(
        &mut s,
        Constraint::Angle {
            a: l1,
            b: l2,
            value: (PI / 3.0).into(),
        },
    );
    solved(&mut s);
    let ang = cross(dir(&s, l1), dir(&s, l2)).atan2(dir(&s, l1).dot(&dir(&s, l2)));
    assert!((ang - 2.0 * PI / 3.0).abs() < EPS, "{ang}");
}

#[test]
fn fixed_entities_do_not_move_and_construction_is_solved() {
    let mut s = Sketch::default();
    let fixed = s.add_line_between(p(0.0, 0.0), p(4.0, 1.0));
    s.set_fixed(fixed, true).unwrap();
    let free = s.add_line_between(p(0.0, 2.0), p(4.0, 2.0));
    s.set_construction(free, true).unwrap();
    add(&mut s, Constraint::Perpendicular(fixed, free));
    let r = solved(&mut s);
    assert_eq!(ends(&s, fixed), (p(0.0, 0.0), p(4.0, 1.0)));
    assert!(dir(&s, fixed).dot(&dir(&s, free)).abs() < EPS);
    assert!(r.is_fully_constrained(fixed));
    assert!(!r.is_fully_constrained(free));
    assert_eq!(r.dof, Some(3));
}

#[test]
fn fully_constrained_triangle() {
    let mut s = Sketch::default();
    let lines = s.add_polyline(&[p(0.0, 0.0), p(4.0, 0.2), p(1.0, 3.0)], true);
    let (origin, _) = line_ids(&s, lines[0]);
    s.set_fixed(origin, true).unwrap();
    add(&mut s, Constraint::Horizontal(lines[0]));
    add(
        &mut s,
        Constraint::Length {
            line: lines[0],
            value: 4.0.into(),
        },
    );
    add(
        &mut s,
        Constraint::Length {
            line: lines[1],
            value: 3.0.into(),
        },
    );
    add(&mut s, Constraint::Perpendicular(lines[1], lines[2]));
    let r = solved(&mut s);
    assert_eq!(r.dof, Some(0));
    assert!(r.under_constrained.is_empty());
    let len = |id| {
        let (a, b) = ends(&s, id);
        (b - a).norm()
    };
    // The right angle is between lines[1] and lines[2], so lines[0] is the hypotenuse.
    assert!((len(lines[2]) - (16.0f64 - 9.0).sqrt()).abs() < EPS);
    assert!(dir(&s, lines[0]).y.abs() < EPS);
}
