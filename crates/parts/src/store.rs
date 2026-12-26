//! The user's own library on the disk. It has the form of any KiCad library.

use crate::found::{Found, Part};
use ecad_library::{OWN_LIBRARY, own_folder};
use ecad_sexpr::{Doc, NodeId, Style};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Where own parts are kept.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Store {
    folder: PathBuf,
    library: String,
}

/// What to do with a part when there is another one of its name.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Same {
    /// The new one gets a number behind its name.
    #[default]
    KeepBoth,
    Replace,
}

/// What became of a part.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Added {
    /// `Library:Name` of the symbol, or of a footprint without one.
    pub name: String,
    pub symbol: Option<String>,
    pub footprint: Option<String>,
    pub models: Vec<PathBuf>,
    /// The library had exactly this already.
    pub was_there: bool,
    /// See [`Part::without_pad`].
    pub without_pad: Vec<String>,
}

impl Store {
    /// The place for the user who runs this. The libraries of every project include it.
    pub fn of_user() -> Option<Store> {
        own_folder().map(Store::at)
    }

    pub fn at(folder: impl Into<PathBuf>) -> Store {
        Store { folder: folder.into(), library: OWN_LIBRARY.to_owned() }
    }

    /// Another library in the same place. Characters that its name cannot have are replaced.
    pub fn library(&self, name: &str) -> Store {
        Store { folder: self.folder.clone(), library: file_name(name) }
    }

    /// How the library is called.
    pub fn name(&self) -> &str {
        &self.library
    }

    /// Whether there is something in the library.
    pub fn exists(&self) -> bool {
        self.symbols().is_dir() || self.footprints().is_dir()
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub(crate) fn symbols(&self) -> PathBuf {
        self.folder.join(format!("{}.kicad_symdir", self.library))
    }

    pub(crate) fn footprints(&self) -> PathBuf {
        self.folder.join(format!("{}.pretty", self.library))
    }

    fn models(&self) -> PathBuf {
        self.folder.join(format!("{}.3dshapes", self.library))
    }

    /// Adds all parts that were found.
    pub fn add(&self, found: &Found, same: Same) -> io::Result<Vec<Added>> {
        let mut out = Vec::new();
        let mut footprints = Vec::new();
        for part in found.parts() {
            out.push(self.add_part(found, &part, same, &mut footprints)?);
        }
        Ok(out)
    }

    fn add_part(
        &self,
        found: &Found,
        part: &Part,
        same: Same,
        // Those that are stored already, by their names in the files: several symbols can share one.
        done: &mut Vec<(String, String)>,
    ) -> io::Result<Added> {
        let mut was_there = true;
        let mut models = Vec::new();
        let mut footprint = part.footprint.clone().filter(|f| f.contains(':'));
        let own = part.footprint.as_ref().and_then(|f| Some((f, found.footprints.get(f)?)));
        if let Some((name, doc)) = own {
            let mut paths = Vec::new();
            for model in &part.models {
                let (file, there) = self.put(&self.models(), model, &found.models[model], same)?;
                was_there &= there;
                paths.push((model.clone(), self.models().join(file)));
            }
            let stored = match done.iter().find(|(n, _)| n == name) {
                Some((_, stored)) => stored.clone(),
                None => {
                    let mut doc = doc.clone();
                    link_models(&mut doc, found, &paths);
                    let (stored, there) =
                        self.put_doc(&self.footprints(), name, "kicad_mod", same, |own| {
                            let mut doc = doc.clone();
                            if let Some(a) = doc.arg(doc.root(), 0) {
                                doc.set_str(a, own);
                            }
                            doc
                        })?;
                    was_there &= there;
                    done.push((name.clone(), stored.clone()));
                    stored
                }
            };
            models = paths.into_iter().map(|(_, p)| p).collect();
            footprint = Some(format!("{}:{stored}", self.library));
        }
        let mut symbol = None;
        if let Some((name, doc)) =
            part.symbol.as_ref().and_then(|s| Some((s, found.symbols.get(s)?)))
        {
            let mut doc = doc.clone();
            if let Some(f) = &footprint {
                set_field(&mut doc, "Footprint", f);
            }
            let (stored, there) =
                self.put_doc(&self.symbols(), name, "kicad_sym", same, |own| renamed(&doc, own))?;
            was_there &= there;
            symbol = Some(format!("{}:{stored}", self.library));
        }
        Ok(Added {
            name: symbol.clone().or_else(|| footprint.clone()).unwrap_or_default(),
            symbol,
            footprint,
            models,
            was_there,
            without_pad: part.without_pad.clone(),
        })
    }

    /// Stores a document and returns the name it got.
    fn put_doc(
        &self,
        folder: &Path,
        name: &str,
        ending: &str,
        same: Same,
        make: impl Fn(&str) -> Doc,
    ) -> io::Result<(String, bool)> {
        let safe = file_name(name);
        let mut number = 1;
        loop {
            let (own, file) = match number {
                1 => (name.to_owned(), safe.clone()),
                n => (format!("{name}_{n}"), format!("{safe}_{n}")),
            };
            // Footprints are called like their files.
            let own = if ending == "kicad_mod" { file.clone() } else { own };
            let path = folder.join(format!("{file}.{ending}"));
            let doc = make(&own);
            let text = doc.write(Style::Normal);
            match fs::read_to_string(&path) {
                Ok(old) if old == text => return Ok((own, true)),
                Ok(_) if same == Same::KeepBoth => number += 1,
                _ => {
                    write(&path, text.as_bytes())?;
                    return Ok((own, false));
                }
            }
        }
    }

    fn put(
        &self,
        folder: &Path,
        name: &str,
        bytes: &[u8],
        same: Same,
    ) -> io::Result<(String, bool)> {
        let (stem, ending) = name.rsplit_once('.').unwrap_or((name, ""));
        for number in 1.. {
            let stem = file_name(stem);
            let file = match number {
                1 => format!("{stem}.{ending}"),
                n => format!("{stem}_{n}.{ending}"),
            };
            match fs::read(folder.join(&file)) {
                Ok(old) if old == bytes => return Ok((file, true)),
                Ok(_) if same == Same::KeepBoth => {}
                _ => {
                    write(&folder.join(&file), bytes)?;
                    return Ok((file, false));
                }
            }
        }
        unreachable!("some number is free")
    }
}

/// Never leaves half a file behind.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut new = path.as_os_str().to_owned();
    new.push(format!(".{}.new", std::process::id()));
    fs::write(&new, bytes)?;
    fs::rename(&new, path)
}

