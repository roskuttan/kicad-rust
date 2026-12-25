//! Writes an import as files KiCad 10 and newer read.

mod board;
mod project;
mod rules;
mod schematic;
mod text;

pub use board::library_docs as footprint_docs;
pub use project::write as project;
pub use schematic::{pages, symbol_doc};
pub use text::Text;

use crate::Import;
use crate::board::TitleBlock;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// The files of a project, by their place in its folder.
#[derive(Clone, Debug, Default)]
pub struct Written {
    /// The project's name, so also that of its main files.
    pub name: String,
    pub files: BTreeMap<PathBuf, Vec<u8>>,
}

impl Written {
    fn add(&mut self, path: impl Into<PathBuf>, content: impl Into<Vec<u8>>) {
        self.files.insert(path.into(), content.into());
    }

    pub fn text(&self, path: impl AsRef<Path>) -> Option<&str> {
        std::str::from_utf8(self.files.get(path.as_ref())?).ok()
    }

    /// Puts the files into `folder`, which must not exist yet or be empty.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        if folder.read_dir().is_ok_and(|mut all| all.next().is_some()) {
            let there = format!("{} is not empty", folder.display());
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, there));
        }
        for (path, content) in &self.files {
            let path = folder.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, content)?;
        }
        Ok(())
    }
}

impl Import {
    /// All files of the project.
    pub fn write(&self) -> Written {
        let name = file_name(&self.name);
        let mut out = Written { name: name.clone(), files: BTreeMap::new() };
        out.add(format!("{name}.kicad_pro"), project::write(self, &name));
        if let Some(s) = &self.schematic {
            for (file, content) in schematic::pages(s, &name) {
                out.add(file, content);
            }
            if !s.symbols.is_empty() {
                out.add(format!("{name}.kicad_sym"), schematic::library(&s.symbols));
                let table = format!(
                    "(sym_lib_table\n  (version 7)\n  (lib (name {n})(type \"KiCad\")(uri {u})(options \"\")(descr \"\"))\n)\n",
                    n = text::quoted(&library_name(&name)),
                    u = text::quoted(&format!("${{KIPRJMOD}}/{name}.kicad_sym")),
                );
                out.add("sym-lib-table", table);
            }
            if let Some(frame) = &s.frame {
                out.add(FRAME, frame.as_str());
            }
        }
        if let Some(b) = &self.board {
            out.add(format!("{name}.kicad_pcb"), board::write(b));
        }
        if let Some(b) = self.board.as_ref().or(self.footprints.as_ref()) {
            let footprints = board::library(b);
            let mut table = String::from("(fp_lib_table\n  (version 7)\n");
            let mut last = "";
            for (library, footprint, content) in &footprints {
                if library != last {
                    table += &format!(
                        "  (lib (name {n})(type \"KiCad\")(uri {u})(options \"\")(descr \"\"))\n",
                        n = text::quoted(library),
                        u = text::quoted(&format!("${{KIPRJMOD}}/{}.pretty", file_name(library))),
                    );
                    last = library;
                }
                let file = format!("{}.kicad_mod", file_name(footprint));
                out.add(
                    Path::new(&format!("{}.pretty", file_name(library))).join(file),
                    content.as_str(),
                );
            }
            if !footprints.is_empty() {
                out.add("fp-lib-table", table + ")\n");
            }
        }
        if let Some(rules) = rules::write(&self.rules) {
            out.add(format!("{name}.kicad_dru"), rules);
        }
        for (file, content) in &self.models {
            out.add(Path::new(MODELS).join(file), content.as_slice());
        }
        out
    }
}

/// The page frame of the schematic.
const FRAME: &str = "page.kicad_wks";

/// A name of a library or of something in one. Some letters have a meaning in links.
pub fn library_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        match c {
            '\\' => out += "{backslash}",
            '<' => out += "{lt}",
            '>' => out += "{gt}",
            ':' => out += "{colon}",
            '"' => out += "{dblquote}",
            '\n' | '\r' => {}
            c => out.push(c),
        }
    }
    out
}

fn title_block(out: &mut Text, t: &TitleBlock) {
    if *t == TitleBlock::default() {
        return;
    }
    out.open("title_block");
    let lines =
        [("title", &t.title), ("date", &t.date), ("rev", &t.revision), ("company", &t.company)];
    for (name, text) in lines.iter().filter(|(_, t)| !t.is_empty()) {
        out.str_of(name, text);
    }
    for (i, text) in t.comments.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
        out.open("comment").word(&(i + 1).to_string()).str(text).close();
    }
    out.close();
}

/// Bytes as letters, in lines of the usual length.
fn base64(data: &[u8]) -> Vec<String> {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let letters = |c: &[u8]| {
        let n = c.iter().fold(0, |n, b| n << 8 | *b as u32) << (8 * (3 - c.len()));
        [18, 12, 6, 0].map(|s| LETTERS[(n >> s) as usize & 63] as char)
    };
    let line = |c: &[u8]| {
        let mut line: String = c.chunks(3).flat_map(letters).collect();
        let missing = (3 - c.len() % 3) % 3;
        line.truncate(line.len() - missing);
        line + &"=".repeat(missing)
    };
    data.chunks(57).map(line).collect()
}

/// The folder for 3D models.
const MODELS: &str = "models";

/// A name without what file systems do not allow.
pub fn file_name(name: &str) -> String {
    let bad = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    let clean: String = name.trim().chars().map(|c| if bad(c) { '_' } else { c }).collect();
    let clean = clean.trim_end_matches(['.', ' ']);
    if clean.is_empty() { "unnamed".to_owned() } else { clean.to_owned() }
}
