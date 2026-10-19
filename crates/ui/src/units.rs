//! Units and value expressions for dialog inputs.
//!
//! Dialog fields accept Fusion-style expressions such as `10`, `25.4 mm`, `1 in + 2 mm`,
//! `width / 2` or `(height - 3 mm) * 2`. Values are stored in base units: millimetres for
//! lengths and degrees for angles.
//!
//! This is a deliberately small evaluator for the shell's stub parameters; the real
//! parameter and expression engine belongs in `model`, and the dialogs will call it once it
//! exists.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The kind of quantity a field holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dimension {
    /// Length, base unit millimetres.
    Length,
    /// Angle, base unit degrees.
    Angle,
    /// Unitless number.
    Scalar,
}

/// Length units a document can use.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LengthUnit {
    /// Millimetres (default).
    #[default]
    Mm,
    /// Centimetres.
    Cm,
    /// Metres.
    M,
    /// Inches.
    In,
    /// Feet.
    Ft,
}

impl LengthUnit {
    /// All units, in menu order.
    pub const ALL: [Self; 5] = [Self::Mm, Self::Cm, Self::M, Self::In, Self::Ft];

    /// Unit symbol as typed and displayed.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Mm => "mm",
            Self::Cm => "cm",
            Self::M => "m",
            Self::In => "in",
            Self::Ft => "ft",
        }
    }

    /// Millimetres per unit.
    pub fn mm_per_unit(self) -> f64 {
        match self {
            Self::Mm => 1.0,
            Self::Cm => 10.0,
            Self::M => 1000.0,
            Self::In => 25.4,
            Self::Ft => 304.8,
        }
    }
}

/// A unit symbol recognised after a number.
fn unit_factor(symbol: &str) -> Option<(Dimension, f64)> {
    let length = |u: LengthUnit| Some((Dimension::Length, u.mm_per_unit()));
    match symbol {
        "mm" => length(LengthUnit::Mm),
        "cm" => length(LengthUnit::Cm),
        "m" => length(LengthUnit::M),
        "in" => length(LengthUnit::In),
        "ft" => length(LengthUnit::Ft),
        "deg" => Some((Dimension::Angle, 1.0)),
        "rad" => Some((Dimension::Angle, 180.0 / std::f64::consts::PI)),
        _ => None,
    }
}

/// Why an expression could not be evaluated.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ExprError {
    /// The text is empty.
    #[error("enter a value")]
    Empty,
    /// A character or token the grammar does not allow.
    #[error("unexpected `{0}`")]
    Unexpected(String),
    /// The expression ended early, e.g. `2 *`.
    #[error("incomplete expression")]
    Incomplete,
    /// A name that is neither a unit nor a known parameter.
    #[error("unknown parameter `{0}`")]
    UnknownName(String),
    /// A unit of the wrong kind, e.g. `deg` in a length field.
    #[error("`{0}` is not a valid unit here")]
    WrongUnit(String),
    /// Division by zero or a non-finite result.
    #[error("result is not a finite number")]
    NotFinite,
}

/// A partially evaluated value: `dimensioned` is false for bare numbers, which take the
/// field's default unit only if the whole expression stays unitless.
#[derive(Debug, Clone, Copy)]
struct Quantity {
    value: f64,
    dimensioned: bool,
}

/// Evaluate `text` as a quantity of `dimension`, returning base units.
///
/// Bare numbers use `default_unit` (lengths) or degrees (angles). `lookup` resolves
/// parameter names to values already in base units.
pub fn evaluate(
    text: &str,
    dimension: Dimension,
    default_unit: LengthUnit,
    lookup: &dyn Fn(&str) -> Option<f64>,
) -> Result<f64, ExprError> {
    let tokens = tokenize(text)?;
    if tokens.is_empty() {
        return Err(ExprError::Empty);
    }
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
        dimension,
        default_factor: match dimension {
            Dimension::Length => default_unit.mm_per_unit(),
            Dimension::Angle | Dimension::Scalar => 1.0,
        },
        lookup,
    };
    let q = parser.expr()?;
    if let Some(token) = parser.peek() {
        return Err(ExprError::Unexpected(token.to_string()));
    }
    let value = if q.dimensioned {
        q.value
    } else {
        q.value * parser.default_factor
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExprError::NotFinite)
    }
}

