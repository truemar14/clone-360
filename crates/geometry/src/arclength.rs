//! Arc-length measurement and reparameterisation.

use c360_core_math::Interval;

use crate::curve::{Curve2, Curve3};
use crate::numeric::gauss_legendre;

/// A table for converting between a curve's parameter and arc length over a range.
///
/// Built once by adaptive Gauss–Legendre quadrature of the speed `|C'(t)|`; queries are
/// then a binary search plus a few Newton steps. Relative accuracy is about `1e-12` for
/// smooth curves.
///
/// ```
/// # use c360_core_math::{Frame3, Interval};
/// # use c360_geometry::{ArcLength, Circle3, Curve3};
/// let circle = Circle3::new(Frame3::world(), 2.0).unwrap();
/// let table = ArcLength::new(&circle, circle.domain());
/// assert!((table.length() - 4.0 * std::f64::consts::PI).abs() < 1e-9);
/// let t = table.parameter_at(std::f64::consts::PI); // a quarter of the way round
/// assert!((t - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
/// ```
#[derive(Debug, Clone)]
pub struct ArcLength {
    /// Breakpoints in parameter space, increasing.
    params: Vec<f64>,
    /// Cumulative length at each breakpoint; `lengths[0] = 0`.
    lengths: Vec<f64>,
    /// Speeds at each segment's ends, for the inverse's quadratic length model.
    speeds: Vec<SegmentSpeed>,
}

#[derive(Debug, Clone, Copy)]
struct SegmentSpeed {
    /// Speeds at the segment's two ends, used to bound Newton steps.
    start: f64,
    end: f64,
}

const MAX_DEPTH: u32 = 30;

impl ArcLength {
    /// Build the table for a 3D curve over `range` (must be finite).
    pub fn new<C: Curve3 + ?Sized>(curve: &C, range: Interval) -> Self {
        Self::from_speed(|t| curve.tangent_at(t).norm(), range, curve.sample_hint())
    }

    /// Build the table for a 2D curve over `range` (must be finite).
    pub fn new_2d<C: Curve2 + ?Sized>(curve: &C, range: Interval) -> Self {
        Self::from_speed(|t| curve.tangent_at(t).norm(), range, curve.sample_hint())
    }

    /// Build the table from a speed function `|C'(t)|`.
    pub fn from_speed(speed: impl Fn(f64) -> f64, range: Interval, segments: usize) -> Self {
        let mut params = vec![range.min];
        let mut lengths = vec![0.0];
        let mut speeds = Vec::new();
        let n = segments.max(4);
        let total_scale = gauss_legendre(&speed, range).abs().max(f64::MIN_POSITIVE);
        for i in 0..n {
            let seg = Interval {
                min: range.lerp(i as f64 / n as f64),
                max: range.lerp((i + 1) as f64 / n as f64),
            };
            let whole = gauss_legendre(&speed, seg);
            subdivide(&speed, seg, whole, total_scale * 1e-13, 0, &mut |s, len| {
                let last = *lengths.last().expect("lengths starts non-empty");
                params.push(s.max);
                lengths.push(last + len);
                speeds.push(SegmentSpeed {
                    start: speed(s.min),
                    end: speed(s.max),
                });
            });
        }
        Self {
            params,
            lengths,
            speeds,
        }
    }

    /// Total arc length of the range.
    pub fn length(&self) -> f64 {
        *self.lengths.last().expect("table is non-empty")
    }

    /// The parameter range the table covers.
    pub fn range(&self) -> Interval {
        Interval::new(self.params[0], *self.params.last().expect("non-empty"))
    }

    /// Arc length from the start of the range to `t` (clamped to the range). Needs the
    /// curve again because the table does not keep it.
    pub fn length_at<C: Curve3 + ?Sized>(&self, curve: &C, t: f64) -> f64 {
        self.length_at_with(|t| curve.tangent_at(t).norm(), t)
    }

    /// [`ArcLength::length_at`] with an explicit speed function.
    pub fn length_at_with(&self, speed: impl Fn(f64) -> f64, t: f64) -> f64 {
        let t = self.range().clamp(t);
        let i = self.segment_of_param(t);
        self.lengths[i] + gauss_legendre(&speed, Interval::new(self.params[i], t))
    }

