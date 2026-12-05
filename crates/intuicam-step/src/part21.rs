//! Generic ISO 10303-21 exchange-structure parser.

use crate::StepError;
use std::collections::HashMap;

/// An attribute value.
#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    /// `$`: unset.
    Null,
    /// `*`: derived.
    Derived,
    /// Integer literal.
    Int(i64),
    /// Real literal.
    Real(f64),
    /// String literal (Part 21 escapes left as written, except `''`).
    Str(String),
    /// Enumeration, without the dots (`.T.` is `"T"`).
    Enum(String),
    /// Reference to another instance (`#42`).
    Ref(u64),
    /// Aggregate.
    List(Vec<Param>),
    /// Typed value such as `LENGTH_MEASURE(2.5)`.
    Typed(String, Box<Param>),
    /// Binary literal (hex digits).
    Binary(String),
}

impl Param {
    /// Numeric value of an integer, real or typed number.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            #[allow(clippy::cast_precision_loss)]
            Self::Int(i) => Some(*i as f64),
            Self::Real(r) => Some(*r),
            Self::Typed(_, p) => p.as_f64(),
            _ => None,
        }
    }

    /// Referenced instance id.
    #[must_use]
    pub fn as_ref_id(&self) -> Option<u64> {
        match self {
            Self::Ref(r) => Some(*r),
            _ => None,
        }
    }

    /// Aggregate members.
    #[must_use]
    pub fn as_list(&self) -> Option<&[Param]> {
        match self {
            Self::List(l) => Some(l),
            _ => None,
        }
    }

    /// Boolean / logical enumeration (`.T.` / `.F.`); unknown is `None`.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Enum(e) if e == "T" => Some(true),
            Self::Enum(e) if e == "F" => Some(false),
            _ => None,
        }
    }

    /// Enumeration name.
    #[must_use]
    pub fn as_enum(&self) -> Option<&str> {
        match self {
            Self::Enum(e) => Some(e),
            _ => None,
        }
    }

    /// String value.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }
}

/// One entity record: a type name and its attributes.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// Upper-case entity type name.
    pub name: String,
    /// Attributes in declaration order.
    pub params: Vec<Param>,
}

/// An entity instance: a simple record or a complex (multi-leaf) instance.
#[derive(Debug, Clone, PartialEq)]
pub enum Instance {
    /// `#1 = NAME(...)`.
    Simple(Record),
    /// `#1 = (A(...) B(...) ...)`.
    Complex(Vec<Record>),
}

impl Instance {
    /// The record of type `name`, if this instance is or contains one.
    #[must_use]
    pub fn record(&self, name: &str) -> Option<&Record> {
        match self {
            Self::Simple(r) => (r.name == name).then_some(r),
            Self::Complex(rs) => rs.iter().find(|r| r.name == name),
        }
    }

    /// `true` when the instance is or contains a record of type `name`.
    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        self.record(name).is_some()
    }

    /// Type name of a simple instance (first leaf of a complex one).
    #[must_use]
    pub fn type_name(&self) -> &str {
        match self {
            Self::Simple(r) => &r.name,
            Self::Complex(rs) => rs.first().map_or("", |r| r.name.as_str()),
        }
    }
}

/// A parsed exchange structure.
#[derive(Debug, Default)]
pub struct StepFile {
    /// `FILE_SCHEMA` identifiers.
    pub schemas: Vec<String>,
    /// `FILE_NAME` name attribute.
    pub file_name: Option<String>,
    /// Data-section instances by id.
    pub instances: HashMap<u64, Instance>,
}

impl StepFile {
    /// The instance with `id`.
    #[must_use]
    pub fn get(&self, id: u64) -> Option<&Instance> {
        self.instances.get(&id)
    }

    /// Ids of all instances that are or contain `name`, sorted.
    #[must_use]
    pub fn ids_of(&self, name: &str) -> Vec<u64> {
        let mut v: Vec<u64> =
            self.instances.iter().filter(|(_, i)| i.is(name)).map(|(id, _)| *id).collect();
        v.sort_unstable();
        v
    }
}

