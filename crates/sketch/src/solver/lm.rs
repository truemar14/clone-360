//! Damped minimum-norm Gauss–Newton (Levenberg–Marquardt) iteration.
//!
//! Sketches are almost always under-constrained, so the system `J dx = -f` has many
//! solutions. Like SolveSpace we take the minimum-(weighted-)norm one,
//! `dx = W Jᵀ (J W Jᵀ + λI)⁻¹ (-f)`, which moves geometry as little as possible: unconstrained
//! entities stay put, and dragged points (small weight) are the last thing to move. The
//! damping `λ` is adapted Levenberg–Marquardt style; it also keeps the step well defined
//! when equations are redundant (`J Jᵀ` singular).
//!
//! The system is split into independent components (variables connected through
//! equations) first, and each is solved on its own.

use c360_core_math::nalgebra::{DMatrix, DVector};

use super::SolverConfig;
use super::build::{Equation, Slot, System};
use crate::dual::Dual;

/// Result of the iteration.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Outcome {
    /// Largest number of iterations any component needed.
    pub iterations: usize,
    /// Largest absolute residual over all equations at the end.
    pub max_residual: f64,
    /// Whether every equation is within tolerance.
    pub converged: bool,
}

/// Scratch evaluator for equations over the global variable vector.
pub(crate) struct Evaluator {
    vals: Vec<f64>,
    duals: Vec<Dual>,
}

impl Evaluator {
    pub fn new() -> Self {
        Self {
            vals: Vec::new(),
            duals: Vec::new(),
        }
    }

    /// Residual of `eq` at variable values `x`.
    pub fn value(&mut self, eq: &Equation, x: &[f64]) -> f64 {
        self.vals.clear();
        self.vals.extend(eq.slots.iter().map(|s| match *s {
            Slot::Var(v) => x[v as usize],
            Slot::Const(c) => c,
        }));
        eq.kind.eval(&self.vals)
    }

    /// Append `(var, ∂f/∂var)` for every distinct variable of `eq` to `row`.
    pub fn gradient(&mut self, eq: &Equation, x: &[f64], row: &mut Vec<(u32, f64)>) {
        let start = row.len();
        for s in &eq.slots {
            if let Slot::Var(v) = *s
                && !row[start..].iter().any(|&(u, _)| u == v)
            {
                row.push((v, 0.0));
            }
        }
        for entry in &mut row[start..] {
            let var = entry.0;
            self.duals.clear();
            self.duals.extend(eq.slots.iter().map(|s| match *s {
                Slot::Var(v) => Dual::new(x[v as usize], if v == var { 1.0 } else { 0.0 }),
                Slot::Const(c) => Dual::new(c, 0.0),
            }));
            entry.1 = eq.kind.eval(&self.duals).d;
        }
    }
}

/// Solve the system in place.
pub(crate) fn solve(sys: &mut System, config: &SolverConfig) -> Outcome {
    let n = sys.var_count();
    // Union–find of variables over shared equations.
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn find(p: &mut [u32], mut a: u32) -> u32 {
        while p[a as usize] != a {
            p[a as usize] = p[p[a as usize] as usize];
            a = p[a as usize];
        }
        a
    }
    for eq in &sys.equations {
        let mut first = None;
        for s in &eq.slots {
            if let Slot::Var(v) = *s {
                match first {
                    None => first = Some(find(&mut parent, v)),
                    Some(r) => {
                        let rv = find(&mut parent, v);
                        if rv != r {
                            parent[rv as usize] = r;
                        }
                    }
                }
            }
        }
    }
    let mut comp_of_root = vec![u32::MAX; n];
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for (i, eq) in sys.equations.iter().enumerate() {
        let v = eq
            .slots
            .iter()
            .find_map(|s| match s {
                Slot::Var(v) => Some(*v),
                Slot::Const(_) => None,
            })
            .expect("equations without variables are filtered when building");
        let root = find(&mut parent, v) as usize;
        if comp_of_root[root] == u32::MAX {
            comp_of_root[root] = comps.len() as u32;
            comps.push(Vec::new());
        }
        comps[comp_of_root[root] as usize].push(i);
    }

    let mut outcome = Outcome {
        iterations: 0,
        max_residual: 0.0,
        converged: true,
    };
    let mut ev = Evaluator::new();
    for eqs in &comps {
        let o = solve_component(sys, eqs, config, &mut ev);
        outcome.iterations = outcome.iterations.max(o.iterations);
        outcome.max_residual = outcome.max_residual.max(o.max_residual);
        outcome.converged &= o.converged;
    }
    outcome
}

