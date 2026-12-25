//! Brings over libraries of parts, and ties symbols to footprints in other files.

use crate::look;
use crate::run::LibraryDone;
use ecad_library::{Libraries, Places};
use ecad_parts::{Found, Same, Store};
use ecad_sexpr::{Doc, Style};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

/// The files of a library and what is in them.
struct Read {
    files: Vec<look::Found>,
    name: String,
    found: Found,
}

impl Read {
    fn new(files: Vec<look::Found>, name: String) -> Read {
        let mut found = Found::default();
        for f in &files {
            found.open(&f.file);
        }
        Read { files, name, found }
    }

    /// The folder that its files are in.
    fn folder(&self) -> &Path {
        self.files.first().and_then(|f| f.shown.parent()).unwrap_or(Path::new(""))
    }

    fn is_single(&self) -> bool {
        self.found.symbols.len() <= 1 && self.found.footprints.len() <= 1
    }

    /// Whether another library of the same name has all of it.
    fn is_in(&self, other: &Read) -> bool {
        let is_in = |a: &BTreeMap<String, Doc>, b: &BTreeMap<String, Doc>| {
            let text = |d: &Doc| d.write(Style::Normal);
            a.iter().all(|(name, doc)| b.get(name).is_some_and(|d| text(d) == text(doc)))
        };
        self.name.eq_ignore_ascii_case(&other.name)
            && is_in(&self.found.symbols, &other.found.symbols)
            && is_in(&self.found.footprints, &other.found.footprints)
    }
}

/// The name of a library that has several files: that of the folder.
fn folder_name(folder: &Path, source: &str) -> String {
    let name = folder.file_name().map(|n| n.to_string_lossy().into_owned());
    name.unwrap_or_else(|| source.to_owned())
}

/// Reads and stores all libraries. `source` is the name of the folder that they are in, and
/// `one_done` is told of each group of files.
pub fn bring(
    groups: &[Vec<look::Found>],
    source: &str,
    store: &Store,
    one_done: &(dyn Fn(&str) -> bool + Sync),
) -> io::Result<Vec<LibraryDone>> {
    let read = |files: &Vec<look::Found>| {
        let first = &files.first()?.shown;
        let stem = first.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let same = files.iter().all(|f| f.shown.file_stem() == first.file_stem());
        let folder = first.parent().unwrap_or(Path::new(""));
        let name = if same { stem } else { folder_name(folder, source) };
        let read = Read::new(files.clone(), name);
        one_done(&read.name).then_some(read)
    };
    let all: Vec<Option<Read>> = groups.par_iter().map(read).collect();
    let all: Option<Vec<Read>> = all.into_iter().collect();
    let all = all.ok_or_else(|| io::Error::new(io::ErrorKind::Interrupted, "stopped"))?;
    let (mut all, mut out) = without_copies(joined(all, source));
    give_names(&mut all, store);
    let ids = store_footprints(&all, store)?;
    for read in &mut all {
        let mut missing = tie(read, &ids);
        missing.sort();
        let own = store.library(&read.name);
        let added = own.add(&read.found, Same::KeepBoth)?;
        out.push(LibraryDone {
            name: own.name().to_owned(),
            files: read.files.iter().map(|f| f.shown.clone()).collect(),
            symbols: added.iter().filter(|a| a.symbol.is_some()).count(),
            footprints: read.found.footprints.len(),
            without_footprint: missing,
            left_out: std::mem::take(&mut read.found.left_out),
            notes: std::mem::take(&mut read.found.notes),
            copy_of: None,
        });
    }
    out.sort_by(|a, b| a.files.cmp(&b.files));
    Ok(out)
}

