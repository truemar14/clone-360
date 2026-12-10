//! 2D affine transforms of [`Curve2d`]s, for block inserts, mirrored OCS and units.

use std::f64::consts::TAU;

use c360_core_math::{Point2, Vector2};

use crate::drawing::{Curve2d, PolyVertex};

/// Relative tolerance for deciding that a transform is a similarity (no shear, equal
/// scale in every direction).
const SIMILARITY_TOL: f64 = 1e-9;

/// `p ↦ A·p + t`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Affine2 {
    /// Row-major linear part `[[a, b], [c, d]]`.
    pub m: [[f64; 2]; 2],
    /// Translation.
    pub t: Vector2,
}

impl Affine2 {
    pub const IDENTITY: Self = Self {
        m: [[1.0, 0.0], [0.0, 1.0]],
        t: Vector2::new(0.0, 0.0),
    };

    /// Uniform scale about the origin.
    #[cfg(test)]
    pub fn scale(s: f64) -> Self {
        Self::scale_xy(s, s)
    }

    /// Scale by `sx`, `sy` about the origin.
    pub fn scale_xy(sx: f64, sy: f64) -> Self {
        Self {
            m: [[sx, 0.0], [0.0, sy]],
            t: Vector2::zeros(),
        }
    }

    /// Counter-clockwise rotation about the origin.
    pub fn rotation(angle: f64) -> Self {
        let (s, c) = angle.sin_cos();
        Self {
            m: [[c, -s], [s, c]],
            t: Vector2::zeros(),
        }
    }

    /// Translation.
    pub fn translation(t: Vector2) -> Self {
        Self {
            t,
            ..Self::IDENTITY
        }
    }

    /// Mirror in the Y axis (`x ↦ -x`): the OCS of an entity with extrusion (0, 0, -1).
    pub fn mirror_x() -> Self {
        Self::scale_xy(-1.0, 1.0)
    }

    pub fn apply(&self, p: &Point2) -> Point2 {
        Point2::from(self.apply_vector(&p.coords) + self.t)
    }

    pub fn apply_vector(&self, v: &Vector2) -> Vector2 {
        let m = &self.m;
        Vector2::new(m[0][0] * v.x + m[0][1] * v.y, m[1][0] * v.x + m[1][1] * v.y)
    }

    /// The transform that applies `self` first and then `outer`.
    pub fn then(&self, outer: &Self) -> Self {
        let (a, b) = (&self.m, &outer.m);
        let mut m = [[0.0; 2]; 2];
        for (r, row) in m.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = b[r][0] * a[0][c] + b[r][1] * a[1][c];
            }
        }
        Self {
            m,
            t: outer.apply_vector(&self.t) + outer.t,
        }
    }

    pub fn determinant(&self) -> f64 {
        self.m[0][0] * self.m[1][1] - self.m[0][1] * self.m[1][0]
    }

    /// The uniform scale factor if the transform is a similarity (rotation, uniform
    /// scale, optional mirror), else `None`.
    fn similarity_scale(&self) -> Option<f64> {
        let c0 = Vector2::new(self.m[0][0], self.m[1][0]);
        let c1 = Vector2::new(self.m[0][1], self.m[1][1]);
        let (l0, l1) = (c0.norm(), c1.norm());
        let scale = l0.max(l1);
        if scale == 0.0 || !scale.is_finite() {
            return None;
        }
        ((l0 - l1).abs() <= SIMILARITY_TOL * scale
            && c0.dot(&c1).abs() <= SIMILARITY_TOL * scale * scale)
            .then_some((l0 + l1) / 2.0)
    }

    /// Whether every entry is finite and the transform is invertible.
    pub fn is_regular(&self) -> bool {
        let finite =
            self.m.iter().flatten().all(|v| v.is_finite()) && self.t.iter().all(|v| v.is_finite());
        let scale = self.m.iter().flatten().fold(0.0f64, |a, v| a.max(v.abs()));
        finite && self.determinant().abs() > 1e-12 * scale * scale
    }
}

