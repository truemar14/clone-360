//! Solver benchmarks. The target is a 500-constraint sketch solving in under 16 ms (one
//! frame at 60 Hz) on a laptop. Run with `cargo bench -p c360-sketch`.

use std::hint::black_box;

use c360_core_math::Vector2;
use c360_sketch::{ConstraintSolver, SolveRequest, SolveStatus, Solver};
use criterion::{Criterion, criterion_group, criterion_main};

mod scenarios;

fn bench(c: &mut Criterion) {
    let solver = Solver::default();
    let mut group = c.benchmark_group("solve_500");
    for (name, build) in [
        ("mixed", scenarios::mixed_chain as fn(usize, bool) -> _),
        ("coupled", scenarios::coupled_chain),
    ] {
        let units = if name == "mixed" { 42 } else { 63 };
        let (sketch, handle) = build(units, true);
        assert!(sketch.constraints().count() >= 500);

        // Full solve from a perturbed drawing, without and with analysis.
        let fast = SolveRequest {
            analyze: false,
            ..SolveRequest::default()
        };
        group.bench_function(format!("{name}/solve"), |b| {
            b.iter_batched(
                || sketch.clone(),
                |mut s| {
                    let r = solver.solve(&mut s, &fast);
                    assert_eq!(r.status, SolveStatus::Solved);
                    black_box(s)
                },
                criterion::BatchSize::LargeInput,
            )
        });
        group.bench_function(format!("{name}/solve+analyze"), |b| {
            b.iter_batched(
                || sketch.clone(),
                |mut s| black_box(solver.solve(&mut s, &SolveRequest::default())),
                criterion::BatchSize::LargeInput,
            )
        });

        // One drag frame on the solved, unfixed sketch.
        let (mut free, handle_free) = build(units, false);
        let _ = handle;
        solver.solve(&mut free, &SolveRequest::default());
        let target = free.point(handle_free).expect("point") + Vector2::new(0.5, -0.3);
        let drag = [(handle_free, target)];
        group.bench_function(format!("{name}/drag"), |b| {
            b.iter_batched(
                || free.clone(),
                |mut s| {
                    let r = solver.solve(&mut s, &SolveRequest::drag(&drag));
                    assert_eq!(r.status, SolveStatus::Solved);
                    black_box(s)
                },
                criterion::BatchSize::LargeInput,
            )
        });
    }
    group.finish();
}

/// Profile extraction on the solved mixed chain (rectangles, circles and tangent lines).
fn profiles(c: &mut Criterion) {
    let (mut sketch, _) = scenarios::mixed_chain(42, true);
    Solver::default().solve(&mut sketch, &SolveRequest::default());
    let curves = sketch.entities().filter(|(_, e)| e.kind.is_curve()).count();
    c.bench_function(&format!("profiles/mixed ({curves} curves)"), |b| {
        b.iter(|| black_box(sketch.profiles()))
    });
}

criterion_group!(benches, bench, profiles);
criterion_main!(benches);
