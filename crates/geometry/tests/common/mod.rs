//! Helpers shared by the geometry integration tests.
#![allow(dead_code)] // Each test binary uses a different subset.

use c360_core_math::{Frame3, Point3, Vector3};
use c360_geometry::{Curve2, Curve3, Surface};
use proptest::prelude::*;

/// Central-difference step. With f64 and smooth functions of unit scale, h ≈ 1e-5 balances
/// truncation (h²) against rounding (ε/h) for first derivatives.
pub const H: f64 = 1e-5;

/// Assert two vectors agree to `tol` relative to `scale`.
pub fn assert_close3(a: &Vector3, b: &Vector3, tol: f64, what: &str) {
    let scale = 1.0 + a.norm().max(b.norm());
    assert!((a - b).norm() <= tol * scale, "{what}: {a:?} vs {b:?}");
}

/// Check `eval`'s first and second derivatives against central differences at `t`.
pub fn check_curve3_derivatives<C: Curve3 + ?Sized>(c: &C, t: f64) {
    let e = c.eval(t);
    let p = |t: f64| c.point_at(t).coords;
    let d1 = (p(t + H) - p(t - H)) / (2.0 * H);
    assert_close3(&e.d1, &d1, 1e-6, "first derivative");
    let d1f = |t: f64| c.tangent_at(t);
    let d2 = (d1f(t + H) - d1f(t - H)) / (2.0 * H);
    assert_close3(&e.d2, &d2, 1e-6, "second derivative");
    assert_close3(&e.point.coords, &c.point_at(t).coords, 1e-15, "point");
}

/// 2D version of [`check_curve3_derivatives`].
pub fn check_curve2_derivatives<C: Curve2 + ?Sized>(c: &C, t: f64) {
    let e = c.eval(t);
    let lift = |v: c360_core_math::Vector2| Vector3::new(v.x, v.y, 0.0);
    let p = |t: f64| c.point_at(t).coords;
    let d1 = (p(t + H) - p(t - H)) / (2.0 * H);
    assert_close3(&lift(e.d1), &lift(d1), 1e-6, "first derivative");
    let d2 = (c.tangent_at(t + H) - c.tangent_at(t - H)) / (2.0 * H);
    assert_close3(&lift(e.d2), &lift(d2), 1e-6, "second derivative");
}

/// Check a surface's partial derivatives against central differences.
pub fn check_surface_derivatives<S: Surface + ?Sized>(s: &S, u: f64, v: f64) {
    let e = s.eval(u, v);
    let p = |u: f64, v: f64| s.point_at(u, v).coords;
    let du = (p(u + H, v) - p(u - H, v)) / (2.0 * H);
    let dv = (p(u, v + H) - p(u, v - H)) / (2.0 * H);
    assert_close3(&e.du, &du, 1e-6, "Su");
    assert_close3(&e.dv, &dv, 1e-6, "Sv");
    let su = |u: f64, v: f64| s.eval(u, v).du;
    let sv = |u: f64, v: f64| s.eval(u, v).dv;
    let duu = (su(u + H, v) - su(u - H, v)) / (2.0 * H);
    let duv = (su(u, v + H) - su(u, v - H)) / (2.0 * H);
    let dvu = (sv(u + H, v) - sv(u - H, v)) / (2.0 * H);
    let dvv = (sv(u, v + H) - sv(u, v - H)) / (2.0 * H);
    assert_close3(&e.duu, &duu, 1e-6, "Suu");
    assert_close3(&e.duv, &duv, 1e-6, "Suv");
    assert_close3(&e.duv, &dvu, 1e-6, "Svu");
    assert_close3(&e.dvv, &dvv, 1e-6, "Svv");
}

/// A random point in a cube of half-size `r`.
pub fn point3(r: f64) -> impl Strategy<Value = Point3> {
    (-r..r, -r..r, -r..r).prop_map(|(x, y, z)| Point3::new(x, y, z))
}

/// A random non-degenerate direction.
pub fn direction3() -> impl Strategy<Value = Vector3> {
    (-1.0..1.0f64, -1.0..1.0f64, -1.0..1.0f64)
        .prop_map(|(x, y, z)| Vector3::new(x, y, z))
        .prop_filter("non-zero", |v| v.norm() > 0.1)
}

/// A random right-handed frame.
pub fn frame3() -> impl Strategy<Value = Frame3> {
    (point3(10.0), direction3(), direction3())
        .prop_filter_map("non-parallel axes", |(o, z, x)| Frame3::new(o, z, x))
}
