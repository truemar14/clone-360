//! Sparse `L D Lᵀ` factorisation of symmetric positive definite matrices.
//!
//! The Gauss–Newton step solves `(J W Jᵀ + λI) y = -f`, where `J W Jᵀ` couples two
//! equations only when they share a variable. Sketch equations touch a handful of variables
//! each, so the matrix is very sparse. The pattern is fixed for a whole solve, so the
//! fill-reducing ordering (greedy minimum degree on the explicit elimination graph) and the
//! symbolic factorisation are computed once and every iteration only refactors numerically.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// A symmetric matrix with a fixed sparsity pattern and its `L D Lᵀ` factorisation.
#[derive(Debug, Clone)]
pub(crate) struct SparseLdl {
    /// `perm[k]` is the original index eliminated at step `k`; `inv` is its inverse.
    perm: Vec<usize>,
    inv: Vec<usize>,
    /// Column `k` of the filled strict lower triangle, in permuted indices:
    /// `rows[col_ptr[k]..col_ptr[k + 1]]` (sorted, all `> k`).
    col_ptr: Vec<usize>,
    rows: Vec<usize>,
    /// The assembled matrix on the filled pattern (fill entries stay zero).
    a_diag: Vec<f64>,
    a_val: Vec<f64>,
    /// The factorisation: unit lower `L` on the same pattern, and `D`.
    l_val: Vec<f64>,
    d: Vec<f64>,
}

/// Union of two sorted lists, dropping `skip_a` and `skip_b`.
fn merge(a: &[usize], b: &[usize], skip_a: usize, skip_b: usize) -> Vec<usize> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        let v = match (a.get(i), b.get(j)) {
            (Some(&x), Some(&y)) if x == y => {
                i += 1;
                j += 1;
                x
            }
            (Some(&x), Some(&y)) if x < y => {
                i += 1;
                x
            }
            (Some(&x), None) => {
                i += 1;
                x
            }
            (_, Some(&y)) => {
                j += 1;
                y
            }
            (None, None) => unreachable!(),
        };
        if v != skip_a && v != skip_b {
            out.push(v);
        }
    }
    out
}

impl SparseLdl {
    /// Analyse an `n × n` symmetric pattern given by its off-diagonal `edges` (either
    /// orientation; duplicates allowed).
    pub fn new(n: usize, edges: impl IntoIterator<Item = (usize, usize)>) -> Self {
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, j) in edges {
            if i != j {
                adj[i].push(j);
                adj[j].push(i);
            }
        }
        for a in &mut adj {
            a.sort_unstable();
            a.dedup();
        }

