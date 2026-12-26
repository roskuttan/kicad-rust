use crate::footprints::packed;
use crate::pack::{Pack, tight};
use crate::{Libraries, Library, LibraryError};
use ecad_sexpr::markup::unescape;
use ecad_sexpr::{Doc, NodeId, Style};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// From this version on `~` is a text like any other. Before, it stood for an empty one.
const TILDE_IS_TEXT: u32 = 20250318;

/// All symbols of a library, read and ready to choose from.
#[derive(Clone, Debug)]
pub struct SymbolLibrary {
    pub name: String,
    files: Vec<File>,
    /// Where each symbol is, in the order of the library.
    symbols: Vec<(String, usize, NodeId)>,
    by_name: HashMap<String, usize>,
}

#[derive(Clone, Debug)]
struct File {
    path: PathBuf,
    doc: Doc,
    version: u32,
}

/// What a chooser shows of a symbol, and searches in.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SymbolInfo {
    /// As people read it.
    pub name: String,
    pub description: String,
    pub keywords: String,
    /// What references of this part start with, such as `R`.
    pub reference: String,
    pub footprint: String,
    pub datasheet: String,
    /// The names of footprints that fit, with `*` and `?`.
    pub footprint_filters: Vec<String>,
    pub is_power: bool,
    pub units: u32,
    /// Counts pins that stand for the same thing in another body style once.
    pub pins: usize,
    /// The symbol that this one is a variation of.
    pub based_on: Option<String>,
}

/// A symbol from a library, complete in itself: what it takes from another symbol is filled in.
#[derive(Clone, Debug)]
pub struct Symbol {
    /// `Library:Name`.
    pub id: String,
    /// The file it is from.
    pub path: PathBuf,
    /// A library with this one symbol.
    pub doc: Doc,
}

impl Library {
    /// Reads a symbol library: a file, or a folder of them.
    pub fn read_symbols(&self) -> Result<SymbolLibrary, LibraryError> {
        if let Some(pack) = &self.pack {
            let own = packed(&pack.symbols, self)?;
            let texts =
                pack.texts(own).map_err(|e| LibraryError::File(self.name.clone().into(), e))?;
            let mut library = SymbolLibrary::empty(&self.name);
            for (part, text) in own.parts.iter().zip(texts) {
                library.add_text(&packed_path(&self.name, &part.name), text)?;
            }
            return Ok(library);
        }
        let path = self.place()?;
        let failed = |e| LibraryError::File(path.to_owned(), e);
        let paths =
            if path.is_dir() { files_in(path).map_err(failed)? } else { vec![path.to_owned()] };
        SymbolLibrary::open(&self.name, &paths)
    }
}

