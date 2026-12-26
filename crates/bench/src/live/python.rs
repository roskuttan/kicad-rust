//! Programs in Python: the files that a program needs, and how they come onto a processor that runs
//! MicroPython. They go over its serial port, as tools for real boards do it.

use super::Live;
use super::find::programs_near;
pub use ecad_library::Python;
use ecad_mcu::{Firmware, open, read};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A file on the processor, with its name there.
pub type Script = (String, Vec<u8>);

/// All that a processor gets.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Program {
    pub firmware: Firmware,
    /// The files in Python and what they read, if it is MicroPython.
    pub scripts: Vec<Script>,
    /// It is MicroPython, so that one can type Python to it.
    pub is_python: bool,
}

/// Why there is no program.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Lack {
    /// It is written in Python, and MicroPython has to be loaded first.
    Python(&'static Python),
    Other(String),
}

/// Whether a file is written in Python, by its name.
pub fn is_python(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("py"))
}

/// Whether a program is MicroPython, which says so in its texts.
fn speaks_python(firmware: &Firmware) -> bool {
    let mark = b"MicroPython v";
    firmware.pieces.iter().any(|(_, bytes)| bytes.windows(mark.len()).any(|w| w == mark))
}

impl Program {
    /// Opens a program for a processor of this name. One in Python runs on the MicroPython that lies near
    /// it, or else on the one that was loaded from its site. Beside MicroPython, `main.py` is taken too.
    pub fn open(path: &Path, chip: &str) -> Result<Program, Lack> {
        let other = |e: ecad_mcu::Trouble| Lack::Other(e.to_string());
        if !is_python(path) {
            let firmware = open(path).map_err(other)?;
            let main = path.with_file_name("main.py");
            let is_python = speaks_python(&firmware);
            let scripts = if is_python && main.is_file() { scripts(&main) } else { Vec::new() };
            return Ok(Program { firmware, scripts, is_python });
        }
        if !path.is_file() {
            return Err(Lack::Other("This file can't be read.".into()));
        }
        let near = programs_near(path.parent().unwrap_or(Path::new("")));
        let near = near.iter().filter(|p| !is_python(p)).filter_map(|p| open(p).ok());
        let firmware = match near.into_iter().find(speaks_python) {
            Some(firmware) => firmware,
            None => {
                let python = Python::of(chip).ok_or_else(|| {
                    Lack::Other(format!(
                        "This program needs MicroPython for {chip}. Put its file beside it."
                    ))
                })?;
                read(&python.kept().ok_or(Lack::Python(python))?).map_err(other)?
            }
        };
        Ok(Program { firmware, scripts: scripts(path), is_python: true })
    }
}

/// When a program was changed last. One in Python also changes with the files beside it.
pub fn changed(path: &Path) -> Option<SystemTime> {
    let of = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if !is_python(path) {
        return of(path);
    }
    let own = of(path)?;
    let beside = files(path.parent().unwrap_or(Path::new("")));
    beside.values().filter(|p| is_python(p)).filter_map(|p| of(p)).chain([own]).max()
}

/// Files that a program may read, by the end of their names.
const DATA: [&str; 14] = [
    "json", "html", "htm", "css", "js", "txt", "csv", "ini", "cfg", "toml", "pbm", "bmp", "bin",
    "raw",
];
/// So many folders deep, and no more files than this are looked at.
const DEEP: usize = 4;
const MANY: usize = 4000;

