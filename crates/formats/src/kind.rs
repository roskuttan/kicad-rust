//! Tells what a file is without turning it into anything.

use crate::{find, orcad, read_library, twin};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// What a file is good for.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Kind {
    Design(Files),
    /// A library of parts, which [`read_library`] can read.
    Library,
    /// A schematic or board that opens as it is.
    Own,
    /// A file of a program that we cannot read, by the name of the program.
    Other(&'static str),
}

/// Which files belong to a design besides the one that was asked for.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Files {
    /// They come along when it is imported.
    pub with: Vec<PathBuf>,
    /// Lower for those that can be expected to bring others along: projects, then boards.
    pub order: u8,
}

/// The endings of parts libraries.
const LIBRARIES: &[&str] =
    &["schlib", "pcblib", "intlib", "lbr", "olb", "elibz", "elibz2", "esym", "efoo", "dra"];

/// Endings that only one program has, or that say something else in the files we know.
const OTHERS: &[(&str, &str)] = &[
    ("brd", "Allegro"),
    ("mcm", "Allegro"),
    ("max", "OrCAD Layout"),
    ("dip", "DipTrace"),
    ("dch", "DipTrace"),
    ("ddb", "Protel 99"),
    ("cpa", "CADSTAR"),
    ("csa", "CADSTAR"),
    ("t3001", "TARGET 3001!"),
    ("lay", "Sprint-Layout"),
    ("lay6", "Sprint-Layout"),
    ("fzz", "Fritzing"),
    ("pdsprj", "Proteus"),
    ("pdsbak", "Proteus"),
    ("ewprj", "Ultiboard"),
    ("ms14", "Multisim"),
];

/// What is known by how a file begins, for endings that many programs use.
const STARTS: &[(&[u8], &str)] = &[
    (b"!PADS-", "PADS"),
    (b"*PADS", "PADS"),
    (b"\0\xfe", "PADS"),
    (b"ACCEL_ASCII", "P-CAD"),
    (b"Personal CAD Systems", "P-CAD"),
    (b"v 19", "gEDA"),
    (b"v 20", "gEDA"),
    (b"PCB FILE", "Protel Autotrax"),
];

const HEAD: u64 = 1 << 16;

/// Looks at a file. `None` if it has nothing to do with boards, as far as we know.
pub fn kind(path: &Path) -> io::Result<Option<Kind>> {
    let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let head = || {
        let mut head = Vec::new();
        File::open(path)?.take(HEAD).read_to_end(&mut head)?;
        io::Result::Ok(head)
    };
    let folder = path.parent().unwrap_or(Path::new(""));
    let kind = match ending.as_str() {
        "prjpcb" | "schdoc" | "pcbdoc" | "cmpcbdoc" | "cspcbdoc" | "swpcbdoc" => {
            let look = ecad_altium::look(&fs::read(path)?);
            let order = look.as_ref().map_or(0, |(kind, _)| *kind as u8);
            let with = look.into_iter().flat_map(|(_, files)| files);
            let with = with.filter_map(|f| find(folder, &f)).collect();
            Kind::Design(Files { with, order })
        }
        "sch" | "brd" => {
            let head = head()?;
            let is_board = ending == "brd";
            if ecad_cadence::is_one(&head) {
                let with = orcad::partner(path, &fs::read(path)?).map(|p| p.0);
                Kind::Design(Files { with: with.into_iter().collect(), order: 2 })
            } else if ecad_eagle::is_one(&head) {
                let twin = path.with_extension("sch");
                let twin = twin.file_name().filter(|_| is_board).unwrap_or_default();
                let with = find(folder, &twin.to_string_lossy()).into_iter().collect();
                Kind::Design(Files { with, order: if is_board { 1 } else { 2 } })
            } else if head.starts_with(b"EESchema") || head.starts_with(b"PCBNEW") {
                Kind::Own
            } else {
                Kind::Other(other(&ending, &head).unwrap_or("another program"))
            }
        }
        "kicad_sch" | "kicad_pcb" => Kind::Own,
        "epro" | "epro2" | "epcb" | "esch" => Kind::Design(Files::default()),
        "json" => {
            // Many programs write such files, and some are large.
            let head = head()?;
            if !head.windows(9).any(|w| w == b"\"docType\"") {
                return Ok(None);
            }
            return both(path);
        }
        "zip" => return both(path),
        e if LIBRARIES.contains(&e) => Kind::Library,
        // Our own program writes such files for routers, and Proteus calls its schematics so.
        "dsn" if head()?.starts_with(&[0xd0, 0xcf]) => {
            let data = fs::read(path)?;
            match orcad::parts_of(path, &data) {
                Some(mut with) => {
                    with.extend(orcad::partner(path, &data).map(|p| p.0));
                    Kind::Design(Files { with, order: 1 })
                }
                None => Kind::Other("another program"),
            }
        }
        "dsn" if head()?.starts_with(b"ISIS SCHEMATIC FILE") => Kind::Other("Proteus"),
        "opj" => {
            let data = fs::read(path)?;
            let with = orcad::schematic_of(folder, &data).into_iter().collect();
            Kind::Design(Files { with, order: 0 })
        }
        "pcb" | "asc" | "txt" if ecad_pads::is_one(&head()?) => {
            Kind::Design(Files { order: 1, ..Files::default() })
        }
        "pcb" | "asc" | "txt" => match other(&ending, &head()?) {
            Some(program) => Kind::Other(program),
            None if ending == "pcb" => Kind::Other("another program"),
            None => return Ok(None),
        },
        _ => match OTHERS.iter().find(|(e, _)| *e == ending) {
            Some((_, program)) => Kind::Other(program),
            None => return Ok(None),
        },
    };
    Ok(Some(kind))
}

/// Of files that can hold designs or parts.
fn both(path: &Path) -> io::Result<Option<Kind>> {
    let data = fs::read(path)?;
    if ecad_easyeda::has_design(&data) {
        let with: Vec<_> = twin(path, &data).map(|(_, other, _)| other).into_iter().collect();
        return Ok(Some(Kind::Design(Files { with, order: 0 })));
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    Ok(read_library(&name, &data).map(|_| Kind::Library))
}

fn other(ending: &str, head: &[u8]) -> Option<&'static str> {
    let start = STARTS.iter().find(|(s, _)| head.starts_with(s)).map(|(_, program)| *program);
    let by_ending = || OTHERS.iter().find(|(e, _)| *e == ending).map(|(_, program)| *program);
    start.or_else(by_ending)
}