/// Normalize a counter-clockwise angle range: `start` in `[0, 2π)`, `end` in
/// `(start, start + 2π]`. An empty range (equal angles) is a full turn.
pub(crate) fn normalize_range(start: f64, end: f64) -> (f64, f64) {
    let start = start.rem_euclid(TAU);
    let mut sweep = (end - start).rem_euclid(TAU);
    if sweep <= 1e-12 {
        sweep = TAU;
    }
    let start = if start >= TAU { 0.0 } else { start };
    (start, start + sweep)
}

/// Whether the range is (numerically) a full turn.
fn is_full(start: f64, end: f64) -> bool {
    ((end - start) - TAU).abs() <= 1e-9 || (end - start) > TAU
}

/// Rotate a vector by +90°.
fn perp(v: &Vector2) -> Vector2 {
    Vector2::new(-v.y, v.x)
}

/// Transform a curve. Returns `None` when the result is not representable as a
/// [`Curve2d`] (arc segments of a polyline under non-uniform scale) or degenerate.
pub(crate) fn transform_curve(curve: &Curve2d, t: &Affine2) -> Option<Curve2d> {
    if !t.is_regular() {
        return None;
    }
    let similarity = t.similarity_scale();
    let mirrored = t.determinant() < 0.0;
    Some(match curve {
        Curve2d::Line { start, end } => Curve2d::Line {
            start: t.apply(start),
            end: t.apply(end),
        },
        Curve2d::Circle { center, radius } => match similarity {
            Some(s) => Curve2d::Circle {
                center: t.apply(center),
                radius: radius * s,
            },
            None => conjugate_ellipse(
                center,
                &Vector2::new(*radius, 0.0),
                &Vector2::new(0.0, *radius),
                0.0,
                TAU,
                t,
            )?,
        },
        Curve2d::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => match similarity {
            Some(s) => {
                let angle_of = |a: f64| {
                    let v = t.apply_vector(&Vector2::new(a.cos(), a.sin()));
                    v.y.atan2(v.x)
                };
                let (a0, a1) = (angle_of(*start_angle), angle_of(*end_angle));
                let (start_angle, end_angle) = if mirrored {
                    normalize_range(a1, a0)
                } else {
                    normalize_range(a0, a1)
                };
                Curve2d::Arc {
                    center: t.apply(center),
                    radius: radius * s,
                    start_angle,
                    end_angle,
                }
            }
            None => conjugate_ellipse(
                center,
                &Vector2::new(*radius, 0.0),
                &Vector2::new(0.0, *radius),
                *start_angle,
                *end_angle,
                t,
            )?,
        },
        Curve2d::Ellipse {
            center,
            major_axis,
            ratio,
            start_param,
            end_param,
        } => {
            let p = major_axis.coords;
            conjugate_ellipse(
                center,
                &p,
                &(perp(&p) * *ratio),
                *start_param,
                *end_param,
                t,
            )?
        }
        Curve2d::Polyline { vertices, closed } => {
            if similarity.is_none() && vertices.iter().any(|v| v.bulge != 0.0) {
                return None;
            }
            Curve2d::Polyline {
                vertices: vertices
                    .iter()
                    .map(|v| PolyVertex {
                        point: t.apply(&v.point),
                        bulge: if mirrored { -v.bulge } else { v.bulge },
                    })
                    .collect(),
                closed: *closed,
            }
        }
        Curve2d::Spline(s) => {
            let mut s = s.clone();
            for p in s.control_points.iter_mut().chain(s.fit_points.iter_mut()) {
                *p = t.apply(p);
            }
            Curve2d::Spline(s)
        }
    })
}

