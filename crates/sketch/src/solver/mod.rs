//! The numeric constraint solver. See the crate README for the design.

mod build;
mod lm;
mod rank;
pub(crate) mod residual;
mod sparse;

use c360_core_math::Point2;

use crate::constraint::{ConstraintId, NoParameters, ParameterResolver};
use crate::entity::EntityId;
use crate::sketch::Sketch;

/// Tuning knobs of the [`Solver`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolverConfig {
    /// Maximum Gauss–Newton iterations per independent component.
    pub max_iterations: usize,
    /// Largest residual (sketch units or radians) that counts as satisfied.
    pub tolerance: f64,
    /// Step weight of dragged points relative to other parameters (`< 1` means they resist
    /// moving away from the cursor).
    pub drag_weight: f64,
}

impl Default for SolverConfig {
    fn default() -> Self {
        Self {
            max_iterations: 100,
            tolerance: 1e-10,
            drag_weight: 1e-6,
        }
    }
}

/// What to solve for.
#[derive(Clone, Copy)]
pub struct SolveRequest<'a> {
    /// Resolves [`Dimension::Expression`](crate::Dimension::Expression) values.
    pub parameters: &'a dyn ParameterResolver,
    /// Points being dragged and where the cursor wants them. The solver satisfies every
    /// constraint while keeping these points as close to their targets as it can.
    pub drag: &'a [(EntityId, Point2)],
    /// Run degree-of-freedom, redundancy and conflict analysis after solving. Drag frames
    /// skip it (a failed frame is just rejected); without it a failed solve reports `Failed`
    /// (or `OverConstrained` for contradictions with fixed geometry) and blames nothing.
    pub analyze: bool,
}

impl std::fmt::Debug for SolveRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SolveRequest")
            .field("drag", &self.drag)
            .field("analyze", &self.analyze)
            .finish_non_exhaustive()
    }
}

impl Default for SolveRequest<'_> {
    fn default() -> Self {
        Self {
            parameters: &NoParameters,
            drag: &[],
            analyze: true,
        }
    }
}

impl<'a> SolveRequest<'a> {
    /// A full solve with analysis, resolving expressions through `parameters`.
    pub fn with_parameters(parameters: &'a dyn ParameterResolver) -> Self {
        Self {
            parameters,
            ..Self::default()
        }
    }

    /// An interactive drag frame: warm-started from the current geometry, no analysis.
    pub fn drag(drag: &'a [(EntityId, Point2)]) -> Self {
        Self {
            drag,
            analyze: false,
            ..Self::default()
        }
    }
}

/// Why a constraint was left out of the solve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// A dimension expression could not be resolved.
    UnresolvedParameter(String),
    /// A dimension resolved to a non-finite or (for lengths) negative value.
    InvalidValue,
    /// The constraint references a missing entity or one of the wrong kind.
    InvalidReference,
    /// Tangency/curvature between these curve types needs them to share an endpoint.
    NeedsSharedEndpoint,
}

/// Overall result of a solve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolveStatus {
    /// Every applied constraint is satisfied. Some may be [redundant](SolveReport::redundant).
    Solved,
    /// Some constraints contradict each other or fixed geometry; see
    /// [`SolveReport::conflicting`] and [`SolveReport::inconsistent`]. The sketch is left
    /// unchanged.
    OverConstrained,
    /// The solver did not converge and found no contradiction (for example the starting
    /// geometry is too far from any solution). The sketch is left unchanged.
    Failed,
}

/// Everything a solve found out.
#[derive(Debug, Clone, PartialEq)]
pub struct SolveReport {
    /// Outcome.
    pub status: SolveStatus,
    /// Remaining degrees of freedom (0 = fully constrained). `None` when analysis was skipped.
    pub dof: Option<u32>,
    /// Iterations used (largest over independent components).
    pub iterations: usize,
    /// Largest residual at the end.
    pub max_residual: f64,
    /// Constraints that add nothing (implied by earlier constraints). Fusion 360 refuses to
    /// add these; the UI can do the same.
    pub redundant: Vec<ConstraintId>,
    /// Constraints that contradict earlier ones.
    pub conflicting: Vec<ConstraintId>,
    /// Constraints that could not be applied.
    pub skipped: Vec<(ConstraintId, SkipReason)>,
    /// Fixed entities whose own geometry cannot hold (an arc whose end is off its circle).
    /// Unfix them or correct the geometry; the solve reports `OverConstrained` meanwhile.
    pub inconsistent: Vec<EntityId>,
    /// Entities that can still move (Fusion draws them blue; the rest black). Empty when
    /// analysis was skipped.
    pub under_constrained: Vec<EntityId>,
}

impl SolveReport {
    /// Whether the entity is fully constrained. Only meaningful when analysis ran.
    pub fn is_fully_constrained(&self, id: EntityId) -> bool {
        self.dof.is_some() && self.under_constrained.binary_search(&id).is_err()
    }
}

