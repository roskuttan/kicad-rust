//! Files before KiCad 6 are lines of words.

use crate::Error;
use crate::write::MIL;

/// One line, read word by word.
pub struct Line<'a> {
    rest: &'a str,
    pub number: usize,
}

impl<'a> Line<'a> {
    pub fn new(text: &'a str, number: usize) -> Line<'a> {
        Line { rest: text.trim(), number }
    }

    pub fn error(&self, what: &str) -> Error {
        Error { line: self.number, what: what.to_owned() }
    }

    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    pub fn rest(&self) -> &'a str {
        self.rest
    }

    /// The next word, without going on.
    pub fn peek(&self) -> &'a str {
        self.rest.split_ascii_whitespace().next().unwrap_or("")
    }

    pub fn word(&mut self) -> Option<&'a str> {
        let word = self.peek();
        self.rest = self.rest[word.len()..].trim_start();
        Some(word).filter(|w| !w.is_empty())
    }

    pub fn need(&mut self) -> Result<&'a str, Error> {
        self.word().ok_or_else(|| self.error("the line ends too early"))
    }

    /// Goes on if the next word is this one.
    pub fn takes(&mut self, word: &str) -> bool {
        let same = self.peek().eq_ignore_ascii_case(word);
        if same {
            self.word();
        }
        same
    }

    /// Goes on after this text, which may be a part of a word.
    pub fn skip(&mut self, text: &str) -> Result<(), Error> {
        let rest = self.rest.strip_prefix(text);
        self.rest = rest.ok_or_else(|| self.error(&format!("expected '{text}'")))?;
        Ok(())
    }

    /// A whole number. Some old files have other things behind it, which KiCad skips.
    pub fn number(&mut self) -> Result<i32, Error> {
        let word = self.peek();
        let digits = word.trim_start_matches(['-', '+']);
        let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
        let length = word.len() - digits.len() + end;
        let value = word[..length].parse().map_err(|_| self.error("expected a number"))?;
        self.rest = self.rest[length..].trim_start();
        Ok(value)
    }

    /// A length in thousandths of an inch, given in steps of 100 nm. What is further away than
    /// the coordinates of boards and schematics reach is moved to the end.
    pub fn mils(&mut self) -> Result<i32, Error> {
        const MOST: i32 = 84_000;
        Ok(self.number()?.clamp(-MOST, MOST) * MIL)
    }

    pub fn point(&mut self) -> Result<[i32; 2], Error> {
        Ok([self.mils()?, self.mils()?])
    }

    pub fn letter(&mut self) -> Result<char, Error> {
        let word = self.need()?;
        let mut all = word.chars();
        match (all.next(), all.next()) {
            (Some(c), None) => Ok(c),
            _ => Err(self.error("expected a single letter")),
        }
    }

    /// Text in quotes. There is none if the line ends here.
    pub fn quoted(&mut self) -> Result<String, Error> {
        if self.rest.is_empty() {
            return Ok(String::new());
        }
        let inside = self.rest.strip_prefix('"').ok_or_else(|| self.error("expected a quote"))?;
        let mut text = String::new();
        let mut chars = inside.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    self.rest = inside[i + 1..].trim_start();
                    return Ok(text);
                }
                '\\' => match chars.next() {
                    Some((_, c @ ('"' | '\\'))) => text.push(c),
                    Some((_, c)) => text.extend(['\\', c]),
                    None => return Err(self.error("the line ends too early")),
                },
                c => text.push(c),
            }
        }
        self.rest = "";
        Ok(text)
    }
}

/// The lines of a file.
pub struct Lines<'a> {
    all: std::iter::Enumerate<std::str::Lines<'a>>,
    last: usize,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a str) -> Lines<'a> {
        Lines { all: text.lines().enumerate(), last: 0 }
    }

    pub fn next(&mut self) -> Option<Line<'a>> {
        let (i, text) = self.all.next()?;
        self.last = i + 1;
        Some(Line::new(text, i + 1))
    }

    pub fn error(&self, what: &str) -> Error {
        Error { line: self.last, what: what.to_owned() }
    }

    pub fn need(&mut self) -> Result<Line<'a>, Error> {
        let error = self.error("the file ends too early");
        self.next().ok_or(error)
    }
}
