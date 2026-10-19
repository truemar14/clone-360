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

use super::SolverConfig;
use super::build::{Equation, Slot, System};
use super::sparse::SparseLdl;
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

/// Equation indices of each independent component: equations connected through shared
/// variables.
pub(crate) fn components(sys: &System) -> Vec<Vec<usize>> {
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
    comps
}

/// Solve the system in place.
pub(crate) fn solve(sys: &mut System, config: &SolverConfig) -> Outcome {
    let comps = components(sys);
    let mut outcome = Outcome {
        iterations: 0,
        max_residual: 0.0,
        converged: true,
    };
    let mut ev = Evaluator::new();
    sys.residuals = vec![0.0; sys.equations.len()];
    sys.exhausted = vec![false; sys.vars.len()];
    for eqs in &comps {
        let o = solve_component(sys, eqs, config, &mut ev);
        outcome.iterations = outcome.iterations.max(o.iterations);
        outcome.max_residual = outcome.max_residual.max(o.max_residual);
        outcome.converged &= o.converged;
    }
    outcome
}

/// Move the variables of violated rows whose gradient vanishes (a distance between two
/// coincident points, the length of a zero-length line) by a tiny deterministic offset, so
/// the iteration can leave the degenerate configuration. Returns whether anything moved.
fn nudge(sys: &mut System, eqs: &[usize], extent: f64, f: &[f64], ev: &mut Evaluator) -> bool {
    let mut grad = Vec::new();
    let mut moved = false;
    for (&e, fi) in eqs.iter().zip(f) {
        let eq = &sys.equations[e];
        if fi.abs() <= eq.tolerance(sys.tolerance, &sys.vars) {
            continue;
        }
        grad.clear();
        ev.gradient(eq, &sys.vars, &mut grad);
        if grad.iter().any(|g| g.1 != 0.0) {
            continue;
        }
        // Dragged points stay on the cursor unless nothing else can move.
        let dragged = |v: u32| sys.weights[v as usize] < 1.0;
        let all_dragged = grad.iter().all(|g| dragged(g.0));
        for s in &sys.equations[e].slots {
            if let Slot::Var(v) = *s
                && (all_dragged || !dragged(v))
            {
                // Distinct, well-spread offsets per variable (golden-ratio sequence).
                let h = ((f64::from(v) + 1.0) * 0.618_033_988_749_895).fract() - 0.5;
                let h = h + 0.25f64.copysign(h);
                sys.vars[v as usize] += 1e-6 * extent * h;
                moved = true;
            }
        }
    }
    moved
}

/// Whether every residual is within its equation's tolerance.
fn within(sys: &System, eqs: &[usize], f: &[f64]) -> bool {
    eqs.iter()
        .zip(f)
        .all(|(&e, fi)| fi.abs() <= sys.equations[e].tolerance(sys.tolerance, &sys.vars))
}

fn residuals(sys: &System, eqs: &[usize], ev: &mut Evaluator, f: &mut [f64]) {
    for (fi, &e) in f.iter_mut().zip(eqs) {
        *fi = ev.value(&sys.equations[e], &sys.vars);
    }
}

fn max_abs(f: &[f64]) -> f64 {
    f.iter().fold(0.0, |m, v| {
        if v.is_nan() {
            f64::INFINITY
        } else {
            m.max(v.abs())
        }
    })
}

fn norm_squared(f: &[f64]) -> f64 {
    f.iter().map(|v| v * v).sum()
}

