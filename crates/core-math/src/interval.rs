//! Closed real intervals, used for curve and surface parameter domains.

/// A closed interval `[min, max]` of the real line. Either end may be infinite (the domain
/// of an unbounded line, or the height of an untrimmed cylinder).
///
/// An interval with `min > max` is *empty*; [`Interval::EMPTY`] is the canonical one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    /// Lower bound.
    pub min: f64,
    /// Upper bound.
    pub max: f64,
}

impl Interval {
    /// The whole real line.
    pub const UNBOUNDED: Self = Self {
        min: f64::NEG_INFINITY,
        max: f64::INFINITY,
    };

    /// The empty interval.
    pub const EMPTY: Self = Self {
        min: f64::INFINITY,
        max: f64::NEG_INFINITY,
    };

    /// `[0, 1]`.
    pub const UNIT: Self = Self { min: 0.0, max: 1.0 };

    /// The interval between `a` and `b`, in either order.
    pub fn new(a: f64, b: f64) -> Self {
        if a <= b {
            Self { min: a, max: b }
        } else {
            Self { min: b, max: a }
        }
    }

    /// Whether the interval contains no points.
    pub fn is_empty(&self) -> bool {
        self.min.partial_cmp(&self.max).is_none_or(|o| o.is_gt())
    }

    /// Whether both ends are finite.
    pub fn is_finite(&self) -> bool {
        self.min.is_finite() && self.max.is_finite()
    }

    /// `max - min` (zero for empty intervals, infinite for unbounded ones).
    pub fn length(&self) -> f64 {
        if self.is_empty() {
            0.0
        } else {
            self.max - self.min
        }
    }

    /// The midpoint.
    pub fn mid(&self) -> f64 {
        0.5 * (self.min + self.max)
    }

    /// Whether `x` lies in the closed interval.
    pub fn contains(&self, x: f64) -> bool {
        self.min <= x && x <= self.max
    }

    /// Whether `x` lies in the interval widened by `eps` at both ends.
    pub fn contains_with(&self, x: f64, eps: f64) -> bool {
        self.min - eps <= x && x <= self.max + eps
    }

    /// The nearest value to `x` inside the interval.
    pub fn clamp(&self, x: f64) -> f64 {
        x.max(self.min).min(self.max)
    }

    /// `min + s * (max - min)`: maps `[0, 1]` onto the interval.
    pub fn lerp(&self, s: f64) -> f64 {
        self.min + s * (self.max - self.min)
    }

    /// The inverse of [`Interval::lerp`]: where `x` sits, as a fraction of the interval.
    pub fn fraction(&self, x: f64) -> f64 {
        (x - self.min) / (self.max - self.min)
    }

    /// The overlap of two intervals (possibly empty).
    pub fn intersection(&self, other: &Self) -> Self {
        Self {
            min: self.min.max(other.min),
            max: self.max.min(other.max),
        }
    }

    /// The smallest interval containing both.
    pub fn hull(&self, other: &Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// The interval widened by `by` at both ends.
    pub fn expanded(&self, by: f64) -> Self {
        Self {
            min: self.min - by,
            max: self.max + by,
        }
    }

    /// Split at `x` into `[min, x]` and `[x, max]`.
    pub fn split_at(&self, x: f64) -> (Self, Self) {
        (
            Self {
                min: self.min,
                max: x,
            },
            Self {
                min: x,
                max: self.max,
            },
        )
    }

    /// `n + 1` evenly spaced values from `min` to `max` inclusive (just `min` when
    /// `n == 0`). The interval must be finite.
    pub fn samples(&self, n: usize) -> impl Iterator<Item = f64> + '_ {
        let d = n.max(1) as f64;
        (0..=n).map(move |i| self.lerp(i as f64 / d))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_queries() {
        let i = Interval::new(3.0, 1.0);
        assert_eq!(i, Interval { min: 1.0, max: 3.0 });
        assert_eq!(i.length(), 2.0);
        assert_eq!(i.mid(), 2.0);
        assert!(i.contains(1.0) && i.contains(3.0) && !i.contains(3.1));
        assert!(i.contains_with(3.05, 0.1));
        assert_eq!(i.clamp(10.0), 3.0);
        assert_eq!(i.lerp(0.25), 1.5);
        assert_eq!(i.fraction(1.5), 0.25);
    }

    #[test]
    fn set_operations() {
        let a = Interval::new(0.0, 2.0);
        let b = Interval::new(1.0, 5.0);
        assert_eq!(a.intersection(&b), Interval::new(1.0, 2.0));
        assert_eq!(a.hull(&b), Interval::new(0.0, 5.0));
        assert!(a.intersection(&Interval::new(3.0, 4.0)).is_empty());
        assert!(Interval::EMPTY.is_empty());
        assert_eq!(Interval::EMPTY.length(), 0.0);
        assert!(!Interval::UNBOUNDED.is_finite());
        assert!(Interval::UNBOUNDED.contains(1e300));
    }

    #[test]
    fn samples_cover_both_ends() {
        let v: Vec<f64> = Interval::new(0.0, 1.0).samples(4).collect();
        assert_eq!(v, vec![0.0, 0.25, 0.5, 0.75, 1.0]);
        assert_eq!(Interval::UNIT.samples(0).collect::<Vec<_>>(), vec![0.0]);
        let (l, r) = Interval::UNIT.split_at(0.3);
        assert_eq!((l.max, r.min), (0.3, 0.3));
    }
}
