//! The text of a STEP file (ISO 10303-21) as a list of records.

use crate::Error;
use std::collections::HashSet;

/// `#12 = NAME(...);`
struct Record<'a> {
    id: u64,
    /// What stands after the equals sign.
    text: &'a str,
}

pub struct File<'a> {
    /// In the order of their numbers.
    records: Vec<Record<'a>>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Value<'a> {
    Ref(u64),
    Number(f64),
    Text(&'a str),
    /// `.TRUE.` and the like, without the points.
    Word(&'a str),
    List(Vec<Value<'a>>),
    /// `NAME(...)` inside of a record.
    Typed(&'a str, Vec<Value<'a>>),
    /// `$` or `*`.
    Nothing,
}

impl<'a> Value<'a> {
    pub fn id(&self) -> Option<u64> {
        if let Value::Ref(id) = self { Some(*id) } else { None }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            Value::Typed(_, list) => list.first()?.number(),
            _ => None,
        }
    }

    pub fn list(&self) -> &[Value<'a>] {
        if let Value::List(l) = self { l } else { &[] }
    }

    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.list().iter().filter_map(Value::id)
    }
}

/// One record: its name and values. Complex ones have several.
pub struct Entity<'a>(Vec<(&'a str, Vec<Value<'a>>)>);

impl<'a> Entity<'a> {
    pub fn get(&self, name: &str) -> Option<&[Value<'a>]> {
        self.0.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_slice())
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.0.iter().map(|p| p.0)
    }

    /// The values of the first name.
    pub fn values(&self) -> &[Value<'a>] {
        self.0.first().map_or(&[], |p| &p.1)
    }
}

/// Moves `at` past a text in quotes that begins there. Two quotes in it stand for one.
fn skip_quotes(b: &[u8], mut at: usize) -> usize {
    while b.get(at) == Some(&b'\'') {
        at = b[at + 1..].iter().position(|&c| c == b'\'').map_or(b.len(), |n| at + n + 2);
    }
    at
}

fn skip_comment(b: &[u8], at: usize) -> usize {
    b[at..].windows(2).position(|w| w == b"*/").map_or(b.len(), |n| at + n + 2)
}

impl<'a> File<'a> {
    pub fn new(text: &'a str) -> Result<File<'a>, Error> {
        let b = text.as_bytes();
        let mut records: Vec<Record> = Vec::with_capacity(b.len() / 60);
        let (mut at, mut start) = (0, 0);
        while at < b.len() {
            match b[at] {
                b'\'' => at = skip_quotes(b, at),
                b'/' if b.get(at + 1) == Some(&b'*') => {
                    let blank = text[start..at].trim().is_empty();
                    at = skip_comment(b, at);
                    if blank {
                        start = at;
                    }
                }
                b';' => {
                    records.extend(record(&text[start..at]));
                    at += 1;
                    start = at;
                }
                _ => at += 1,
            }
        }
        if records.is_empty() {
            // A header with its quotes in disorder hides everything behind it.
            if let Some((_, data)) = text.split_once("DATA;").filter(|(h, _)| h.contains("HEADER;"))
            {
                return File::new(data);
            }
            return Err(Error::Damaged("it holds no records".to_owned()));
        }
        if !records.is_sorted_by_key(|r| r.id) {
            records.sort_by_key(|r| r.id);
        }
        Ok(File { records })
    }

    pub fn all(&self) -> impl Iterator<Item = (u64, &'a str)> + '_ {
        self.records.iter().map(|r| (r.id, r.text))
    }

    pub fn text(&self, id: u64) -> Option<&'a str> {
        // Most files number their records without gaps.
        let first = self.records.first()?.id;
        let guess = id.checked_sub(first)? as usize;
        if let Some(r) = self.records.get(guess).filter(|r| r.id == id) {
            return Some(r.text);
        }
        let i = self.records.binary_search_by_key(&id, |r| r.id).ok()?;
        Some(self.records[i].text)
    }

    pub fn entity(&self, id: u64) -> Option<Entity<'a>> {
        self.text(id).map(entity)
    }