fn read(path: &Path) -> Result<String, LibraryError> {
    let bytes = std::fs::read(path).map_err(|e| LibraryError::File(path.to_owned(), e))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The text of a `.lib` file of KiCad 5 or older as that of a `.kicad_sym` file. These have the
/// descriptions in a `.dcm` file beside them.
pub fn converted(path: &Path) -> Result<String, LibraryError> {
    let notes = read(&path.with_extension("dcm")).ok();
    let old = ecad_legacy::Library::parse(&read(path)?, notes.as_deref());
    Ok(old.map_err(|e| LibraryError::Old(path.to_owned(), e))?.write())
}

/// The files of a library that is a folder.
fn files_in(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let all = std::fs::read_dir(folder)?.filter_map(|f| Some(f.ok()?.path()));
    let mut paths: Vec<_> =
        all.filter(|p| p.extension().is_some_and(|e| e == "kicad_sym")).collect();
    paths.sort();
    Ok(paths)
}

/// What a chooser shows of a library that is a folder. Such libraries can be very large, so this
/// does not hold all their files at once.
fn infos_in_folder(
    library: &str,
    folder: &Path,
) -> Result<Vec<(String, SymbolInfo)>, LibraryError> {
    /// The symbols of a file that are complete, and the file itself if there are others.
    type Read = (Vec<(String, Option<SymbolInfo>)>, bool);
    let paths = files_in(folder).map_err(|e| LibraryError::File(folder.to_owned(), e))?;
    let read = |path: &PathBuf| -> Result<Read, LibraryError> {
        let file = SymbolLibrary::open(library, std::slice::from_ref(path))?;
        let names = file.names().map(|name| (name.to_owned(), file.info(name).ok()));
        let all: Vec<_> = names.collect();
        let lacks = all.iter().any(|(_, info)| info.is_none());
        Ok((all, lacks))
    };
    let read: Vec<Read> = paths.par_iter().map(read).collect::<Result<_, _>>()?;
    let at: HashMap<&str, usize> = read
        .iter()
        .enumerate()
        .flat_map(|(i, (all, _))| all.iter().map(move |(name, _)| (name.as_str(), i)))
        .collect();
    // Those that are based on symbols in other files, with these.
    let mut few = SymbolLibrary::empty(library);
    let mut taken: HashSet<usize> = HashSet::new();
    let mut next: Vec<usize> = (0..read.len()).filter(|&i| read[i].1).collect();
    while let Some(i) = next.pop() {
        if !taken.insert(i) {
            continue;
        }
        let first = few.symbols.len();
        few.add(&paths[i])?;
        let bases = (first..few.symbols.len()).filter_map(|s| few.based_on(s));
        next.extend(bases.filter_map(|b| at.get(b.as_str()).copied()));
    }
    let all = read.into_iter().flat_map(|(all, _)| all);
    let info = |(name, info): (String, Option<SymbolInfo>)| {
        let info = info.or_else(|| few.info(&name).ok())?;
        Some((name, info))
    };
    Ok(all.filter_map(info).collect())
}

/// A symbol of a library that is a folder, read with only the files that it needs. `None` if the
/// files are not called like their symbols.
fn symbol_in_folder(library: &str, folder: &Path, name: &str) -> Option<Symbol> {
    let mut few = SymbolLibrary::empty(library);
    let mut wanted = name.to_owned();
    while few.find(&wanted).is_none() {
        // A name from a file could lead elsewhere.
        if wanted.contains(['/', '\\']) {
            return None;
        }
        few.add(&folder.join(format!("{wanted}.kicad_sym"))).ok()?;
        match few.based_on(few.find(&wanted)?) {
            Some(base) => wanted = base,
            None => break,
        }
    }
    few.symbol(name).ok()
}

/// Only a name for messages.
fn packed_path(library: &str, name: &str) -> PathBuf {
    PathBuf::from(format!("{library}.kicad_symdir/{name}.kicad_sym"))
}

/// A symbol of a pack, read with only those that it is based on.
fn packed_symbol(library: &Library, pack: &Pack, name: &str) -> Result<Symbol, LibraryError> {
    let own = packed(&pack.symbols, library)?;
    let missing = |name: &str| LibraryError::NotFound {
        library: library.name.clone(),
        name: name.to_owned(),
    };
    // People write some characters as they are, not as `{slash}`.
    let find = |name: &str| {
        let same = || own.parts.iter().find(|p| p.info.name == unescape(name));
        own.find(name).or_else(same).ok_or_else(|| missing(name))
    };
    let mut chain = vec![find(name)?];
    while let Some(base) = &chain[chain.len() - 1].info.based_on {
        let next = find(base)?;
        if chain.iter().any(|p| p.name == next.name) {
            break;
        }
        chain.push(next);
    }
    let mut few = SymbolLibrary::empty(&library.name);
    for part in &chain {
        let path = packed_path(&library.name, &part.name);
        let text = pack.text(part).map_err(|e| LibraryError::File(path.clone(), e))?;
        few.add_text(&path, text)?;
    }
    few.symbol(&chain[0].name)
}

impl Library {
    /// Reads a single symbol. This is quick for libraries that are part of the program; of others
    /// it reads all. One from a pack outside may have to be loaded first.
    pub fn symbol(&self, name: &str) -> Result<Symbol, LibraryError> {
        match &self.pack {
            Some(pack) => packed_symbol(self, pack, name),
            None => {
                let folder = self.place()?;
                let single = folder.is_dir().then(|| symbol_in_folder(&self.name, folder, name));
                match single.flatten() {
                    Some(symbol) => Ok(symbol),
                    None => self.read_symbols()?.symbol(name),
                }
            }
        }
    }

    /// The symbols in this library by the names that files write, with what a chooser shows of
    /// them.
    pub fn symbol_infos(&self) -> Result<Vec<(String, SymbolInfo)>, LibraryError> {
        if let Some(pack) = &self.pack {
            let library = packed(&pack.symbols, self)?;
            return Ok(library.parts.iter().map(|p| (p.name.clone(), p.info.clone())).collect());
        }
        let place = self.place()?;
        if place.is_dir() {
            return infos_in_folder(&self.name, place);
        }
        let library = self.read_symbols()?;
        let info = |name: &str| Some((name.to_owned(), library.info(name).ok()?));
        Ok(library.names().filter_map(info).collect())
    }
}

impl Libraries {
    /// Reads a symbol, named `Library:Name`. To take many from a library of the project or the
    /// user, keep a [`SymbolLibrary`] instead: this reads the whole library each time.
    pub fn symbol(&self, id: &str) -> Result<Symbol, LibraryError> {
        let (library, name) = Libraries::find(&self.symbols, id)?;
        library.symbol(name)
    }
}

impl SymbolLibrary {
    fn empty(name: &str) -> SymbolLibrary {
        let (files, symbols, by_name) = (Vec::new(), Vec::new(), HashMap::new());
        SymbolLibrary { name: name.to_owned(), files, symbols, by_name }
    }

    /// Reads these files as one library called `name`.
    pub fn open(name: &str, paths: &[PathBuf]) -> Result<SymbolLibrary, LibraryError> {
        let mut library = SymbolLibrary::empty(name);
        for path in paths {
            library.add(path)?;
        }
        Ok(library)
    }

    /// Reads the text of a file as a library called `name`. `path` is only for messages.
    pub fn parse(name: &str, path: &Path, text: String) -> Result<SymbolLibrary, LibraryError> {
        let mut library = SymbolLibrary::empty(name);
        library.add_text(path, text)?;
        Ok(library)
    }

    fn add(&mut self, path: &Path) -> Result<(), LibraryError> {
        let is_old = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lib"));
        let text = if is_old { converted(path)? } else { read(path)? };
        self.add_text(path, text)
    }

    /// Adds the symbols of a file with this text.
    pub fn add_text(&mut self, path: &Path, text: String) -> Result<(), LibraryError> {
        let doc = Doc::parse(text).map_err(|e| LibraryError::Syntax(path.to_owned(), e))?;
        if doc.head(doc.root()) != Some("kicad_symbol_lib") {
            return Err(LibraryError::WrongFile(path.to_owned()));
        }
        for n in doc.find_all(doc.root(), "symbol") {
            let name = doc.arg(n, 0).map_or(String::new(), |a| doc.text(a).into_owned());
            // Some libraries that KiCad made to rescue old projects name themselves here too.
            let name = name.split_once(':').map_or(name.as_str(), |(_, own)| own).to_owned();
            self.by_name.entry(name.clone()).or_insert(self.symbols.len());
            self.symbols.push((name, self.files.len(), n));
        }
        let version = doc.find(doc.root(), "version").and_then(|v| doc.arg(v, 0));
        let version = version.and_then(|a| doc.raw(a).parse().ok()).unwrap_or(0);
        self.files.push(File { path: path.to_owned(), doc, version });
        Ok(())
    }

    /// Every symbol in a file of its own, without the space that is there for people.
    pub(crate) fn single_files(&self) -> impl Iterator<Item = (&str, String)> {
        self.symbols.iter().enumerate().map(|(i, (name, ..))| {
            let (doc, version, n) = self.at(i);
            let head = format!("(kicad_symbol_lib (version {version}))");
            let mut own = Doc::parse(head).expect("this is a list");
            let symbol = own.import(doc, n);
            own.append(own.root(), symbol);
            (name.as_str(), tight(&own.write(Style::Normal)))
        })
    }

    /// Whether the first symbol of a file is this one of the library, without any difference.
    pub fn is_same(&self, name: &str, file: &Doc) -> bool {
        let Some(i) = self.find(name) else { return false };
        let (doc, _, n) = self.at(i);
        let Some(other) = file.find(file.root(), "symbol") else { return false };
        let alone = |doc: &Doc, n| {
            let mut own = Doc::parse("()").expect("this is a list");
            let copy = own.import(doc, n);
            own.append(own.root(), copy);
            own
        };
        alone(doc, n).same_tokens(&alone(file, other))
    }

    /// The names of the symbols as files have them, which `symbol` and `info` take.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.symbols.iter().map(|(name, ..)| name.as_str())
    }

    fn find(&self, name: &str) -> Option<usize> {
        // People and old files write some characters as they are, not as `{slash}`.
        let same = || self.symbols.iter().position(|(n, ..)| unescape(n) == unescape(name));
        self.by_name.get(name).copied().or_else(same)
    }

    /// The symbol with all that it is based on, the most basic one last.
    fn chain(&self, name: &str) -> Result<Vec<usize>, LibraryError> {
        let missing = |name: &str| LibraryError::NotFound {
            library: self.name.clone(),
            name: name.to_owned(),
        };
        let mut chain = vec![self.find(name).ok_or_else(|| missing(name))?];
        let mut seen: HashSet<usize> = chain.iter().copied().collect();
        while let Some(base) = self.based_on(chain[chain.len() - 1]) {
            let next = self.find(&base).ok_or_else(|| missing(&base))?;
            if !seen.insert(next) {
                break;
            }
            chain.push(next);
        }
        Ok(chain)
    }

    fn based_on(&self, i: usize) -> Option<String> {
        let (doc, _, n) = self.at(i);
        Some(doc.text(doc.arg(doc.find(n, "extends")?, 0)?).into_owned())
    }

    fn at(&self, i: usize) -> (&Doc, u32, NodeId) {
        let (_, file, n) = &self.symbols[i];
        (&self.files[*file].doc, self.files[*file].version, *n)
    }

    /// What there is to know about a symbol, without making it.
    pub fn info(&self, name: &str) -> Result<SymbolInfo, LibraryError> {
        let chain = self.chain(name)?;
        let field = |names: &[&str]| {
            chain.iter().find_map(|&i| {
                let (doc, version, n) = self.at(i);
                let value = fields(doc, n).find(|(name, _)| names.contains(&&**name))?.1;
                Some(value).filter(|v| !is_empty(v, version))
            })
        };
        let field = |names: &[&str]| field(names).unwrap_or_default();
        let (doc, _, base) = self.at(chain[chain.len() - 1]);
        let mut info = SymbolInfo {
            name: unescape(&self.symbols[chain[0]].0),
            description: field(&["Description", "ki_description"]),
            keywords: field(&["ki_keywords"]),
            reference: field(&["Reference"]),
            footprint: field(&["Footprint"]),
            datasheet: field(&["Datasheet"]),
            footprint_filters: field(&["ki_fp_filters"]).split_whitespace().map(unescape).collect(),
            is_power: doc.find(base, "power").is_some(),
            units: 1,
            pins: doc.find_all(base, "pin").count(),
            based_on: self.based_on(chain[0]).map(|b| unescape(&b)),
        };
        for part in doc.find_all(base, "symbol") {
            let name = doc.arg(part, 0).map_or(String::new(), |a| doc.text(a).into_owned());
            let Some((_, unit, body)) = split_part_name(&name) else { continue };
            info.units = info.units.max(unit);
            if body < 2 {
                info.pins += doc.find_all(part, "pin").count();
            }
        }
        Ok(info)
    }

    /// Takes a symbol out of the library, with what it has from others filled in.
    pub fn symbol(&self, name: &str) -> Result<Symbol, LibraryError> {
        let chain = self.chain(name)?;
        let (own_name, file, _) = &self.symbols[chain[0]];
        let (base, _, n) = self.at(chain[chain.len() - 1]);
        let path = self.files[*file].path.clone();
        let version = self.at(chain[chain.len() - 1]).1;
        let head = format!("(kicad_symbol_lib (version {version}))");
        let mut doc = Doc::parse(head).map_err(|e| LibraryError::Syntax(path.clone(), e))?;
        let symbol = doc.import(base, n);
        doc.append(doc.root(), symbol);
        // Only a circle still has this here.
        doc.remove_where(symbol, |doc, c| doc.head(c) == Some("extends"));
        for &i in chain.iter().rev().skip(1) {
            let (source, version, n) = self.at(i);
            vary(&mut doc, symbol, source, n, version);
        }
        rename(&mut doc, symbol, own_name);
        Ok(Symbol { id: format!("{}:{own_name}", self.name), path, doc })
    }
}

