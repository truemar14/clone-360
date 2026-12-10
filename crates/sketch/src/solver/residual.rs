//! Residual functions: one scalar equation `f(x) = 0` per row.
//!
//! Each equation reads its inputs from a small local slice laid out as documented on its
//! [`EqKind`] variant. Points occupy two consecutive slots `(x, y)`; a line is its two
//! endpoints (4 slots). Functions are generic over [`Real`] so the same code produces values
//! and exact Jacobian entries.

use crate::dual::Real;
use crate::spline;

/// How a "round" curve (circle or arc) is laid out in slots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Round {
    /// `[cx, cy, r]`
    Circle,
    /// `[cx, cy, sx, sy]`; the radius is `|s - c|`.
    Arc,
}

impl Round {
    pub fn len(self) -> usize {
        match self {
            Self::Circle => 3,
            Self::Arc => 4,
        }
    }

    /// Centre and radius.
    fn read<R: Real>(self, x: &[R]) -> ([R; 2], R) {
        let c = [x[0], x[1]];
        let r = match self {
            Self::Circle => x[2],
            Self::Arc => dist([x[2], x[3]], c),
        };
        (c, r)
    }
}

/// One end of an open curve, for tangency and curvature at a joint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum End {
    /// Line `[s, e]` at its start (`at_end = false`) or end.
    Line { at_end: bool },
    /// Counter-clockwise arc `[c, s, e]` at its start or end.
    Arc { at_end: bool },
    /// Spline with `n` control points; slots are the `min(n, 3)` control points nearest the
    /// joint, listed from the joint inward (reversed for the spline's end). Clamped uniform
    /// knots are symmetric, so the end of a spline is the start of its reversal.
    Spline { n: usize, degree: u32 },
}

impl End {
    pub fn len(self) -> usize {
        match self {
            Self::Line { .. } => 4,
            Self::Arc { .. } => 6,
            Self::Spline { n, .. } => 2 * n.min(3),
        }
    }

    /// Tangent pointing from the joint into the curve, and the signed curvature when the
    /// curve is traversed in that direction (positive = turning left).
    fn frame<R: Real>(self, x: &[R]) -> ([R; 2], R) {
        match self {
            Self::Line { at_end } => {
                let (s, e) = ([x[0], x[1]], [x[2], x[3]]);
                let t = if at_end { sub(s, e) } else { sub(e, s) };
                (t, R::cst(0.0))
            }
            Self::Arc { at_end } => {
                let c = [x[0], x[1]];
                let s = [x[2], x[3]];
                let p = if at_end { [x[4], x[5]] } else { s };
                let r = floor(dist(s, c));
                let radial = sub(p, c);
                // Counter-clockwise direction at p is perp(radial).
                let ccw = [-radial[1], radial[0]];
                if at_end {
                    ([-ccw[0], -ccw[1]], -(R::cst(1.0) / r))
                } else {
                    (ccw, R::cst(1.0) / r)
                }
            }
            Self::Spline { n, degree } => {
                let ctrl: Vec<[R; 2]> = (0..n.min(3)).map(|i| [x[2 * i], x[2 * i + 1]]).collect();
                let (d1, d2) = spline::start_derivatives(n, degree, &ctrl);
                let speed = floor(norm(d1));
                (d1, cross(d1, d2) / (speed * speed * speed))
            }
        }
    }
}

/// Which tangency between two round curves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum RoundTangency {
    /// `|c1 - c2| = r1 + r2`
    External,
    /// `|c1 - c2| = sign · (r1 - r2)`
    Internal { sign: f64 },
}