        // Greedy minimum degree on the elimination graph. Eliminating `v` turns its
        // neighbours into a clique; those neighbours are exactly column `v` of L.
        let mut heap: BinaryHeap<Reverse<(usize, usize)>> =
            (0..n).map(|v| Reverse((adj[v].len(), v))).collect();
        let mut eliminated = vec![false; n];
        let mut perm = Vec::with_capacity(n);
        let mut structure: Vec<Vec<usize>> = vec![Vec::new(); n];
        while let Some(Reverse((deg, v))) = heap.pop() {
            if eliminated[v] || deg != adj[v].len() {
                continue; // stale entry
            }
            eliminated[v] = true;
            perm.push(v);
            let nbrs = std::mem::take(&mut adj[v]);
            for &u in &nbrs {
                adj[u] = merge(&adj[u], &nbrs, u, v);
                heap.push(Reverse((adj[u].len(), u)));
            }
            structure[v] = nbrs;
        }
        let mut inv = vec![0; n];
        for (k, &v) in perm.iter().enumerate() {
            inv[v] = k;
        }
        let mut col_ptr = Vec::with_capacity(n + 1);
        let mut rows = Vec::new();
        col_ptr.push(0);
        for &v in &perm {
            let mut col: Vec<usize> = structure[v].iter().map(|&u| inv[u]).collect();
            col.sort_unstable();
            rows.extend(col);
            col_ptr.push(rows.len());
        }
        let nnz = rows.len();
        Self {
            perm,
            inv,
            col_ptr,
            rows,
            a_diag: vec![0.0; n],
            a_val: vec![0.0; nnz],
            l_val: vec![0.0; nnz],
            d: vec![0.0; n],
        }
    }

    /// Position of permuted entry `(r, c)`, `r > c`, in the column arrays.
    fn position(&self, r: usize, c: usize) -> usize {
        let col = &self.rows[self.col_ptr[c]..self.col_ptr[c + 1]];
        self.col_ptr[c]
            + col
                .binary_search(&r)
                .expect("entry is inside the analysed pattern")
    }

    /// Zero the assembled matrix.
    pub fn clear(&mut self) {
        self.a_diag.fill(0.0);
        self.a_val.fill(0.0);
    }

    /// Add `v` to entry `(i, j)` (original indices). Off-diagonal entries are stored once,
    /// so add each symmetric pair once.
    pub fn add(&mut self, i: usize, j: usize, v: f64) {
        let (pi, pj) = (self.inv[i], self.inv[j]);
        if pi == pj {
            self.a_diag[pi] += v;
        } else {
            let p = self.position(pi.max(pj), pi.min(pj));
            self.a_val[p] += v;
        }
    }

    /// Largest diagonal entry of the assembled matrix.
    pub fn max_diagonal(&self) -> f64 {
        self.a_diag.iter().copied().fold(0.0, f64::max)
    }

    /// Factor `A + shift·I`. Returns `false` if it is not numerically positive definite.
    pub fn factor(&mut self, shift: f64) -> bool {
        let n = self.d.len();
        self.l_val.copy_from_slice(&self.a_val);
        for (d, a) in self.d.iter_mut().zip(&self.a_diag) {
            *d = a + shift;
        }
        let scale = self.d.iter().copied().fold(0.0, f64::max);
        for k in 0..n {
            let dk = self.d[k];
            if dk.is_nan() || dk <= 1e-14 * scale {
                return false;
            }
            let (start, end) = (self.col_ptr[k], self.col_ptr[k + 1]);
            for p in start..end {
                self.l_val[p] /= dk;
            }
            // Right-looking update of the trailing submatrix.
            for p in start..end {
                let (rp, lp) = (self.rows[p], self.l_val[p]);
                self.d[rp] -= lp * lp * dk;
                for q in p + 1..end {
                    let (rq, lq) = (self.rows[q], self.l_val[q]);
                    let pos = self.position(rq, rp);
                    self.l_val[pos] -= lq * lp * dk;
                }
            }
        }
        true
    }

    /// Solve `(A + shift·I) x = b` in place with the last factorisation.
    pub fn solve(&self, b: &mut [f64]) {
        let n = self.d.len();
        let mut y: Vec<f64> = (0..n).map(|k| b[self.perm[k]]).collect();
        for k in 0..n {
            let yk = y[k];
            for p in self.col_ptr[k]..self.col_ptr[k + 1] {
                y[self.rows[p]] -= self.l_val[p] * yk;
            }
        }
        for (yk, dk) in y.iter_mut().zip(&self.d) {
            *yk /= dk;
        }
        for k in (0..n).rev() {
            let mut s = y[k];
            for p in self.col_ptr[k]..self.col_ptr[k + 1] {
                s -= self.l_val[p] * y[self.rows[p]];
            }
            y[k] = s;
        }
        for k in 0..n {
            b[self.perm[k]] = y[k];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use c360_core_math::nalgebra::{DMatrix, DVector};

    /// A random-ish sparse SPD matrix solves the same as nalgebra's dense Cholesky.
    #[test]
    fn matches_dense_cholesky() {
        let n = 40;
        let mut edges = Vec::new();
        let mut dense = DMatrix::<f64>::zeros(n, n);
        for i in 0..n {
            for j in 0..i {
                if (i * 7 + j * 13) % 11 == 0 || i == j + 1 {
                    let v = ((i * 31 + j * 17) % 19) as f64 / 19.0 - 0.5;
                    edges.push((i, j));
                    dense[(i, j)] = v;
                    dense[(j, i)] = v;
                }
            }
        }
        for i in 0..n {
            dense[(i, i)] = 6.0 + (i % 5) as f64;
        }
        let mut ldl = SparseLdl::new(n, edges.iter().copied());
        for i in 0..n {
            ldl.add(i, i, dense[(i, i)]);
            for j in 0..i {
                if dense[(i, j)] != 0.0 {
                    ldl.add(i, j, dense[(i, j)]);
                }
            }
        }
        assert!(ldl.factor(0.5));
        let b: Vec<f64> = (0..n).map(|i| (i as f64).sin()).collect();
        let mut x = b.clone();
        ldl.solve(&mut x);
        let shifted = &dense + DMatrix::<f64>::identity(n, n) * 0.5;
        let expected = shifted.cholesky().unwrap().solve(&DVector::from_vec(b));
        for i in 0..n {
            assert!(
                (x[i] - expected[i]).abs() < 1e-12,
                "{i}: {} vs {}",
                x[i],
                expected[i]
            );
        }
    }

    #[test]
    fn rejects_indefinite() {
        let mut ldl = SparseLdl::new(2, [(0, 1)]);
        ldl.add(0, 0, 1.0);
        ldl.add(1, 1, 1.0);
        ldl.add(0, 1, 2.0);
        assert!(!ldl.factor(0.0));
    }
}