    /// Records that are, or as one of several names have, a name that `wanted` accepts.
    pub fn find(&self, wanted: impl Fn(&str) -> bool) -> Vec<(u64, Entity<'a>)> {
        let mut out = Vec::new();
        for r in &self.records {
            if !r.text.starts_with('(') {
                let end = r.text.find(['(', ' ', '\n', '\r', '\t']).unwrap_or(r.text.len());
                if !wanted(&r.text[..end]) {
                    continue;
                }
            }
            let e = entity(r.text);
            if e.names().any(&wanted) {
                out.push((r.id, e));
            }
        }
        out
    }

    /// Everything that `from` refers to, directly or not, and `from` itself.
    pub fn below(&self, from: impl IntoIterator<Item = u64>) -> Vec<u64> {
        let mut open: Vec<u64> = from.into_iter().collect();
        let mut seen: HashSet<u64> = open.iter().copied().collect();
        let mut at = 0;
        while at < open.len() {
            if let Some(text) = self.text(open[at]) {
                refs(text, |id| {
                    if seen.insert(id) {
                        open.push(id);
                    }
                });
            }
            at += 1;
        }
        open
    }
}

fn record(text: &str) -> Option<Record<'_>> {
    let (id, rest) = text.trim_start().strip_prefix('#')?.split_once('=')?;
    Some(Record { id: id.trim_end().parse().ok()?, text: rest.trim() })
}

/// Calls `found` with every number after a `#`.
fn refs(text: &str, mut found: impl FnMut(u64)) {
    let b = text.as_bytes();
    let mut at = 0;
    while at < b.len() {
        match b[at] {
            b'\'' => at = skip_quotes(b, at),
            b'#' => {
                at += 1;
                let start = at;
                let mut id = 0u64;
                while let Some(d) = b.get(at).filter(|c| c.is_ascii_digit()) {
                    id = id.wrapping_mul(10).wrapping_add((d - b'0') as u64);
                    at += 1;
                }
                if at > start {
                    found(id);
                }
            }
            _ => at += 1,
        }
    }
}