/// The files that a program needs: what it imports from beside it or from `lib`, what those import, and
/// files that they name. The program itself becomes `main.py`.
fn scripts(main: &Path) -> Vec<Script> {
    let folder = main.parent().unwrap_or(Path::new(""));
    let all = files(folder);
    let mut out: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut texts = VecDeque::new();
    let first = std::fs::read(main).unwrap_or_default();
    texts.push_back(String::from_utf8_lossy(&first).into_owned());
    if let Some(path) = all.get("boot.py")
        && let Ok(bytes) = std::fs::read(path)
    {
        texts.push_back(String::from_utf8_lossy(&bytes).into_owned());
        out.insert("boot.py".into(), bytes);
    }
    while let Some(text) = texts.pop_front() {
        let wants = imports(&text);
        for (name, path) in &all {
            let own = name.strip_prefix("lib/").unwrap_or(name);
            let is_wanted = match own.rsplit_once('.') {
                Some((module, "py" | "mpy")) => {
                    wants.contains(module.split('/').next().unwrap_or(module))
                }
                _ => is_named(&text, name),
            };
            let is_itself = folder.join(name) == main || name == "main.py";
            if !is_wanted || is_itself || out.contains_key(name) {
                continue;
            }
            let Ok(bytes) = std::fs::read(path) else { continue };
            if is_python(path) {
                texts.push_back(String::from_utf8_lossy(&bytes).into_owned());
            }
            out.insert(name.clone(), bytes);
        }
    }
    out.into_iter().chain([("main.py".to_owned(), first)]).collect()
}

/// Whether a text names a file, in quotes and with folders or without the first slash.
fn is_named(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(k, _)| {
        let before = text[..k].trim_end_matches('/').chars().next_back();
        let after = text[k + name.len()..].chars().next();
        [before, after].iter().all(|c| matches!(c, Some('"' | '\'')))
    })
}

/// The first names of the modules that a text imports.
fn imports(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in text.lines().flat_map(|l| l.split(';')) {
        let line = line.split('#').next().unwrap_or("").trim_start();
        let names = if let Some(rest) = line.strip_prefix("import ") {
            rest.split(',').collect()
        } else if let Some(rest) = line.strip_prefix("from ") {
            vec![rest]
        } else {
            continue;
        };
        let first = |n: &str| {
            let name = n.split_whitespace().next()?.split('.').next()?;
            (!name.is_empty()).then(|| name.to_owned())
        };
        out.extend(names.into_iter().filter_map(first));
    }
    out
}

/// Python files and what they may read in a folder and below, by their names from there.
fn files(folder: &Path) -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    let here = if folder.as_os_str().is_empty() { Path::new(".") } else { folder };
    let mut folders = vec![(here.to_owned(), String::new(), 0)];
    let mut looked = 0;
    while let Some((folder, before, deep)) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            looked += 1;
            if looked > MANY {
                return out;
            }
            let path = entry.path();
            let Ok(name) = entry.file_name().into_string() else { continue };
            let is_folder = path.is_dir();
            if name.starts_with(['.', '_']) && name != "__init__.py" {
                continue;
            }
            if is_folder && deep < DEEP {
                folders.push((path, format!("{before}{name}/"), deep + 1));
            } else if !is_folder {
                let end = name.rsplit_once('.').map(|e| e.1.to_ascii_lowercase());
                let is_it =
                    end.is_some_and(|e| e == "py" || e == "mpy" || DATA.contains(&e.as_str()));
                if is_it {
                    out.insert(format!("{before}{name}"), path);
                }
            }
        }
    }
    out
}

/// So many bytes of a file go at a time, as MicroPython's own tool does it.
const PIECE: usize = 256;
/// Seconds on the board that it has for an answer, and how often all of it is tried.
const PATIENCE: f64 = 8.0;
const TRIES: u32 = 3;
/// How often it is looked at what it said, in seconds.
pub(super) const LOOKS: f64 = 2e-3;
/// Keys that a person would press together with Ctrl: C, A, B and D.
const STOP: &[u8] = b"\r\x03\x03";
const RAW: &[u8] = b"\x01";
const FRIENDLY: &[u8] = b"\x02";
const DO: u8 = 4;