    /// The parameter at arc length `s` from the start (clamped to `[0, length]`), using
    /// linear interpolation within the table's (fine) segments. Accurate to the table's
    /// resolution; use [`ArcLength::parameter_at_exact`] for full precision.
    pub fn parameter_at(&self, s: f64) -> f64 {
        let s = s.clamp(0.0, self.length());
        let i = self.segment_of_length(s);
        let (l0, l1) = (self.lengths[i], self.lengths[i + 1]);
        let (t0, t1) = (self.params[i], self.params[i + 1]);
        if l1 <= l0 {
            return t0;
        }
        // Hermite-style correction: the speeds at the ends give the slope dt/ds.
        let f = (s - l0) / (l1 - l0);
        let sp = self.speeds[i];
        if sp.start > 0.0 && sp.end > 0.0 {
            // Inverse of a quadratic length model l(τ) = l0 + a τ + b τ².
            let h = t1 - t0;
            let a = sp.start * h;
            let b = (l1 - l0) - a;
            let target = s - l0;
            let tau = if b.abs() < 1e-14 * (l1 - l0) {
                target / a
            } else {
                let disc = (a * a + 4.0 * b * target).max(0.0);
                2.0 * target / (a + disc.sqrt())
            };
            return t0 + tau.clamp(0.0, 1.0) * h;
        }
        t0 + f * (t1 - t0)
    }

    /// The parameter at arc length `s`, polished by Newton's method on the curve's speed to
    /// full precision.
    pub fn parameter_at_exact(&self, speed: impl Fn(f64) -> f64, s: f64) -> f64 {
        let s = s.clamp(0.0, self.length());
        let i = self.segment_of_length(s);
        let seg = Interval::new(self.params[i], self.params[i + 1]);
        let mut t = self.parameter_at(s);
        for _ in 0..16 {
            let err = self.lengths[i] + gauss_legendre(&speed, Interval::new(seg.min, t)) - s;
            let v = speed(t);
            if v <= 0.0 {
                break;
            }
            let next = seg.clamp(t - err / v);
            if (next - t).abs() <= 1e-15 * seg.length().max(1.0) {
                t = next;
                break;
            }
            t = next;
        }
        t
    }

    fn segment_of_param(&self, t: f64) -> usize {
        let i = self.params.partition_point(|&p| p <= t);
        i.saturating_sub(1).min(self.params.len() - 2)
    }

    fn segment_of_length(&self, s: f64) -> usize {
        let i = self.lengths.partition_point(|&l| l <= s);
        i.saturating_sub(1).min(self.lengths.len() - 2)
    }
}

fn subdivide(
    speed: &impl Fn(f64) -> f64,
    seg: Interval,
    whole: f64,
    abs_tol: f64,
    depth: u32,
    emit: &mut impl FnMut(Interval, f64),
) {
    let (l, r) = seg.split_at(seg.mid());
    let (gl, gr) = (gauss_legendre(speed, l), gauss_legendre(speed, r));
    if depth >= MAX_DEPTH || (gl + gr - whole).abs() <= abs_tol {
        emit(l, gl);
        emit(r, gr);
        return;
    }
    subdivide(speed, l, gl, abs_tol * 0.5, depth + 1, emit);
    subdivide(speed, r, gr, abs_tol * 0.5, depth + 1, emit);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ellipse3, Line3};
    use c360_core_math::{Frame3, Point3, Tolerance};

    #[test]
    fn line_length_is_exact() {
        let l = Line3::through(
            Point3::origin(),
            Point3::new(3.0, 4.0, 0.0),
            &Tolerance::DEFAULT,
        )
        .unwrap();
        let t = ArcLength::new(&l, Interval::UNIT);
        assert!((t.length() - 5.0).abs() < 1e-12);
        assert!((t.parameter_at(2.5) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn ellipse_perimeter_matches_ramanujan_series() {
        let (a, b) = (5.0, 3.0);
        let e = Ellipse3::new(Frame3::world(), a, b).unwrap();
        let table = ArcLength::new(&e, e.domain());
        // Ramanujan II is accurate to ~1e-10 relative at this eccentricity; compare with
        // a very fine trapezoid instead for a tight bound.
        let n = 200_000;
        let h = std::f64::consts::TAU / n as f64;
        let trap: f64 = (0..n).map(|i| e.tangent_at(i as f64 * h).norm() * h).sum();
        assert!(
            (table.length() - trap).abs() < 1e-8,
            "{} vs {}",
            table.length(),
            trap
        );
    }

    #[test]
    fn exact_inverse_round_trips() {
        let e = Ellipse3::new(Frame3::world(), 7.0, 1.0).unwrap();
        let table = ArcLength::new(&e, e.domain());
        let speed = |t: f64| e.tangent_at(t).norm();
        for &frac in &[0.0, 0.1, 0.37, 0.5, 0.92, 1.0] {
            let s = frac * table.length();
            let t = table.parameter_at_exact(speed, s);
            let back = table.length_at(&e, t);
            assert!((back - s).abs() < 1e-9, "frac {frac}: {back} vs {s}");
            let approx = table.parameter_at(s);
            assert!((approx - t).abs() < 1e-4, "frac {frac}: {approx} vs {t}");
        }
    }
}