/// Scale a curve about the origin by `f > 0` (unit conversion), leaving angles and
/// parameters exactly as they are.
pub(crate) fn scale_curve(curve: &mut Curve2d, f: f64) {
    match curve {
        Curve2d::Line { start, end } => {
            *start *= f;
            *end *= f;
        }
        Curve2d::Circle { center, radius } | Curve2d::Arc { center, radius, .. } => {
            *center *= f;
            *radius *= f;
        }
        Curve2d::Ellipse {
            center, major_axis, ..
        } => {
            *center *= f;
            *major_axis *= f;
        }
        Curve2d::Polyline { vertices, .. } => {
            for v in vertices {
                v.point *= f;
            }
        }
        Curve2d::Spline(s) => {
            for p in s.control_points.iter_mut().chain(s.fit_points.iter_mut()) {
                *p *= f;
            }
        }
    }
}

/// The ellipse `t(center + p·cos s + q·sin s)` for `s` from `s0` to `s1`
/// (counter-clockwise in `s`), in principal-axis form.
fn conjugate_ellipse(
    center: &Point2,
    p: &Vector2,
    q: &Vector2,
    s0: f64,
    s1: f64,
    t: &Affine2,
) -> Option<Curve2d> {
    let (p, q) = (t.apply_vector(p), t.apply_vector(q));
    // |p cos s + q sin s|² is largest at s = t0.
    let t0 = 0.5 * (2.0 * p.dot(&q)).atan2(p.dot(&p) - q.dot(&q));
    let (sin, cos) = t0.sin_cos();
    let major = p * cos + q * sin;
    let minor = q * cos - p * sin;
    let (lmaj, lmin) = (major.norm(), minor.norm());
    if !(lmaj > 0.0 && lmin > 0.0 && lmaj.is_finite()) {
        return None;
    }
    let ratio = (lmin / lmaj).min(1.0);
    let full = is_full(s0, s1);
    let (start, end) = if major.perp(&minor) >= 0.0 {
        // minor = ratio · perp(major): parameter u = s - t0.
        (s0 - t0, s1 - t0)
    } else {
        // minor = -ratio · perp(major): parameter w = t0 - s, which runs backwards.
        (t0 - s1, t0 - s0)
    };
    let (start_param, end_param) = if full {
        (0.0, TAU)
    } else {
        normalize_range(start, end)
    };
    Some(Curve2d::Ellipse {
        center: t.apply(center),
        major_axis: Point2::from(major),
        ratio,
        start_param,
        end_param,
    })
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI};

    use super::*;

    fn pt(x: f64, y: f64) -> Point2 {
        Point2::new(x, y)
    }

    /// Point on a curve at fraction `f` of its parameter range.
    fn sample(c: &Curve2d, f: f64) -> Point2 {
        match c {
            Curve2d::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let a = start_angle + f * (end_angle - start_angle);
                center + Vector2::new(a.cos(), a.sin()) * *radius
            }
            Curve2d::Ellipse {
                center,
                major_axis,
                ratio,
                start_param,
                end_param,
            } => {
                let s = start_param + f * (end_param - start_param);
                let m = major_axis.coords;
                center + m * s.cos() + perp(&m) * *ratio * s.sin()
            }
            _ => unreachable!(),
        }
    }

    fn close(a: &Point2, b: &Point2) -> bool {
        (a - b).norm() < 1e-9
    }

    #[test]
    fn range_normalization() {
        assert_eq!(normalize_range(0.0, PI), (0.0, PI));
        let (s, e) = normalize_range(-FRAC_PI_2, FRAC_PI_2);
        assert!((s - 1.5 * PI).abs() < 1e-12 && (e - 2.5 * PI).abs() < 1e-12);
        assert_eq!(normalize_range(1.0, 1.0), (1.0, 1.0 + TAU));
        let (s, e) = normalize_range(350f64.to_radians(), 10f64.to_radians());
        assert!((e - s - 20f64.to_radians()).abs() < 1e-12);
    }

    #[test]
    fn compose() {
        let a = Affine2::rotation(FRAC_PI_2).then(&Affine2::translation(Vector2::new(5.0, 0.0)));
        assert!(close(&a.apply(&pt(1.0, 0.0)), &pt(5.0, 1.0)));
        let b = Affine2::scale_xy(2.0, 3.0).then(&a);
        assert!(close(&b.apply(&pt(1.0, 1.0)), &pt(2.0, 2.0)));
        assert!(!Affine2::scale_xy(1.0, 0.0).is_regular());
    }

    #[test]
    fn arcs_under_mirror_and_non_uniform_scale() {
        let arc = Curve2d::Arc {
            center: pt(1.0, 0.0),
            radius: 2.0,
            start_angle: 0.0,
            end_angle: FRAC_PI_2,
        };
        for t in [
            Affine2::mirror_x(),
            Affine2::rotation(0.3).then(&Affine2::scale(2.0)),
            Affine2::scale_xy(2.0, 0.5),
            Affine2::scale_xy(-1.0, 3.0).then(&Affine2::rotation(1.0)),
        ] {
            let out = transform_curve(&arc, &t).unwrap();
            // The image of the arc's end points are the new curve's ends, in some order,
            // and the image of its midpoint is the new midpoint.
            let ends = [sample(&out, 0.0), sample(&out, 1.0)];
            let want = [t.apply(&sample(&arc, 0.0)), t.apply(&sample(&arc, 1.0))];
            assert!(
                (close(&ends[0], &want[0]) && close(&ends[1], &want[1]))
                    || (close(&ends[0], &want[1]) && close(&ends[1], &want[0])),
                "{t:?}: {out:?}"
            );
            assert!(
                close(&sample(&out, 0.5), &t.apply(&sample(&arc, 0.5))),
                "{t:?}"
            );
        }
    }

    #[test]
    fn ellipses_stay_ellipses() {
        let e = Curve2d::Ellipse {
            center: pt(0.0, 0.0),
            major_axis: pt(0.0, 4.0),
            ratio: 0.25,
            start_param: 0.5,
            end_param: 2.0,
        };
        let t = Affine2::scale_xy(3.0, -1.0).then(&Affine2::rotation(0.7));
        let out = transform_curve(&e, &t).unwrap();
        let Curve2d::Ellipse { ratio, .. } = out else {
            panic!("{out:?}")
        };
        assert!(ratio > 0.0 && ratio <= 1.0);
        for f in [0.0, 0.25, 0.5, 1.0] {
            let p = t.apply(&sample(&e, f));
            assert!(
                [0.0, 0.25, 0.5, 0.75, 1.0]
                    .iter()
                    .any(|&g| close(&sample(&out, g), &p)),
                "{f}"
            );
        }
        // A full circle under non-uniform scale becomes a full ellipse.
        let c = Curve2d::Circle {
            center: pt(1.0, 1.0),
            radius: 1.0,
        };
        let out = transform_curve(&c, &Affine2::scale_xy(1.0, 2.0)).unwrap();
        let Curve2d::Ellipse {
            center,
            major_axis,
            ratio,
            start_param,
            end_param,
        } = out
        else {
            panic!("{out:?}")
        };
        assert_eq!(center, pt(1.0, 2.0));
        assert!(close(&major_axis, &pt(0.0, 2.0)) || close(&major_axis, &pt(0.0, -2.0)));
        assert!((ratio - 0.5).abs() < 1e-12);
        assert_eq!((start_param, end_param), (0.0, TAU));
    }

    #[test]
    fn bulged_polylines_need_similarity() {
        let pl = Curve2d::Polyline {
            vertices: vec![
                PolyVertex {
                    point: pt(0.0, 0.0),
                    bulge: 1.0,
                },
                PolyVertex {
                    point: pt(1.0, 0.0),
                    bulge: 0.0,
                },
            ],
            closed: false,
        };
        assert!(transform_curve(&pl, &Affine2::scale_xy(1.0, 2.0)).is_none());
        let Some(Curve2d::Polyline { vertices, .. }) = transform_curve(&pl, &Affine2::mirror_x())
        else {
            panic!()
        };
        assert_eq!(vertices[0].bulge, -1.0);
        assert_eq!(vertices[1].point, pt(-1.0, 0.0));
    }
}