/// Puts files onto a processor that runs MicroPython.
#[derive(Clone, Debug)]
pub(super) struct Teacher {
    pub part: u32,
    scripts: Vec<Script>,
    /// What is said next, and the end of the answer to it.
    steps: VecDeque<(Vec<u8>, &'static [u8])>,
    count: usize,
    heard: Vec<u8>,
    since: f64,
    tries: u32,
}

/// How a word of Python writes these bytes.
fn quoted(bytes: &[u8]) -> String {
    let mut out = String::from("b'");
    for b in bytes {
        match b {
            b'\\' | b'\'' => out.extend(['\\', char::from(*b)]),
            b' '..=b'~' => out.push(char::from(*b)),
            _ => out += &format!("\\x{b:02x}"),
        }
    }
    out + "'"
}

impl Teacher {
    pub fn new(part: u32, scripts: &[Script], now: f64) -> Teacher {
        let steps = Teacher::steps(scripts);
        let (count, scripts) = (steps.len(), scripts.to_vec());
        Teacher { part, scripts, steps, count, heard: Vec::new(), since: now, tries: 1 }
    }

    fn steps(scripts: &[Script]) -> VecDeque<(Vec<u8>, &'static [u8])> {
        // First it only waits until the processor is ready.
        let mut out =
            VecDeque::from([(Vec::new(), &b">>> "[..]), (RAW.to_vec(), &b"exit\r\n>"[..])]);
        let mut tell = |text: String| {
            let mut bytes = text.into_bytes();
            bytes.push(DO);
            out.push_back((bytes, &b"\x04>"[..]));
        };
        let mut made = BTreeSet::new();
        tell("import os".into());
        for (name, bytes) in scripts {
            for (k, _) in name.match_indices('/') {
                if made.insert(&name[..k]) {
                    let folder = quoted(&name.as_bytes()[..k]);
                    tell(format!("try: os.mkdir({})\nexcept OSError: pass", &folder[1..]));
                }
            }
            tell(format!("f=open({},'wb')", &quoted(name.as_bytes())[1..]));
            for piece in bytes.chunks(PIECE) {
                tell(format!("f.write({})", quoted(piece)));
            }
            tell("f.close()".into());
        }
        out.push_back((FRIENDLY.to_vec(), b">>> "));
        // It begins anew, and runs `main.py`.
        out.push_back((vec![DO], b"soft reboot\r\n"));
        out
    }

    /// How much of it is done.
    pub fn done(&self) -> f64 {
        1.0 - self.steps.len() as f64 / self.count.max(1) as f64
    }

    /// Hears what the processor said and goes on. Gives what to say, and at the end what is left over
    /// for others to read.
    fn go_on(&mut self, now: f64, said: &[u8], is_held: bool) -> (Vec<u8>, Option<Vec<u8>>) {
        self.heard.extend(said);
        if is_held {
            self.since = now;
        }
        let end = |all: &[u8], end: &[u8]| {
            all.windows(end.len()).position(|w| w == end).map(|k| k + end.len())
        };
        let Some((_, wanted)) = self.steps.front() else { return (Vec::new(), Some(Vec::new())) };
        // A command that failed says why between two marks.
        if let Some(k) = end(&self.heard, wanted) {
            let answer: Vec<u8> = self.heard.drain(..k).collect();
            if *wanted == b"\x04>" {
                let why = answer.split(|b| *b == DO).nth(1).unwrap_or(&[]);
                if !why.is_empty() {
                    return (FRIENDLY.to_vec(), Some(fault(&String::from_utf8_lossy(why))));
                }
            }
            self.steps.pop_front();
            self.since = now;
            return match self.steps.front() {
                Some((next, _)) => (next.clone(), None),
                None => (Vec::new(), Some(std::mem::take(&mut self.heard))),
            };
        }
        if now - self.since < PATIENCE {
            return (Vec::new(), None);
        }
        if self.tries == TRIES {
            return (Vec::new(), Some(fault("it doesn't answer")));
        }
        self.tries += 1;
        self.since = now;
        self.heard.clear();
        self.steps = Teacher::steps(&self.scripts);
        // Whatever it does, it shall stop and listen.
        ([FRIENDLY, STOP].concat(), None)
    }
}

fn fault(why: &str) -> Vec<u8> {
    format!("The Python files couldn't be put on it: {}\r\n", why.trim()).into_bytes()
}

impl Live {
    /// Gives a processor its program with all that belongs to it, and starts it.
    pub fn begin(&mut self, part: u32, program: &Program) -> Result<(), String> {
        self.load(part, &program.firmware)?;
        self.teachers.retain(|t| t.part != part);
        if !program.scripts.is_empty() {
            self.teachers.push(Teacher::new(part, &program.scripts, self.time()));
        }
        Ok(())
    }