fn residuals(sys: &System, eqs: &[usize], x: &[f64], ev: &mut Evaluator, f: &mut DVector<f64>) {
    for (i, &e) in eqs.iter().enumerate() {
        f[i] = ev.value(&sys.equations[e], x);
    }
}

fn max_abs(f: &DVector<f64>) -> f64 {
    f.iter().fold(0.0, |m, v| {
        if v.is_nan() {
            f64::INFINITY
        } else {
            m.max(v.abs())
        }
    })
}

fn solve_component(
    sys: &mut System,
    eqs: &[usize],
    config: &SolverConfig,
    ev: &mut Evaluator,
) -> Outcome {
    let m = eqs.len();
    let mut x = sys.vars.clone();
    let mut f = DVector::zeros(m);
    residuals(sys, eqs, &x, ev, &mut f);
    let mut err = f.norm_squared();

    let mut rows: Vec<Vec<(u32, f64)>> = vec![Vec::new(); m];
    let mut a = DMatrix::<f64>::zeros(m, m);
    let mut x_new = x.clone();
    let mut f_new = DVector::zeros(m);
    let mut lambda: f64 = 0.0;
    let mut iterations = 0;

    let converged = loop {
        if max_abs(&f) <= config.tolerance {
            break true;
        }
        if iterations >= config.max_iterations {
            break false;
        }
        iterations += 1;

        // Jacobian rows, then A = J W Jᵀ, accumulated column by column of J.
        let mut cols: std::collections::HashMap<u32, Vec<(usize, f64)>> =
            std::collections::HashMap::new();
        for (i, &e) in eqs.iter().enumerate() {
            rows[i].clear();
            ev.gradient(&sys.equations[e], &x, &mut rows[i]);
            for &(v, d) in &rows[i] {
                if d != 0.0 {
                    cols.entry(v).or_default().push((i, d));
                }
            }
        }
        a.fill(0.0);
        for (&v, col) in &cols {
            let w = sys.weights[v as usize];
            for &(i, di) in col {
                for &(j, dj) in col {
                    a[(i, j)] += di * w * dj;
                }
            }
        }
        let max_diag = (0..m).map(|i| a[(i, i)]).fold(0.0, f64::max);
        if max_diag <= 0.0 {
            break false; // all gradients vanish: nothing can reduce the residual
        }
        let lambda_min = 1e-12 * max_diag;
        lambda = lambda.max(lambda_min);

        let accepted = loop {
            let mut damped = a.clone();
            for i in 0..m {
                damped[(i, i)] += lambda;
            }
            let Some(chol) = damped.cholesky() else {
                lambda *= 10.0;
                if lambda > 1e10 * max_diag {
                    break false;
                }
                continue;
            };
            let y = chol.solve(&(-&f));
            x_new.copy_from_slice(&x);
            for (&v, col) in &cols {
                let step: f64 = col.iter().map(|&(i, d)| d * y[i]).sum();
                x_new[v as usize] += sys.weights[v as usize] * step;
            }
            residuals(sys, eqs, &x_new, ev, &mut f_new);
            let err_new = f_new.norm_squared();
            if err_new.is_finite() && err_new < err {
                std::mem::swap(&mut x, &mut x_new);
                std::mem::swap(&mut f, &mut f_new);
                err = err_new;
                lambda = (lambda * 0.1).max(lambda_min);
                break true;
            }
            lambda *= 10.0;
            if lambda > 1e10 * max_diag {
                break false;
            }
        };
        if !accepted {
            break max_abs(&f) <= config.tolerance;
        }
    };

    // Only this component's variables changed; copy them back.
    for &e in eqs {
        for s in &sys.equations[e].slots {
            if let Slot::Var(v) = *s {
                sys.vars[v as usize] = x[v as usize];
            }
        }
    }
    Outcome {
        iterations,
        max_residual: max_abs(&f),
        converged,
    }
}
