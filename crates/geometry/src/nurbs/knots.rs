//! Clamped knot vectors and B-spline basis functions.

use c360_core_math::Interval;

use crate::GeometryError;

/// Highest degree the allocation-free evaluation paths handle.
pub(crate) const FAST_DEGREE: usize = 15;

/// A clamped (open) knot vector of a given degree: the first and last knots each repeat
/// `degree + 1` times, so the spline interpolates its end control points.
///
/// Knots are non-decreasing and no interior knot repeats more than `degree` times (more
/// would make the curve discontinuous).
#[derive(Debug, Clone, PartialEq)]
pub struct KnotVector {
    degree: usize,
    knots: Vec<f64>,
}

impl KnotVector {
    /// Validate and wrap `knots` for splines of `degree ≥ 1`.
    pub fn new(degree: usize, knots: Vec<f64>) -> Result<Self, GeometryError> {
        let p = degree;
        if p == 0 {
            return Err(GeometryError::InvalidInput(
                "degree must be at least 1".into(),
            ));
        }
        if knots.len() < 2 * (p + 1) {
            return Err(GeometryError::InvalidInput(format!(
                "a degree {p} knot vector needs at least {} knots, got {}",
                2 * (p + 1),
                knots.len()
            )));
        }
        if knots.iter().any(|k| !k.is_finite()) {
            return Err(GeometryError::InvalidInput("knots must be finite".into()));
        }
        if knots.windows(2).any(|w| w[1] < w[0]) {
            return Err(GeometryError::InvalidInput(
                "knots must be non-decreasing".into(),
            ));
        }
        let n = knots.len();
        let (a, b) = (knots[0], knots[n - 1]);
        if b <= a {
            return Err(GeometryError::Degenerate("knot vector spans no interval"));
        }
        if knots[..=p].iter().any(|&k| k != a) || knots[n - p - 1..].iter().any(|&k| k != b) {
            return Err(GeometryError::InvalidInput(
                "knot vector must be clamped (end knots repeated degree + 1 times)".into(),
            ));
        }
        if knots[p + 1] <= a || knots[n - p - 2] >= b {
            return Err(GeometryError::InvalidInput(
                "end knots may repeat at most degree + 1 times".into(),
            ));
        }
        let interior = &knots[p + 1..n - p - 1];
        let mut run = 0;
        for (i, &k) in interior.iter().enumerate() {
            run = if i > 0 && interior[i - 1] == k {
                run + 1
            } else {
                1
            };
            if run > p {
                return Err(GeometryError::InvalidInput(format!(
                    "interior knot {k} repeats more than the degree"
                )));
            }
        }
        Ok(Self { degree, knots })
    }

    /// Uniform clamped knots on `[0, 1]` for `count` control points (`count > degree`).
    pub fn uniform(degree: usize, count: usize) -> Result<Self, GeometryError> {
        if count <= degree {
            return Err(GeometryError::InvalidInput(format!(
                "{count} control points are too few for degree {degree}"
            )));
        }
        let spans = count - degree;
        let mut k = vec![0.0; degree + 1];
        k.extend((1..spans).map(|i| i as f64 / spans as f64));
        k.extend(std::iter::repeat_n(1.0, degree + 1));
        Self::new(degree, k)
    }

    /// The degree of the splines this vector defines.
    pub fn degree(&self) -> usize {
        self.degree
    }

    /// The knots.
    pub fn knots(&self) -> &[f64] {
        &self.knots
    }

    /// Number of basis functions, which is the number of control points.
    pub fn count(&self) -> usize {
        self.knots.len() - self.degree - 1
    }

    /// The parameter interval `[first knot, last knot]`.
    pub fn domain(&self) -> Interval {
        Interval::new(self.knots[0], self.knots[self.knots.len() - 1])
    }

    /// Distinct knot values with their multiplicities, in increasing order.
    pub fn distinct(&self) -> Vec<(f64, usize)> {
        let mut out: Vec<(f64, usize)> = Vec::new();
        for &k in &self.knots {
            match out.last_mut() {
                Some((v, m)) if *v == k => *m += 1,
                _ => out.push((k, 1)),
            }
        }
        out
    }

    /// How many times `t` occurs in the vector.
    pub fn multiplicity(&self, t: f64) -> usize {
        self.knots.iter().filter(|&&k| k == t).count()
    }

    /// The span index `i` with `knots[i] ≤ t < knots[i + 1]`, clamped to the valid range
    /// `[degree, count − 1]`; `t` at or beyond the end maps to the last non-empty span.
    pub fn span(&self, t: f64) -> usize {
        let p = self.degree;
        let n = self.count() - 1;
        if t >= self.knots[n + 1] {
            return n;
        }
        if t <= self.knots[p] {
            return p;
        }
        // Largest i in [p, n] with knots[i] <= t.
        let i = self.knots[..=n + 1].partition_point(|&k| k <= t);
        (i - 1).clamp(p, n)
    }

