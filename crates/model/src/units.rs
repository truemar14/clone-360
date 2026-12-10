//! Units and physical dimensions for parameters and expressions.
//!
//! Internally every length is stored in millimetres and every angle in radians. Units
//! only matter when parsing user input (`2 in`) and when formatting values for display.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The physical dimension of a quantity as exponents of length and angle.
///
/// `length: 2` is an area, `length: 3` a volume, all-zero a plain number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Dimension {
    /// Exponent of length.
    pub length: i8,
    /// Exponent of angle.
    pub angle: i8,
}

impl Dimension {
    /// A plain number.
    pub const SCALAR: Self = Self {
        length: 0,
        angle: 0,
    };
    /// A length.
    pub const LENGTH: Self = Self {
        length: 1,
        angle: 0,
    };
    /// An area.
    pub const AREA: Self = Self {
        length: 2,
        angle: 0,
    };
    /// A volume.
    pub const VOLUME: Self = Self {
        length: 3,
        angle: 0,
    };
    /// An angle.
    pub const ANGLE: Self = Self {
        length: 0,
        angle: 1,
    };

    /// Whether this is a plain number.
    pub fn is_scalar(self) -> bool {
        self == Self::SCALAR
    }

    /// The dimension of a product.
    pub fn times(self, other: Self) -> Self {
        Self {
            length: self.length.saturating_add(other.length),
            angle: self.angle.saturating_add(other.angle),
        }
    }

    /// The dimension of a quotient.
    pub fn per(self, other: Self) -> Self {
        Self {
            length: self.length.saturating_sub(other.length),
            angle: self.angle.saturating_sub(other.angle),
        }
    }

    /// The dimension raised to an integer power.
    pub fn pow(self, n: i8) -> Self {
        Self {
            length: self.length.saturating_mul(n),
            angle: self.angle.saturating_mul(n),
        }
    }
}

impl fmt::Display for Dimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::SCALAR => f.write_str("unitless"),
            Self::LENGTH => f.write_str("length"),
            Self::AREA => f.write_str("area"),
            Self::VOLUME => f.write_str("volume"),
            Self::ANGLE => f.write_str("angle"),
            Self { length, angle } => write!(f, "length^{length}·angle^{angle}"),
        }
    }
}

/// A unit a parameter can be expressed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    /// No unit: a count or ratio.
    Unitless,
    /// Millimetre (the internal length unit).
    Millimeter,
    /// Centimetre.
    Centimeter,
    /// Metre.
    Meter,
    /// Inch.
    Inch,
    /// Foot.
    Foot,
    /// Degree.
    Degree,
    /// Radian (the internal angle unit).
    Radian,
}

impl Unit {
    /// Every unit, for parsers and pickers.
    pub const ALL: [Unit; 8] = [
        Unit::Unitless,
        Unit::Millimeter,
        Unit::Centimeter,
        Unit::Meter,
        Unit::Inch,
        Unit::Foot,
        Unit::Degree,
        Unit::Radian,
    ];

    /// The dimension this unit measures.
    pub fn dimension(self) -> Dimension {
        match self {
            Unit::Unitless => Dimension::SCALAR,
            Unit::Millimeter | Unit::Centimeter | Unit::Meter | Unit::Inch | Unit::Foot => {
                Dimension::LENGTH
            }
            Unit::Degree | Unit::Radian => Dimension::ANGLE,
        }
    }

    /// Multiply a value in this unit by this factor to get the internal unit (mm or rad).
    pub fn factor(self) -> f64 {
        match self {
            Unit::Unitless | Unit::Millimeter | Unit::Radian => 1.0,
            Unit::Centimeter => 10.0,
            Unit::Meter => 1000.0,
            Unit::Inch => 25.4,
            Unit::Foot => 304.8,
            Unit::Degree => std::f64::consts::PI / 180.0,
        }
    }

    /// The symbol shown after values and accepted by the expression parser.
    pub fn symbol(self) -> &'static str {
        match self {
            Unit::Unitless => "",
            Unit::Millimeter => "mm",
            Unit::Centimeter => "cm",
            Unit::Meter => "m",
            Unit::Inch => "in",
            Unit::Foot => "ft",
            Unit::Degree => "deg",
            Unit::Radian => "rad",
        }
    }

    /// Parse a unit symbol as it appears in an expression (`mm`, `in`, `deg`, ...).
    pub fn from_symbol(s: &str) -> Option<Unit> {
        Some(match s {
            "mm" => Unit::Millimeter,
            "cm" => Unit::Centimeter,
            "m" => Unit::Meter,
            "in" | "inch" => Unit::Inch,
            "ft" => Unit::Foot,
            "deg" | "°" => Unit::Degree,
            "rad" => Unit::Radian,
            _ => return None,
        })
    }

    /// Convert a value in this unit to the internal unit.
    pub fn to_internal(self, value: f64) -> f64 {
        value * self.factor()
    }

    /// Convert an internal value (mm or rad) to this unit.
    pub fn from_internal(self, value: f64) -> f64 {
        value / self.factor()
    }

    /// Format an internal value in this unit, e.g. `25.4 mm` → `"1 in"`.
    pub fn format(self, internal: f64) -> String {
        let v = self.from_internal(internal);
        // Round away float noise such as 0.30000000000000004 without losing real digits.
        let v = (v * 1e9).round() / 1e9;
        match self {
            Unit::Unitless => format!("{v}"),
            _ => format!("{v} {}", self.symbol()),
        }
    }
}

impl fmt::Display for Unit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.symbol())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_round_trip() {
        for unit in Unit::ALL {
            let internal = unit.to_internal(3.5);
            assert!(
                (unit.from_internal(internal) - 3.5).abs() < 1e-12,
                "{unit:?}"
            );
        }
        assert_eq!(Unit::Inch.to_internal(1.0), 25.4);
        assert_eq!(Unit::Inch.format(25.4), "1 in");
        assert_eq!(Unit::Degree.format(std::f64::consts::FRAC_PI_2), "90 deg");
    }

    #[test]
    fn dimension_algebra() {
        assert_eq!(Dimension::LENGTH.times(Dimension::LENGTH), Dimension::AREA);
        assert_eq!(Dimension::VOLUME.per(Dimension::AREA), Dimension::LENGTH);
        assert_eq!(Dimension::LENGTH.pow(3), Dimension::VOLUME);
        assert!(Dimension::ANGLE.per(Dimension::ANGLE).is_scalar());
    }
}
