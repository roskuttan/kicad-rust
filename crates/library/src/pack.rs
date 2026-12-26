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
//! A newer form begins with `ECADPACK2\n` and has a check sum (SHA-256, 32 bytes) of the index and of
//! each piece after the lengths. Its index also says what the pack is called, under which licence it
//! may be used and whom to thank. A pack elsewhere is read by its beginning and then piece by piece,
//! see [`crate::outside`].
//!
//! The index is text: tables, their columns, and the values in them, divided by control characters.
//! Written by columns, it becomes a third smaller.

use crate::outside::Far;
use crate::{SymbolInfo, SymbolLibrary, skim};
use ecad_sexpr::{Doc, Kind, Style};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Error, ErrorKind, Read, Result};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

const MAGIC: &[u8] = b"ECADPACK1\n";
const CHECKED: &[u8] = b"ECADPACK2\n";
/// More pieces than any pack has.
const MOST: usize = 1 << 20;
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
    pieces: Vec<Piece>,
    /// Empty for those of the program, which are told elsewhere.
    pub about: About,
    pub symbols: Vec<PackedLibrary>,
    pub footprints: Vec<PackedLibrary>,
}

/// Still compressed.
enum Piece {
    Here(&'static [u8]),
    /// The piece of this number in a pack elsewhere.
    Far(Arc<Far>, usize),
}

/// What people have to know about a pack before they use or share it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct About {
    pub name: String,
    pub licence: String,
    pub credits: String,
}

impl std::fmt::Debug for Pack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pack({}, {} pieces)", self.about.name, self.pieces.len())
    }
}

/// The beginning of a pack: where its pieces are, and what they must add up to.
pub(crate) struct Head {
    /// Length of the index, then of each piece.
    lengths: Vec<usize>,
    /// Of the same ones. Empty in the old form.
    sums: Vec<[u8; 32]>,
    /// Where the index begins.
    index: usize,
}

impl Head {
    /// `None` if more of the file is needed.
    pub(crate) fn read(bytes: &[u8]) -> Result<Option<Head>> {
        let begins = |magic: &[u8]| bytes.starts_with(magic);
        if bytes.len() >= MAGIC.len() && !begins(MAGIC) && !begins(CHECKED) {
            return Err(Error::new(ErrorKind::InvalidData, "this is not a pack of parts"));
        }
        let number = |i: usize| {
            let at = MAGIC.len() + 4 * i;
            let four = bytes.get(at..at + 4)?;
            Some(u32::from_le_bytes([four[0], four[1], four[2], four[3]]) as usize)
        };
        let (Some(index), Some(count)) = (number(0), number(1)) else {
            return Ok(None);
        };
        if count > MOST {
            return Err(broken());
        }
        let lengths = (0..count).map(|i| number(i + 2));
        let Some(lengths) = std::iter::once(Some(index)).chain(lengths).collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let from = MAGIC.len() + 4 * (count + 2);
        if begins(MAGIC) {
            return Ok(Some(Head { lengths, sums: Vec::new(), index: from }));
        }
        let to = from + 32 * lengths.len();
        let Some(sums) = bytes.get(from..to) else {
            return Ok(None);
        };
        let sums = sums.chunks_exact(32).map(|s| s.try_into().expect("32 of them")).collect();
        Ok(Some(Head { lengths, sums, index: to }))
    }

    /// Where the pieces begin.
    pub(crate) fn end(&self) -> usize {
        self.index + self.lengths[0]
    }

    pub(crate) fn count(&self) -> usize {
        self.lengths.len() - 1
    }

    /// The whole file.
    pub(crate) fn length(&self) -> usize {
        self.index + self.lengths.iter().sum::<usize>()
    }

    /// From where to where a piece is in the file.
    pub(crate) fn place(&self, piece: usize) -> (usize, usize) {
        let from = self.index + self.lengths[..=piece].iter().sum::<usize>();
        (from, from + self.lengths[piece + 1])
    }

    /// Whether these are the bytes of a piece. 0 is the index, the first piece is 1.
    pub(crate) fn fits(&self, number: usize, bytes: &[u8]) -> bool {
        self.lengths[number] == bytes.len()
            && self.sums.get(number).is_none_or(|s| s[..] == Sha256::digest(bytes)[..])
    }

    /// Whether changes in the file would be seen.
    pub(crate) fn is_checked(&self) -> bool {
        !self.sums.is_empty()
    }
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
pub fn built_in() -> &'static Arc<Pack> {
    static PACK: OnceLock<Arc<Pack>> = OnceLock::new();
    PACK.get_or_init(|| {
        let open = |bytes| Pack::open(bytes).expect("the program's own libraries are whole");
        Arc::new(open(KICAD).and(open(SHEETS)))
    })
}