/// Format a base-unit value for display, e.g. `12.50 mm` or `45.0 deg`.
pub fn format_value(value: f64, dimension: Dimension, unit: LengthUnit) -> String {
    match dimension {
        Dimension::Length => format!("{:.2} {}", value / unit.mm_per_unit(), unit.symbol()),
        Dimension::Angle => format!("{value:.1} deg"),
        Dimension::Scalar => format!("{value}"),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Ident(String),
    Op(char),
}

impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Number(n) => write!(f, "{n}"),
            Self::Ident(s) => f.write_str(s),
            Self::Op(c) => write!(f, "{c}"),
        }
    }
}

fn tokenize(text: &str) -> Result<Vec<Token>, ExprError> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some(&(start, c)) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c.is_ascii_digit() || c == '.' {
            let mut end = start;
            while let Some(&(i, d)) = chars.peek() {
                if d.is_ascii_digit() || d == '.' {
                    end = i + d.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let number = text[start..end]
                .parse()
                .map_err(|_| ExprError::Unexpected(text[start..end].to_owned()))?;
            tokens.push(Token::Number(number));
        } else if c.is_alphabetic() || c == '_' {
            let mut end = start;
            while let Some(&(i, d)) = chars.peek() {
                if d.is_alphanumeric() || d == '_' {
                    end = i + d.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(Token::Ident(text[start..end].to_owned()));
        } else if "+-*/()".contains(c) {
            tokens.push(Token::Op(c));
            chars.next();
        } else {
            return Err(ExprError::Unexpected(c.to_string()));
        }
    }
    Ok(tokens)
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    dimension: Dimension,
    /// Base units per bare number when it meets a dimensioned value.
    default_factor: f64,
    lookup: &'a dyn Fn(&str) -> Option<f64>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        self.pos += 1;
        token
    }

    fn eat_op(&mut self, op: char) -> bool {
        if self.peek() == Some(&Token::Op(op)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// A bare number added to a dimensioned value takes the default unit (`10 + 5 mm`).
    fn in_base(&self, q: Quantity, other: Quantity) -> f64 {
        if !q.dimensioned && other.dimensioned {
            q.value * self.default_factor
        } else {
            q.value
        }
    }

    fn expr(&mut self) -> Result<Quantity, ExprError> {
        let mut acc = self.term()?;
        loop {
            let sign = if self.eat_op('+') {
                1.0
            } else if self.eat_op('-') {
                -1.0
            } else {
                return Ok(acc);
            };
            let rhs = self.term()?;
            acc = Quantity {
                value: self.in_base(acc, rhs) + sign * self.in_base(rhs, acc),
                dimensioned: acc.dimensioned || rhs.dimensioned,
            };
        }
    }

    fn term(&mut self) -> Result<Quantity, ExprError> {
        let mut acc = self.factor()?;
        loop {
            if self.eat_op('*') {
                let rhs = self.factor()?;
                acc = Quantity {
                    value: acc.value * rhs.value,
                    dimensioned: acc.dimensioned || rhs.dimensioned,
                };
            } else if self.eat_op('/') {
                let rhs = self.factor()?;
                acc = Quantity {
                    value: acc.value / rhs.value,
                    // length / length is a ratio; length / 2 is still a length.
                    dimensioned: acc.dimensioned && !rhs.dimensioned,
                };
            } else {
                return Ok(acc);
            }
        }
    }

    fn factor(&mut self) -> Result<Quantity, ExprError> {
        match self.next() {
            None => Err(ExprError::Incomplete),
            Some(Token::Op('-')) => {
                let q = self.factor()?;
                Ok(Quantity {
                    value: -q.value,
                    ..q
                })
            }
            Some(Token::Op('(')) => {
                let q = self.expr()?;
                if self.eat_op(')') {
                    Ok(q)
                } else {
                    Err(ExprError::Incomplete)
                }
            }
            Some(Token::Number(n)) => {
                if let Some(Token::Ident(unit)) = self.peek().cloned()
                    && let Some((dimension, factor)) = unit_factor(&unit)
                {
                    self.pos += 1;
                    // Scalar fields accept ratios such as `width / 10 mm`.
                    if dimension != self.dimension && self.dimension != Dimension::Scalar {
                        return Err(ExprError::WrongUnit(unit));
                    }
                    return Ok(Quantity {
                        value: n * factor,
                        dimensioned: true,
                    });
                }
                Ok(Quantity {
                    value: n,
                    dimensioned: false,
                })
            }
            Some(Token::Ident(name)) => match (self.lookup)(&name) {
                Some(value) => Ok(Quantity {
                    value,
                    dimensioned: true,
                }),
                None => Err(ExprError::UnknownName(name)),
            },
            Some(token) => Err(ExprError::Unexpected(token.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_params(_: &str) -> Option<f64> {
        None
    }

    fn len(text: &str, unit: LengthUnit) -> Result<f64, ExprError> {
        evaluate(text, Dimension::Length, unit, &no_params)
    }

    #[test]
    fn bare_numbers_take_the_document_unit() {
        assert_eq!(len("10", LengthUnit::Mm), Ok(10.0));
        assert_eq!(len("2", LengthUnit::Cm), Ok(20.0));
        assert_eq!(len("1", LengthUnit::In), Ok(25.4));
    }

    #[test]
    fn explicit_units_override_the_default() {
        assert_eq!(len("1 in", LengthUnit::Mm), Ok(25.4));
        assert_eq!(len("1in + 2 mm", LengthUnit::Cm), Ok(27.4));
        assert_eq!(len("3 mm", LengthUnit::Ft), Ok(3.0));
        assert_eq!(len("10 + 5 mm", LengthUnit::Cm), Ok(105.0));
    }

    #[test]
    fn arithmetic_and_precedence() {
        assert_eq!(len("2 + 3 * 4", LengthUnit::Mm), Ok(14.0));
        assert_eq!(len("(2 + 3) * 4", LengthUnit::Mm), Ok(20.0));
        assert_eq!(len("-5 mm", LengthUnit::Mm), Ok(-5.0));
        assert_eq!(len("10 mm / 4", LengthUnit::Cm), Ok(2.5));
    }

    #[test]
    fn parameters_resolve_in_base_units() {
        let params = |name: &str| (name == "width").then_some(40.0);
        let v = evaluate("width / 2", Dimension::Length, LengthUnit::In, &params);
        assert_eq!(v, Ok(20.0));
        let ratio = evaluate("width / 10 mm", Dimension::Scalar, LengthUnit::Mm, &params);
        assert_eq!(ratio, Ok(4.0));
    }

    #[test]
    fn angles() {
        let deg = |t: &str| evaluate(t, Dimension::Angle, LengthUnit::Mm, &no_params);
        assert_eq!(deg("45"), Ok(45.0));
        let rad = deg("3.141592653589793 rad").unwrap();
        assert!((rad - 180.0).abs() < 1e-9);
        assert_eq!(deg("5 mm"), Err(ExprError::WrongUnit("mm".into())));
    }

    #[test]
    fn errors() {
        assert_eq!(len("", LengthUnit::Mm), Err(ExprError::Empty));
        assert_eq!(len("2 *", LengthUnit::Mm), Err(ExprError::Incomplete));
        assert_eq!(len("(2", LengthUnit::Mm), Err(ExprError::Incomplete));
        assert_eq!(
            len("depth", LengthUnit::Mm),
            Err(ExprError::UnknownName("depth".into()))
        );
        assert_eq!(
            len("2 $", LengthUnit::Mm),
            Err(ExprError::Unexpected("$".into()))
        );
        assert_eq!(len("1 / 0", LengthUnit::Mm), Err(ExprError::NotFinite));
        assert_eq!(
            len("1.2.3", LengthUnit::Mm),
            Err(ExprError::Unexpected("1.2.3".into()))
        );
        assert_eq!(
            len("2 3", LengthUnit::Mm),
            Err(ExprError::Unexpected("3".into()))
        );
    }

    #[test]
    fn formatting() {
        assert_eq!(
            format_value(25.4, Dimension::Length, LengthUnit::In),
            "1.00 in"
        );
        assert_eq!(
            format_value(12.5, Dimension::Length, LengthUnit::Mm),
            "12.50 mm"
        );
        assert_eq!(
            format_value(45.0, Dimension::Angle, LengthUnit::Mm),
            "45.0 deg"
        );
    }
}
