//! Rank analysis of the constraint Jacobian: degrees of freedom, redundant equations and
//! which variables are fully determined.
//!
//! Rows are processed in equation order (internal equations, then constraints in creation
//! order) and reduced against the rows accepted so far, keeping the accepted set in reduced
//! row echelon form. A row that reduces to (numerically) zero depends on earlier rows, so the
//! *later* constraint is the one reported, which is what a user who just added it expects.
//! Each row carries its residual through the same elimination (the augmented matrix
//! `[J | f]`): when a dependent row's residual does not reduce to zero too, the linearised
//! equations it depends on contradict each other.
//! Everything stays sparse; sketch Jacobians have a handful of entries per row and little
//! fill-in.

use super::build::System;
use super::lm::Evaluator;

/// Relative threshold below which a reduced row counts as zero.
const DEPENDENT: f64 = 1e-8;
/// Entries smaller than this are dropped to limit fill-in.
const DROP: f64 = 1e-14;

/// Result of [`analyze`].
#[derive(Debug, Clone)]
pub(crate) struct Rank {
    /// Rank of the Jacobian.
    pub rank: usize,
    /// Equations that depend on earlier ones, with their reduced residual: the amount by
    /// which they contradict the equations they depend on (zero when consistent).
    pub dependent: Vec<(usize, f64)>,
    /// Per variable: whether the constraints pin it down locally.
    pub determined: Vec<bool>,
}

type Row = Vec<(u32, f64)>;

/// `r + alpha * b` for sparse rows sorted by column.
fn axpy(r: &Row, alpha: f64, b: &Row) -> Row {
    let mut out = Vec::with_capacity(r.len() + b.len());
    let (mut i, mut j) = (0, 0);
    while i < r.len() || j < b.len() {
        let (c, v) = match (r.get(i), b.get(j)) {
            (Some(&(ci, vi)), Some(&(cj, vj))) if ci == cj => {
                i += 1;
                j += 1;
                (ci, vi + alpha * vj)
            }
            (Some(&(ci, vi)), Some(&(cj, _))) if ci < cj => {
                i += 1;
                (ci, vi)
            }
            (Some(&(ci, vi)), None) => {
                i += 1;
                (ci, vi)
            }
            (_, Some(&(cj, vj))) => {
                j += 1;
                (cj, alpha * vj)
            }
            (None, None) => unreachable!(),
        };
        if v.abs() > DROP {
            out.push((c, v));
        }
    }
    out
}

fn get(r: &Row, c: u32) -> f64 {
    r.binary_search_by_key(&c, |e| e.0).map_or(0.0, |k| r[k].1)
}

/// Analyse the Jacobian of `sys` at its current variable values.
///
/// With `step_limits` (per equation), a row also counts as dependent when satisfying its
/// linearisation would take a step longer than its limit (its reduced residual over its pivot). That is how a
/// failed solve stopped just short of a degenerate least-squares minimum looks: two distance
/// circles that cannot meet, a triangle with an impossible side.
pub(crate) fn analyze(sys: &System, step_limits: Option<&[f64]>) -> Rank {
    let n = sys.var_count();
    let mut ev = Evaluator::new();
    let mut basis: Vec<Row> = Vec::new();
    let mut basis_rhs: Vec<f64> = Vec::new();
    let mut pivot_of_col: Vec<Option<usize>> = vec![None; n];
    let mut pivot_cols: Vec<u32> = Vec::new();
    // Per column: basis rows that may have an entry there (a superset; checked on use).
    let mut col_rows: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut dependent = Vec::new();

    for (index, eq) in sys.equations.iter().enumerate() {
        let mut r: Row = Vec::new();
        ev.gradient(eq, &sys.vars, &mut r);
        r.retain(|e| e.1 != 0.0);
        r.sort_unstable_by_key(|e| e.0);
        let mut rhs = ev.value(eq, &sys.vars);
        let norm = r.iter().map(|e| e.1 * e.1).sum::<f64>().sqrt();
        if norm < 1e-12 {
            dependent.push((index, rhs));
            continue;
        }
        for e in &mut r {
            e.1 /= norm;
        }
        rhs /= norm;
        // Eliminate existing pivots. Basis rows are zero in every other pivot column, so the
        // pivots present now are all that need eliminating.
        let present: Vec<(usize, f64)> = r
            .iter()
            .filter_map(|&(c, v)| pivot_of_col[c as usize].map(|k| (k, v)))
            .collect();
        for (k, v) in present {
            r = axpy(&r, -v, &basis[k]);
            rhs -= v * basis_rhs[k];
        }
        let Some(&(pc, pv)) = r.iter().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())) else {
            dependent.push((index, rhs));
            continue;
        };
        if pv.abs() < DEPENDENT || step_limits.is_some_and(|l| rhs.abs() > l[index] * pv.abs()) {
            dependent.push((index, rhs));
            continue;
        }
        for e in &mut r {
            e.1 /= pv;
        }
        rhs /= pv;
        let mut touched = std::mem::take(&mut col_rows[pc as usize]);
        touched.sort_unstable();
        touched.dedup();
        for k in touched {
            let v = get(&basis[k], pc);
            if v != 0.0 {
                basis[k] = axpy(&basis[k], -v, &r);
                basis_rhs[k] -= v * rhs;
                for &(c, _) in &r {
                    if c != pc {
                        col_rows[c as usize].push(k);
                    }
                }
            }
        }
        let k = basis.len();
        for &(c, _) in &r {
            col_rows[c as usize].push(k);
        }
        pivot_of_col[pc as usize] = Some(k);
        pivot_cols.push(pc);
        basis.push(r);
        basis_rhs.push(rhs);
    }

    // In reduced row echelon form, e_c lies in the row space exactly when the pivot row of
    // column c has no entries in free columns.
    let mut determined = vec![false; n];
    for (k, row) in basis.iter().enumerate() {
        let c = pivot_cols[k];
        determined[c as usize] = row
            .iter()
            .all(|&(cc, v)| cc == c || pivot_of_col[cc as usize].is_some() || v.abs() < 1e-9);
    }
    Rank {
        rank: basis.len(),
        dependent,
        determined,
    }
}
