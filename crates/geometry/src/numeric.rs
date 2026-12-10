//! Small numeric building blocks shared by curves and surfaces: closest-point Newton
//! iterations, trigonometric extents and Gauss–Legendre quadrature.

use c360_core_math::nalgebra::{self, SVector};
use c360_core_math::{Interval, Tolerance};

/// Maximum Newton iterations for projections. Newton converges quadratically from a good
/// seed, so hitting this means the seed was poor; the best iterate is still returned.
pub(crate) const MAX_NEWTON_ITERATIONS: usize = 64;

/// Replace infinite ends by ±`1e9` so numeric sampling never sees an infinity. Every
/// analytic curve with an unbounded domain overrides the numeric paths, so this is only a
/// guard.
pub(crate) fn finite_range(range: Interval) -> Interval {
    const BIG: f64 = 1e9;
    Interval {
        min: if range.min.is_finite() {
            range.min
        } else {
            -BIG
        },
        max: if range.max.is_finite() {
            range.max
        } else {
            BIG
        },
    }
}

/// Map `t` into `[range.min, range.min + period)`.
pub(crate) fn wrap(t: f64, start: f64, period: f64) -> f64 {
    let w = (t - start).rem_euclid(period);
    start + w
}

/// Result of a 1-parameter projection: `(t, squared distance)`.
pub(crate) struct Projection1 {
    pub t: f64,
    pub dist2: f64,
}

/// Find the parameter in `range` minimising `|C(t) - target|` for a curve in `D`
/// dimensions.
///
/// `eval` returns `(C, C', C'')` at a parameter. The range is sampled at `samples + 1`
/// points; Newton's method on `f(t) = (C - P)·C'` is started from every sampled local
/// minimum, and the endpoints are always candidates, so the global minimum is found as long
/// as the sampling resolves the curve's wiggles. When `period` is `Some` and `range` covers
/// a full period, iterates wrap around instead of clamping.
pub(crate) fn project_on_curve<const D: usize>(
    eval: impl Fn(f64) -> [SVector<f64, D>; 3],
    target: &SVector<f64, D>,
    range: Interval,
    samples: usize,
    period: Option<f64>,
) -> Projection1 {
    let range = finite_range(range);
    let samples = samples.max(4);
    let wraps = period.filter(|p| range.length() >= p - Tolerance::PARAMETRIC * p.max(1.0));
    let dist2_at = |t: f64| (eval(t)[0] - target).norm_squared();

    let ts: Vec<f64> = range.samples(samples).collect();
    let ds: Vec<f64> = ts.iter().map(|&t| dist2_at(t)).collect();

    let mut best = Projection1 {
        t: ts[0],
        dist2: ds[0],
    };
    let consider = |t: f64, d: f64, best: &mut Projection1| {
        if d < best.dist2 {
            *best = Projection1 { t, dist2: d };
        }
    };
    consider(ts[samples], ds[samples], &mut best);

    let n = ts.len();
    for i in 0..n {
        let left = if i > 0 {
            ds[i - 1]
        } else if wraps.is_some() {
            ds[n - 2]
        } else {
            f64::INFINITY
        };
        let right = if i + 1 < n {
            ds[i + 1]
        } else if wraps.is_some() {
            ds[1]
        } else {
            f64::INFINITY
        };
        if ds[i] <= left && ds[i] <= right {
            let t = newton_curve(&eval, target, ts[i], range, wraps);
            let d = dist2_at(t);
            consider(t, d, &mut best);
        }
    }
    best
}

fn newton_curve<const D: usize>(
    eval: &impl Fn(f64) -> [SVector<f64, D>; 3],
    target: &SVector<f64, D>,
    mut t: f64,
    range: Interval,
    wraps: Option<f64>,
) -> f64 {
    let eps = Tolerance::PARAMETRIC * range.length().max(1.0);
    let mut best_t = t;
    let mut best_d = f64::INFINITY;
    for _ in 0..MAX_NEWTON_ITERATIONS {
        let [c, d1, d2] = eval(t);
        let r = c - target;
        let dist2 = r.norm_squared();
        if dist2 < best_d {
            best_d = dist2;
            best_t = t;
        }
        let f = r.dot(&d1);
        let speed2 = d1.norm_squared();
        if speed2 <= Tolerance::ZERO_LENGTH * Tolerance::ZERO_LENGTH {
            break;
        }
        let fp = speed2 + r.dot(&d2);
        // Use the full Newton step only where it heads for a minimum; otherwise fall back
        // to the Gauss–Newton step, which always descends.
        let step = if fp > 0.0 { -f / fp } else { -f / speed2 };
        let mut next = t + step;
        next = match wraps {
            Some(p) => wrap(next, range.min, p),
            None => range.clamp(next),
        };
        let moved = (next - t).abs();
        t = next;
        if moved <= eps {
            break;
        }
    }
    let [c, ..] = eval(t);
    if (c - target).norm_squared() <= best_d {
        t
    } else {
        best_t
    }
}

