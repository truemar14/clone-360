//! Fitting B-spline curves through points.

use c360_core_math::nalgebra::{DMatrix, SVector};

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
        let mut m = DMatrix::<f64>::zeros(n, n);
        for (r, &tr) in t.iter().enumerate() {
            let span = kv.span(tr);
            let basis = kv.basis(span, tr);
            for (j, bj) in basis.iter().enumerate() {
                m[(r, span - p + j)] = *bj;
            }
        }
        let lu = m.lu();
        let mut rhs = DMatrix::<f64>::zeros(n, D);
        for (r, q) in points.iter().enumerate() {
            for c in 0..D {
                rhs[(r, c)] = q[c];
            }
        }
        let sol = lu.solve(&rhs).ok_or(GeometryError::Degenerate(
            "interpolation system is singular",
        ))?;
        let ctrl = (0..n)
            .map(|r| SVector::<f64, D>::from_fn(|c, _| sol[(r, c)]))
            .collect();
        Self::bspline(kv, ctrl)
    }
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
