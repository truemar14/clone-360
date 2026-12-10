//! Least-squares fitting of the sketch's clamped uniform B-spline to sampled points, for
//! geometry the sketch cannot hold exactly (projected elliptical arcs and free-form edges,
//! DXF splines with non-uniform knots or weights).

use c360_core_math::Point2;
use c360_core_math::nalgebra::{DMatrix, DVector};
use c360_geometry::Curve2;

use crate::curve::BSpline2;
use crate::spline;

/// Control-point counts tried, in order, until the fit is within tolerance.
const COUNTS: [usize; 10] = [4, 6, 8, 12, 16, 24, 32, 48, 64, 96];

/// Fit a cubic (or lower, for few points) clamped uniform spline through `points`, which
/// are samples along a curve in order. The first and last points are interpolated exactly;
/// the rest are approximated within `tol` where the control-point budget allows (the best
/// fit found is returned otherwise). Returns `None` for fewer than two points.
pub fn fit_spline(points: &[Point2], tol: f64) -> Option<BSpline2> {
    if points.len() < 2 {
        return None;
    }
    if points.len() == 2 {
        return BSpline2::new(1, points.to_vec());
    }
    let params0 = chord_params(points);
    let mut best: Option<(f64, BSpline2)> = None;
    for &m in &COUNTS {
        // Interior unknowns must be determined by the samples.
        if m > points.len() {
            break;
        }
        let mut params = params0.clone();
        for _round in 0..4 {
            let Some(s) = solve(points, &params, m) else {
                break;
            };
            let err = max_error(&s, points, &params);
            if best.as_ref().is_none_or(|(e, _)| err < *e) {
                best = Some((err, s.clone()));
            }
            if err <= tol {
                return Some(s);
            }
            // Parameter correction: move each parameter to the foot of its sample.
            for (u, p) in params.iter_mut().zip(points).skip(1) {
                let e = s.eval(*u);
                let dd = e.d1.norm_squared();
                if dd > 0.0 {
                    *u = (*u - (e.point - p).dot(&e.d1) / dd).clamp(0.0, 1.0);
                }
            }
            let n = params.len();
            params[0] = 0.0;
            params[n - 1] = 1.0;
        }
    }
    best.map(|(_, s)| s)
}

/// Normalised cumulative chord length.
fn chord_params(points: &[Point2]) -> Vec<f64> {
    let mut acc = vec![0.0];
    for w in points.windows(2) {
        acc.push(acc.last().expect("non-empty") + (w[1] - w[0]).norm());
    }
    let total = *acc.last().expect("non-empty");
    if total == 0.0 {
        let n = points.len() - 1;
        return (0..=n).map(|i| i as f64 / n as f64).collect();
    }
    acc.iter().map(|a| a / total).collect()
}

fn max_error(s: &BSpline2, points: &[Point2], params: &[f64]) -> f64 {
    points
        .iter()
        .zip(params)
        .map(|(p, u)| (s.point_at(*u) - p).norm())
        .fold(0.0, f64::max)
}

/// Basis functions `N_{i,p}(u)` for all `i` (Cox–de Boor).
fn basis(knots: &[f64], n: usize, p: usize, u: f64) -> Vec<f64> {
    let mut out = vec![0.0; n];
    // Degree 0, with the last span closed at u = 1.
    let mut b: Vec<f64> = (0..knots.len() - 1)
        .map(|i| {
            let (a, c) = (knots[i], knots[i + 1]);
            if (a <= u && u < c) || (u >= 1.0 && a < c && c >= 1.0) {
                1.0
            } else {
                0.0
            }
        })
        .collect();
    for d in 1..=p {
        let next: Vec<f64> = (0..knots.len() - 1 - d)
            .map(|i| {
                let mut v = 0.0;
                let den1 = knots[i + d] - knots[i];
                if den1 > 0.0 {
                    v += (u - knots[i]) / den1 * b[i];
                }
                let den2 = knots[i + d + 1] - knots[i + 1];
                if den2 > 0.0 {
                    v += (knots[i + d + 1] - u) / den2 * b[i + 1];
                }
                v
            })
            .collect();
        b = next;
    }
    out[..n].copy_from_slice(&b[..n]);
    out
}

/// Least-squares control points for `m` control points with fixed ends.
fn solve(points: &[Point2], params: &[f64], m: usize) -> Option<BSpline2> {
    let degree = 3u32;
    let p = spline::effective_degree(m, degree);
    let knots = spline::clamped_knots(m, p);
    let (q0, qn) = (points[0], *points.last().expect("non-empty"));
    if m == 2 {
        return BSpline2::new(degree, vec![q0, qn]);
    }
    let k = m - 2;
    let mut ata = DMatrix::<f64>::zeros(k, k);
    let mut atb = [DVector::<f64>::zeros(k), DVector::<f64>::zeros(k)];
    for (q, &u) in points.iter().zip(params) {
        let n = basis(&knots, m, p, u);
        let r = q - q0 * n[0] - qn.coords * n[m - 1];
        for i in 0..k {
            let ni = n[i + 1];
            if ni == 0.0 {
                continue;
            }
            for j in 0..k {
                ata[(i, j)] += ni * n[j + 1];
            }
            atb[0][i] += ni * r.x;
            atb[1][i] += ni * r.y;
        }
    }
    let chol = ata.cholesky()?;
    let (x, y) = (chol.solve(&atb[0]), chol.solve(&atb[1]));
    let mut ctrl = vec![q0];
    ctrl.extend((0..k).map(|i| Point2::new(x[i], y[i])));
    ctrl.push(qn);
    if ctrl.iter().any(|c| !c.x.is_finite() || !c.y.is_finite()) {
        return None;
    }
    BSpline2::new(degree, ctrl)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basis_partitions_unity() {
        let (m, p) = (7, 3);
        let knots = spline::clamped_knots(m, p);
        for i in 0..=20 {
            let u = i as f64 / 20.0;
            let n = basis(&knots, m, p, u);
            assert!((n.iter().sum::<f64>() - 1.0).abs() < 1e-12, "u = {u}");
        }
    }

    #[test]
    fn reproduces_a_spline_exactly() {
        let s = BSpline2::new(
            3,
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 2.0),
                Point2::new(3.0, 2.0),
                Point2::new(4.0, 0.0),
            ],
        )
        .unwrap();
        let pts: Vec<Point2> = (0..=50).map(|i| s.point_at(i as f64 / 50.0)).collect();
        let f = fit_spline(&pts, 1e-7).unwrap();
        for (i, p) in pts.iter().enumerate() {
            let q = f.project(p);
            assert!(q.distance < 1e-6, "sample {i}: {}", q.distance);
        }
    }

    #[test]
    fn fits_an_elliptical_arc() {
        let pts: Vec<Point2> = (0..=200)
            .map(|i| {
                let t = 0.3 + 2.0 * i as f64 / 200.0;
                Point2::new(5.0 * t.cos(), 2.0 * t.sin())
            })
            .collect();
        let f = fit_spline(&pts, 1e-5).unwrap();
        for p in &pts {
            assert!(f.project(p).distance < 1e-5);
        }
        assert_eq!(f.control_points[0], pts[0]);
    }
}