/// Some people have a file for every part. Those of a folder become one library.
fn joined(all: Vec<Read>, source: &str) -> Vec<Read> {
    const MANY: usize = 3;
    let mut single: BTreeMap<PathBuf, usize> = BTreeMap::new();
    for read in all.iter().filter(|r| r.is_single()) {
        *single.entry(read.folder().to_owned()).or_default() += 1;
    }
    let mut files: BTreeMap<PathBuf, Vec<look::Found>> = BTreeMap::new();
    let mut out = Vec::new();
    for read in all {
        let folder = read.folder().to_owned();
        if read.is_single() && single[&folder] >= MANY {
            files.entry(folder).or_default().extend(read.files);
        } else {
            out.push(read);
        }
    }
    let join = |(folder, files): (PathBuf, _)| Read::new(files, folder_name(&folder, source));
    out.extend(files.into_iter().map(join));
    out
}

/// Libraries that are there twice, as when a program puts them into a file for others too.
fn without_copies(all: Vec<Read>) -> (Vec<Read>, Vec<LibraryDone>) {
    let mut keep: Vec<Read> = Vec::new();
    let mut copies = Vec::new();
    for read in all {
        let is_empty = read.found.is_empty();
        match keep.iter().find(|k| !is_empty && read.is_in(k)) {
            Some(other) => copies.push(LibraryDone {
                name: read.name,
                files: read.files.into_iter().map(|f| f.shown).collect(),
                copy_of: other.files.first().map(|f| f.shown.clone()),
                ..LibraryDone::default()
            }),
            None => keep.push(read),
        }
    }
    (keep, copies)
}

/// Gives each library a name of its own, which is none of the libraries that are there already,
/// except for those that came from here before.
fn give_names(all: &mut [Read], store: &Store) {
    let there = Libraries::with(&Places { own: PathBuf::new(), ..Places::of_user(Path::new("")) });
    let names = there.symbols.iter().chain(&there.footprints).map(|l| l.name.to_lowercase());
    let there: HashSet<String> = names.collect();
    let mut taken = HashSet::new();
    for read in all {
        let mut name = store.library(&read.name).name().to_owned();
        if there.contains(&name.to_lowercase()) {
            name = format!("My_{name}");
        }
        let names = (2..).map(|n| format!("{name}_{n}"));
        let mut names = std::iter::once(name.clone()).chain(names);
        let is_free = |n: &String| {
            let n = n.to_lowercase();
            !taken.contains(&n) && !there.contains(&n)
        };
        read.name = names.find(is_free).expect("some number is free");
        taken.insert(read.name.to_lowercase());
    }
}

/// Where a footprint is: the folder of its library, and its id.
type Ids = HashMap<String, Vec<(PathBuf, String)>>;

/// Stores all footprints, so that symbols of other libraries can name them.
fn store_footprints(all: &[Read], store: &Store) -> io::Result<Ids> {
    let mut ids = Ids::new();
    for read in all {
        let mut only = read.found.clone();
        only.symbols.clear();
        // Without symbols, each footprint is a part, in the order of the names.
        let added = store.library(&read.name).add(&only, Same::KeepBoth)?;
        for (name, id) in only.footprints.keys().zip(added.into_iter().filter_map(|a| a.footprint))
        {
            let folder = read.folder().to_owned();
            ids.entry(name.to_lowercase()).or_default().push((folder, id));
        }
    }
    Ok(ids)
}

/// Finds the footprints of symbols in other libraries: first in those of the same folder. Gives
/// the names of the symbols whose footprint is nowhere, with that of the footprint.
fn tie(read: &mut Read, ids: &Ids) -> Vec<(String, String)> {
    let folder = read.folder().to_owned();
    let open: Vec<(String, String)> =
        read.found.without_footprint().map(|(s, f)| (s.to_owned(), f)).collect();
    let mut missing = Vec::new();
    for (symbol, wanted) in open {
        let all = ids.get(&wanted.to_lowercase()).map_or(&[][..], Vec::as_slice);
        match all.iter().find(|(f, _)| *f == folder).or(all.first()) {
            Some((_, id)) => read.found.tie(&symbol, id),
            None => missing.push((symbol, wanted)),
        }
    }
    missing
}
