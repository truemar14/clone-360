//! Clamped, uniform, non-rational B-spline evaluation (The NURBS Book, A2.2 and eq. 3.8),
//! generic over [`Real`] so the solver can differentiate through it.

use crate::dual::Real;

/// Effective degree for a spline with `n` control points and requested `degree`.
pub(crate) fn effective_degree(n: usize, degree: u32) -> usize {
    (degree.max(1) as usize).min(n.saturating_sub(1)).max(1)
}

/// The clamped uniform knot vector on `[0, 1]` for `n` control points of degree `p`.
pub(crate) fn clamped_knots(n: usize, p: usize) -> Vec<f64> {
    let m = n + p + 1;
    let interior = n - p; // number of spans
    (0..m)
        .map(|i| {
            if i <= p {
                0.0
            } else if i >= n {
                1.0
            } else {
                (i - p) as f64 / interior as f64
            }
        })
        .collect()
}

/// De Boor evaluation of a single point.
fn de_boor<R: Real>(knots: &[f64], p: usize, ctrl: &[[R; 2]], u: f64) -> [R; 2] {
    let n = ctrl.len();
    if p == 0 {
        let k = span(knots, n, 0, u);
        return ctrl[k];
    }
    let k = span(knots, n, p, u);
    let mut d: Vec<[R; 2]> = (0..=p).map(|j| ctrl[j + k - p]).collect();
    for r in 1..=p {
        for j in (r..=p).rev() {
            let lo = knots[j + k - p];
            let hi = knots[j + 1 + k - r];
            let alpha = if hi > lo { (u - lo) / (hi - lo) } else { 0.0 };
            let (a, b) = (R::cst(1.0 - alpha), R::cst(alpha));
            d[j] = [a * d[j - 1][0] + b * d[j][0], a * d[j - 1][1] + b * d[j][1]];
        }
    }
    d[p]
}

/// The knot span index `k` with `knots[k] <= u < knots[k + 1]`, clamped to the valid range.
fn span(knots: &[f64], n: usize, p: usize, u: f64) -> usize {
    if u >= knots[n] {
        return n - 1;
    }
    let mut k = p;
    while k < n - 1 && knots[k + 1] <= u {
        k += 1;
    }
    k
}

/// Control points and knots of the derivative curve (hodograph).
fn hodograph<R: Real>(knots: &[f64], p: usize, ctrl: &[[R; 2]]) -> (Vec<f64>, Vec<[R; 2]>) {
    let q = (0..ctrl.len() - 1)
        .map(|i| {
            let den = knots[i + p + 1] - knots[i + 1];
            let s = R::cst(if den > 0.0 { p as f64 / den } else { 0.0 });
            [
                s * (ctrl[i + 1][0] - ctrl[i][0]),
                s * (ctrl[i + 1][1] - ctrl[i][1]),
            ]
        })
        .collect();
    (knots[1..knots.len() - 1].to_vec(), q)
}

/// First and second derivative at the start of a clamped uniform spline with `n` control
/// points, given only its first `min(n, 3)` control points (all the start depends on).
pub(crate) fn start_derivatives<R: Real>(
    n: usize,
    degree: u32,
    ctrl: &[[R; 2]],
) -> ([R; 2], [R; 2]) {
    let p = effective_degree(n, degree);
    let u = clamped_knots(n, p);
    let leg = |i: usize, den: f64| {
        let s = R::cst(p as f64 / den);
        [
            s * (ctrl[i + 1][0] - ctrl[i][0]),
            s * (ctrl[i + 1][1] - ctrl[i][1]),
        ]
    };
    let q0 = leg(0, u[p + 1] - u[1]);
    if p < 2 {
        return (q0, [R::cst(0.0), R::cst(0.0)]);
    }
    let q1 = leg(1, u[p + 2] - u[2]);
    let s = R::cst((p - 1) as f64 / (u[p + 1] - u[2]));
    (q0, [s * (q1[0] - q0[0]), s * (q1[1] - q0[1])])
}