    /// Values of the `degree + 1` basis functions that are non-zero on `span` at `t`:
    /// `N[span − degree + j](t)` for `j = 0..=degree`.
    pub fn basis(&self, span: usize, t: f64) -> Vec<f64> {
        self.basis_derivatives(span, t, 0).swap_remove(0)
    }

    /// Basis functions and their derivatives up to order `n` on `span` at `t`:
    /// `out[k][j]` is the `k`-th derivative of `N[span − degree + j]`. Orders above the
    /// degree are zero.
    pub fn basis_derivatives(&self, span: usize, t: f64, n: usize) -> Vec<Vec<f64>> {
        let p = self.degree;
        let u = &self.knots;
        // table[q][j] = N[span − q + j, q](t): the non-zero basis functions of every degree
        // q ≤ p on this span (Cox–de Boor, built up one degree at a time).
        let mut table: Vec<Vec<f64>> = vec![vec![1.0]];
        for q in 1..=p {
            let prev = &table[q - 1];
            let mut row = vec![0.0; q + 1];
            for (j, slot) in row.iter_mut().enumerate() {
                let i = span + j - q;
                let mut v = 0.0;
                if j >= 1 {
                    let d = u[i + q] - u[i];
                    if d != 0.0 {
                        v += (t - u[i]) / d * prev[j - 1];
                    }
                }
                if j < q {
                    let d = u[i + q + 1] - u[i + 1];
                    if d != 0.0 {
                        v += (u[i + q + 1] - t) / d * prev[j];
                    }
                }
                *slot = v;
            }
            table.push(row);
        }
        // D^k N[i, q] = q (D^(k−1) N[i, q−1] / (u[i+q] − u[i])
        //                 − D^(k−1) N[i+1, q−1] / (u[i+q+1] − u[i+1])).
        let deriv = |k: usize| -> Vec<f64> {
            // cur[q'] for q' = p − k + m, m = 0..=k: derivative of order m of degree q'.
            let mut cur = table[p - k.min(p)].clone();
            for q in (p - k.min(p) + 1)..=p {
                let mut row = vec![0.0; q + 1];
                for (j, slot) in row.iter_mut().enumerate() {
                    let i = span + j - q;
                    let mut v = 0.0;
                    if j >= 1 {
                        let d = u[i + q] - u[i];
                        if d != 0.0 {
                            v += cur[j - 1] / d;
                        }
                    }
                    if j < q {
                        let d = u[i + q + 1] - u[i + 1];
                        if d != 0.0 {
                            v -= cur[j] / d;
                        }
                    }
                    *slot = q as f64 * v;
                }
                cur = row;
            }
            cur
        };
        (0..=n)
            .map(|k| if k > p { vec![0.0; p + 1] } else { deriv(k) })
            .collect()
    }

    /// [`basis_derivatives`](Self::basis_derivatives) up to order 2 without allocating,
    /// for degrees up to [`FAST_DEGREE`]: `out[k][j]`, `k ≤ 2`, `j ≤ degree`. Returns
    /// `false` (leaving `out` untouched) for higher degrees.
    pub(crate) fn basis_derivatives2(
        &self,
        span: usize,
        t: f64,
        out: &mut [[f64; FAST_DEGREE + 1]; 3],
    ) -> bool {
        let p = self.degree;
        if p > FAST_DEGREE {
            return false;
        }
        let u = &self.knots;
        let mut table = [[0.0f64; FAST_DEGREE + 1]; FAST_DEGREE + 1];
        table[0][0] = 1.0;
        for q in 1..=p {
            for j in 0..=q {
                let i = span + j - q;
                let mut v = 0.0;
                if j >= 1 {
                    let d = u[i + q] - u[i];
                    if d != 0.0 {
                        v += (t - u[i]) / d * table[q - 1][j - 1];
                    }
                }
                if j < q {
                    let d = u[i + q + 1] - u[i + 1];
                    if d != 0.0 {
                        v += (u[i + q + 1] - t) / d * table[q - 1][j];
                    }
                }
                table[q][j] = v;
            }
        }
        for (k, row_out) in out.iter_mut().enumerate() {
            if k > p {
                row_out[..=p].fill(0.0);
                continue;
            }
            let mut cur = [0.0f64; FAST_DEGREE + 1];
            cur[..=p - k].copy_from_slice(&table[p - k][..=p - k]);
            for q in (p - k + 1)..=p {
                let mut row = [0.0f64; FAST_DEGREE + 1];
                for (j, slot) in row.iter_mut().enumerate().take(q + 1) {
                    let i = span + j - q;
                    let mut v = 0.0;
                    if j >= 1 {
                        let d = u[i + q] - u[i];
                        if d != 0.0 {
                            v += cur[j - 1] / d;
                        }
                    }
                    if j < q {
                        let d = u[i + q + 1] - u[i + 1];
                        if d != 0.0 {
                            v -= cur[j] / d;
                        }
                    }
                    *slot = q as f64 * v;
                }
                cur = row;
            }
            row_out[..=p].copy_from_slice(&cur[..=p]);
        }
        true
    }

