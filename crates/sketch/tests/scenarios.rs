//! The benchmark sketches solve correctly (so the benchmark measures real work).

use c360_sketch::{ConstraintSolver, SolveRequest, SolveStatus, Solver};

#[path = "../benches/scenarios/mod.rs"]
mod scenarios;

#[test]
fn mixed_chain_is_fully_constrained() {
    let (mut s, _) = scenarios::mixed_chain(42, true);
    assert!(s.constraints().count() >= 500);
    let r = Solver::default().solve(&mut s, &SolveRequest::default());
    assert_eq!(r.status, SolveStatus::Solved, "{r:?}");
    assert_eq!(r.dof, Some(0));
    assert!(r.redundant.is_empty(), "{:?}", r.redundant);
}

#[test]
fn coupled_chain_is_fully_constrained() {
    let (mut s, _) = scenarios::coupled_chain(63, true);
    assert!(s.constraints().count() >= 500);
    let r = Solver::default().solve(&mut s, &SolveRequest::default());
    assert_eq!(r.status, SolveStatus::Solved, "{r:?}");
    assert_eq!(r.dof, Some(0));
    assert!(r.redundant.is_empty(), "{:?}", r.redundant);
}