/// A residual equation kind. Slot layouts are listed per variant; `target`s are in sketch
/// units (lengths) or radians (angles) and orientation signs are chosen when the system is
/// built so the solve keeps the current configuration.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EqKind {
    /// `[a, b]`: `a - b - target`.
    Diff { target: f64 },
    /// `[m, a, b]`: `m - (a + b) / 2`.
    Mid,
    /// `[a(2), b(2)]`: `|a - b| - target`.
    PointPointDistance { target: f64 },
    /// `[p(2), line(4)]`: signed distance of `p` from the line, minus `target`.
    PointLineDistance { target: f64 },
    /// `[line_b(4), line_a(4)]`: signed distance of the midpoint of `b` from line `a`.
    MidLineDistance { target: f64 },
    /// `[p(2), round]`: `|p - c| - r`.
    OnRound(Round),
    /// `[p(2), c(2), a, b, rot]`: approximately the distance of `p` from the ellipse.
    OnEllipse,
    /// `[l1(4), l2(4)]`: sine of the angle between the lines.
    Parallel,
    /// `[l1(4), l2(4)]`: cosine of the angle between the lines.
    Perpendicular,
    /// `[l1(4), l2(4)]`: signed angle from `l1` to `l2` minus `target`, wrapped to (-π, π].
    Angle { target: f64 },
    /// `[l1(4), l2(4)]`: `|l1| - |l2|`.
    EqualLength,
    /// `[round1, round2]`: `r1 - r2`.
    EqualRadius(Round, Round),
    /// `[round]`: `scale · r - target` (scale 2 for a diameter).
    Radius {
        round: Round,
        scale: f64,
        target: f64,
    },
    /// `[line(4), round]`: signed distance of the centre from the line minus `sign · r`.
    TangentLineRound { round: Round, sign: f64 },
    /// `[round1, round2]`.
    TangentRoundRound {
        a: Round,
        b: Round,
        mode: RoundTangency,
    },
    /// `[line(4), c(2), a, b, rot]`: line tangent to an ellipse on side `sign`.
    TangentLineEllipse { sign: f64 },
    /// `[end_a, end_b]`: the curves leave the joint in opposite directions (G1); the angle
    /// between `t_a` and `-t_b`.
    EndTangent { a: End, b: End },
    /// `[end_a, end_b]`: curvature is continuous through the joint (G2, given G1).
    EndCurvature { a: End, b: End },
    /// `[m(2), c(2), s(2), e(2)]`: coordinate `axis` of `m - (c + r·n̂)`, where `r = |s - c|`
    /// and `n̂` is the unit right normal of the chord `s → e` (the arc midpoint direction for
    /// a counter-clockwise arc of any sweep).
    ArcMidpoint { axis: usize },
    /// `[p(2), q(2), line(4)]`: midpoint of `pq` on the line.
    SymmetricMid,
    /// `[p(2), q(2), line(4)]`: `pq` perpendicular to the line (scaled by `1/|line|`).
    SymmetricPerp,
}

impl EqKind {
    /// Number of slots the equation reads.
    pub fn arity(&self) -> usize {
        use EqKind::*;
        match self {
            Diff { .. } => 2,
            Mid => 3,
            PointPointDistance { .. } => 4,
            PointLineDistance { .. } => 6,
            MidLineDistance { .. } | Parallel | Perpendicular | Angle { .. } | EqualLength => 8,
            OnRound(r) => 2 + r.len(),
            OnEllipse => 7,
            EqualRadius(a, b) => a.len() + b.len(),
            Radius { round, .. } => round.len(),
            TangentLineRound { round, .. } => 4 + round.len(),
            TangentRoundRound { a, b, .. } => a.len() + b.len(),
            TangentLineEllipse { .. } => 9,
            EndTangent { a, b } | EndCurvature { a, b } => a.len() + b.len(),
            ArcMidpoint { .. } => 8,
            SymmetricMid | SymmetricPerp => 8,
        }
    }

