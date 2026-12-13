//! ISO 10303-21 ("Part 21") clear-text encoding: a streaming parser into untyped entity
//! records, and a streaming writer.
//!
//! This layer knows the syntax only: instance ids, entity names, and parameter values.
//! What the entities mean is up to [`crate::read`] and [`crate::write`].
//!
//! The parser accepts the forms real files use: comments anywhere between tokens, complex
//! (multi-leaf) instances `#1=(A() B());`, typed parameters `LENGTH_MEASURE(1.)`, the
//! `\X2\…\X0\`, `\X\hh` and `\S\` string escapes, reals without digits after the point
//! (`1.`, `1.E-5`), and forward references.

use std::collections::HashMap;
use std::io::{BufRead, Write};

use crate::StepError;

/// One parameter value of an entity record.
#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    /// `$`: no value.
    Unset,
    /// `*`: value derived from a supertype (in complex instances and redeclared attributes).
    Derived,
    /// `#123`.
    Ref(u64),
    /// An integer.
    Int(i64),
    /// A real.
    Real(f64),
    /// A string (escapes decoded).
    Str(String),
    /// An enumeration value or logical, without the dots (`T`, `F`, `U`, `MILLI`).
    Enum(String),
    /// A binary value, as written (hex digits with the leading count digit).
    Binary(String),
    /// A list or set `( … )`.
    List(Vec<Param>),
    /// A typed value `NAME(value)`, e.g. `LENGTH_MEASURE(25.4)`.
    Typed(String, Box<Param>),
}

impl Param {
    /// The referenced instance id, if this is a reference.
    pub fn as_ref_id(&self) -> Option<u64> {
        match self {
            Param::Ref(r) => Some(*r),
            _ => None,
        }
    }

    /// The value as a real; integers convert, typed values unwrap.
    pub fn as_real(&self) -> Option<f64> {
        match self {
            Param::Real(r) => Some(*r),
            Param::Int(i) => Some(*i as f64),
            Param::Typed(_, v) => v.as_real(),
            _ => None,
        }
    }

    /// The value as an integer.
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Param::Int(i) => Some(*i),
            Param::Real(r) if r.fract() == 0.0 => Some(*r as i64),
            Param::Typed(_, v) => v.as_int(),
            _ => None,
        }
    }

    /// The value as a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Param::Str(s) => Some(s),
            Param::Typed(_, v) => v.as_str(),
            _ => None,
        }
    }

    /// The enumeration value (without dots).
    pub fn as_enum(&self) -> Option<&str> {
        match self {
            Param::Enum(s) => Some(s),
            _ => None,
        }
    }

    /// A logical/boolean: `.T.` is true, `.F.` false, anything else `None`.
    pub fn as_bool(&self) -> Option<bool> {
        match self.as_enum()? {
            "T" | "TRUE" => Some(true),
            "F" | "FALSE" => Some(false),
            _ => None,
        }
    }

    /// The elements of a list.
    pub fn as_list(&self) -> Option<&[Param]> {
        match self {
            Param::List(l) => Some(l),
            _ => None,
        }
    }
}

/// One `NAME(params)` record. A simple instance has one; a complex instance has one per
/// leaf type, in the order written.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// Upper-case entity type name.
    pub name: String,
    /// Parameters.
    pub params: Vec<Param>,
}

/// An entity instance: simple or complex.
#[derive(Debug, Clone, PartialEq)]
pub enum Instance {
    /// `#1=NAME(…);`
    Simple(Record),
    /// `#1=(A(…) B(…));`
    Complex(Vec<Record>),
}

impl Instance {
    /// The record with this type name: the instance itself if simple and named so, or the
    /// matching leaf of a complex instance.
    pub fn record(&self, name: &str) -> Option<&Record> {
        match self {
            Instance::Simple(r) => (r.name == name).then_some(r),
            Instance::Complex(rs) => rs.iter().find(|r| r.name == name),
        }
    }

    /// Whether the instance is (or contains a leaf) of this type.
    pub fn is(&self, name: &str) -> bool {
        self.record(name).is_some()
    }

    /// The type name of a simple instance, or `None` for a complex one.
    pub fn simple_name(&self) -> Option<&str> {
        match self {
            Instance::Simple(r) => Some(&r.name),
            Instance::Complex(_) => None,
        }
    }

