//! Fitting B-spline curves through points.

use c360_core_math::nalgebra::SVector;

use super::curve::NurbsCurve;
use super::knots::KnotVector;
use crate::GeometryError;

impl<const D: usize> NurbsCurve<D> {
    /// The non-rational B-spline of `degree` that passes through `points` in order.
    ///
    /// `params` gives the parameter at each point (strictly increasing); without it,
    /// centripetal parameters on `[0, 1]` are used, which behave well around sharp turns.
    /// Knots are averaged from the parameters, so the linear system is well conditioned.
    /// The degree is lowered when there are too few points.
    pub fn interpolate(
        points: &[SVector<f64, D>],
        degree: usize,
        params: Option<&[f64]>,
    ) -> Result<Self, GeometryError> {
        let n = points.len();
        if n < 2 {
            return Err(GeometryError::InvalidInput(
                "interpolation needs at least two points".into(),
            ));
        }
        let p = degree.clamp(1, n - 1);
        let t: Vec<f64> = match params {
            Some(ts) => {
                if ts.len() != n {
                    return Err(GeometryError::InvalidInput(format!(
                        "{} parameters for {n} points",
                        ts.len()
                    )));
                }
                if ts.windows(2).any(|w| w[1] <= w[0] || w[1].is_nan()) {
                    return Err(GeometryError::InvalidInput(
                        "interpolation parameters must increase".into(),
                    ));
                }
                ts.to_vec()
            }
            None => centripetal(points)?,
        };
        let (a, b) = (t[0], t[n - 1]);
        let mut knots = vec![a; p + 1];
        for j in 1..n - p {
            knots.push(t[j..j + p].iter().sum::<f64>() / p as f64);
        }
        knots.extend(std::iter::repeat_n(b, p + 1));
        // Averaged knots can coincide for very uneven parameters; nudge them apart so the
        // vector stays valid (multiplicity ≤ degree).
        for i in p + 1..n {
            let lo = knots[i - 1];
            if knots[i] <= lo {
                knots[i] = lo + (b - a) * 1e-9;
            }
        }
        let kv = KnotVector::new(p, knots)?;
        // The collocation matrix is banded (row r is non-zero only in the p + 1 columns
        // of its knot span) and totally positive, so banded elimination without pivoting
        // is stable and costs O(n·p²) instead of a dense O(n³) solve.
        let mut rows: Vec<(usize, Vec<f64>)> = t
            .iter()
            .map(|&tr| {
                let span = kv.span(tr);
                (span - p, kv.basis(span, tr))
            })
            .collect();
        let rhs: Vec<SVector<f64, D>> = points.to_vec();
        let sol = solve_banded(&mut rows, rhs).ok_or(GeometryError::Degenerate(
            "interpolation system is singular",
        ))?;
        let ctrl = sol;
        Self::bspline(kv, ctrl)
    }
}

/// Solve `A x = b` where row `r` of `A` is `rows[r].1` starting at column `rows[r].0`
/// (start columns non-decreasing, each row ending no earlier than the one above), by
/// Gaussian elimination without pivoting. `None` if a pivot vanishes.
fn solve_banded<const D: usize>(
    rows: &mut [(usize, Vec<f64>)],
    mut rhs: Vec<SVector<f64, D>>,
) -> Option<Vec<SVector<f64, D>>> {
    let n = rows.len();
    let end = |row: &(usize, Vec<f64>)| row.0 + row.1.len();
    let at = |row: &(usize, Vec<f64>), c: usize| {
        if c >= row.0 && c < end(row) {
            row.1[c - row.0]
        } else {
            0.0
        }
    };
    for k in 0..n {
        let pivot = at(&rows[k], k);
        if pivot.is_nan() || pivot.abs() <= 1e-300 {
            return None;
        }
        let (head, tail) = rows.split_at_mut(k + 1);
        let pk = &head[k];
        let (pk_end, rk) = (end(pk), rhs[k]);
        for (i, row) in tail.iter_mut().enumerate() {
            if row.0 > k {
                break;
            }
            let f = at(row, k) / pivot;
            if f != 0.0 {
                if end(row) < pk_end {
                    let extra = pk_end - end(row);
                    row.1.extend(std::iter::repeat_n(0.0, extra));
                }
                for c in k..pk_end {
                    let v = at(pk, c);
                    row.1[c - row.0] -= f * v;
                }
                rhs[k + 1 + i] -= rk * f;
            }
        }
    }
    let mut x = vec![SVector::<f64, D>::zeros(); n];
    for k in (0..n).rev() {
        let row = &rows[k];
        let mut acc = rhs[k];
        for (c, xc) in x.iter().enumerate().take(end(row)).skip(k + 1) {
            acc -= xc * at(row, c);
        }
        x[k] = acc / at(row, k);
    }
    Some(x)
}

/// Centripetal parameters on `[0, 1]`: steps proportional to the square root of the
/// distance between consecutive points.
fn centripetal<const D: usize>(points: &[SVector<f64, D>]) -> Result<Vec<f64>, GeometryError> {
    let steps: Vec<f64> = points
        .windows(2)
        .map(|w| (w[1] - w[0]).norm().sqrt())
        .collect();
    let total: f64 = steps.iter().sum();
    if total.is_nan() || total <= 0.0 {
        return Err(GeometryError::Degenerate(
            "all interpolation points coincide",
        ));
    }
    let mut t = Vec::with_capacity(points.len());
    let mut acc = 0.0;
    t.push(0.0);
    for s in &steps {
        acc += s / total;
        t.push(acc);
    }
    let last = t.len() - 1;
    t[last] = 1.0;
    // Repeated points would give repeated parameters; spread them minimally.
    for i in 1..t.len() {
        if t[i] <= t[i - 1] {
            t[i] = t[i - 1] + 1e-12;
        }
    }
    if t[last] > 1.0 {
        let s = t[last];
        t.iter_mut().for_each(|x| *x /= s);
    }
    Ok(t)
}
