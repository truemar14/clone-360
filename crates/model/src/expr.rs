//! Parameter expressions: `width * 2 + 5 mm`, `sin(30 deg) * r`, `(a + b) / 2`.
//!
//! Expressions are parsed into an [`Expr`] tree and evaluated with dimensional analysis:
//! lengths, angles, areas and plain numbers are tracked, and adding a length to an angle is
//! an error. As in Fusion 360, a number written without a unit takes the default unit of
//! wherever it ends up: `10` typed into a length field means 10 of the document's length
//! unit, and `width + 2` adds 2 of that unit. Inside `sin()`/`cos()`/`tan()` a bare number
//! is read as degrees.
//!
//! Grammar (lowest to highest precedence):
//!
//! ```text
//! expr    := term (('+' | '-') term)*
//! term    := unary (('*' | '/') unary)*
//! unary   := ('-' | '+') unary | power
//! power   := postfix ('^' unary)?
//! postfix := primary unit?          // `10 mm`, `(1 + 1) in`, `pi rad`
//! primary := number | ident | ident '(' args ')' | '(' expr ')'
//! ```

use std::collections::BTreeSet;
use std::fmt;

use crate::units::{Dimension, Unit};

/// A parsed expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// A numeric literal without a unit.
    Number(f64),
    /// A reference to a parameter or constant by name.
    Ident(String),
    /// A unitless value expressed in a unit: `10 mm`, `(1 + 1) in`, `count mm`.
    WithUnit(Box<Expr>, Unit),
    /// Unary minus.
    Neg(Box<Expr>),
    /// A binary operation.
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    /// A function call such as `sqrt(x)`.
    Call(String, Vec<Expr>),
}

/// Binary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
    /// `^`
    Pow,
}

/// Errors from parsing or evaluating an expression.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ExprError {
    /// The text is not a valid expression.
    #[error("syntax error at position {position}: {message}")]
    Syntax {
        /// Byte offset of the problem.
        position: usize,
        /// What was wrong.
        message: String,
    },
    /// A name that is neither a parameter nor a constant.
    #[error("unknown parameter `{0}`")]
    UnknownIdentifier(String),
    /// A function name that does not exist.
    #[error("unknown function `{0}`")]
    UnknownFunction(String),
    /// A function was called with the wrong number of arguments.
    #[error("`{name}` takes {expected} argument(s), got {found}")]
    Arity {
        /// Function name.
        name: String,
        /// Expected argument count.
        expected: usize,
        /// Actual argument count.
        found: usize,
    },
    /// Quantities of incompatible dimensions were combined.
    #[error("unit mismatch: expected {expected}, found {found}")]
    DimensionMismatch {
        /// The dimension required.
        expected: Dimension,
        /// The dimension found.
        found: Dimension,
    },
    /// The result is infinite or not a number (division by zero, `sqrt(-1)`, ...).
    #[error("result is not a finite number")]
    NotFinite,
    /// A referenced parameter could not be evaluated.
    #[error("parameter `{0}` has an error")]
    Upstream(String),
}

/// An evaluated quantity in internal units (mm, rad).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Value {
    /// Magnitude in internal units.
    pub value: f64,
    /// Physical dimension.
    pub dim: Dimension,
    /// True while the value comes only from unitless literals, so it can still adopt the
    /// default unit of the context it is used in.
    bare: bool,
}

impl Value {
    /// A dimensioned value, such as a parameter's evaluated result.
    pub fn new(value: f64, dim: Dimension) -> Self {
        Self {
            value,
            dim,
            bare: false,
        }
    }

    fn bare(value: f64) -> Self {
        Self {
            value,
            dim: Dimension::SCALAR,
            bare: true,
        }
    }
}

/// Default units used to interpret unitless numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvalSettings {
    /// Unit for bare numbers in length context.
    pub length_unit: Unit,
    /// Unit for bare numbers in angle context.
    pub angle_unit: Unit,
}

