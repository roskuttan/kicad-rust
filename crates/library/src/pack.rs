//! Many libraries in one small file, from which single parts can be taken quickly.
//!
//! The file is made of pieces, each compressed by itself with zstd. The first one is the index: it
//! has all that a search needs, so that nothing else has to be read before a part is chosen.
//!
//! ```text
//! "ECADPACK1\n"  length of the index (u32)  number of pieces (u32)  their lengths (u32 each)
//! index  piece  piece ...
//! ```
//!
//! The index is text: tables, their columns, and the values in them, divided by control characters.
//! Written by columns, it becomes a third smaller.

use crate::{SymbolInfo, SymbolLibrary, skim};
use ecad_sexpr::{Doc, Kind, Style};
use std::collections::HashMap;
use std::io::{Error, ErrorKind, Read, Result};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MAGIC: &[u8] = b"ECADPACK1\n";
const TABLE: char = '\u{1d}';
const COLUMN: char = '\u{1e}';
const VALUE: char = '\u{1f}';
/// A piece ends with the part that makes it at least this long. Shorter ones are read faster,
/// longer ones become smaller.
const PIECE: usize = 1 << 22;
/// A damaged file must not fill the memory.
const LONGEST: u64 = 1 << 28;

/// KiCad's libraries.
static KICAD: &[u8] = include_bytes!("../data/parts.pack");
/// Parts made from the data sheets of their makers, see `docs/notes/datasheets.md`.
static SHEETS: &[u8] = include_bytes!("../data/sheets.pack");

/// A file of libraries.
pub struct Pack {
    /// Each still compressed.
    pieces: Vec<&'static [u8]>,
    pub symbols: Vec<PackedLibrary>,
    pub footprints: Vec<PackedLibrary>,
}

/// A library in a pack.
pub struct PackedLibrary {
    pub name: String,
    pub description: String,
    pub parts: Vec<Packed>,
    by_name: HashMap<String, usize>,
}

/// A symbol or footprint in a pack.
pub struct Packed {
    /// As files write it.
    pub name: String,
    pub info: SymbolInfo,
    /// The piece, and from where to where it is there.
    piece: usize,
    from: usize,
    to: usize,
}

impl PackedLibrary {
    fn new(name: String, description: String, parts: Vec<Packed>) -> PackedLibrary {
        let by_name = parts.iter().enumerate().map(|(i, p)| (p.name.clone(), i)).collect();
        PackedLibrary { name, description, parts, by_name }
    }

    pub fn find(&self, name: &str) -> Option<&Packed> {
        self.by_name.get(name).map(|&i| &self.parts[i])
    }
}

/// The libraries that are part of the program: KiCad's, then those made from data sheets.
pub fn built_in() -> &'static Pack {
    static PACK: OnceLock<Pack> = OnceLock::new();
    PACK.get_or_init(|| {
        let open = |bytes| Pack::open(bytes).expect("the program's own libraries are whole");
        open(KICAD).and(open(SHEETS))
    })
}

/// Only KiCad's libraries, to compare other parts with.
pub fn of_kicad() -> &'static Pack {
    static PACK: OnceLock<Pack> = OnceLock::new();
    PACK.get_or_init(|| Pack::open(KICAD).expect("the program's own libraries are whole"))
}

fn broken() -> Error {
    Error::new(ErrorKind::InvalidData, "the file of libraries is damaged")
}

fn unpack(bytes: &[u8]) -> Result<String> {
    let reader = ruzstd::decoding::StreamingDecoder::new(bytes).map_err(|_| broken())?;
    let mut text = String::new();
    reader.take(LONGEST).read_to_string(&mut text)?;
    Ok(text)
}

impl Pack {
    pub fn open(bytes: &'static [u8]) -> Result<Pack> {
        let number = |i: usize| -> Result<usize> {
            let at = MAGIC.len() + 4 * i;
            let four = bytes.get(at..at + 4).ok_or_else(broken)?;
            Ok(u32::from_le_bytes([four[0], four[1], four[2], four[3]]) as usize)
        };
        if !bytes.starts_with(MAGIC) {
            return Err(broken());
        }
        let count = number(1)?;
        let mut at = MAGIC.len() + 4 * (count + 2);
        let mut next = |length: usize| {
            let from = at;
            at = from.checked_add(length).filter(|to| *to <= bytes.len()).ok_or_else(broken)?;
            Ok::<_, Error>((from, at))
        };
        let index = next(number(0)?)?;
        let piece = |(from, to): (usize, usize)| &bytes[from..to];
        let pieces = (0..count).map(|i| Ok(piece(next(number(i + 2)?)?)));
        let pieces = pieces.collect::<Result<Vec<_>>>()?;
        let index = unpack(&bytes[index.0..index.1])?;
        let mut tables = index.split(TABLE);
        let mut table = || read_table(tables.next().unwrap_or(""), count);
        Ok(Pack { pieces, symbols: table()?, footprints: table()? })
    }

