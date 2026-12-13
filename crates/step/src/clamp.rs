//! Clamping of unclamped (for example periodic) B-spline knot vectors.
//!
//! STEP allows any knot vector; the geometry crate's NURBS are clamped (the curve starts
//! and ends at its end control points). An unclamped B-spline of degree `p` is defined
//! over `[U[p], U[m - p]]`; inserting knots at both ends until each has multiplicity `p`
//! and dropping what lies outside gives the same curve with a clamped knot vector.
//!
//! Control "points" here are rows of homogeneous coordinates of any length, so one call
//! clamps a curve (one point per row) or one direction of a surface (a whole row of the
//! net per entry).

/// Whether `knots` is clamped for `degree`: the first and the last `degree + 1` knots are
/// equal.
pub(crate) fn is_clamped(knots: &[f64], degree: usize) -> bool {
    let n = knots.len();
    n >= 2 * (degree + 1)
        && knots[..=degree].iter().all(|k| *k == knots[0])
        && knots[n - degree - 1..].iter().all(|k| *k == knots[n - 1])
}

/// Clamp `knots` and `rows` (one entry per control point) in place.
pub(crate) fn clamp(knots: &mut Vec<f64>, rows: &mut Vec<Vec<f64>>, degree: usize) {
    if is_clamped(knots, degree) {
        return;
    }
    clamp_start(knots, rows, degree);
    // The end is the start of the reversed spline.
    reverse(knots, rows);
    clamp_start(knots, rows, degree);
    reverse(knots, rows);
}

fn reverse(knots: &mut [f64], rows: &mut [Vec<f64>]) {
    knots.reverse();
    for k in knots.iter_mut() {
        *k = -*k;
    }
    rows.reverse();
}

fn clamp_start(knots: &mut Vec<f64>, rows: &mut Vec<Vec<f64>>, p: usize) {
    let a = knots[p];
    let mult = |knots: &[f64]| knots.iter().filter(|k| **k == a).count();
    while mult(knots) < p {
        insert(knots, rows, p, a);
    }
    // Knots `a` now occupy `s..s + p` (at least); only the basis function starting at
    // `s - 1` reaches past `a`, and it does not depend on the knots before `a`.
    let s = knots.iter().position(|k| *k == a).unwrap_or(0);
    if s >= 1 {
        knots.drain(..s - 1);
        rows.drain(..s - 1);
        knots[0] = a;
    }
}

/// Insert knot `t` once (Boehm's algorithm).
fn insert(knots: &mut Vec<f64>, rows: &mut Vec<Vec<f64>>, p: usize, t: f64) {
    // Span k: knots[k] <= t < knots[k + 1], taking the last such k for an existing knot.
    let k = knots.iter().rposition(|u| *u <= t).unwrap_or(0);
    let s = knots.iter().filter(|u| **u == t).count();
    let mut out = Vec::with_capacity(rows.len() + 1);
    for i in 0..=rows.len() {
        let row = if i + p <= k {
            rows[i].clone()
        } else if i + s <= k {
            let alpha = (t - knots[i]) / (knots[i + p] - knots[i]);
            rows[i]
                .iter()
                .zip(&rows[i - 1])
                .map(|(a, b)| alpha * a + (1.0 - alpha) * b)
                .collect()
        } else {
            rows[i - 1].clone()
        };
        out.push(row);
    }
    knots.insert(k + 1, t);
    *rows = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// De Boor evaluation of a non-rational curve (rows of length 1) at `t`.
    fn eval(knots: &[f64], rows: &[Vec<f64>], p: usize, t: f64) -> f64 {
        let k = (p..knots.len() - p - 1)
            .rev()
            .find(|&k| knots[k] <= t)
            .unwrap_or(p);
        let mut d: Vec<f64> = (0..=p).map(|j| rows[j + k - p][0]).collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = j + k - p;
                let alpha = (t - knots[i]) / (knots[i + p - r + 1] - knots[i]);
                d[j] = (1.0 - alpha) * d[j - 1] + alpha * d[j];
            }
        }
        d[p]
    }

    #[test]
    fn clamping_keeps_the_curve() {
        let p = 3;
        let knots: Vec<f64> = (0..12).map(f64::from).collect();
        let rows: Vec<Vec<f64>> = [0.0, 2.0, -1.0, 4.0, 3.0, 0.5, 2.5, -2.0]
            .iter()
            .map(|v| vec![*v])
            .collect();
        let (mut k2, mut r2) = (knots.clone(), rows.clone());
        clamp(&mut k2, &mut r2, p);
        assert!(is_clamped(&k2, p));
        assert_eq!(k2.len(), r2.len() + p + 1);
        for i in 0..=40 {
            let t = 3.0 + 5.0 * f64::from(i) / 40.0;
            let a = eval(&knots, &rows, p, t);
            let b = eval(&k2, &r2, p, t);
            assert!((a - b).abs() < 1e-12, "t={t}: {a} vs {b}");
        }
    }
}