/// Names and values of the fields.
fn fields(doc: &Doc, n: NodeId) -> impl Iterator<Item = (String, String)> + '_ {
    let texts = |p| {
        let mut texts = doc.args(p).filter(|&a| doc.raw(a) != "private");
        let mut next = || texts.next().map(|a| doc.text(a).into_owned());
        Some((next()?, next()?))
    };
    doc.find_all(n, "property").filter_map(texts)
}

fn is_empty(value: &str, version: u32) -> bool {
    value.is_empty() || (value == "~" && version < TILDE_IS_TEXT)
}

/// `LM358_2_1` is unit 2 in body style 1.
fn split_part_name(name: &str) -> Option<(&str, u32, u32)> {
    let (rest, body) = name.rsplit_once('_')?;
    let (rest, unit) = rest.rsplit_once('_')?;
    Some((rest, unit.parse().ok()?, body.parse().ok()?))
}

fn rename(doc: &mut Doc, symbol: NodeId, name: &str) {
    if let Some(a) = doc.arg(symbol, 0) {
        doc.set_str(a, name);
    }
    let parts: Vec<NodeId> = doc.find_all(symbol, "symbol").collect();
    for part in parts {
        let Some(a) = doc.arg(part, 0) else { continue };
        let own =
            split_part_name(&doc.text(a)).map(|(_, unit, body)| format!("{name}_{unit}_{body}"));
        if let Some(own) = own {
            doc.set_str(a, &own);
        }
    }
}