    /// The text of a piece, which has many parts.
    fn piece(&self, i: usize) -> Result<String> {
        unpack(self.pieces[i])
    }

    /// Both as one, with the libraries of the other one last.
    fn and(mut self, mut other: Pack) -> Pack {
        let before = self.pieces.len();
        for library in other.symbols.iter_mut().chain(&mut other.footprints) {
            library.parts.iter_mut().for_each(|p| p.piece += before);
        }
        self.pieces.extend(other.pieces);
        self.symbols.extend(other.symbols);
        self.footprints.extend(other.footprints);
        self
    }

    /// The file of a part.
    pub fn text(&self, part: &Packed) -> Result<String> {
        let piece = self.piece(part.piece)?;
        Ok(piece.get(part.from..part.to).ok_or_else(broken)?.to_owned())
    }

    /// The files of all parts of a library, in order.
    pub fn texts(&self, library: &PackedLibrary) -> Result<Vec<String>> {
        let mut open: Option<(usize, String)> = None;
        let mut out = Vec::with_capacity(library.parts.len());
        for part in &library.parts {
            let piece = match open.take().filter(|(i, _)| *i == part.piece) {
                Some((_, piece)) => piece,
                None => self.piece(part.piece)?,
            };
            out.push(piece.get(part.from..part.to).ok_or_else(broken)?.to_owned());
            open = Some((part.piece, piece));
        }
        Ok(out)
    }
}

/// The columns of a table of parts. A library is given by its number.
const COLUMNS: usize = 16;

fn read_table(text: &str, pieces: usize) -> Result<Vec<PackedLibrary>> {
    let mut columns = text.split(COLUMN).map(|c| c.split(VALUE));
    let mut column = || columns.next().ok_or_else(broken);
    let (names, descriptions) = (column()?, column()?);
    let mut parts: Vec<Vec<Packed>> = names.clone().map(|_| Vec::new()).collect();
    let mut rows = (0..COLUMNS).map(|_| column()).collect::<Result<Vec<_>>>()?;
    let count = rows[0].clone().count();
    for _ in 0..count {
        let mut value = {
            let mut rows = rows.iter_mut();
            move || rows.next().and_then(|r| r.next()).ok_or_else(broken)
        };
        let number = |text: &str| text.parse::<usize>().map_err(|_| broken());
        let library = number(value()?)?;
        let name = value()?.to_owned();
        let mut text = || value().map(str::to_owned);
        let part = Packed {
            info: SymbolInfo {
                name: text()?,
                description: text()?,
                keywords: text()?,
                reference: text()?,
                footprint: text()?,
                datasheet: text()?,
                footprint_filters: text()?.split_whitespace().map(str::to_owned).collect(),
                is_power: text()? == "1",
                units: number(&text()?)? as u32,
                pins: number(&text()?)?,
                based_on: Some(text()?).filter(|b| !b.is_empty()),
            },
            piece: number(&text()?)?,
            from: number(&text()?)?,
            to: number(&text()?)?,
            name,
        };
        if part.piece >= pieces {
            return Err(broken());
        }
        parts.get_mut(library).ok_or_else(broken)?.push(part);
    }
    let libraries = names.zip(descriptions).zip(parts);
    let library = |((n, d), p): ((&str, &str), _)| PackedLibrary::new(n.into(), d.into(), p);
    Ok(libraries.map(library).filter(|l| !l.name.is_empty()).collect())
}

/// Puts libraries together to a pack.
#[derive(Default)]
pub struct Packer {
    pieces: Vec<String>,
    symbols: Table,
    footprints: Table,
}

#[derive(Default)]
struct Table {
    names: Vec<String>,
    descriptions: Vec<String>,
    columns: [Vec<String>; COLUMNS],
}

impl Table {
    fn library(&mut self, name: &str, description: &str) {
        self.names.push(plain(name));
        self.descriptions.push(plain(description));
    }

    fn part(&mut self, name: &str, info: &SymbolInfo, place: (usize, usize, usize)) {
        let row = [
            (self.names.len() - 1).to_string(),
            name.to_owned(),
            info.name.clone(),
            info.description.clone(),
            info.keywords.clone(),
            info.reference.clone(),
            info.footprint.clone(),
            info.datasheet.clone(),
            info.footprint_filters.join(" "),
            (info.is_power as u32).to_string(),
            info.units.to_string(),
            info.pins.to_string(),
            info.based_on.clone().unwrap_or_default(),
            place.0.to_string(),
            place.1.to_string(),
            place.2.to_string(),
        ];
        for (column, value) in self.columns.iter_mut().zip(row) {
            column.push(plain(&value));
        }
    }