    /// A short description for messages: the simple name, or the leaf names joined.
    pub fn type_label(&self) -> String {
        match self {
            Instance::Simple(r) => r.name.clone(),
            Instance::Complex(rs) => rs
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>()
                .join("+"),
        }
    }
}

/// The parsed file: header records and the data section's instances.
#[derive(Debug, Clone, Default)]
pub struct Exchange {
    /// Header records (`FILE_DESCRIPTION`, `FILE_NAME`, `FILE_SCHEMA`, …).
    pub header: Vec<Record>,
    /// Instances by id.
    pub instances: HashMap<u64, Instance>,
    /// Instance ids in file order.
    pub order: Vec<u64>,
}

impl Exchange {
    /// The instance with this id.
    pub fn get(&self, id: u64) -> Option<&Instance> {
        self.instances.get(&id)
    }

    /// The schema names declared in `FILE_SCHEMA`, upper-case.
    pub fn schemas(&self) -> Vec<String> {
        self.header
            .iter()
            .filter(|r| r.name == "FILE_SCHEMA")
            .filter_map(|r| r.params.first()?.as_list().map(<[Param]>::to_vec))
            .flatten()
            .filter_map(|p| p.as_str().map(|s| s.trim().to_ascii_uppercase()))
            .collect()
    }

    /// The `FILE_NAME` name attribute, if present.
    pub fn file_name(&self) -> Option<&str> {
        self.header
            .iter()
            .find(|r| r.name == "FILE_NAME")?
            .params
            .first()?
            .as_str()
    }

    /// Ids of every simple instance with this type name, in file order.
    pub fn ids_of<'a>(&'a self, name: &'a str) -> impl Iterator<Item = u64> + 'a {
        self.order.iter().copied().filter(move |id| {
            self.instances
                .get(id)
                .and_then(Instance::simple_name)
                .is_some_and(|n| n == name)
        })
    }
}

// ----- lexer ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Token {
    /// `#123` as an instance id or reference.
    Hash(u64),
    /// A keyword (entity or type name), upper-cased; also `ISO-10303-21`,
    /// `END-ISO-10303-21`, `HEADER`, `DATA`, `ENDSEC`.
    Keyword(String),
    Int(i64),
    Real(f64),
    Str(String),
    Enum(String),
    Binary(String),
    Dollar,
    Star,
    LParen,
    RParen,
    Comma,
    Equals,
    Semicolon,
    Eof,
}

/// A byte reader over a `BufRead` with one byte of lookahead and line counting.
struct Lexer<'a> {
    src: &'a mut dyn BufRead,
    buf: Vec<u8>,
    pos: usize,
    line: usize,
    /// Line on which the last token returned by `next` started.
    tok_line: usize,
    eof: bool,
}

const CHUNK: usize = 1 << 16;

impl<'a> Lexer<'a> {
    fn new(src: &'a mut dyn BufRead) -> Self {
        Self {
            src,
            buf: Vec::with_capacity(CHUNK),
            pos: 0,
            line: 1,
            tok_line: 1,
            eof: false,
        }
    }

    fn err(&self, msg: impl std::fmt::Display) -> StepError {
        StepError::Syntax(format!("line {}: {msg}", self.line))
    }

    fn fill(&mut self) -> Result<(), StepError> {
        if self.pos < self.buf.len() || self.eof {
            return Ok(());
        }
        self.buf.clear();
        self.pos = 0;
        let chunk = self.src.fill_buf()?;
        if chunk.is_empty() {
            self.eof = true;
            return Ok(());
        }
        let n = chunk.len().min(CHUNK);
        self.buf.extend_from_slice(&chunk[..n]);
        self.src.consume(n);
        Ok(())
    }

    fn peek(&mut self) -> Result<Option<u8>, StepError> {
        self.fill()?;
        Ok(self.buf.get(self.pos).copied())
    }

    fn bump(&mut self) -> Result<Option<u8>, StepError> {
        let b = self.peek()?;
        if let Some(c) = b {
            self.pos += 1;
            if c == b'\n' {
                self.line += 1;
            }
        }
        Ok(b)
    }