impl Default for EvalSettings {
    fn default() -> Self {
        Self {
            length_unit: Unit::Millimeter,
            angle_unit: Unit::Degree,
        }
    }
}

impl EvalSettings {
    fn default_factor(&self, dim: Dimension) -> Option<f64> {
        match dim {
            Dimension::LENGTH => Some(self.length_unit.factor()),
            Dimension::ANGLE => Some(self.angle_unit.factor()),
            Dimension::SCALAR => Some(1.0),
            _ => None,
        }
    }

    /// Give a bare value the dimension `dim`, scaling it by the default unit.
    fn adopt(&self, v: Value, dim: Dimension) -> Option<Value> {
        if v.bare && v.dim.is_scalar() {
            let factor = self.default_factor(dim)?;
            Some(Value {
                value: v.value * factor,
                dim,
                bare: false,
            })
        } else {
            None
        }
    }

    /// Convert `v` to `dim`, adopting the default unit for bare numbers.
    pub fn coerce(&self, v: Value, dim: Dimension) -> Result<f64, ExprError> {
        if v.dim == dim {
            return Ok(v.value);
        }
        self.adopt(v, dim)
            .map(|v| v.value)
            .ok_or(ExprError::DimensionMismatch {
                expected: dim,
                found: v.dim,
            })
    }
}

/// Supplies values for identifiers during evaluation.
pub trait Scope {
    /// The value of `name`, `None` if it is unknown, or an error if it is known but failed.
    fn lookup(&self, name: &str) -> Option<Result<Value, ExprError>>;
}

/// A scope with no parameters, only built-in constants.
#[derive(Debug, Clone, Copy, Default)]
pub struct EmptyScope;

impl Scope for EmptyScope {
    fn lookup(&self, _: &str) -> Option<Result<Value, ExprError>> {
        None
    }
}

/// Built-in constants. Parameter names may not shadow them.
pub const CONSTANTS: &[(&str, f64)] = &[
    ("pi", std::f64::consts::PI),
    ("PI", std::f64::consts::PI),
    ("e", std::f64::consts::E),
    ("E", std::f64::consts::E),
];

/// Built-in function names. Parameter names may not shadow them.
pub const FUNCTIONS: &[&str] = &[
    "sqrt", "abs", "min", "max", "floor", "ceil", "round", "sin", "cos", "tan", "asin", "acos",
    "atan", "atan2", "exp", "ln", "log", "pow",
];

/// Whether `name` is reserved (a unit symbol, constant or function).
pub fn is_reserved(name: &str) -> bool {
    Unit::from_symbol(name).is_some()
        || CONSTANTS.iter().any(|(c, _)| *c == name)
        || FUNCTIONS.contains(&name)
}

/// Whether `name` is a valid identifier: a letter or `_`, then letters, digits or `_`.
pub fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

// ---------------------------------------------------------------------------------------
// Lexer

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Sym(char),
}

#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    start: usize,
    end: usize,
}

