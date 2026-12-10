//! Scalar abstraction used by residual functions, so one generic implementation yields both
//! the residual value (`f64`) and an exact partial derivative (forward-mode [`Dual`]).

use std::ops::{Add, Div, Mul, Neg, Sub};

/// A real number type that residuals can be written against.
pub(crate) trait Real:
    Copy
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    /// Lift a constant.
    fn cst(v: f64) -> Self;
    /// The plain value (derivative part dropped).
    fn val(self) -> f64;
    fn sqrt(self) -> Self;
    fn sin(self) -> Self;
    fn cos(self) -> Self;
    /// `atan2(self, x)`, i.e. the angle of the vector `(x, self)`.
    fn atan2(self, x: Self) -> Self;

    fn sq(self) -> Self {
        self * self
    }

    /// `sqrt` that stays differentiable at zero (derivative 0 instead of infinity), so a
    /// degenerate configuration does not poison the Jacobian with NaNs.
    fn safe_sqrt(self) -> Self {
        if self.val() <= 1e-300 {
            Self::cst(0.0)
        } else {
            self.sqrt()
        }
    }
}

impl Real for f64 {
    fn cst(v: f64) -> Self {
        v
    }
    fn val(self) -> f64 {
        self
    }
    fn sqrt(self) -> Self {
        f64::sqrt(self)
    }
    fn sin(self) -> Self {
        f64::sin(self)
    }
    fn cos(self) -> Self {
        f64::cos(self)
    }
    fn atan2(self, x: Self) -> Self {
        f64::atan2(self, x)
    }
}

/// A forward-mode dual number `v + d·ε` with `ε² = 0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Dual {
    pub v: f64,
    pub d: f64,
}

impl Dual {
    pub fn new(v: f64, d: f64) -> Self {
        Self { v, d }
    }
}

impl Add for Dual {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.v + o.v, self.d + o.d)
    }
}

impl Sub for Dual {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.v - o.v, self.d - o.d)
    }
}

impl Mul for Dual {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self::new(self.v * o.v, self.d * o.v + self.v * o.d)
    }
}

impl Div for Dual {
    type Output = Self;
    fn div(self, o: Self) -> Self {
        Self::new(self.v / o.v, (self.d * o.v - self.v * o.d) / (o.v * o.v))
    }
}

impl Neg for Dual {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.v, -self.d)
    }
}

impl Real for Dual {
    fn cst(v: f64) -> Self {
        Self::new(v, 0.0)
    }
    fn val(self) -> f64 {
        self.v
    }
    fn sqrt(self) -> Self {
        let s = self.v.sqrt();
        Self::new(s, self.d / (2.0 * s))
    }
    fn sin(self) -> Self {
        Self::new(self.v.sin(), self.d * self.v.cos())
    }
    fn cos(self) -> Self {
        Self::new(self.v.cos(), -self.d * self.v.sin())
    }
    fn atan2(self, x: Self) -> Self {
        let r2 = self.v * self.v + x.v * x.v;
        // At the origin the angle is undefined; report no sensitivity rather than NaN.
        let d = if r2 > 0.0 {
            (x.v * self.d - self.v * x.d) / r2
        } else {
            0.0
        };
        Self::new(self.v.atan2(x.v), d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f<R: Real>(x: R) -> R {
        (x * x + R::cst(1.0)).sqrt() * x.sin() / (x.atan2(R::cst(2.0)) + x.cos())
    }

    #[test]
    fn dual_matches_central_difference() {
        for &x in &[0.3, 1.1, -2.4, 5.0] {
            let d = f(Dual::new(x, 1.0)).d;
            let h = 1e-6;
            let fd = (f(x + h) - f(x - h)) / (2.0 * h);
            assert!(
                (d - fd).abs() < 1e-6 * (1.0 + d.abs()),
                "x={x}: {d} vs {fd}"
            );
            assert_eq!(f(Dual::new(x, 1.0)).v, f(x));
        }
    }
}
