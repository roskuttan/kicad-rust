//! The lines of a file, and the numbers and words in them.

use ecad_geom::Vec2;
use ecad_import::letters;

/// The sections that a board can have. Lines that begin with a star and are not one of these are
/// names or texts.
const SECTIONS: [&str; 19] = [
    "PCB",
    "REUSE",
    "TEXT",
    "LINES",
    "CLUSTER",
    "VIA",
    "PARTDECAL",
    "PARTTYPE",
    "PART",
    "PARTT",
    "JUMPER",
    "NET",
    "CONNECTION",
    "ROUTE",
    "POUR",
    "TESTPOINT",
    "MISC",
    "MATRIX",
    "END",
];

pub struct Lines {
    all: Vec<String>,
    at: usize,
    /// The length of one unit in nanometres.
    pub unit: f64,
}

pub fn section(line: &str) -> Option<&str> {
    let name = line.strip_prefix('*')?.split_once('*')?.0;
    SECTIONS.contains(&name).then_some(name)
}

impl Lines {
    pub fn new(data: &[u8]) -> Lines {
        let all = data.split(|b| *b == b'\n').map(|l| {
            let l = l.strip_suffix(b"\r").unwrap_or(l);
            letters::decoded(l)
        });
        Lines { all: all.collect(), at: 0, unit: 1.0 }
    }

    /// The line exactly as it is: what a text says.
    pub fn raw(&mut self) -> String {
        let line = self.all.get(self.at).cloned().unwrap_or_default();
        self.at += 1;
        line
    }

    fn skip_remarks(&mut self) {
        while self.all.get(self.at).is_some_and(|l| {
            let l = l.trim();
            l.is_empty() || l.starts_with("*REMARK*")
        }) {
            self.at += 1;
        }
    }

    /// The next line that says something, which stays the next one.
    pub fn peek(&mut self) -> Option<&str> {
        self.skip_remarks();
        self.all.get(self.at).map(|l| l.trim())
    }

    /// The next line that says something.
    pub fn any(&mut self) -> Option<String> {
        self.skip_remarks();
        let line = self.all.get(self.at)?.trim().to_owned();
        self.at += 1;
        Some(line)
    }

    /// The next line of this section.
    pub fn next(&mut self) -> Option<String> {
        match self.peek() {
            Some(l) if section(l).is_none() => self.any(),
            _ => None,
        }
    }

    /// The next line if it begins with a number and has at least so many of them.
    pub fn numbers(&mut self, least: usize) -> Option<Vec<f64>> {
        let line = self.peek()?;
        let mut out = Vec::new();
        for word in line.split_whitespace() {
            let Some(n) = number(word) else { break };
            out.push(n);
        }
        if out.len() < least {
            return None;
        }
        self.at += 1;
        Some(out)
    }

    /// Whether a comment says that lines have this column.
    pub fn remarks_have(&self, line: &str, column: &str) -> Option<bool> {
        let mut found = self.all.iter().filter(|l| l.starts_with("*REMARK*") && l.contains(line));
        found.next().map(|l| l.contains(column))
    }

    pub fn length(&self, n: f64) -> f64 {
        n * self.unit
    }

    pub fn point(&self, x: f64, y: f64) -> Vec2 {
        Vec2 { x: x * self.unit, y: y * self.unit }
    }
}

/// Numbers that cannot be a place on a board are none.
pub fn number(word: &str) -> Option<f64> {
    if !word.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.')) {
        return None;
    }
    word.parse::<f64>().ok().filter(|n| n.is_finite() && n.abs() < 1e13)
}

/// The words of a line, one after the other.
pub struct Words<'a> {
    rest: std::iter::Peekable<std::str::SplitWhitespace<'a>>,
}

impl<'a> Words<'a> {
    pub fn new(line: &'a str) -> Words<'a> {
        Words { rest: line.split_whitespace().peekable() }
    }

    pub fn word(&mut self) -> &'a str {
        self.rest.next().unwrap_or_default()
    }

    /// The next word if it is a number.
    pub fn number(&mut self) -> Option<f64> {
        let n = number(self.rest.peek()?)?;
        self.rest.next();
        Some(n)
    }

    pub fn integer(&mut self) -> i32 {
        self.number().map_or(0, |n| n as i32)
    }

    pub fn is(&mut self, word: &str) -> bool {
        self.rest.peek() == Some(&word) && self.rest.next().is_some()
    }

    pub fn peek(&mut self) -> Option<&'a str> {
        self.rest.peek().copied()
    }
}