/// Point, first and second derivative of the spline at `u ∈ [0, 1]`.
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "used by tests; profiles will flatten splines with it"
    )
)]
pub(crate) fn eval2<R: Real>(degree: u32, ctrl: &[[R; 2]], u: f64) -> [[R; 2]; 3] {
    let n = ctrl.len();
    let p = effective_degree(n, degree);
    let knots = clamped_knots(n, p);
    let c0 = de_boor(&knots, p, ctrl, u);
    let (k1, q1) = hodograph(&knots, p, ctrl);
    let c1 = de_boor(&k1, p - 1, &q1, u);
    let c2 = if p >= 2 {
        let (k2, q2) = hodograph(&k1, p - 1, &q1);
        de_boor(&k2, p - 2, &q2, u)
    } else {
        [R::cst(0.0), R::cst(0.0)]
    };
    [c0, c1, c2]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamped_spline_interpolates_ends_and_matches_bezier() {
        // A cubic with 4 control points is a Bézier curve.
        let ctrl = [[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]];
        let [p0, d0, dd0] = eval2(3, &ctrl, 0.0);
        let [p1, d1, _] = eval2(3, &ctrl, 1.0);
        assert_eq!(p0, [0.0, 0.0]);
        assert!((p1[0] - 4.0).abs() < 1e-12 && p1[1].abs() < 1e-12);
        assert!((d0[0] - 3.0).abs() < 1e-12 && (d0[1] - 6.0).abs() < 1e-12);
        assert!((d1[0] - 3.0).abs() < 1e-12 && (d1[1] + 6.0).abs() < 1e-12);
        // B''(0) = 6 (P0 - 2 P1 + P2)
        assert!((dd0[0] - 6.0).abs() < 1e-12 && (dd0[1] + 12.0).abs() < 1e-12);
        let [mid, _, _] = eval2(3, &ctrl, 0.5);
        assert!((mid[0] - 2.0).abs() < 1e-12 && (mid[1] - 1.5).abs() < 1e-12);
    }

    #[test]
    fn start_derivatives_match_full_evaluation_at_both_ends() {
        for n in 2..8 {
            for degree in 1..5 {
                let ctrl: Vec<[f64; 2]> = (0..n)
                    .map(|i| [i as f64 * 1.3, ((i * i) % 5) as f64])
                    .collect();
                let [_, d1, d2] = eval2(degree, &ctrl, 0.0);
                let (s1, s2) = start_derivatives(n, degree, &ctrl[..n.min(3)]);
                for i in 0..2 {
                    assert!((d1[i] - s1[i]).abs() < 1e-9 && (d2[i] - s2[i]).abs() < 1e-9);
                }
                // The end of the curve is the start of the reversed control polygon.
                let rev: Vec<[f64; 2]> = ctrl.iter().rev().copied().collect();
                let [_, e1, e2] = eval2(degree, &ctrl, 1.0);
                let (r1, r2) = start_derivatives(n, degree, &rev[..n.min(3)]);
                for i in 0..2 {
                    assert!((e1[i] + r1[i]).abs() < 1e-9 && (e2[i] - r2[i]).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn multi_span_spline_derivative_matches_finite_difference() {
        let ctrl = [
            [0.0, 0.0],
            [1.0, 2.0],
            [3.0, 2.0],
            [4.0, 0.0],
            [6.0, 1.0],
            [7.0, 3.0],
        ];
        for &u in &[0.1, 0.33, 0.5, 0.71, 0.9] {
            let h = 1e-6;
            let [_, d, dd] = eval2(3, &ctrl, u);
            let [a, da, _] = eval2(3, &ctrl, u - h);
            let [b, db, _] = eval2(3, &ctrl, u + h);
            for i in 0..2 {
                assert!((d[i] - (b[i] - a[i]) / (2.0 * h)).abs() < 1e-5);
                assert!((dd[i] - (db[i] - da[i]) / (2.0 * h)).abs() < 1e-3);
            }
        }
    }
}