fn entity(text: &str) -> Entity<'_> {
    let mut p = Parser { text, at: 0 };
    p.space();
    let complex = p.eat(b'(');
    p.space();
    let mut parts = Vec::new();
    while let Some(name) = p.name() {
        p.space();
        let values = if p.eat(b'(') { p.values() } else { Vec::new() };
        parts.push((name, values));
        if !complex {
            break;
        }
        p.space();
    }
    Entity(parts)
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while let Some(c) = self.peek() {
            if c == b'/' && self.text.as_bytes().get(self.at + 1) == Some(&b'*') {
                self.at = skip_comment(self.text.as_bytes(), self.at);
            } else if c.is_ascii_whitespace() {
                self.at += 1;
            } else {
                break;
            }
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        let found = self.peek() == Some(c);
        self.at += found as usize;
        found
    }

    fn take(&mut self, accept: impl Fn(u8) -> bool) -> &'a str {
        let start = self.at;
        while self.peek().is_some_and(&accept) {
            self.at += 1;
        }
        self.text.get(start..self.at).unwrap_or("")
    }

    fn name(&mut self) -> Option<&'a str> {
        let name = self.take(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'!');
        (!name.is_empty()).then_some(name)
    }

    /// Up to and with the closing bracket.
    fn values(&mut self) -> Vec<Value<'a>> {
        // Lists in lists are kept on a stack here, so that no file can exhaust ours.
        let mut open: Vec<(Option<&'a str>, Vec<Value<'a>>)> = vec![(None, Vec::new())];
        loop {
            self.space();
            let value = match self.peek() {
                None => break,
                Some(b')') => {
                    self.at += 1;
                    match open.pop() {
                        Some((_, done)) if open.is_empty() => return done,
                        Some((Some(name), done)) => Value::Typed(name, done),
                        Some((None, done)) => Value::List(done),
                        None => return Vec::new(),
                    }
                }
                Some(b'(') => {
                    self.at += 1;
                    open.push((None, Vec::new()));
                    continue;
                }
                Some(b'\'') => {
                    let start = self.at + 1;
                    self.at = skip_quotes(self.text.as_bytes(), self.at);
                    Value::Text(self.text.get(start..self.at - 1).unwrap_or(""))
                }
                Some(b'#') => {
                    self.at += 1;
                    self.take(|c| c.is_ascii_digit()).parse().map_or(Value::Nothing, Value::Ref)
                }
                Some(b'.')
                    if !self.text.as_bytes().get(self.at + 1).is_some_and(u8::is_ascii_digit) =>
                {
                    self.at += 1;
                    let word = self.take(|c| c != b'.' && c != b')' && c != b',');
                    self.eat(b'.');
                    Value::Word(word)
                }
                Some(b'+' | b'-' | b'.' | b'0'..=b'9') => {
                    let digits = self.take(|c| {
                        c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.' | b'e' | b'E')
                    });
                    digits.parse().map_or(Value::Nothing, Value::Number)
                }
                Some(c) if c.is_ascii_alphabetic() => {
                    let name = self.name().unwrap_or("");
                    self.space();
                    if self.eat(b'(') {
                        open.push((Some(name), Vec::new()));
                        continue;
                    }
                    Value::Word(name)
                }
                Some(b'$' | b'*') => {
                    self.at += 1;
                    Value::Nothing
                }
                // Commas, and what should not be here.
                Some(_) => {
                    self.at += 1;
                    while !self.text.is_char_boundary(self.at) {
                        self.at += 1;
                    }
                    continue;
                }
            };
            if let Some((_, list)) = open.last_mut() {
                list.push(value);
            }
        }
        open.into_iter().next().map_or(Vec::new(), |(_, list)| list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "ISO-10303-21;\nHEADER; FILE_NAME('a;b''c #9',$); ENDSEC; DATA;\n\
        #1 = POINT('it''s #7',(0.5,-1.E-3,.5));\n#2=( A(1) B((#1,#1),.T.));/* #4=X(); */\n\
        #30=C(LENGTH(2.),*,$,#2);\nENDSEC;";

    #[test]
    fn reads_records() {
        let f = File::new(TEXT).unwrap();
        assert_eq!(f.records.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 2, 30]);
        let point = f.entity(1).unwrap();
        let place: Vec<f64> = point.values()[1].list().iter().flat_map(Value::number).collect();
        assert_eq!(place, [0.5, -0.001, 0.5]);
        let two = f.entity(2).unwrap();
        assert_eq!(two.names().collect::<Vec<_>>(), ["A", "B"]);
        assert_eq!(two.get("B").unwrap()[0].ids().collect::<Vec<_>>(), [1, 1]);
        assert_eq!(two.get("B").unwrap()[1], Value::Word("T"));
        let c = f.entity(30).unwrap();
        assert_eq!(c.values()[0].number(), Some(2.0));
        assert_eq!(c.values()[1], Value::Nothing);
        assert_eq!(f.below([30]), [30, 2, 1]);
        assert_eq!(f.find(|n| n == "B").len(), 1);
    }

    #[test]
    fn copes_with_broken_headers() {
        let f = File::new("HEADER;FILE_NAME(a','b');ENDSEC;DATA;#1=A('');").unwrap();
        assert_eq!(f.text(1), Some("A('')"));
    }

    #[test]
    fn survives_nonsense() {
        for text in ["#1=", "#1=A((((;", "#1=A('", "'", "#1=A(.;", "#=B();", "/*", "#1=(;#2=é(é);"]
        {
            if let Ok(f) = File::new(text) {
                f.find(|_| true);
                f.below([1]);
            }
        }
    }
}