fn solve_component(
    sys: &mut System,
    eqs: &[usize],
    config: &SolverConfig,
    ev: &mut Evaluator,
) -> Outcome {
    let m = eqs.len();
    // Local numbering of the component's variables, and which rows use each.
    let mut vars: Vec<u32> = eqs
        .iter()
        .flat_map(|&e| sys.equations[e].slots.iter())
        .filter_map(|s| match *s {
            Slot::Var(v) => Some(v),
            Slot::Const(_) => None,
        })
        .collect();
    vars.sort_unstable();
    vars.dedup();
    let local = |v: u32| vars.binary_search(&v).expect("variable of this component");
    let mut var_rows: Vec<Vec<usize>> = vec![Vec::new(); vars.len()];
    for (i, &e) in eqs.iter().enumerate() {
        for s in &sys.equations[e].slots {
            if let Slot::Var(v) = *s {
                let rows = &mut var_rows[local(v)];
                if rows.last() != Some(&i) {
                    rows.push(i);
                }
            }
        }
    }
    let mut ldl = SparseLdl::new(
        m,
        var_rows.iter().flat_map(|rows| {
            rows.iter()
                .flat_map(move |&i| rows.iter().map(move |&j| (i, j)))
        }),
    );

    // The iterate lives in `sys.vars` (only this component's entries change); `base` holds
    // the accepted values so a rejected trial step can be undone.
    let mut base: Vec<f64> = vars.iter().map(|&v| sys.vars[v as usize]).collect();
    let extent = sys.extent(vars.iter().copied());
    let mut f = vec![0.0; m];
    residuals(sys, eqs, ev, &mut f);
    let mut err = norm_squared(&f);

    let mut grad: Vec<(u32, f64)> = Vec::new();
    // Per local variable: (row, ∂f_row/∂var) for the current Jacobian.
    let mut cols: Vec<Vec<(usize, f64)>> = vec![Vec::new(); vars.len()];
    let mut f_new = vec![0.0; m];
    let mut y = vec![0.0; m];
    let mut lambda: f64 = 0.0;
    let mut iterations = 0;
    let mut stalled = false;
    let mut nudged = false;
    // Take the current `sys.vars` as the new accepted point.
    macro_rules! restart {
        () => {
            for (k, &v) in vars.iter().enumerate() {
                base[k] = sys.vars[v as usize];
            }
            residuals(sys, eqs, ev, &mut f);
            err = norm_squared(&f);
            lambda = 0.0;
        };
    }

    let converged = loop {
        if within(sys, eqs, &f) {
            break true;
        }
        if iterations >= config.max_iterations {
            break false;
        }
        iterations += 1;

        // Jacobian by columns, then A = J W Jᵀ.
        for c in &mut cols {
            c.clear();
        }
        for (i, &e) in eqs.iter().enumerate() {
            grad.clear();
            ev.gradient(&sys.equations[e], &sys.vars, &mut grad);
            for &(v, d) in &grad {
                cols[local(v)].push((i, d));
            }
        }
        ldl.clear();
        for (k, col) in cols.iter().enumerate() {
            let w = sys.weights[vars[k] as usize];
            for (a, &(i, di)) in col.iter().enumerate() {
                for &(j, dj) in &col[..=a] {
                    ldl.add(i, j, di * w * dj);
                }
            }
        }
        let max_diag = ldl.max_diagonal();
        if max_diag <= 0.0 {
            // All gradients vanish: nothing can reduce the residual, unless the vanishing is
            // an artefact of degenerate geometry.
            if !nudged && nudge(sys, eqs, extent, &f, ev) {
                nudged = true;
                restart!();
                continue;
            }
            stalled = true;
            break false;
        }
        let lambda_min = 1e-12 * max_diag;
        lambda = lambda.max(lambda_min);

        let accepted = loop {
            if !ldl.factor(lambda) {
                lambda *= 10.0;
                if lambda > 1e10 * max_diag {
                    break false;
                }
                continue;
            }
            for (yi, fi) in y.iter_mut().zip(&f) {
                *yi = -fi;
            }
            ldl.solve(&mut y);
            for (k, col) in cols.iter().enumerate() {
                let v = vars[k] as usize;
                let step: f64 = col.iter().map(|&(i, d)| d * y[i]).sum();
                sys.vars[v] = base[k] + sys.weights[v] * step;
            }
            residuals(sys, eqs, ev, &mut f_new);
            let err_new = norm_squared(&f_new);
            if err_new.is_finite() && err_new < err {
                for (k, &v) in vars.iter().enumerate() {
                    base[k] = sys.vars[v as usize];
                }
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
        // Leave `sys.vars` at the accepted point (a rejected trial may have overwritten it).
        for (k, &v) in vars.iter().enumerate() {
            sys.vars[v as usize] = base[k];
        }
        if !accepted {
            if !nudged && nudge(sys, eqs, extent, &f, ev) {
                nudged = true;
                restart!();
                continue;
            }
            stalled = true;
            break within(sys, eqs, &f);
        }
    };

    for (i, &e) in eqs.iter().enumerate() {
        sys.residuals[e] = f[i];
    }
    for &v in &vars {
        sys.exhausted[v as usize] = !converged && !stalled;
    }
    Outcome {
        iterations,
        max_residual: max_abs(&f),
        converged,
    }
}