    /// The vector with `t` inserted `times` times (no validation of the multiplicity).
    pub(crate) fn with_inserted(&self, t: f64, times: usize) -> Vec<f64> {
        let at = self.knots.partition_point(|&k| k <= t);
        let mut k = self.knots.clone();
        k.splice(at..at, std::iter::repeat_n(t, times));
        k
    }

    /// Affinely map the domain onto `[a, b]`.
    pub fn reparameterized(&self, a: f64, b: f64) -> Result<Self, GeometryError> {
        let d = self.domain();
        let s = (b - a) / d.length();
        Self::new(
            self.degree,
            self.knots.iter().map(|&k| a + (k - d.min) * s).collect(),
        )
    }

    /// The knots of the reversed curve: `k ↦ a + b − k`, in increasing order.
    pub fn reversed(&self) -> Self {
        let d = self.domain();
        let mut k: Vec<f64> = self.knots.iter().map(|&k| d.min + d.max - k).collect();
        k.reverse();
        Self {
            degree: self.degree,
            knots: k,
        }
    }
}

/// Binomial coefficient `n choose k` as `f64` (small arguments).
pub(crate) fn binomial(n: usize, k: usize) -> f64 {
    if k > n {
        return 0.0;
    }
    let k = k.min(n - k);
    let mut r = 1.0;
    for i in 0..k {
        r = r * (n - i) as f64 / (i + 1) as f64;
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bad_vectors() {
        assert!(KnotVector::new(0, vec![0.0, 1.0]).is_err());
        assert!(KnotVector::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0]).is_err());
        assert!(KnotVector::new(1, vec![0.0, 0.5, 1.0, 1.0]).is_err());
        assert!(KnotVector::new(1, vec![0.0, 0.0, 1.0, 0.5, 1.0, 1.0]).is_err());
        assert!(KnotVector::new(1, vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0]).is_err());
        assert!(KnotVector::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).is_err());
        assert!(KnotVector::new(2, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).is_err());
        assert!(KnotVector::new(2, vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]).is_ok());
    }

    #[test]
    #[allow(clippy::needless_range_loop)]
    fn basis_is_a_partition_of_unity_with_matching_derivatives() {
        let kv = KnotVector::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.5, 0.5, 0.8, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let h = 1e-6;
        for i in 0..=50 {
            let t = i as f64 / 50.0;
            let s = kv.span(t);
            let d = kv.basis_derivatives(s, t, 3);
            assert!((d[0].iter().sum::<f64>() - 1.0).abs() < 1e-12);
            assert!(d[1].iter().sum::<f64>().abs() < 1e-9);
            // Compare against finite differences away from knots.
            if [0.3, 0.5, 0.8].iter().all(|k: &f64| (t - k).abs() > 1e-3)
                && t > 1e-3
                && t < 1.0 - 1e-3
            {
                let full = |t: f64| {
                    let s = kv.span(t);
                    let b = kv.basis(s, t);
                    let mut v = vec![0.0; kv.count()];
                    for j in 0..=3 {
                        v[s - 3 + j] = b[j];
                    }
                    v
                };
                let (lo, hi) = (full(t - h), full(t + h));
                let mid = full(t);
                for j in 0..=3 {
                    let k = s - 3 + j;
                    let fd1 = (hi[k] - lo[k]) / (2.0 * h);
                    let fd2 = (hi[k] - 2.0 * mid[k] + lo[k]) / (h * h);
                    assert!((d[1][j] - fd1).abs() < 1e-5, "d1 at {t}");
                    assert!(
                        (d[2][j] - fd2).abs() < 1e-2,
                        "d2 at {t}: {} vs {fd2}",
                        d[2][j]
                    );
                }
            }
        }
    }

    #[test]
    fn span_lookup_handles_ends_and_repeated_knots() {
        let kv = KnotVector::new(2, vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]).unwrap();
        assert_eq!(kv.span(0.0), 2);
        assert_eq!(kv.span(0.25), 2);
        assert_eq!(kv.span(0.5), 4);
        assert_eq!(kv.span(1.0), 4);
        assert_eq!(kv.span(7.0), 4);
        assert_eq!(kv.span(-1.0), 2);
    }

    #[test]
    fn binomials() {
        assert_eq!(binomial(4, 2), 6.0);
        assert_eq!(binomial(5, 0), 1.0);
        assert_eq!(binomial(2, 3), 0.0);
    }
}