    fn write(&self) -> String {
        let join = |values: &Vec<String>| values.join(&VALUE.to_string());
        let columns = [&self.names, &self.descriptions].into_iter().chain(&self.columns);
        columns.map(join).collect::<Vec<_>>().join(&COLUMN.to_string())
    }
}

/// Without the characters that divide the values.
fn plain(text: &str) -> String {
    text.replace([TABLE, COLUMN, VALUE], " ")
}

impl Packer {
    /// Adds a library of symbols, given as files.
    pub fn add_symbols(
        &mut self,
        name: &str,
        description: &str,
        files: &[PathBuf],
    ) -> std::result::Result<(), crate::LibraryError> {
        let library = SymbolLibrary::open(name, files)?;
        self.symbols.library(name, description);
        for (symbol, text) in library.single_files() {
            let info = library.info(symbol)?;
            let place = self.place(&text);
            self.symbols.part(symbol, &info, place);
        }
        Ok(())
    }

    /// Adds a library of footprints, given as files.
    pub fn add_footprints(
        &mut self,
        name: &str,
        description: &str,
        files: &[PathBuf],
    ) -> Result<()> {
        self.footprints.library(name, description);
        for path in files {
            let text = std::fs::read_to_string(path)?;
            let own = path.file_stem().unwrap_or_default().to_string_lossy();
            let info = SymbolInfo { name: own.clone().into_owned(), ..skim(&text) };
            let text = without_ids(&text).map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
            let place = self.place(&tight(&text));
            self.footprints.part(&own, &info, place);
        }
        Ok(())
    }

    fn place(&mut self, text: &str) -> (usize, usize, usize) {
        if self.pieces.last().is_none_or(|p| p.len() >= PIECE) {
            self.pieces.push(String::new());
        }
        let i = self.pieces.len() - 1;
        let from = self.pieces[i].len();
        self.pieces[i].push_str(text);
        (i, from, self.pieces[i].len())
    }

    /// The file, compressed by this function, which has to give a zstd frame.
    pub fn write(&self, compress: impl Fn(&[u8]) -> Vec<u8> + Sync) -> Vec<u8> {
        use rayon::prelude::*;
        let index = [self.symbols.write(), self.footprints.write()].join(&TABLE.to_string());
        let mut all: Vec<&str> = vec![&index];
        all.extend(self.pieces.iter().map(String::as_str));
        let all: Vec<Vec<u8>> = all.into_par_iter().map(|p| compress(p.as_bytes())).collect();
        let mut out = MAGIC.to_vec();
        let mut number = |n: usize| out.extend((n as u32).to_le_bytes());
        number(all[0].len());
        number(all.len() - 1);
        all[1..].iter().for_each(|p| number(p.len()));
        out.extend(all.concat());
        out
    }
}

/// The same file without identifiers. A footprint gets new ones when it comes on a board, and they
/// would take more space here than all the rest.
pub fn without_ids(text: &str) -> std::result::Result<String, ecad_sexpr::Error> {
    let mut doc = Doc::parse(text)?;
    if doc.find(doc.root(), "group").is_some() {
        // Groups name their members by them.
        return Ok(text.to_owned());
    }
    let mut open = vec![doc.root()];
    while let Some(list) = open.pop() {
        doc.remove_where(list, |doc, c| doc.head(c) == Some("uuid"));
        open.extend(doc.children(list).filter(|&c| doc.kind(c) == Kind::List));
    }
    Ok(doc.write(Style::Normal))
}

/// The same file without the space that is there for people.
pub(crate) fn tight(text: &str) -> String {
    let mut out = String::with_capacity(text.len() / 2);
    let (mut in_text, mut after_slash, mut space) = (false, false, false);
    for c in text.chars() {
        if in_text {
            out.push(c);
            in_text = c != '"' || after_slash;
            after_slash = c == '\\' && !after_slash;
        } else if c.is_ascii_whitespace() {
            space = true;
        } else {
            if space && !matches!(c, '(' | ')') && !out.ends_with(['(', ')']) {
                out.push(' ');
            }
            space = false;
            in_text = c == '"';
            out.push(c);
        }
    }
    out
}

/// The files of a library's folder that have this ending, in order.
pub fn files(folder: &Path, ending: &str) -> Result<Vec<PathBuf>> {
    let all = std::fs::read_dir(folder)?.map(|f| Ok(f?.path())).collect::<Result<Vec<_>>>()?;
    let mut all: Vec<PathBuf> =
        all.into_iter().filter(|p| p.extension().is_some_and(|e| e == ending)).collect();
    all.sort();
    Ok(all)
}