    /// Skip whitespace and `/* … */` comments.
    fn skip_space(&mut self) -> Result<(), StepError> {
        loop {
            match self.peek()? {
                Some(c) if c.is_ascii_whitespace() => {
                    self.bump()?;
                }
                Some(b'/') => {
                    self.bump()?;
                    if self.peek()? != Some(b'*') {
                        return Err(self.err("stray '/'"));
                    }
                    self.bump()?;
                    let mut prev = 0u8;
                    loop {
                        match self.bump()? {
                            Some(b'/') if prev == b'*' => break,
                            Some(c) => prev = c,
                            None => return Err(self.err("unterminated comment")),
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn next(&mut self) -> Result<Token, StepError> {
        self.skip_space()?;
        self.tok_line = self.line;
        let Some(c) = self.bump()? else {
            return Ok(Token::Eof);
        };
        Ok(match c {
            b'(' => Token::LParen,
            b')' => Token::RParen,
            b',' => Token::Comma,
            b'=' => Token::Equals,
            b';' => Token::Semicolon,
            b'$' => Token::Dollar,
            b'*' => Token::Star,
            b'#' => {
                let mut n: u64 = 0;
                let mut any = false;
                while let Some(d) = self.peek()?.filter(u8::is_ascii_digit) {
                    self.bump()?;
                    n = n
                        .checked_mul(10)
                        .and_then(|n| n.checked_add(u64::from(d - b'0')))
                        .ok_or_else(|| self.err("instance id too large"))?;
                    any = true;
                }
                if !any {
                    return Err(self.err("'#' without a number"));
                }
                Token::Hash(n)
            }
            b'\'' => Token::Str(self.string()?),
            b'"' => {
                let mut s = String::new();
                loop {
                    match self.bump()? {
                        Some(b'"') => break,
                        Some(c) if c.is_ascii_hexdigit() => s.push(c as char),
                        Some(c) if c.is_ascii_whitespace() => {}
                        _ => return Err(self.err("bad binary value")),
                    }
                }
                Token::Binary(s)
            }
            b'.' => {
                // Enumeration `.NAME.` (a real never starts with '.').
                let mut s = String::new();
                loop {
                    match self.bump()? {
                        Some(b'.') => break,
                        Some(c) if c.is_ascii_alphanumeric() || c == b'_' => {
                            s.push(c.to_ascii_uppercase() as char)
                        }
                        _ => return Err(self.err("bad enumeration value")),
                    }
                }
                Token::Enum(s)
            }
            b'+' | b'-' | b'0'..=b'9' => self.number(c)?,
            c if c.is_ascii_alphabetic() || c == b'_' || c == b'!' => {
                let mut s = String::new();
                s.push(c.to_ascii_uppercase() as char);
                while let Some(d) = self
                    .peek()?
                    .filter(|d| d.is_ascii_alphanumeric() || *d == b'_' || *d == b'-')
                {
                    self.bump()?;
                    s.push(d.to_ascii_uppercase() as char);
                }
                Token::Keyword(s)
            }
            c => return Err(self.err(format!("unexpected character {:?}", c as char))),
        })
    }

    fn number(&mut self, first: u8) -> Result<Token, StepError> {
        let mut s = String::new();
        s.push(first as char);
        let mut real = false;
        while let Some(c) = self.peek()? {
            match c {
                b'0'..=b'9' => {}
                b'.' => real = true,
                b'E' | b'e' => {
                    real = true;
                    s.push('E');
                    self.bump()?;
                    if let Some(sign @ (b'+' | b'-')) = self.peek()? {
                        s.push(sign as char);
                        self.bump()?;
                    }
                    continue;
                }
                _ => break,
            }
            s.push(c as char);
            self.bump()?;
        }
        if real {
            // Rust does not parse "1." followed by 'E' ("1.E-5") nor "1.": insert a zero.
            let fixed = s.replacen(".E", ".0E", 1);
            let fixed = if fixed.ends_with('.') {
                format!("{fixed}0")
            } else {
                fixed
            };
            fixed
                .parse::<f64>()
                .map(Token::Real)
                .map_err(|_| self.err(format!("bad real {s:?}")))
        } else if s == "+" || s == "-" {
            Err(self.err("sign without a number"))
        } else {
            s.parse::<i64>()
                .map(Token::Int)
                .or_else(|_| s.parse::<f64>().map(Token::Real))
                .map_err(|_| self.err(format!("bad integer {s:?}")))
        }
    }

    /// A string after its opening quote, with `''` and the Part 21 escapes decoded.
    fn string(&mut self) -> Result<String, StepError> {
        let mut raw: Vec<u8> = Vec::new();
        loop {
            match self.bump()? {
                Some(b'\'') => {
                    if self.peek()? == Some(b'\'') {
                        self.bump()?;
                        raw.push(b'\'');
                    } else {
                        break;
                    }
                }
                // Line breaks inside strings are not part of the value.
                Some(b'\n' | b'\r') => {}
                Some(c) => raw.push(c),
                None => return Err(self.err("unterminated string")),
            }
        }
        Ok(decode_string(&raw))
    }
}

fn hex_val(c: u8) -> Option<u32> {
    (c as char).to_digit(16)
}

/// Decode Part 21 string escapes: `\\`, `\X\hh` (ISO 8859-1), `\X2\hhhh…\X0\` (UCS-2),
/// `\X4\hhhhhhhh…\X0\` (UCS-4) and `\S\c` (upper half of the code page). Directives the
/// decoder does not understand (`\P…\`) are dropped. Bytes that are not ASCII are taken
/// as UTF-8 (many writers emit UTF-8 directly).
fn decode_string(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    let mut plain: Vec<u8> = Vec::new();
    let flush = |plain: &mut Vec<u8>, out: &mut String| {
        if !plain.is_empty() {
            out.push_str(&String::from_utf8_lossy(plain));
            plain.clear();
        }
    };
    while i < raw.len() {
        let rest = &raw[i..];
        if rest.starts_with(b"\\\\") {
            plain.push(b'\\');
            i += 2;
        } else if rest.starts_with(b"\\X\\") && rest.len() >= 5 {
            flush(&mut plain, &mut out);
            if let (Some(a), Some(b)) = (hex_val(rest[3]), hex_val(rest[4])) {
                out.push(char::from_u32(a * 16 + b).unwrap_or('\u{fffd}'));
            }
            i += 5;
        } else if rest.starts_with(b"\\X2\\") || rest.starts_with(b"\\X4\\") {
            flush(&mut plain, &mut out);
            let width = if rest[2] == b'2' { 4 } else { 8 };
            let mut j = 4;
            let mut units: Vec<u16> = Vec::new();
            while j + width <= rest.len() && !rest[j..].starts_with(b"\\X0\\") {
                let mut v = 0u32;
                for &c in &rest[j..j + width] {
                    v = v * 16 + hex_val(c).unwrap_or(0);
                }
                if width == 4 {
                    // \X2\ is UTF-16 in practice: keep code units so surrogate pairs join.
                    units.push(v as u16);
                } else {
                    out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                }
                j += width;
            }
            out.extend(char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')));
            i += (j + 4).min(rest.len());
        } else if rest.starts_with(b"\\S\\") && rest.len() >= 4 {
            flush(&mut plain, &mut out);
            out.push(char::from_u32(u32::from(rest[3]) + 128).unwrap_or('\u{fffd}'));
            i += 4;
        } else if rest.starts_with(b"\\P") && rest.len() >= 4 && rest[3] == b'\\' {
            i += 4;
        } else {
            plain.push(raw[i]);
            i += 1;
        }
    }
    flush(&mut plain, &mut out);
    out
}

/// Encode a string for Part 21: quotes doubled, backslashes doubled, characters outside
/// printable ASCII as `\X2\…\X0\`.
pub fn encode_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    let mut wide: Vec<u16> = Vec::new();
    let flush = |wide: &mut Vec<u16>, out: &mut String| {
        if !wide.is_empty() {
            out.push_str("\\X2\\");
            for u in wide.iter() {
                out.push_str(&format!("{u:04X}"));
            }
            out.push_str("\\X0\\");
            wide.clear();
        }
    };
    for c in s.chars() {
        if (' '..='~').contains(&c) {
            flush(&mut wide, &mut out);
            match c {
                '\'' => out.push_str("''"),
                '\\' => out.push_str("\\\\"),
                c => out.push(c),
            }
        } else {
            let mut buf = [0u16; 2];
            wide.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    flush(&mut wide, &mut out);
    out.push('\'');
    out
}

// ----- parser --------------------------------------------------------------------------

struct Parser<'a> {
    lex: Lexer<'a>,
    tok: Token,
    /// Line of `tok`.
    line: usize,
    /// Line of the token before `tok`.
    prev_line: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a mut dyn BufRead) -> Result<Self, StepError> {
        let mut lex = Lexer::new(src);
        let tok = lex.next()?;
        let line = lex.tok_line;
        Ok(Self {
            lex,
            tok,
            line,
            prev_line: line,
        })
    }

    fn err(&self, msg: impl std::fmt::Display) -> StepError {
        StepError::Syntax(format!("line {}: {msg}", self.line))
    }

    /// Return the current token and move to the next. Errors about the returned token
    /// should use `prev_err`.
    fn advance(&mut self) -> Result<Token, StepError> {
        let next = self.lex.next()?;
        self.prev_line = self.line;
        self.line = self.lex.tok_line;
        Ok(std::mem::replace(&mut self.tok, next))
    }

    fn prev_err(&self, msg: impl std::fmt::Display) -> StepError {
        StepError::Syntax(format!("line {}: {msg}", self.prev_line))
    }

    fn expect(&mut self, t: &Token) -> Result<(), StepError> {
        if &self.tok == t {
            self.advance()?;
            Ok(())
        } else {
            Err(self.err(format!("expected {t:?}, found {:?}", self.tok)))
        }
    }

    fn keyword(&mut self) -> Result<String, StepError> {
        match self.advance()? {
            Token::Keyword(k) => Ok(k),
            t => Err(self.prev_err(format!("expected a keyword, found {t:?}"))),
        }
    }

    /// `( p, p, … )` after the opening parenthesis has been seen as the current token.
    fn param_list(&mut self) -> Result<Vec<Param>, StepError> {
        self.expect(&Token::LParen)?;
        let mut out = Vec::new();
        if self.tok == Token::RParen {
            self.advance()?;
            return Ok(out);
        }
        loop {
            out.push(self.param()?);
            match self.advance()? {
                Token::Comma => continue,
                Token::RParen => return Ok(out),
                t => return Err(self.prev_err(format!("expected ',' or ')', found {t:?}"))),
            }
        }
    }

    fn param(&mut self) -> Result<Param, StepError> {
        Ok(match &self.tok {
            Token::LParen => Param::List(self.param_list()?),
            Token::Keyword(_) => {
                let name = self.keyword()?;
                let mut inner = self.param_list()?;
                let v = if inner.len() == 1 {
                    inner.pop().unwrap_or(Param::Unset)
                } else {
                    Param::List(inner)
                };
                Param::Typed(name, Box::new(v))
            }
            _ => match self.advance()? {
                Token::Hash(n) => Param::Ref(n),
                Token::Int(i) => Param::Int(i),
                Token::Real(r) => Param::Real(r),
                Token::Str(s) => Param::Str(s),
                Token::Enum(e) => Param::Enum(e),
                Token::Binary(b) => Param::Binary(b),
                Token::Dollar => Param::Unset,
                Token::Star => Param::Derived,
                t => return Err(self.prev_err(format!("unexpected {t:?} in parameters"))),
            },
        })
    }

    fn record(&mut self) -> Result<Record, StepError> {
        let name = self.keyword()?;
        let params = self.param_list()?;
        Ok(Record { name, params })
    }

    fn instance(&mut self) -> Result<Instance, StepError> {
        if self.tok == Token::LParen {
            self.advance()?;
            let mut leaves = Vec::new();
            while self.tok != Token::RParen {
                leaves.push(self.record()?);
            }
            self.advance()?;
            Ok(Instance::Complex(leaves))
        } else {
            Ok(Instance::Simple(self.record()?))
        }
    }
}

/// Parse a whole Part 21 file. Only syntax is checked; unknown entity types are kept.
pub fn parse(src: &mut dyn BufRead) -> Result<Exchange, StepError> {
    let mut p = Parser::new(src)?;
    match p.advance()? {
        Token::Keyword(k) if k == "ISO-10303-21" => {}
        _ => {
            return Err(StepError::Syntax(
                "not a STEP file (missing ISO-10303-21;)".into(),
            ));
        }
    }
    p.expect(&Token::Semicolon)?;
    let mut ex = Exchange::default();
    loop {
        match p.advance()? {
            Token::Keyword(k) if k == "HEADER" => {
                p.expect(&Token::Semicolon)?;
                while !matches!(&p.tok, Token::Keyword(k) if k == "ENDSEC") {
                    let r = p.record()?;
                    p.expect(&Token::Semicolon)?;
                    ex.header.push(r);
                }
                p.advance()?;
                p.expect(&Token::Semicolon)?;
            }
            Token::Keyword(k) if k == "DATA" => {
                // `DATA;` or `DATA('name', (schemas));` (Part 21 edition 3).
                if p.tok == Token::LParen {
                    p.param_list()?;
                }
                p.expect(&Token::Semicolon)?;
                loop {
                    match p.advance()? {
                        Token::Hash(id) => {
                            p.expect(&Token::Equals)?;
                            let inst = p.instance()?;
                            p.expect(&Token::Semicolon)?;
                            if ex.instances.insert(id, inst).is_some() {
                                return Err(p.prev_err(format!("instance #{id} defined twice")));
                            }
                            ex.order.push(id);
                        }
                        Token::Keyword(k) if k == "ENDSEC" => {
                            p.expect(&Token::Semicolon)?;
                            break;
                        }
                        Token::Eof => return Err(p.prev_err("unexpected end of file in DATA")),
                        t => return Err(p.prev_err(format!("expected an instance, found {t:?}"))),
                    }
                }
            }
            Token::Keyword(k) if k == "ANCHOR" || k == "REFERENCE" || k == "SIGNATURE" => {
                // Edition 3 sections we do not use: skip to ENDSEC.
                while !matches!(&p.tok, Token::Keyword(k) if k == "ENDSEC") {
                    if p.advance()? == Token::Eof {
                        return Err(p.err("unexpected end of file"));
                    }
                }
                p.advance()?;
                p.expect(&Token::Semicolon)?;
            }
            Token::Keyword(k) if k == "END-ISO-10303-21" => break,
            // Tolerate files truncated after the last ENDSEC.
            Token::Eof => break,
            t => return Err(p.prev_err(format!("unexpected {t:?} at top level"))),
        }
    }
    Ok(ex)
}

// ----- writer --------------------------------------------------------------------------

/// Format a real the way Part 21 requires (always with a decimal point), with enough
/// digits to round-trip exactly.
pub fn format_real(x: f64) -> String {
    if !x.is_finite() {
        // Not representable; callers validate geometry first. Write zero rather than an
        // unreadable file.
        return "0.".into();
    }
    if x == 0.0 {
        return "0.".into();
    }
    let s = format!("{x:?}");
    let (mantissa, exp) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s.as_str(), None),
    };
    let mantissa = match mantissa.strip_suffix(".0") {
        Some(m) => format!("{m}."),
        None if mantissa.contains('.') => mantissa.to_string(),
        None => format!("{mantissa}."),
    };
    match exp {
        Some(e) => format!("{mantissa}E{e}"),
        None => mantissa,
    }
}

/// Builds parameter lists without allocating `Param` trees.
#[derive(Debug, Default, Clone)]
pub struct Args(String);

impl Args {
    /// An empty argument list.
    pub fn new() -> Self {
        Self::default()
    }

    fn sep(&mut self) {
        if !self.0.is_empty() {
            self.0.push(',');
        }
    }

    /// A string.
    pub fn s(mut self, v: &str) -> Self {
        self.sep();
        self.0.push_str(&encode_string(v));
        self
    }

    /// A reference.
    pub fn r(mut self, id: u64) -> Self {
        self.sep();
        self.0.push_str(&format!("#{id}"));
        self
    }

    /// An optional reference (`$` when absent).
    pub fn opt_r(self, id: Option<u64>) -> Self {
        match id {
            Some(id) => self.r(id),
            None => self.raw("$"),
        }
    }

    /// A real.
    pub fn f(mut self, v: f64) -> Self {
        self.sep();
        self.0.push_str(&format_real(v));
        self
    }

    /// An integer.
    pub fn i(mut self, v: i64) -> Self {
        self.sep();
        self.0.push_str(&v.to_string());
        self
    }

    /// A logical `.T.`/`.F.`.
    pub fn b(self, v: bool) -> Self {
        self.raw(if v { ".T." } else { ".F." })
    }

    /// An enumeration value, without dots.
    pub fn e(self, v: &str) -> Self {
        self.raw(&format!(".{v}."))
    }

    /// Raw text, e.g. `$`, `*` or a typed value.
    pub fn raw(mut self, v: &str) -> Self {
        self.sep();
        self.0.push_str(v);
        self
    }

    /// A list of references.
    pub fn refs(self, ids: &[u64]) -> Self {
        let inner = ids
            .iter()
            .map(|i| format!("#{i}"))
            .collect::<Vec<_>>()
            .join(",");
        self.raw(&format!("({inner})"))
    }

    /// A list of reals.
    pub fn reals(self, vs: &[f64]) -> Self {
        let inner = vs
            .iter()
            .map(|v| format_real(*v))
            .collect::<Vec<_>>()
            .join(",");
        self.raw(&format!("({inner})"))
    }

    /// A list of integers.
    pub fn ints(self, vs: &[i64]) -> Self {
        let inner = vs.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        self.raw(&format!("({inner})"))
    }

    /// The arguments as written between parentheses.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Streams instances to a sink, numbering them from 1.
#[derive(Debug)]
pub struct Writer<W: Write> {
    out: W,
    next: u64,
}

impl<W: Write> Writer<W> {
    /// Write the `ISO-10303-21;` line and the header section.
    pub fn new(mut out: W, header: &[(&str, Args)]) -> Result<Self, StepError> {
        writeln!(out, "ISO-10303-21;")?;
        writeln!(out, "HEADER;")?;
        for (name, args) in header {
            writeln!(out, "{name}({});", args.as_str())?;
        }
        writeln!(out, "ENDSEC;")?;
        writeln!(out, "DATA;")?;
        Ok(Self { out, next: 1 })
    }

    /// Write a simple instance and return its id.
    pub fn add(&mut self, name: &str, args: Args) -> Result<u64, StepError> {
        let id = self.next;
        self.next += 1;
        writeln!(self.out, "#{id}={name}({});", args.as_str())?;
        Ok(id)
    }

    /// Write a complex instance from `(leaf name, args)` pairs, which must be in
    /// alphabetical order of leaf name (Part 21 external mapping).
    pub fn add_complex(&mut self, leaves: &[(&str, Args)]) -> Result<u64, StepError> {
        let id = self.next;
        self.next += 1;
        let body = leaves
            .iter()
            .map(|(n, a)| format!("{n}({})", a.as_str()))
            .collect::<Vec<_>>()
            .join(" ");
        writeln!(self.out, "#{id}=({body});")?;
        Ok(id)
    }

    /// Close the data section and the file, returning the sink.
    pub fn finish(mut self) -> Result<W, StepError> {
        writeln!(self.out, "ENDSEC;")?;
        writeln!(self.out, "END-ISO-10303-21;")?;
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(s: &str) -> Result<Exchange, StepError> {
        parse(&mut std::io::Cursor::new(s.as_bytes()))
    }

    #[test]
    fn parses_simple_complex_and_typed_instances() {
        let ex = parse_str(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('x'),'2;1');\n\
             FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\n\
             DATA;\n/* comment */\n#1=CARTESIAN_POINT('',(0.,1.5,-2.E-3));\n\
             #2 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );\n\
             #3=MEASURE(LENGTH_MEASURE(25.4),#2,$,*);\n\
             #4=X('it''s',\"0FF\",-3,+4);\nENDSEC;\nEND-ISO-10303-21;\n",
        )
        .unwrap();
        assert_eq!(
            ex.schemas(),
            vec!["AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }"]
        );
        let Instance::Simple(p) = ex.get(1).unwrap() else {
            panic!()
        };
        assert_eq!(p.name, "CARTESIAN_POINT");
        let coords: Vec<f64> = p.params[1]
            .as_list()
            .unwrap()
            .iter()
            .map(|c| c.as_real().unwrap())
            .collect();
        assert_eq!(coords, vec![0.0, 1.5, -2e-3]);
        let unit = ex.get(2).unwrap();
        assert!(unit.is("SI_UNIT") && unit.is("LENGTH_UNIT"));
        assert_eq!(
            unit.record("SI_UNIT").unwrap().params[0].as_enum(),
            Some("MILLI")
        );
        let Instance::Simple(m) = ex.get(3).unwrap() else {
            panic!()
        };
        assert_eq!(m.params[0].as_real(), Some(25.4));
        assert_eq!(m.params[1], Param::Ref(2));
        assert_eq!(m.params[2], Param::Unset);
        assert_eq!(m.params[3], Param::Derived);
        let Instance::Simple(x) = ex.get(4).unwrap() else {
            panic!()
        };
        assert_eq!(x.params[0].as_str(), Some("it's"));
        assert_eq!(x.params[1], Param::Binary("0FF".into()));
        assert_eq!(x.params[2], Param::Int(-3));
        assert_eq!(x.params[3], Param::Int(4));
        assert_eq!(ex.order, vec![1, 2, 3, 4]);
    }

    #[test]
    fn decodes_string_escapes() {
        assert_eq!(decode_string(br"a\X2\00E400F6\X0\b"), "aäöb");
        assert_eq!(decode_string(br"\X\E4\\"), "ä\\");
        assert_eq!(decode_string(br"\S\d"), "ä");
        assert_eq!(decode_string("plain ü".as_bytes()), "plain ü");
        assert_eq!(encode_string("it's ä\\"), r"'it''s \X2\00E4\X0\\\'");
        assert_eq!(decode_string(br"it's \X2\00E4\X0\\\"), "it's ä\\");
        // Characters outside the BMP survive a round trip as a UTF-16 surrogate pair.
        let encoded = encode_string("gear ⚙ 𝔾");
        assert_eq!(
            decode_string(&encoded.as_bytes()[1..encoded.len() - 1]),
            "gear ⚙ 𝔾"
        );
    }

    #[test]
    fn reals_round_trip_and_always_have_a_point() {
        for x in [
            0.0,
            1.0,
            -2.5,
            1e-7,
            123456789.0,
            0.1 + 0.2,
            -1.234e300,
            std::f64::consts::PI,
        ] {
            let s = format_real(x);
            assert!(s.contains('.'), "{s}");
            let ex = parse_str(&format!(
                "ISO-10303-21;HEADER;ENDSEC;DATA;#1=A({s});ENDSEC;END-ISO-10303-21;"
            ))
            .unwrap();
            let Instance::Simple(r) = ex.get(1).unwrap() else {
                panic!()
            };
            assert_eq!(r.params[0].as_real(), Some(x), "{s}");
        }
        assert_eq!(format_real(1.0), "1.");
        assert_eq!(format_real(1e-7), "1.E-7");
    }

    #[test]
    fn syntax_errors_name_the_line() {
        let e = parse_str("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=A(;\n").unwrap_err();
        assert!(e.to_string().contains("line 5"), "{e}");
        assert!(parse_str("hello").is_err());
        let dup = parse_str("ISO-10303-21;HEADER;ENDSEC;DATA;#1=A();#1=B();ENDSEC;");
        assert!(dup.unwrap_err().to_string().contains("twice"));
    }

    #[test]
    fn writer_output_parses_back() {
        let mut w = Writer::new(
            Vec::new(),
            &[("FILE_SCHEMA", Args::new().raw("('AUTOMOTIVE_DESIGN')"))],
        )
        .unwrap();
        let a = w
            .add(
                "CARTESIAN_POINT",
                Args::new().s("p").reals(&[1.0, 2.0, 3.0]),
            )
            .unwrap();
        let b = w
            .add_complex(&[
                ("LENGTH_UNIT", Args::new()),
                ("NAMED_UNIT", Args::new().raw("*")),
                ("SI_UNIT", Args::new().e("MILLI").e("METRE")),
            ])
            .unwrap();
        w.add("X", Args::new().r(a).r(b).b(true).opt_r(None))
            .unwrap();
        let bytes = w.finish().unwrap();
        let ex = parse(&mut std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(ex.instances.len(), 3);
        assert!(ex.get(2).unwrap().is("SI_UNIT"));
        assert_eq!(ex.schemas(), vec!["AUTOMOTIVE_DESIGN"]);
    }
}