/// Parses a Part 21 exchange structure.
///
/// # Errors
///
/// [`StepError::Syntax`] for malformed input.
pub fn parse(data: &[u8]) -> Result<StepFile, StepError> {
    let mut p = Parser { s: data, i: 0 };
    let mut file = StepFile::default();
    p.skip_ws()?;
    if !p.eat_keyword("ISO-10303-21") {
        return Err(p.err("missing ISO-10303-21 header"));
    }
    p.expect(b';')?;
    loop {
        p.skip_ws()?;
        if p.eof() {
            break;
        }
        let kw = p.keyword()?;
        match kw.as_str() {
            "HEADER" => {
                p.expect(b';')?;
                p.header(&mut file)?;
            }
            "DATA" => {
                // DATA may carry parameters in AP242 e3 (`DATA('name', ...)`)
                p.skip_ws()?;
                if p.peek() == Some(b'(') {
                    p.param()?;
                }
                p.expect(b';')?;
                p.data(&mut file)?;
            }
            "END-ISO-10303-21" => break,
            _ => return Err(p.err(&format!("unexpected section {kw}"))),
        }
    }
    Ok(file)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn err(&self, m: &str) -> StepError {
        StepError::Syntax { offset: self.i, message: m.to_string() }
    }

    fn eof(&self) -> bool {
        self.i >= self.s.len()
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn skip_ws(&mut self) -> Result<(), StepError> {
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() {
                self.i += 1;
            } else if c == b'/' && self.s.get(self.i + 1) == Some(&b'*') {
                let start = self.i;
                self.i += 2;
                loop {
                    if self.eof() {
                        self.i = start;
                        return Err(self.err("unterminated comment"));
                    }
                    if self.s[self.i] == b'*' && self.s.get(self.i + 1) == Some(&b'/') {
                        self.i += 2;
                        break;
                    }
                    self.i += 1;
                }
            } else {
                break;
            }
        }
        Ok(())
    }

    fn expect(&mut self, c: u8) -> Result<(), StepError> {
        self.skip_ws()?;
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(self.err(&format!("expected '{}'", c as char)))
        }
    }

    fn eat_keyword(&mut self, kw: &str) -> bool {
        if self.s[self.i..].starts_with(kw.as_bytes()) {
            self.i += kw.len();
            true
        } else {
            false
        }
    }

    fn keyword(&mut self) -> Result<String, StepError> {
        self.skip_ws()?;
        let start = self.i;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == b'_' || c == b'-' || c == b'!' {
                self.i += 1;
            } else {
                break;
            }
        }
        if start == self.i {
            return Err(self.err("expected keyword"));
        }
        Ok(String::from_utf8_lossy(&self.s[start..self.i]).to_ascii_uppercase())
    }

    fn header(&mut self, file: &mut StepFile) -> Result<(), StepError> {
        loop {
            let kw = self.keyword()?;
            if kw == "ENDSEC" {
                return self.expect(b';');
            }
            let params = self.param_list()?;
            self.expect(b';')?;
            match kw.as_str() {
                "FILE_SCHEMA" => {
                    if let Some(Param::List(l)) = params.first() {
                        file.schemas = l.iter().filter_map(|p| p.as_str().map(String::from)).collect();
                    }
                }
                "FILE_NAME" => file.file_name = params.first().and_then(|p| p.as_str().map(String::from)),
                _ => {}
            }
        }
    }

    fn data(&mut self, file: &mut StepFile) -> Result<(), StepError> {
        loop {
            self.skip_ws()?;
            match self.peek() {
                Some(b'#') => {
                    self.i += 1;
                    let id = self.uint()?;
                    self.expect(b'=')?;
                    self.skip_ws()?;
                    let inst = if self.peek() == Some(b'(') {
                        self.i += 1;
                        let mut recs = Vec::new();
                        loop {
                            self.skip_ws()?;
                            if self.peek() == Some(b')') {
                                self.i += 1;
                                break;
                            }
                            let name = self.keyword()?;
                            let params = self.param_list()?;
                            recs.push(Record { name, params });
                        }
                        Instance::Complex(recs)
                    } else {
                        let name = self.keyword()?;
                        let params = self.param_list()?;
                        Instance::Simple(Record { name, params })
                    };
                    self.expect(b';')?;
                    file.instances.insert(id, inst);
                }
                Some(_) => {
                    let kw = self.keyword()?;
                    if kw == "ENDSEC" {
                        return self.expect(b';');
                    }
                    return Err(self.err(&format!("unexpected {kw} in DATA")));
                }
                None => return Err(self.err("unexpected end of file in DATA")),
            }
        }
    }

    fn uint(&mut self) -> Result<u64, StepError> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[start..self.i])
            .ok()
            .and_then(|t| t.parse().ok())
            .ok_or_else(|| self.err("expected instance number"))
    }

    fn param_list(&mut self) -> Result<Vec<Param>, StepError> {
        self.expect(b'(')?;
        let mut out = Vec::new();
        self.skip_ws()?;
        if self.peek() == Some(b')') {
            self.i += 1;
            return Ok(out);
        }
        loop {
            out.push(self.param()?);
            self.skip_ws()?;
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b')') => {
                    self.i += 1;
                    return Ok(out);
                }
                _ => return Err(self.err("expected ',' or ')'")),
            }
        }
    }

    fn param(&mut self) -> Result<Param, StepError> {
        self.skip_ws()?;
        let Some(c) = self.peek() else {
            return Err(self.err("unexpected end of file"));
        };
        match c {
            b'$' => {
                self.i += 1;
                Ok(Param::Null)
            }
            b'*' => {
                self.i += 1;
                Ok(Param::Derived)
            }
            b'#' => {
                self.i += 1;
                Ok(Param::Ref(self.uint()?))
            }
            b'(' => Ok(Param::List(self.param_list()?)),
            b'\'' => self.string(),
            b'"' => {
                self.i += 1;
                let start = self.i;
                while self.peek().is_some_and(|c| c != b'"') {
                    self.i += 1;
                }
                let s = String::from_utf8_lossy(&self.s[start..self.i]).into_owned();
                self.i += 1;
                Ok(Param::Binary(s))
            }
            b'.' => {
                self.i += 1;
                let start = self.i;
                while self.peek().is_some_and(|c| c != b'.') {
                    self.i += 1;
                }
                let s = String::from_utf8_lossy(&self.s[start..self.i]).trim().to_ascii_uppercase();
                self.i += 1;
                Ok(Param::Enum(s))
            }
            b'+' | b'-' | b'0'..=b'9' => self.number(),
            c if c.is_ascii_alphabetic() || c == b'!' => {
                let name = self.keyword()?;
                self.expect(b'(')?;
                let inner = self.param()?;
                self.expect(b')')?;
                Ok(Param::Typed(name, Box::new(inner)))
            }
            _ => Err(self.err(&format!("unexpected character '{}'", c as char))),
        }
    }

    fn string(&mut self) -> Result<Param, StepError> {
        self.i += 1;
        let mut out = Vec::new();
        loop {
            match self.peek() {
                None => return Err(self.err("unterminated string")),
                Some(b'\'') => {
                    if self.s.get(self.i + 1) == Some(&b'\'') {
                        out.push(b'\'');
                        self.i += 2;
                    } else {
                        self.i += 1;
                        break;
                    }
                }
                Some(c) => {
                    out.push(c);
                    self.i += 1;
                }
            }
        }
        Ok(Param::Str(decode_string(&String::from_utf8_lossy(&out))))
    }

    fn number(&mut self) -> Result<Param, StepError> {
        let start = self.i;
        let mut real = false;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.i += 1;
        }
        while let Some(c) = self.peek() {
            match c {
                b'0'..=b'9' => self.i += 1,
                b'.' | b'E' | b'e' => {
                    real = true;
                    self.i += 1;
                    if matches!(c, b'E' | b'e') && matches!(self.peek(), Some(b'+' | b'-')) {
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
        let t = std::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
        if real {
            // Part 21 allows "1." and "1.E5"; Rust parses both.
            t.parse::<f64>().map(Param::Real).map_err(|_| self.err(&format!("bad real {t}")))
        } else {
            t.parse::<i64>().map(Param::Int).map_err(|_| self.err(&format!("bad integer {t}")))
        }
    }
}

/// Decodes the Part 21 string escapes `\\`, `\X\hh`, `\X2\hhhh..\X0\`,
/// `\X4\hhhhhhhh..\X0\` and `\S\c`.
#[must_use]
pub fn decode_string(s: &str) -> String {
    if !s.contains('\\') {
        return s.to_string();
    }
    let b: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let hex = |cs: &[char]| -> Option<u32> { u32::from_str_radix(&cs.iter().collect::<String>(), 16).ok() };
    let mut i = 0;
    while i < b.len() {
        let rest = &b[i..];
        let starts = |p: &str| rest.iter().take(p.len()).copied().eq(p.chars());
        if starts("\\\\") {
            out.push('\\');
            i += 2;
        } else if starts("\\X2\\") || starts("\\X4\\") {
            let w = if starts("\\X2\\") { 4 } else { 8 };
            i += 4;
            while i + w <= b.len() && !b[i..].starts_with(&['\\', 'X', '0', '\\']) {
                if let Some(c) = hex(&b[i..i + w]).and_then(char::from_u32) {
                    out.push(c);
                }
                i += w;
            }
            i += 4;
        } else if starts("\\X\\") && i + 5 <= b.len() {
            if let Some(c) = hex(&b[i + 3..i + 5]).and_then(char::from_u32) {
                out.push(c);
            }
            i += 5;
        } else if starts("\\S\\") && i + 3 < b.len() {
            if let Some(c) = char::from_u32(u32::from(b[i + 3]) + 128) {
                out.push(c);
            }
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simple_and_complex() {
        let src = b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n\
#1=CARTESIAN_POINT('',(0.,1.5,-2.E1));\n\
#2=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );\n\
#3=MEASURE_REPRESENTATION_ITEM('x',LENGTH_MEASURE(2.5),#2);\n\
/* comment */ #4=PRODUCT('it''s','',$,(#5));\nENDSEC;\nEND-ISO-10303-21;\n";
        let f = parse(src).unwrap();
        assert_eq!(f.schemas, vec!["AUTOMOTIVE_DESIGN"]);
        let p = f.get(1).unwrap().record("CARTESIAN_POINT").unwrap();
        let coords: Vec<f64> = p.params[1].as_list().unwrap().iter().filter_map(Param::as_f64).collect();
        assert_eq!(coords, vec![0.0, 1.5, -20.0]);
        assert!(f.get(2).unwrap().is("SI_UNIT"));
        assert_eq!(f.get(3).unwrap().record("MEASURE_REPRESENTATION_ITEM").unwrap().params[1].as_f64(), Some(2.5));
        assert_eq!(f.get(4).unwrap().record("PRODUCT").unwrap().params[0].as_str(), Some("it's"));
    }

    #[test]
    fn decodes_escapes() {
        assert_eq!(decode_string("K\\X\\F6rper1"), "Körper1");
        assert_eq!(decode_string("\\X2\\00E400F6\\X0\\x"), "äöx");
        assert_eq!(decode_string("a\\\\b"), "a\\b");
    }
}