    /// How much of its files a processor has, in percent, while it gets some.
    pub(super) fn learnt(&self, part: u32) -> Option<u8> {
        self.teachers.iter().find(|t| t.part == part).map(|t| (100.0 * t.done()) as u8)
    }

    /// Goes on with putting files onto processors.
    pub(super) fn teach(&mut self) {
        let now = self.time();
        let brains = &mut self.host.world.brains;
        let left = &mut self.left;
        self.teachers.retain_mut(|t| {
            let Some(brain) = brains.iter_mut().find(|b| b.part == t.part) else { return false };
            let said = brain.said(now);
            let (says, end) = t.go_on(now, &said, brain.is_held());
            if !says.is_empty() {
                brain.hear(now, &says);
            }
            match end {
                Some(rest) => left.push((t.part, rest)),
                None => return true,
            }
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_brings_what_it_needs() {
        let folder = std::env::temp_dir().join(format!("ecad-python-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("lib/net")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
        write(
            "lamp.py",
            "import time, ssd1306\nfrom net.web import serve  # and other\nopen('/page.html')\n",
        );
        write("lib/ssd1306.py", "import framebuf\n");
        write("lib/net/web.py", "import helper\n");
        write("lib/net/__init__.py", "");
        write("helper.py", "");
        write("other.py", "");
        write("page.html", "<p>");
        write("bill.csv", "");
        let names: Vec<String> =
            scripts(&folder.join("lamp.py")).into_iter().map(|s| s.0).collect();
        std::fs::remove_dir_all(&folder).unwrap();
        let wanted = [
            "helper.py",
            "lib/net/__init__.py",
            "lib/net/web.py",
            "lib/ssd1306.py",
            "page.html",
            "main.py",
        ];
        assert_eq!(names, wanted);
    }

    #[test]
    fn bytes_are_written_as_python_reads_them() {
        assert_eq!(quoted(b"it's\\\n\xFF~"), r"b'it\'s\\\x0a\xff~'");
    }

    /// A processor that answers as MicroPython does gets all of a file, piece by piece.
    #[test]
    fn a_file_arrives_whole() {
        let text: Vec<u8> = (0..=255).cycle().take(1000).collect();
        let mut t = Teacher::new(0, &[("lib/a.py".into(), text)], 0.0);
        let mut told = t.go_on(0.0, b"boot\r\n>>> ", false).0;
        assert_eq!(told, RAW);
        told = t.go_on(0.0, b"raw REPL; CTRL-B to exit\r\n>", false).0;
        let mut writes = 0;
        let rest = loop {
            let answer: &[u8] = match told.as_slice() {
                FRIENDLY => b"\r\n>>> ",
                [DO] => b"\r\nMPY: soft reboot\r\nhello",
                _ => {
                    writes += usize::from(told.starts_with(b"f.write("));
                    b"OK256\r\n\x04\x04>"
                }
            };
            match t.go_on(0.0, answer, false) {
                (_, Some(rest)) => break rest,
                (next, None) => told = next,
            }
        };
        assert_eq!((writes, rest.as_slice()), (4, &b"hello"[..]));
    }

    #[test]
    fn a_full_flash_is_told() {
        let mut t = Teacher::new(0, &[("a.py".into(), vec![1])], 0.0);
        t.go_on(0.0, b">>> ", false);
        t.go_on(0.0, b"exit\r\n>", false);
        let (_, end) = t.go_on(0.0, b"OK\x04OSError: 28\r\n\x04>", false);
        assert_eq!(end.unwrap(), b"The Python files couldn't be put on it: OSError: 28\r\n");
    }
}