/// A name that every system takes for a file, and that cannot lead to another folder.
pub(crate) fn file_name(name: &str) -> String {
    let safe = |c: char| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c };
    let name: String = name.chars().map(safe).take(120).collect();
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() { "part".to_owned() } else { name.to_owned() }
}

fn renamed(symbol: &Doc, name: &str) -> Doc {
    let mut doc = symbol.clone();
    let Some(root) = doc.find(doc.root(), "symbol") else { return doc };
    let own = name.replace('/', "{slash}").replace(':', "{colon}");
    let Some(old) = doc.arg(root, 0).map(|a| (a, doc.text(a).into_owned())) else { return doc };
    if old.1 == own {
        return doc;
    }
    let units: Vec<NodeId> = doc.find_all(root, "symbol").filter_map(|u| doc.arg(u, 0)).collect();
    for unit in units {
        // `NAME_1_1`
        let text = doc.text(unit).into_owned();
        if let Some(end) = text.strip_prefix(&old.1) {
            doc.set_str(unit, &format!("{own}{end}"));
        }
    }
    doc.set_str(old.0, &own);
    doc
}

pub(crate) fn set_field(symbol: &mut Doc, name: &str, value: &str) {
    let Some(root) = symbol.find(symbol.root(), "symbol") else { return };
    let is_it = |p: &NodeId| symbol.arg(*p, 0).is_some_and(|a| symbol.text(a) == name);
    let field = symbol.find_all(root, "property").find(is_it);
    if let Some(value_at) = field.and_then(|f| symbol.arg(f, 1)) {
        symbol.set_str(value_at, value);
        return;
    }
    let text = format!(
        "(property \"{name}\" {} (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))",
        quote(value)
    );
    let Ok(new) = symbol.new_from_text(&text) else { return };
    match symbol.find_all(root, "property").last() {
        Some(last) => symbol.insert_after(last, new),
        None => symbol.append(root, new),
    }
}

/// Leads the models of a footprint to the stored files, and adds those that it does not name.
fn link_models(doc: &mut Doc, found: &Found, paths: &[(String, PathBuf)]) {
    let root = doc.root();
    let named: Vec<NodeId> = doc.find_all(root, "model").filter_map(|m| doc.arg(m, 0)).collect();
    let mut linked = false;
    for name in named {
        let model = found.model(&doc.text(name));
        if let Some((_, path)) = paths.iter().find(|(m, _)| Some(m) == model.as_ref()) {
            doc.set_str(name, &path.to_string_lossy().replace('\\', "/"));
            linked = true;
        }
    }
    if linked {
        return;
    }
    for (_, path) in paths {
        let path = path.to_string_lossy().replace('\\', "/").replace('"', "\\\"");
        let text = format!(
            "(model \"{path}\" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))"
        );
        if let Ok(new) = doc.new_from_text(&text) {
            doc.append(root, new);
        }
    }
}

pub(crate) fn quote(text: &str) -> String {
    let text = text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    format!("\"{text}\"")
}