/// Moves sketch entities so constraints are satisfied.
pub trait ConstraintSolver: std::fmt::Debug {
    /// Solve in place, keeping entities as close to their current positions as possible.
    /// On failure the sketch is left unchanged.
    fn solve(&self, sketch: &mut Sketch, request: &SolveRequest<'_>) -> SolveReport;
}

/// The default solver: substitution, then damped minimum-norm Gauss–Newton per independent
/// component, then sparse rank analysis.
#[derive(Debug, Clone, Copy, Default)]
pub struct Solver {
    /// Tuning knobs.
    pub config: SolverConfig,
}

impl Solver {
    /// A solver with the given configuration.
    pub fn new(config: SolverConfig) -> Self {
        Self { config }
    }
}

impl ConstraintSolver for Solver {
    fn solve(&self, sketch: &mut Sketch, request: &SolveRequest<'_>) -> SolveReport {
        let mut sys = build::build(sketch, request, &self.config, build::Mode::Solve);
        let outcome = lm::solve(&mut sys, &self.config);
        let inconsistent = std::mem::take(&mut sys.inconsistent);
        let solved = outcome.converged && !sys.has_fixed_conflict() && inconsistent.is_empty();

        let mut redundant = Vec::new();
        let mut conflicting = Vec::new();
        let mut dof = None;
        let mut under_constrained = Vec::new();
        // Drag frames skip analysis even when they fail: the frame is simply rejected and the
        // next full solve explains it.
        if request.analyze {
            let analysis = self.analyze(sketch, request, &sys, solved);
            redundant = analysis.redundant;
            conflicting = analysis.conflicting;
            dof = Some(analysis.dof);
            under_constrained = analysis.under_constrained;
        }

        let status = if solved {
            sys.write_back(sketch);
            SolveStatus::Solved
        } else if !conflicting.is_empty() || !inconsistent.is_empty() || sys.has_fixed_conflict() {
            SolveStatus::OverConstrained
        } else {
            SolveStatus::Failed
        };
        SolveReport {
            status,
            dof,
            iterations: outcome.iterations,
            max_residual: outcome.max_residual,
            redundant,
            conflicting,
            skipped: sys.skipped,
            inconsistent,
            under_constrained,
        }
    }
}

/// Result of rank analysis.
struct Analysis {
    redundant: Vec<ConstraintId>,
    conflicting: Vec<ConstraintId>,
    dof: u32,
    under_constrained: Vec<EntityId>,
}

impl Solver {
    /// Rank analysis on the sketch rebuilt without substitution, so every constraint's rows
    /// appear in creation order, at the values of `solved`.
    ///
    /// A constraint is redundant when every one of its rows holds and is either fixed-only or
    /// dependent on earlier rows. If the solve failed, a constraint conflicts when one of its
    /// fixed-only rows is violated, or when one of its rows depends on earlier rows that its
    /// residual contradicts (the linearised equations have no solution). Variables whose
    /// component merely ran out of iterations blame nothing.
    fn analyze(
        &self,
        sketch: &Sketch,
        request: &SolveRequest<'_>,
        solved: &build::System,
        success: bool,
    ) -> Analysis {
        let values = solved.raw_values();
        let sys = build::build(sketch, request, &self.config, build::Mode::Analyze(&values));
        let exhausted = sys.var_flags(&solved.raw_flags(&solved.exhausted));
        // A failed solve stops short of degenerate minima; a row whose linearisation needs a
        // step of over 1000 times the size of its component counts as dependent.
        let mut step_limits = vec![0.0; sys.equations.len()];
        if !success {
            for eqs in lm::components(&sys) {
                let vars = eqs.iter().flat_map(|&e| &sys.equations[e].slots);
                let extent = sys.extent(vars.filter_map(|s| match *s {
                    build::Slot::Var(v) => Some(v),
                    build::Slot::Const(_) => None,
                }));
                for e in eqs {
                    step_limits[e] = 1e3 * extent;
                }
            }
        }
        let rank = rank::analyze(&sys, (!success).then_some(&step_limits[..]));
        let tolerance = |eq: &build::Equation| eq.tolerance(sys.tolerance.max(1e-9), &sys.vars);

        let mut dependent_holding = vec![0u32; sketch.constraint_capacity()];
        let mut violated: Vec<bool> = sys.rows.iter().map(|r| r.violated).collect();
        let mut ev = lm::Evaluator::new();
        for &(i, contradiction) in &rank.dependent {
            let eq = &sys.equations[i];
            let Some(cid) = eq.constraint else {
                continue;
            };
            let settled = eq.slots.iter().all(|s| match s {
                build::Slot::Var(v) => !exhausted[*v as usize],
                build::Slot::Const(_) => true,
            });
            if !success && settled && contradiction.abs() > 100.0 * tolerance(eq) {
                violated[cid.index()] = true;
            } else if ev.value(eq, &sys.vars).abs() <= tolerance(eq) {
                dependent_holding[cid.index()] += 1;
            }
        }

        let mut redundant = Vec::new();
        let mut conflicting = Vec::new();
        for (cid, _) in sketch.constraints() {
            let rows = sys.rows[cid.index()];
            if violated[cid.index()] {
                conflicting.push(cid);
            } else if rows.total > 0 && rows.holding + dependent_holding[cid.index()] == rows.total
            {
                redundant.push(cid);
            }
        }
        let under_constrained = sketch
            .entities()
            .filter(|(id, _)| {
                sys.entity_vars(sketch, *id)
                    .iter()
                    .any(|&v| !rank.determined[v as usize])
            })
            .map(|(id, _)| id)
            .collect();
        Analysis {
            redundant,
            conflicting,
            dof: (sys.var_count() - rank.rank) as u32,
            under_constrained,
        }
    }
}
