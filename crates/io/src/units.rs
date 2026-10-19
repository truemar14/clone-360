//! Length units used by exchange formats.
//!
//! Everything inside Clone 360 is in millimetres. Formats that carry a unit (STEP, 3MF,
//! DXF) are converted on import; formats that do not (STL, OBJ) take the unit from the
//! caller's [`ImportOptions`](crate::ImportOptions) / [`ExportOptions`](crate::ExportOptions).

/// A unit of length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LengthUnit {
    /// 1e-6 m.
    Micrometer,
    /// 1e-3 m. The internal unit.
    #[default]
    Millimeter,
    /// 1e-2 m.
    Centimeter,
    /// 1 m.
    Meter,
    /// 25.4 mm.
    Inch,
    /// 304.8 mm.
    Foot,
}

impl LengthUnit {
    /// All units, smallest first.
    pub const ALL: [Self; 6] = [
        Self::Micrometer,
        Self::Millimeter,
        Self::Centimeter,
        Self::Meter,
        Self::Inch,
        Self::Foot,
    ];

    /// How many millimetres one of this unit is.
    pub fn to_mm(self) -> f64 {
        match self {
            Self::Micrometer => 1e-3,
            Self::Millimeter => 1.0,
            Self::Centimeter => 10.0,
            Self::Meter => 1000.0,
            Self::Inch => 25.4,
            Self::Foot => 304.8,
        }
    }

    /// Factor that converts a length in `self` into a length in `to`.
    pub fn factor_to(self, to: Self) -> f64 {
        self.to_mm() / to.to_mm()
    }

    /// The unit whose size in millimetres matches `mm` to 1e-9 relative, if any.
    pub fn from_mm(mm: f64) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|u| ((u.to_mm() - mm) / u.to_mm()).abs() < 1e-9)
    }

    /// Short symbol, e.g. `mm`.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Micrometer => "um",
            Self::Millimeter => "mm",
            Self::Centimeter => "cm",
            Self::Meter => "m",
            Self::Inch => "in",
            Self::Foot => "ft",
        }
    }

    /// The name 3MF uses in its `unit` attribute.
    pub fn threemf_name(self) -> &'static str {
        match self {
            Self::Micrometer => "micron",
            Self::Millimeter => "millimeter",
            Self::Centimeter => "centimeter",
            Self::Meter => "meter",
            Self::Inch => "inch",
            Self::Foot => "foot",
        }
    }

    /// Parse a unit name or symbol case-insensitively (`mm`, `millimeter`, `inch`, `micron`, ...).
    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_lowercase();
        Some(match name.as_str() {
            "um" | "µm" | "micron" | "micrometer" | "micrometre" => Self::Micrometer,
            "mm" | "millimeter" | "millimetre" => Self::Millimeter,
            "cm" | "centimeter" | "centimetre" => Self::Centimeter,
            "m" | "meter" | "metre" => Self::Meter,
            "in" | "inch" | "inches" => Self::Inch,
            "ft" | "foot" | "feet" => Self::Foot,
            _ => return None,
        })
    }
}

impl std::fmt::Display for LengthUnit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.symbol())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions() {
        assert_eq!(LengthUnit::Inch.factor_to(LengthUnit::Millimeter), 25.4);
        assert_eq!(LengthUnit::Millimeter.factor_to(LengthUnit::Meter), 0.001);
        assert_eq!(LengthUnit::from_mm(25.4), Some(LengthUnit::Inch));
        assert_eq!(LengthUnit::from_mm(3.0), None);
    }

    #[test]
    fn parse_names() {
        for unit in LengthUnit::ALL {
            assert_eq!(LengthUnit::parse(unit.symbol()), Some(unit));
            assert_eq!(LengthUnit::parse(unit.threemf_name()), Some(unit));
        }
        assert_eq!(LengthUnit::parse("parsec"), None);
    }
}
