//! Turns files into statements: follows includes, joins continued lines, drops comments.

use crate::{Dialect, Error};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where a statement stands.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Place {
    pub file: Arc<str>,
    pub line: u32,
}

/// One statement with its continued lines joined, in lower case apart from quoted text.
#[derive(Clone, Debug)]
pub(crate) struct Statement {
    pub text: String,
    pub place: Place,
}

/// Gives the content of a file.
pub type Files<'a> = dyn Fn(&Path) -> std::io::Result<Vec<u8>> + 'a;

/// How deep files may include each other.
const MAX_INCLUDES: usize = 32;

pub(crate) struct Reader<'a> {
    pub files: &'a Files<'a>,
    pub dialect: Dialect,
    pub statements: Vec<Statement>,
}

impl Reader<'_> {
    /// Reads the main netlist. Its first line is the title. Returns the title.
    pub fn main(&mut self, name: &str, text: &str, folder: &Path) -> Result<String, Error> {
        let title = text.lines().next().unwrap_or("").trim();
        self.text(name, text, folder, None, 0, 1)?;
        let title = title.strip_prefix(".title").unwrap_or(title);
        Ok(title.trim_start_matches('*').trim().to_string())
    }

    /// Reads the statements of one file, or only those of one `.lib` section of it.
    fn text(
        &mut self,
        name: &str,
        text: &str,
        folder: &Path,
        section: Option<&str>,
        depth: usize,
        skip: usize,
    ) -> Result<(), Error> {
        let file: Arc<str> = name.into();
        let mut inside = section.is_none();
        let mut control = false;
        for (line, statement) in statements(text, skip, self.dialect) {
            let place = Place { file: file.clone(), line };
            let (command, rest) = split(&statement);
            match command.as_str() {
                ".control" => control = true,
                ".endc" => control = false,
                _ if control => {}
                ".end" if depth == 0 => break,
                ".end" | ".title" | ".backanno" | ".distribution" | ".enddistribution" => {}
                ".endl" if section.is_some() && inside => break,
                ".endl" => {}
                ".include" | ".inc" | ".incl" if inside => {
                    self.include(rest, None, folder, depth, &place)?;
                }
                ".lib" => {
                    let (path, entry) = quoted(rest);
                    if self.dialect.pspice || self.dialect.ltspice || !entry.is_empty() {
                        if inside {
                            let entry = Some(entry).filter(|entry| !entry.is_empty());
                            self.include(path, entry, folder, depth, &place)?;
                        }
                    } else if section.is_some_and(|wanted| wanted.eq_ignore_ascii_case(path)) {
                        inside = true;
                    }
                }
                _ if inside => {
                    self.statements.push(Statement { text: lower(&statement), place });
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn include(
        &mut self,
        path: &str,
        section: Option<&str>,
        folder: &Path,
        depth: usize,
        place: &Place,
    ) -> Result<(), Error> {
        let fail = |message: String| Err(Error { place: place.clone(), message });
        let (path, _) = quoted(path);
        if depth == MAX_INCLUDES {
            return fail(format!("`{path}` is included too deeply"));
        }
        let mut full = folder.join(path);
        let mut content = (self.files)(&full);
        if content.is_err() && path.contains('\\') {
            // Libraries made on Windows.
            full = folder.join(path.replace('\\', "/"));
            content = (self.files)(&full);
        }
        let content = match content {
            Ok(content) => content,
            Err(error) => return fail(format!("cannot read `{path}`: {error}")),
        };
        let folder = full.parent().map(PathBuf::from).unwrap_or_default();
        self.text(&full.to_string_lossy(), &decode(content), &folder, section, depth + 1, 0)
    }
}

/// The statements in a netlist or a library with the numbers of their lines. Continued lines are
/// joined and comments left out.
pub fn statements(text: &str, skip: usize, dialect: Dialect) -> Vec<(u32, String)> {
    let mut all: Vec<(u32, String)> = Vec::new();
    // Whether the last line said that it goes on.
    let mut open = false;
    for (index, raw) in text.lines().enumerate().skip(skip) {
        let line = uncomment(raw, dialect).trim();
        let (line, goes_on) = match line.strip_suffix("\\\\") {
            Some(line) => (line.trim_end(), true),
            None => (line, false),
        };
        if line.is_empty() {
            continue;
        }
        let more = line.strip_prefix('+').or(open.then_some(line));
        match (more, all.last_mut()) {
            (Some(more), Some((_, last))) => {
                last.push(' ');
                last.push_str(more);
            }
            (Some(_), None) => {}
            (None, _) => all.push((index as u32 + 1, line.to_owned())),
        }
        open = goes_on;
    }
    all
}

/// Model libraries come in all sorts of encodings. Those that are not UTF-8 are read as Latin-1.
pub fn decode(bytes: Vec<u8>) -> String {
    let text = match bytes {
        bytes if bytes.starts_with(&[0xff, 0xfe]) => {
            let units: Vec<u16> =
                bytes[2..].as_chunks().0.iter().map(|&pair| u16::from_le_bytes(pair)).collect();
            String::from_utf16_lossy(&units)
        }
        bytes => String::from_utf8(bytes)
            .unwrap_or_else(|error| error.as_bytes().iter().map(|&b| char::from(b)).collect()),
    };
    // Some files end their lines with a single carriage return.
    if text.contains('\n') { text } else { text.replace('\r', "\n") }
}

/// The first word in lower case, and what follows.
pub(crate) fn split(line: &str) -> (String, &str) {
    let end = line.find(|c: char| c.is_whitespace()).unwrap_or(line.len());
    (line[..end].to_ascii_lowercase(), line[end..].trim())
}

/// Takes a path that may stand in quotes, and what follows it.
fn quoted(text: &str) -> (&str, &str) {
    let text = text.trim();
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''));
    match quote.and_then(|quote| text[1..].find(quote)) {
        Some(end) => (&text[1..=end], text[end + 2..].trim()),
        None => match text.find(char::is_whitespace) {
            Some(end) => (&text[..end], text[end..].trim()),
            None => (text, ""),
        },
    }
}

/// Cuts off a comment. `*` starts one at the start of a line; `;`, `//` and, where the dialect
/// has it, `$` anywhere.
fn uncomment(line: &str, dialect: Dialect) -> &str {
    if line.trim_start().starts_with('*') {
        return "";
    }
    let bytes = line.as_bytes();
    let mut quoted = false;
    for (at, &byte) in bytes.iter().enumerate() {
        let before = at.checked_sub(1).map(|before| bytes[before]);
        match byte {
            b'"' => quoted = !quoted,
            _ if quoted => {}
            b';' => return &line[..at],
            b'/' if bytes.get(at + 1) == Some(&b'/') => return &line[..at],
            b'$' if !dialect.pspice && matches!(before, None | Some(b' ' | b'\t' | b',')) => {
                return &line[..at];
            }
            _ => {}
        }
    }
    line
}

/// Lower case, but for text in double quotes. The micro sign becomes `u`.
fn lower(text: &str) -> String {
    let mut quoted = false;
    let lower = |c: char| match c {
        '"' => {
            quoted = !quoted;
            c
        }
        _ if quoted => c,
        'µ' | 'μ' => 'u',
        // A space that looks like one but is not.
        '\u{a0}' => ' ',
        _ => c.to_ascii_lowercase(),
    };
    text.chars().map(lower).collect()
}