    /// Evaluate the residual.
    pub fn eval<R: Real>(&self, x: &[R]) -> R {
        use EqKind::*;
        let pt = |i: usize| [x[i], x[i + 1]];
        match *self {
            Diff { target } => x[0] - x[1] - R::cst(target),
            Mid => x[0] - (x[1] + x[2]) * R::cst(0.5),
            PointPointDistance { target } => dist(pt(0), pt(2)) - R::cst(target),
            PointLineDistance { target } => line_dist(pt(0), pt(2), pt(4)) - R::cst(target),
            MidLineDistance { target } => {
                let m = mid(pt(0), pt(2));
                line_dist(m, pt(4), pt(6)) - R::cst(target)
            }
            OnRound(round) => {
                let (c, r) = round.read(&x[2..]);
                dist(pt(0), c) - r
            }
            OnEllipse => {
                let (q, a, b) = ellipse_local(pt(0), &x[2..7]);
                // Exact on circles; a smooth, distance-scaled implicit form otherwise.
                ((q[0] * b).sq() + (q[1] * a).sq()).safe_sqrt() / ((a + b) * R::cst(0.5))
                    - a * b / ((a + b) * R::cst(0.5))
            }
            Parallel => {
                let (d1, d2) = (sub(pt(2), pt(0)), sub(pt(6), pt(4)));
                cross(d1, d2) / (floor(norm(d1)) * floor(norm(d2)))
            }
            Perpendicular => {
                let (d1, d2) = (sub(pt(2), pt(0)), sub(pt(6), pt(4)));
                dot(d1, d2) / (floor(norm(d1)) * floor(norm(d2)))
            }
            Angle { target } => {
                let (d1, d2) = (sub(pt(2), pt(0)), sub(pt(6), pt(4)));
                let a = cross(d1, d2).atan2(dot(d1, d2)) - R::cst(target);
                let wrapped = wrap_angle(a.val());
                a + R::cst(wrapped - a.val())
            }
            EqualLength => dist(pt(0), pt(2)) - dist(pt(4), pt(6)),
            EqualRadius(ra, rb) => {
                let (_, r1) = ra.read(x);
                let (_, r2) = rb.read(&x[ra.len()..]);
                r1 - r2
            }
            Radius {
                round,
                scale,
                target,
            } => R::cst(scale) * round.read(x).1 - R::cst(target),
            TangentLineRound { round, sign } => {
                let (c, r) = round.read(&x[4..]);
                line_dist(c, pt(0), pt(2)) - R::cst(sign) * r
            }
            TangentRoundRound { a, b, mode } => {
                let (c1, r1) = a.read(x);
                let (c2, r2) = b.read(&x[a.len()..]);
                let d = dist(c1, c2);
                match mode {
                    RoundTangency::External => d - (r1 + r2),
                    RoundTangency::Internal { sign } => d - R::cst(sign) * (r1 - r2),
                }
            }
            TangentLineEllipse { sign } => {
                let (l0, l1) = (pt(0), pt(2));
                let d = sub(l1, l0);
                let len = floor(norm(d));
                let n = [-d[1] / len, d[0] / len];
                let c = pt(4);
                let (a, b, rot) = (x[6], x[7], x[8]);
                let (u, v) = ([rot.cos(), rot.sin()], [-rot.sin(), rot.cos()]);
                let support = ((a * dot(n, u)).sq() + (b * dot(n, v)).sq()).safe_sqrt();
                dot(n, sub(c, l0)) - R::cst(sign) * support
            }
            EndTangent { a, b } => {
                let (ta, _) = a.frame(x);
                let (tb, _) = b.frame(&x[a.len()..]);
                // Angle between `ta` and `-tb`: zero only when the curves continue smoothly
                // (a cusp, where the tangents point the same way, is ±π, not a root).
                let tb = [-tb[0], -tb[1]];
                cross(ta, tb).atan2(dot(ta, tb))
            }
            EndCurvature { a, b } => {
                let (_, ka) = a.frame(x);
                let (_, kb) = b.frame(&x[a.len()..]);
                ka + kb
            }
            ArcMidpoint { axis } => {
                let (m, c, s, e) = (pt(0), pt(2), pt(4), pt(6));
                let chord = sub(e, s);
                let len = floor(norm(chord));
                let n = [chord[1] / len, -chord[0] / len];
                let r = dist(s, c);
                m[axis] - (c[axis] + r * n[axis])
            }
            SymmetricMid => line_dist(mid(pt(0), pt(2)), pt(4), pt(6)),
            SymmetricPerp => {
                let d = sub(pt(6), pt(4));
                dot(sub(pt(2), pt(0)), d) / floor(norm(d))
            }
        }
    }
}

/// Point `p` in an ellipse's local frame, plus the semi-axes; `e = [cx, cy, a, b, rot]`.
fn ellipse_local<R: Real>(p: [R; 2], e: &[R]) -> ([R; 2], R, R) {
    let d = sub(p, [e[0], e[1]]);
    let (c, s) = (e[4].cos(), e[4].sin());
    ([d[0] * c + d[1] * s, -d[0] * s + d[1] * c], e[2], e[3])
}

/// Wrap an angle to (-π, π].
pub(crate) fn wrap_angle(a: f64) -> f64 {
    use std::f64::consts::{PI, TAU};
    let mut a = a % TAU;
    if a <= -PI {
        a += TAU;
    } else if a > PI {
        a -= TAU;
    }
    a
}