/// Only KiCad's libraries, to compare other parts with.
pub fn of_kicad() -> &'static Pack {
    static PACK: OnceLock<Pack> = OnceLock::new();
    PACK.get_or_init(|| Pack::open(KICAD).expect("the program's own libraries are whole"))
}

pub(crate) fn broken() -> Error {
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
        let head = Head::read(bytes)?.ok_or_else(broken)?;
        if head.length() > bytes.len() {
            return Err(broken());
        }
        let piece = |i| {
            let (from, to) = head.place(i);
            let piece = &bytes[from..to];
            head.fits(i + 1, piece).then_some(Piece::Here(piece)).ok_or_else(broken)
        };
        let pieces = (0..head.count()).map(piece).collect::<Result<Vec<_>>>()?;
        Pack::with(&head, bytes, pieces)
    }

    /// One of which only the beginning is here.
    pub(crate) fn open_far(far: Arc<Far>, bytes: &[u8]) -> Result<Pack> {
        let pieces = (0..far.head.count()).map(|i| Piece::Far(far.clone(), i)).collect();
        Pack::with(&far.head, bytes, pieces)
    }

    fn with(head: &Head, bytes: &[u8], pieces: Vec<Piece>) -> Result<Pack> {
        let index = bytes.get(head.index..head.end()).ok_or_else(broken)?;
        if !head.fits(0, index) {
            return Err(broken());
        }
        let index = unpack(index)?;
        let mut tables = index.split(TABLE);
        let mut table = || read_table(tables.next().unwrap_or(""), head.count());
        let (symbols, footprints) = (table()?, table()?);
        let mut about = tables.next().unwrap_or("").split(VALUE);
        let mut text = || about.next().unwrap_or("").to_owned();
        let about = About { name: text(), licence: text(), credits: text() };
        Ok(Pack { pieces, about, symbols, footprints })
    }

    /// The text of a piece, which has many parts.
    fn piece(&self, i: usize) -> Result<String> {
        match &self.pieces[i] {
            Piece::Here(bytes) => unpack(bytes),
            Piece::Far(far, i) => unpack(&far.piece(*i)?),
        }
    }

    /// Whether a part can be read without loading it first.
    pub(crate) fn is_here(&self, part: &Packed) -> bool {
        match &self.pieces[part.piece] {
            Piece::Here(_) => true,
            Piece::Far(far, i) => far.has(*i),
        }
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
    // Of nothing, there is still one empty text.
    let count = rows[0].clone().filter(|l| !l.is_empty()).count();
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
    about: About,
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
    pub fn new(about: About) -> Packer {
        Packer { about, ..Packer::default() }
    }

    /// Adds a library of symbols, given as files.
    pub fn add_symbols(
        &mut self,
        name: &str,
        description: &str,
        files: &[PathBuf],
    ) -> std::result::Result<(), crate::LibraryError> {
        self.add_symbol_library(name, description, &SymbolLibrary::open(name, files)?)
    }

    /// The same for one that is open already.
    pub fn add_symbol_library(
        &mut self,
        name: &str,
        description: &str,
        library: &SymbolLibrary,
    ) -> std::result::Result<(), crate::LibraryError> {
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
        let read = |path: &PathBuf| {
            let own = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            Ok((own, std::fs::read_to_string(path)?))
        };
        self.add_footprint_texts(name, description, files.iter().map(read))
    }

    /// The same with names and texts instead of files.
    pub fn add_footprint_texts(
        &mut self,
        name: &str,
        description: &str,
        all: impl IntoIterator<Item = Result<(String, String)>>,
    ) -> Result<()> {
        self.footprints.library(name, description);
        for footprint in all {
            let (own, text) = footprint?;
            let info = SymbolInfo { name: own.clone(), ..skim(&text) };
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
        let about = [&self.about.name, &self.about.licence, &self.about.credits];
        let about = about.map(|t| plain(t)).join(&VALUE.to_string());
        let index = [self.symbols.write(), self.footprints.write(), about];
        let index = index.join(&TABLE.to_string());
        let mut all: Vec<&str> = vec![&index];
        all.extend(self.pieces.iter().map(String::as_str));
        let all: Vec<Vec<u8>> = all.into_par_iter().map(|p| compress(p.as_bytes())).collect();
        let mut out = CHECKED.to_vec();
        let mut number = |n: usize| out.extend((n as u32).to_le_bytes());
        number(all[0].len());
        number(all.len() - 1);
        all[1..].iter().for_each(|p| number(p.len()));
        all.iter().for_each(|p| out.extend(Sha256::digest(p)));
        out.extend(all.concat());
        out
    }
}

/// A way to compress for [`Packer::write`] that needs no C. The files are larger than those of the
/// program's own packs, which are made once with the best that there is.
pub fn compress(piece: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(piece, ruzstd::encoding::CompressionLevel::Fastest)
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