/// Result of a 2-parameter projection.
pub(crate) struct Projection2 {
    pub u: f64,
    pub v: f64,
    pub dist2: f64,
}

/// Evaluation callback for [`project_on_surface`]: `[S, Su, Sv, Suu, Suv, Svv]`.
pub(crate) type SurfaceEvalFn<'a> = dyn Fn(f64, f64) -> [SVector<f64, 3>; 6] + 'a;

/// Find `(u, v)` in the given box minimising `|S(u, v) - target|`.
///
/// Samples a `(nu + 1) × (nv + 1)` grid, then runs a damped Newton iteration on the
/// gradient of the squared distance from the best few grid points.
pub(crate) fn project_on_surface(
    eval: &SurfaceEvalFn<'_>,
    target: &SVector<f64, 3>,
    u_range: Interval,
    v_range: Interval,
    samples: (usize, usize),
    periods: (Option<f64>, Option<f64>),
) -> Projection2 {
    let u_range = finite_range(u_range);
    let v_range = finite_range(v_range);
    let (nu, nv) = (samples.0.max(4), samples.1.max(4));
    let mut grid = Vec::with_capacity((nu + 1) * (nv + 1));
    for i in 0..=nu {
        let u = u_range.lerp(i as f64 / nu as f64);
        for j in 0..=nv {
            let v = v_range.lerp(j as f64 / nv as f64);
            let d = (eval(u, v)[0] - target).norm_squared();
            grid.push((u, v, d));
        }
    }
    grid.sort_by(|a, b| a.2.total_cmp(&b.2));

    let wrap_u = periods
        .0
        .filter(|p| u_range.length() >= p - Tolerance::PARAMETRIC * p.max(1.0));
    let wrap_v = periods
        .1
        .filter(|p| v_range.length() >= p - Tolerance::PARAMETRIC * p.max(1.0));

    let mut best = Projection2 {
        u: grid[0].0,
        v: grid[0].1,
        dist2: grid[0].2,
    };
    for &(u0, v0, _) in grid.iter().take(6) {
        let (u, v) = newton_surface(eval, target, u0, v0, (u_range, v_range), (wrap_u, wrap_v));
        let d = (eval(u, v)[0] - target).norm_squared();
        if d < best.dist2 {
            best = Projection2 { u, v, dist2: d };
        }
    }
    best
}

fn newton_surface(
    eval: &SurfaceEvalFn<'_>,
    target: &SVector<f64, 3>,
    mut u: f64,
    mut v: f64,
    ranges: (Interval, Interval),
    wraps: (Option<f64>, Option<f64>),
) -> (f64, f64) {
    let (ur, vr) = ranges;
    let eps_u = Tolerance::PARAMETRIC * ur.length().max(1.0);
    let eps_v = Tolerance::PARAMETRIC * vr.length().max(1.0);
    let place = |x: f64, r: Interval, w: Option<f64>| match w {
        Some(p) => wrap(x, r.min, p),
        None => r.clamp(x),
    };
    let dist2 = |u: f64, v: f64| (eval(u, v)[0] - target).norm_squared();
    let mut current = dist2(u, v);
    for _ in 0..MAX_NEWTON_ITERATIONS {
        let [s, su, sv, suu, suv, svv] = eval(u, v);
        let r = s - target;
        let g = nalgebra::Vector2::new(r.dot(&su), r.dot(&sv));
        // Full Hessian of ½|r|²; fall back to Gauss–Newton (JᵀJ) if it is not positive
        // definite, and to a gradient step if even that is singular (surface poles).
        let jtj = nalgebra::Matrix2::new(su.dot(&su), su.dot(&sv), su.dot(&sv), sv.dot(&sv));
        let h = jtj + nalgebra::Matrix2::new(r.dot(&suu), r.dot(&suv), r.dot(&suv), r.dot(&svv));
        let step = h
            .cholesky()
            .map(|c| c.solve(&-g))
            .or_else(|| jtj.cholesky().map(|c| c.solve(&-g)))
            .unwrap_or_else(|| {
                let scale = jtj.trace().max(Tolerance::ZERO_LENGTH);
                -g / scale
            });
        // Backtrack so each accepted step decreases the distance.
        let mut lambda = 1.0;
        let mut accepted = None;
        for _ in 0..12 {
            let nu = place(u + lambda * step.x, ur, wraps.0);
            let nv = place(v + lambda * step.y, vr, wraps.1);
            let d = dist2(nu, nv);
            if d <= current {
                accepted = Some((nu, nv, d));
                break;
            }
            lambda *= 0.5;
        }
        let Some((nu, nv, d)) = accepted else { break };
        let (du, dv) = ((nu - u).abs(), (nv - v).abs());
        u = nu;
        v = nv;
        current = d;
        if du <= eps_u && dv <= eps_v {
            break;
        }
    }
    (u, v)
}

