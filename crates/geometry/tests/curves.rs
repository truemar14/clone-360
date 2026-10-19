//! Property tests for the analytic curves: derivatives against finite differences,
//! projection optimality and point inversion.

mod common;

use c360_core_math::{Interval, Point2, Similarity3, Tolerance, Vector2, Vector3};
use c360_geometry::{Circle2, Circle3, Curve3, Ellipse2, Ellipse3, Line2, Line3};
use common::*;
use proptest::prelude::*;

/// Brute-force distance from `p` to a 3D curve over `range`.
fn brute_distance3<C: Curve3>(c: &C, p: &c360_core_math::Point3, range: Interval) -> f64 {
    range
        .samples(20_000)
        .map(|t| (c.point_at(t) - p).norm())
        .fold(f64::INFINITY, f64::min)
}

fn circle3() -> impl Strategy<Value = Circle3> {
    (frame3(), 0.1..20.0f64).prop_map(|(f, r)| Circle3::new(f, r).unwrap())
}

fn ellipse3() -> impl Strategy<Value = Ellipse3> {
    (frame3(), 0.1..20.0f64, 0.05..1.0f64)
        .prop_map(|(f, a, ratio)| Ellipse3::new(f, a, a * ratio).unwrap())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn line3_derivatives(o in point3(100.0), d in direction3(), t in -10.0..10.0f64) {
        let l = Line3::new(o, d).unwrap();
        check_curve3_derivatives(&l, t);
    }

    #[test]
    fn circle3_derivatives(c in circle3(), t in -7.0..7.0f64) {
        check_curve3_derivatives(&c, t);
    }

    #[test]
    fn ellipse3_derivatives(e in ellipse3(), t in -7.0..7.0f64) {
        check_curve3_derivatives(&e, t);
    }

    #[test]
    fn circle2_and_ellipse2_derivatives(
        cx in -5.0..5.0f64, cy in -5.0..5.0f64, r in 0.1..10.0f64,
        ax in -1.0..1.0f64, ay in -1.0..1.0f64, ratio in 0.05..1.0f64, t in -7.0..7.0f64,
    ) {
        prop_assume!(ax.hypot(ay) > 0.1);
        let c = Circle2::new(Point2::new(cx, cy), r).unwrap();
        check_curve2_derivatives(&c, t);
        let e = Ellipse2::new(Point2::new(cx, cy), Vector2::new(ax, ay), r, r * ratio).unwrap();
        check_curve2_derivatives(&e, t);
        let l = Line2::new(Point2::new(cx, cy), Vector2::new(ax, ay)).unwrap();
        check_curve2_derivatives(&l, t);
    }

    #[test]
    fn circle_projection_is_optimal(c in circle3(), p in point3(30.0), a in 0.0..6.0f64, len in 0.1..6.2f64) {
        let range = Interval::new(a, a + len);
        let proj = c.closest_point(&p, range);
        prop_assert!(range.contains_with(proj.t, 1e-12));
        let brute = brute_distance3(&c, &p, range);
        prop_assert!(proj.distance <= brute + 1e-9, "{} > {}", proj.distance, brute);
    }

    #[test]
    fn ellipse_projection_is_optimal(e in ellipse3(), p in point3(30.0)) {
        let proj = e.project(&p);
        let brute = brute_distance3(&e, &p, e.domain());
        prop_assert!(proj.distance <= brute + 1e-7, "{} > {}", proj.distance, brute);
    }

    #[test]
    fn inversion_round_trips(c in circle3(), e in ellipse3(), t in 0.0..6.2f64) {
        let tol = Tolerance::DEFAULT;
        let tc = c.parameter_of(&c.point_at(t), &tol).expect("on circle");
        prop_assert!((c.point_at(tc) - c.point_at(t)).norm() < 1e-9);
        let te = e.parameter_of(&e.point_at(t), &tol).expect("on ellipse");
        prop_assert!((e.point_at(te) - e.point_at(t)).norm() < 1e-8);
        // A point well off the curve does not invert.
        let off = c.point_at(t) + c.frame.z.into_inner() * 1e-3;
        prop_assert!(c.parameter_of(&off, &tol).is_none());
    }

    #[test]
    fn bounding_box_contains_samples(e in ellipse3(), a in -3.0..3.0f64, len in 0.0..6.2f64) {
        let range = Interval::new(a, a + len);
        let bb = e.bounding_box(range).expanded(1e-9);
        for t in range.samples(64) {
            prop_assert!(bb.contains(&e.point_at(t)));
        }
    }

    #[test]
    fn similarity_commutes_with_evaluation(e in ellipse3(), t in -7.0..7.0f64, s in 0.1..10.0f64) {
        let xf = Similarity3::new(Vector3::new(1.0, -2.0, 3.0), Vector3::new(0.4, 0.1, -0.7), s);
        let m = e.transformed(&xf);
        prop_assert!((m.point_at(t) - xf * e.point_at(t)).norm() < 1e-9 * (1.0 + s * 20.0));
        prop_assert!((m.tangent_at(t) - xf * e.tangent_at(t)).norm() < 1e-9 * (1.0 + s * 20.0));
    }
}