fn lex(src: &str) -> Result<Vec<Token>, ExprError> {
    let mut out = Vec::new();
    let mut iter = src.char_indices().peekable();
    while let Some(&(start, c)) = iter.peek() {
        if c.is_whitespace() {
            iter.next();
        } else if c.is_ascii_digit() || c == '.' {
            let mut end = start;
            let mut seen_exp = false;
            while let Some(&(i, d)) = iter.peek() {
                let exp_sign = seen_exp
                    && (d == '+' || d == '-')
                    && matches!(src[..i].chars().last(), Some('e' | 'E'));
                if d.is_ascii_digit() || d == '.' || exp_sign {
                    end = i + d.len_utf8();
                    iter.next();
                } else if (d == 'e' || d == 'E') && !seen_exp {
                    // Only an exponent if a digit (or sign + digit) follows; `2e` could be
                    // `2 * e`, which we do not support implicitly, so require a digit.
                    let rest = &src[i + 1..];
                    let mut rc = rest.chars();
                    let next = rc.next();
                    let is_exp = matches!(next, Some(x) if x.is_ascii_digit())
                        || (matches!(next, Some('+' | '-'))
                            && matches!(rc.next(), Some(x) if x.is_ascii_digit()));
                    if !is_exp {
                        break;
                    }
                    seen_exp = true;
                    end = i + 1;
                    iter.next();
                } else {
                    break;
                }
            }
            let text = &src[start..end];
            let value = text.parse::<f64>().map_err(|_| ExprError::Syntax {
                position: start,
                message: format!("invalid number `{text}`"),
            })?;
            out.push(Token {
                tok: Tok::Num(value),
                start,
                end,
            });
        } else if c.is_alphabetic() || c == '_' || c == '°' {
            let mut end = start;
            if c == '°' {
                iter.next();
                end += c.len_utf8();
            } else {
                while let Some(&(i, d)) = iter.peek() {
                    if d.is_alphanumeric() || d == '_' {
                        end = i + d.len_utf8();
                        iter.next();
                    } else {
                        break;
                    }
                }
            }
            out.push(Token {
                tok: Tok::Ident(src[start..end].to_string()),
                start,
                end,
            });
        } else if "+-*/^(),".contains(c) {
            iter.next();
            out.push(Token {
                tok: Tok::Sym(c),
                start,
                end: start + 1,
            });
        } else {
            return Err(ExprError::Syntax {
                position: start,
                message: format!("unexpected character `{c}`"),
            });
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Parser

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    len: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos).map(|t| &t.tok)
    }

    fn position(&self) -> usize {
        self.tokens.get(self.pos).map_or(self.len, |t| t.start)
    }

    fn error<T>(&self, message: impl Into<String>) -> Result<T, ExprError> {
        Err(ExprError::Syntax {
            position: self.position(),
            message: message.into(),
        })
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(&Tok::Sym(c)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expr(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.term()?;
        loop {
            let op = if self.eat('+') {
                BinaryOp::Add
            } else if self.eat('-') {
                BinaryOp::Sub
            } else {
                return Ok(lhs);
            };
            let rhs = self.term()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
    }

    fn term(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.unary()?;
        loop {
            let op = if self.eat('*') {
                BinaryOp::Mul
            } else if self.eat('/') {
                BinaryOp::Div
            } else {
                return Ok(lhs);
            };
            let rhs = self.unary()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
    }

    fn unary(&mut self) -> Result<Expr, ExprError> {
        if self.eat('-') {
            Ok(Expr::Neg(Box::new(self.unary()?)))
        } else if self.eat('+') {
            self.unary()
        } else {
            self.power()
        }
    }

    fn power(&mut self) -> Result<Expr, ExprError> {
        let base = self.postfix()?;
        if self.eat('^') {
            let exp = self.unary()?;
            Ok(Expr::Binary(BinaryOp::Pow, Box::new(base), Box::new(exp)))
        } else {
            Ok(base)
        }
    }

    fn postfix(&mut self) -> Result<Expr, ExprError> {
        let primary = self.primary()?;
        if let Some(Tok::Ident(name)) = self.peek()
            && let Some(unit) = Unit::from_symbol(name)
        {
            self.pos += 1;
            return Ok(Expr::WithUnit(Box::new(primary), unit));
        }
        Ok(primary)
    }

    fn primary(&mut self) -> Result<Expr, ExprError> {
        match self.peek().cloned() {
            Some(Tok::Num(v)) => {
                self.pos += 1;
                Ok(Expr::Number(v))
            }
            Some(Tok::Ident(name)) => {
                self.pos += 1;
                if self.eat('(') {
                    let mut args = Vec::new();
                    if !self.eat(')') {
                        loop {
                            args.push(self.expr()?);
                            if self.eat(')') {
                                break;
                            }
                            if !self.eat(',') {
                                return self.error("expected `,` or `)`");
                            }
                        }
                    }
                    Ok(Expr::Call(name, args))
                } else {
                    Ok(Expr::Ident(name))
                }
            }
            Some(Tok::Sym('(')) => {
                self.pos += 1;
                let inner = self.expr()?;
                if !self.eat(')') {
                    return self.error("expected `)`");
                }
                Ok(inner)
            }
            Some(Tok::Sym(c)) => self.error(format!("unexpected `{c}`")),
            None => self.error("unexpected end of expression"),
        }
    }
}

impl Expr {
    /// Parse expression text.
    pub fn parse(src: &str) -> Result<Expr, ExprError> {
        let tokens = lex(src)?;
        let mut parser = Parser {
            tokens,
            pos: 0,
            len: src.len(),
        };
        if parser.peek().is_none() {
            return parser.error("empty expression");
        }
        let expr = parser.expr()?;
        if parser.peek().is_some() {
            return parser.error("unexpected input after expression");
        }
        Ok(expr)
    }

    /// Names of parameters referenced by this expression (constants excluded).
    pub fn identifiers(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        self.collect_identifiers(&mut out);
        out
    }

    fn collect_identifiers(&self, out: &mut BTreeSet<String>) {
        match self {
            Expr::Number(_) => {}
            Expr::Ident(name) => {
                if !CONSTANTS.iter().any(|(c, _)| c == name) {
                    out.insert(name.clone());
                }
            }
            Expr::WithUnit(e, _) | Expr::Neg(e) => e.collect_identifiers(out),
            Expr::Binary(_, a, b) => {
                a.collect_identifiers(out);
                b.collect_identifiers(out);
            }
            Expr::Call(_, args) => args.iter().for_each(|a| a.collect_identifiers(out)),
        }
    }

    /// Evaluate the expression.
    pub fn eval(&self, scope: &dyn Scope, settings: &EvalSettings) -> Result<Value, ExprError> {
        let v = self.eval_inner(scope, settings)?;
        if v.value.is_finite() {
            Ok(v)
        } else {
            Err(ExprError::NotFinite)
        }
    }

    /// Evaluate and convert to `dim` in internal units, applying the default unit to bare
    /// numbers.
    pub fn eval_as(
        &self,
        dim: Dimension,
        scope: &dyn Scope,
        settings: &EvalSettings,
    ) -> Result<f64, ExprError> {
        let v = self.eval(scope, settings)?;
        settings.coerce(v, dim)
    }

    fn eval_inner(&self, scope: &dyn Scope, s: &EvalSettings) -> Result<Value, ExprError> {
        Ok(match self {
            Expr::Number(v) => Value::bare(*v),
            Expr::Ident(name) => match scope.lookup(name) {
                Some(result) => result?,
                None => match CONSTANTS.iter().find(|(c, _)| c == name) {
                    Some((_, v)) => Value::new(*v, Dimension::SCALAR),
                    None => return Err(ExprError::UnknownIdentifier(name.clone())),
                },
            },
            Expr::WithUnit(inner, unit) => {
                let v = inner.eval_inner(scope, s)?;
                if !v.dim.is_scalar() {
                    return Err(ExprError::DimensionMismatch {
                        expected: Dimension::SCALAR,
                        found: v.dim,
                    });
                }
                Value::new(unit.to_internal(v.value), unit.dimension())
            }
            Expr::Neg(inner) => {
                let v = inner.eval_inner(scope, s)?;
                Value {
                    value: -v.value,
                    ..v
                }
            }
            Expr::Binary(op, a, b) => {
                let a = a.eval_inner(scope, s)?;
                let b = b.eval_inner(scope, s)?;
                binary(*op, a, b, s)?
            }
            Expr::Call(name, args) => {
                let values = args
                    .iter()
                    .map(|a| a.eval_inner(scope, s))
                    .collect::<Result<Vec<_>, _>>()?;
                call(name, &values, s)?
            }
        })
    }
}

/// Bring two values to a common dimension for `+`, `-`, `min`, `max`, `atan2`.
fn unify(a: Value, b: Value, s: &EvalSettings) -> Result<(Value, Value), ExprError> {
    if a.dim == b.dim {
        return Ok((a, b));
    }
    if let Some(a2) = s.adopt(a, b.dim) {
        return Ok((a2, b));
    }
    if let Some(b2) = s.adopt(b, a.dim) {
        return Ok((a, b2));
    }
    Err(ExprError::DimensionMismatch {
        expected: a.dim,
        found: b.dim,
    })
}

fn binary(op: BinaryOp, a: Value, b: Value, s: &EvalSettings) -> Result<Value, ExprError> {
    let bare = a.bare && b.bare;
    Ok(match op {
        BinaryOp::Add | BinaryOp::Sub => {
            let (a, b) = unify(a, b, s)?;
            let value = if op == BinaryOp::Add {
                a.value + b.value
            } else {
                a.value - b.value
            };
            Value {
                value,
                dim: a.dim,
                bare,
            }
        }
        BinaryOp::Mul => Value {
            value: a.value * b.value,
            dim: a.dim.times(b.dim),
            bare,
        },
        BinaryOp::Div => Value {
            value: a.value / b.value,
            dim: a.dim.per(b.dim),
            bare,
        },
        BinaryOp::Pow => {
            if !b.dim.is_scalar() {
                return Err(ExprError::DimensionMismatch {
                    expected: Dimension::SCALAR,
                    found: b.dim,
                });
            }
            let dim = if a.dim.is_scalar() {
                Dimension::SCALAR
            } else if b.value.fract() == 0.0 && b.value.abs() <= 8.0 {
                a.dim.pow(b.value as i8)
            } else {
                return Err(ExprError::DimensionMismatch {
                    expected: Dimension::SCALAR,
                    found: a.dim,
                });
            };
            Value {
                value: a.value.powf(b.value),
                dim,
                bare,
            }
        }
    })
}

fn call(name: &str, args: &[Value], s: &EvalSettings) -> Result<Value, ExprError> {
    let arity = |expected: usize| {
        if args.len() == expected {
            Ok(())
        } else {
            Err(ExprError::Arity {
                name: name.to_string(),
                expected,
                found: args.len(),
            })
        }
    };
    let scalar = |v: Value| -> Result<f64, ExprError> { s.coerce(v, Dimension::SCALAR) };
    let angle_of = |v: Value| -> Result<f64, ExprError> { s.coerce(v, Dimension::ANGLE) };
    let angle = |r: f64| Value::new(r, Dimension::ANGLE);
    let num = |r: f64| Value::new(r, Dimension::SCALAR);
    Ok(match name {
        "sqrt" => {
            arity(1)?;
            let v = args[0];
            if v.dim.length % 2 != 0 || v.dim.angle % 2 != 0 {
                return Err(ExprError::DimensionMismatch {
                    expected: Dimension::AREA,
                    found: v.dim,
                });
            }
            Value {
                value: v.value.sqrt(),
                dim: Dimension {
                    length: v.dim.length / 2,
                    angle: v.dim.angle / 2,
                },
                bare: v.bare,
            }
        }
        "abs" => {
            arity(1)?;
            Value {
                value: args[0].value.abs(),
                ..args[0]
            }
        }
        "floor" | "ceil" | "round" => {
            arity(1)?;
            let f = match name {
                "floor" => f64::floor,
                "ceil" => f64::ceil,
                _ => f64::round,
            };
            Value {
                value: f(args[0].value),
                ..args[0]
            }
        }
        "min" | "max" => {
            if args.is_empty() {
                return Err(ExprError::Arity {
                    name: name.to_string(),
                    expected: 1,
                    found: 0,
                });
            }
            let mut best = args[0];
            for &next in &args[1..] {
                let (a, b) = unify(best, next, s)?;
                if a.value.is_nan() || b.value.is_nan() {
                    // Propagate so the final finiteness check reports it.
                    best = Value {
                        value: f64::NAN,
                        ..a
                    };
                    continue;
                }
                let pick_b = if name == "min" {
                    b.value < a.value
                } else {
                    b.value > a.value
                };
                best = if pick_b { b } else { a };
            }
            best
        }
        "sin" | "cos" | "tan" => {
            arity(1)?;
            let a = angle_of(args[0])?;
            num(match name {
                "sin" => a.sin(),
                "cos" => a.cos(),
                _ => a.tan(),
            })
        }
        "asin" | "acos" | "atan" => {
            arity(1)?;
            let x = scalar(args[0])?;
            angle(match name {
                "asin" => x.asin(),
                "acos" => x.acos(),
                _ => x.atan(),
            })
        }
        "atan2" => {
            arity(2)?;
            let (y, x) = unify(args[0], args[1], s)?;
            angle(y.value.atan2(x.value))
        }
        "exp" => {
            arity(1)?;
            num(scalar(args[0])?.exp())
        }
        "ln" => {
            arity(1)?;
            num(scalar(args[0])?.ln())
        }
        "log" => {
            arity(1)?;
            num(scalar(args[0])?.log10())
        }
        "pow" => {
            arity(2)?;
            binary(BinaryOp::Pow, args[0], args[1], s)?
        }
        _ => return Err(ExprError::UnknownFunction(name.to_string())),
    })
}

/// Rewrite every reference to parameter `old` in `src` as `new`, keeping the rest of the
/// text (spacing, units, formatting) intact. Function names and unit suffixes are left
/// alone. Returns `None` if `src` does not lex.
pub fn rename_identifier(src: &str, old: &str, new: &str) -> Option<String> {
    let tokens = lex(src).ok()?;
    let mut out = String::with_capacity(src.len());
    let mut last = 0;
    for (i, t) in tokens.iter().enumerate() {
        if let Tok::Ident(name) = &t.tok {
            let is_call = matches!(
                tokens.get(i + 1),
                Some(Token {
                    tok: Tok::Sym('('),
                    ..
                })
            );
            if name == old && !is_call {
                out.push_str(&src[last..t.start]);
                out.push_str(new);
                last = t.end;
            }
        }
    }
    out.push_str(&src[last..]);
    Some(out)
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Expr::Number(v) => write!(f, "{v}"),
            Expr::Ident(name) => f.write_str(name),
            Expr::WithUnit(e, unit) => match **e {
                Expr::Number(v) => write!(f, "{v} {unit}"),
                _ => write!(f, "({e}) {unit}"),
            },
            Expr::Neg(e) => write!(f, "-({e})"),
            Expr::Binary(op, a, b) => {
                let sym = match op {
                    BinaryOp::Add => "+",
                    BinaryOp::Sub => "-",
                    BinaryOp::Mul => "*",
                    BinaryOp::Div => "/",
                    BinaryOp::Pow => "^",
                };
                write!(f, "({a} {sym} {b})")
            }
            Expr::Call(name, args) => {
                write!(f, "{name}(")?;
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{a}")?;
                }
                f.write_str(")")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::f64::consts::PI;

    use super::*;

    struct Map(HashMap<&'static str, Value>);

    impl Scope for Map {
        fn lookup(&self, name: &str) -> Option<Result<Value, ExprError>> {
            self.0.get(name).copied().map(Ok)
        }
    }

    fn scope() -> Map {
        Map(HashMap::from([
            ("width", Value::new(20.0, Dimension::LENGTH)),
            ("count", Value::new(4.0, Dimension::SCALAR)),
            ("tilt", Value::new(PI / 6.0, Dimension::ANGLE)),
        ]))
    }

    fn len(src: &str) -> f64 {
        Expr::parse(src)
            .unwrap()
            .eval_as(Dimension::LENGTH, &scope(), &EvalSettings::default())
            .unwrap()
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn literals_and_units() {
        close(len("10"), 10.0);
        close(len("10 mm"), 10.0);
        close(len("10mm"), 10.0);
        close(len("2 in"), 50.8);
        close(len("1.5 cm"), 15.0);
        close(len("0.1 m"), 100.0);
        close(len("1e2 mm"), 100.0);
        close(len("2.5e-1 m"), 250.0);
        let in_inches = EvalSettings {
            length_unit: Unit::Inch,
            ..Default::default()
        };
        let v = Expr::parse("2")
            .unwrap()
            .eval_as(Dimension::LENGTH, &EmptyScope, &in_inches)
            .unwrap();
        close(v, 50.8);
    }

    #[test]
    fn arithmetic_precedence_and_references() {
        close(len("width * 2 + 5 mm"), 45.0);
        close(len("(width + 10) / 2"), 15.0);
        close(len("width + 2"), 22.0); // bare 2 adopts mm
        close(len("-width + 30"), 10.0);
        close(len("width / count"), 5.0);
        close(len("2 ^ 3 * 1 mm"), 8.0);
        close(len("sqrt(width * width)"), 20.0);
        close(len("max(width, 1 in, 3)"), 25.4);
        close(len("(1 + 1) in"), 50.8);
        close(len("width * sin(30)"), 10.0);
        close(len("width * cos(tilt * 2)"), 10.0);
    }

    #[test]
    fn angles() {
        let s = EvalSettings::default();
        let angle = |src: &str| {
            Expr::parse(src)
                .unwrap()
                .eval_as(Dimension::ANGLE, &scope(), &s)
                .unwrap()
        };
        close(angle("90"), PI / 2.0);
        close(angle("90 deg"), PI / 2.0);
        close(angle("1 rad"), 1.0);
        close(angle("tilt + 60"), PI / 2.0);
        close(angle("atan2(1 mm, 1 mm)"), PI / 4.0);
        close(angle("asin(0.5)"), PI / 6.0);
        close(angle("pi rad"), PI);
    }

    #[test]
    fn dimension_errors() {
        let s = EvalSettings::default();
        let err = |src: &str, dim: Dimension| {
            Expr::parse(src)
                .unwrap()
                .eval_as(dim, &scope(), &s)
                .unwrap_err()
        };
        assert!(matches!(
            err("width + tilt", Dimension::LENGTH),
            ExprError::DimensionMismatch { .. }
        ));
        assert!(matches!(
            err("width * width", Dimension::LENGTH),
            ExprError::DimensionMismatch { .. }
        ));
        assert!(matches!(
            err("max(1 mm, sqrt(-1) mm)", Dimension::LENGTH),
            ExprError::NotFinite
        ));
        assert!(matches!(
            err("width / 0", Dimension::LENGTH),
            ExprError::NotFinite
        ));
        assert_eq!(
            err("height", Dimension::LENGTH),
            ExprError::UnknownIdentifier("height".into())
        );
        assert!(matches!(
            err("frob(1)", Dimension::LENGTH),
            ExprError::UnknownFunction(_)
        ));
        assert!(matches!(
            err("sin(width)", Dimension::SCALAR),
            ExprError::DimensionMismatch { .. }
        ));
    }

    #[test]
    fn syntax_errors_report_position() {
        for src in ["", "1 +", "(1", "1 2", "3 $", "f(1,", "*2"] {
            assert!(
                matches!(Expr::parse(src), Err(ExprError::Syntax { .. })),
                "{src:?} should fail"
            );
        }
        match Expr::parse("1 + )") {
            Err(ExprError::Syntax { position, .. }) => assert_eq!(position, 4),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn identifiers_and_rename() {
        let e = Expr::parse("width * 2 + max(height, pi) + 1 mm").unwrap();
        let ids: Vec<_> = e.identifiers().into_iter().collect();
        assert_eq!(ids, ["height", "width"]);
        assert_eq!(
            rename_identifier("width*2 + widths + max(width, 1 mm)", "width", "w").unwrap(),
            "w*2 + widths + max(w, 1 mm)"
        );
    }

    #[test]
    fn reserved_names() {
        assert!(is_reserved("mm"));
        assert!(is_reserved("sin"));
        assert!(is_reserved("pi"));
        assert!(!is_reserved("width"));
        assert!(is_identifier("_a1"));
        assert!(!is_identifier("1a"));
        assert!(!is_identifier("a-b"));
    }
}