/// The range of `a·cos t + b·sin t` over `t ∈ range` (the per-axis extent of a circle or
/// ellipse arc).
pub(crate) fn trig_extent(a: f64, b: f64, range: Interval) -> (f64, f64) {
    let f = |t: f64| a * t.cos() + b * t.sin();
    let amp = a.hypot(b);
    if range.length() >= std::f64::consts::TAU {
        return (-amp, amp);
    }
    let (mut lo, mut hi) = {
        let (x, y) = (f(range.min), f(range.max));
        (x.min(y), x.max(y))
    };
    // Extremes at t = φ + kπ where φ = atan2(b, a).
    let phi = b.atan2(a);
    let pi = std::f64::consts::PI;
    let k0 = ((range.min - phi) / pi).ceil() as i64;
    let mut k = k0;
    loop {
        let t = phi + k as f64 * pi;
        if t > range.max {
            break;
        }
        let y = f(t);
        lo = lo.min(y);
        hi = hi.max(y);
        k += 1;
    }
    (lo, hi)
}

/// Gauss–Legendre nodes and weights on `[-1, 1]` (8 points, exact for polynomials up to
/// degree 15).
pub(crate) const GAUSS_LEGENDRE_8: [(f64, f64); 8] = [
    (-0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
    (-0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (-0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (-0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
];

/// Integrate `f` over `range` with 8-point Gauss–Legendre quadrature.
pub(crate) fn gauss_legendre(f: impl Fn(f64) -> f64, range: Interval) -> f64 {
    let half = 0.5 * range.length();
    let mid = range.mid();
    GAUSS_LEGENDRE_8
        .iter()
        .map(|&(x, w)| w * f(mid + half * x))
        .sum::<f64>()
        * half
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trig_extent_matches_dense_sampling() {
        for &(a, b, lo, hi) in &[
            (1.0, 0.0, 0.0, 1.0),
            (0.3, -2.0, -1.0, 2.5),
            (-1.0, 1.0, 2.0, 9.0),
            (2.0, 1.0, -0.1, 0.1),
        ] {
            let range = Interval::new(lo, hi);
            let (min, max) = trig_extent(a, b, range);
            let mut smin = f64::INFINITY;
            let mut smax = f64::NEG_INFINITY;
            for t in range.samples(20_000) {
                let y = a * t.cos() + b * t.sin();
                smin = smin.min(y);
                smax = smax.max(y);
            }
            assert!(
                min <= smin + 1e-12 && (min - smin).abs() < 1e-6,
                "{a} {b} {lo} {hi}"
            );
            assert!(
                max >= smax - 1e-12 && (max - smax).abs() < 1e-6,
                "{a} {b} {lo} {hi}"
            );
        }
    }

    #[test]
    fn gauss_legendre_is_exact_for_polynomials() {
        let r = Interval::new(-1.0, 3.0);
        let integral = gauss_legendre(|x| 5.0 * x.powi(7) - x * x + 2.0, r);
        let exact = |x: f64| 5.0 / 8.0 * x.powi(8) - x.powi(3) / 3.0 + 2.0 * x;
        assert!((integral - (exact(3.0) - exact(-1.0))).abs() < 1e-9);
    }

    #[test]
    fn wrap_maps_into_period() {
        let p = std::f64::consts::TAU;
        assert!((wrap(-0.5, 0.0, p) - (p - 0.5)).abs() < 1e-15);
        assert!((wrap(p + 0.25, 0.0, p) - 0.25).abs() < 1e-12);
    }
}