/// Changes a symbol the way another one that is based on it says.
fn vary(doc: &mut Doc, symbol: NodeId, by: &Doc, variation: NodeId, version: u32) {
    let name = |doc: &Doc, p| {
        let name = doc.args(p).find(|&a| doc.raw(a) != "private");
        let name = name.map_or(String::new(), |a| doc.text(a).into_owned());
        if name == "ki_description" { "Description".to_owned() } else { name }
    };
    for (p, (_, value)) in by.find_all(variation, "property").zip(fields(by, variation)) {
        let field = name(by, p);
        // These cannot be made empty again.
        let keeps = [
            "Reference",
            "Value",
            "Footprint",
            "Datasheet",
            "Description",
            "ki_keywords",
            "ki_fp_filters",
        ];
        if keeps.contains(&&*field) && is_empty(&value, version) {
            continue;
        }
        let new = doc.import(by, p);
        let last = doc.find_all(symbol, "property").last();
        let old = doc.find_all(symbol, "property").find(|&o| name(doc, o) == field);
        match (old, last) {
            (Some(old), _) => {
                doc.insert_after(old, new);
                doc.remove(symbol, old);
            }
            (None, Some(last)) => doc.insert_after(last, new),
            (None, None) => doc.append(symbol, new),
        }
    }
    let has_maps = ["pin_maps", "associated_footprints"].map(|h| by.find(variation, h));
    if has_maps.iter().any(Option::is_some) {
        doc.remove_where(symbol, |doc, c| {
            matches!(doc.head(c), Some("pin_maps" | "associated_footprints"))
        });
        for list in has_maps.into_iter().flatten() {
            let new = doc.import(by, list);
            match doc.find_all(symbol, "property").last() {
                Some(last) => doc.insert_after(last, new),
                None => doc.append(symbol, new),
            }
        }
    }
    if let Some(files) = by.find(variation, "embedded_files") {
        let new = doc.import(by, files);
        if let Some(old) = doc.find(symbol, "embedded_files") {
            let named = |doc: &Doc, f| {
                doc.find(f, "name").and_then(|n| doc.arg(n, 0)).map(|a| doc.text(a).into_owned())
            };
            let own: HashSet<Option<String>> =
                doc.find_all(new, "file").map(|f| named(doc, f)).collect();
            let more: Vec<NodeId> =
                doc.find_all(old, "file").filter(|&f| !own.contains(&named(doc, f))).collect();
            for file in more {
                let copy = doc.copy(file);
                doc.append(new, copy);
            }
            doc.remove(symbol, old);
        }
        doc.append(symbol, new);
    }
}