fn sub<R: Real>(a: [R; 2], b: [R; 2]) -> [R; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn mid<R: Real>(a: [R; 2], b: [R; 2]) -> [R; 2] {
    let h = R::cst(0.5);
    [(a[0] + b[0]) * h, (a[1] + b[1]) * h]
}

fn dot<R: Real>(a: [R; 2], b: [R; 2]) -> R {
    a[0] * b[0] + a[1] * b[1]
}

fn cross<R: Real>(a: [R; 2], b: [R; 2]) -> R {
    a[0] * b[1] - a[1] * b[0]
}

fn norm<R: Real>(a: [R; 2]) -> R {
    dot(a, a).safe_sqrt()
}

fn dist<R: Real>(a: [R; 2], b: [R; 2]) -> R {
    norm(sub(a, b))
}

/// Signed distance of `p` from the line through `a` and `b` (positive on the left).
fn line_dist<R: Real>(p: [R; 2], a: [R; 2], b: [R; 2]) -> R {
    let d = sub(b, a);
    cross(d, sub(p, a)) / floor(norm(d))
}

/// A length used as a divisor, kept away from zero so degenerate geometry (a zero-length
/// line, a collapsed arc) yields finite residuals instead of NaN.
fn floor<R: Real>(len: R) -> R {
    if len.val() < 1e-12 {
        R::cst(1e-12)
    } else {
        len
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dual::Dual;

    /// Exact Jacobians from dual numbers agree with central differences for every kind.
    #[test]
    fn dual_jacobians_match_finite_differences() {
        let arc = Round::Arc;
        let circle = Round::Circle;
        let kinds = [
            EqKind::Diff { target: 1.0 },
            EqKind::Mid,
            EqKind::PointPointDistance { target: 2.0 },
            EqKind::PointLineDistance { target: 0.5 },
            EqKind::MidLineDistance { target: 0.5 },
            EqKind::OnRound(circle),
            EqKind::OnRound(arc),
            EqKind::OnEllipse,
            EqKind::Parallel,
            EqKind::Perpendicular,
            EqKind::Angle { target: 0.3 },
            EqKind::EqualLength,
            EqKind::EqualRadius(circle, arc),
            EqKind::Radius {
                round: arc,
                scale: 2.0,
                target: 3.0,
            },
            EqKind::TangentLineRound {
                round: circle,
                sign: 1.0,
            },
            EqKind::TangentRoundRound {
                a: arc,
                b: circle,
                mode: RoundTangency::Internal { sign: -1.0 },
            },
            EqKind::TangentLineEllipse { sign: -1.0 },
            EqKind::EndTangent {
                a: End::Arc { at_end: true },
                b: End::Spline { n: 4, degree: 3 },
            },
            EqKind::EndCurvature {
                a: End::Line { at_end: false },
                b: End::Spline { n: 5, degree: 3 },
            },
            EqKind::ArcMidpoint { axis: 0 },
            EqKind::ArcMidpoint { axis: 1 },
            EqKind::SymmetricMid,
            EqKind::SymmetricPerp,
        ];
        for kind in kinds {
            let n = kind.arity();
            let x: Vec<f64> = (0..n)
                .map(|i| 1.0 + 0.37 * i as f64 + 0.11 * ((i * i) % 7) as f64)
                .collect();
            for k in 0..n {
                let dual: Vec<Dual> = x
                    .iter()
                    .enumerate()
                    .map(|(i, &v)| Dual::new(v, if i == k { 1.0 } else { 0.0 }))
                    .collect();
                let exact = kind.eval(&dual).d;
                let h = 1e-6;
                let (mut lo, mut hi) = (x.clone(), x.clone());
                lo[k] -= h;
                hi[k] += h;
                let fd = (kind.eval(&hi) - kind.eval(&lo)) / (2.0 * h);
                assert!(
                    (exact - fd).abs() < 1e-5 * (1.0 + fd.abs()),
                    "{kind:?} slot {k}: dual {exact} vs fd {fd}"
                );
            }
        }
    }

    #[test]
    fn on_ellipse_is_distance_on_circles() {
        // Unit circle as an ellipse, point at distance 2 from the centre.
        let x = [3.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.7];
        assert!((EqKind::OnEllipse.eval(&x) - 1.0).abs() < 1e-12);
    }
}
