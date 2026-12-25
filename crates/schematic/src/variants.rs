//! Versions of one design that have the same board but not the same parts on it.
//!
//! Every use of a symbol, sheet or rule area says what is different in which variant. One variant
//! can be chosen for the whole [`Design`]. Then [`Design::symbol`] and [`Design::sheet_symbol`]
//! give the items as they are in it, and so does everything built on them. The design as such is
//! the variant with the empty name.

use crate::design::{Design, Part, Sheet};
use crate::edit::{Edit, instances};
use crate::edit_all::EditAll;
use crate::model::*;
use ecad_edit::EditError;
use ecad_edit::values::{quoted, set_value, yes};
use ecad_project::{Setting, Variant, Vary};
use ecad_sexpr::{Doc, NodeId};
use std::collections::BTreeMap;
use std::io;

/// The first version of schematic files with variants in which `in_bom` means what it says.
const PLAIN_IN_BOM: u32 = 20260306;
const VARIANTS: u32 = 20250922;
/// Older files keep the names of the parts elsewhere, or show pictures at another size.
const OLDEST_TO_RAISE: u32 = 20230620;

/// What is different about an item in one variant.
#[derive(Debug, Clone, Default)]
pub struct Difference {
    pub variant: String,
    /// `None` leaves it as it is without a variant.
    pub on_board: Option<bool>,
    pub in_bom: Option<bool>,
    pub in_simulation: Option<bool>,
    pub in_position_files: Option<bool>,
    pub dnp: Option<bool>,
    pub fields: Vec<(String, String)>,
    /// Another symbol from the page's library to take the place of this one.
    pub symbol: Option<String>,
    pub pin_map: Option<PinMapChoice>,
}

/// How schematic files name a setting, and whether they say the opposite.
fn word(setting: Setting) -> (&'static str, bool) {
    match setting {
        Setting::Fitted => ("dnp", true),
        Setting::InPartsList => ("in_bom", false),
        Setting::OnBoard => ("on_board", false),
        Setting::InSimulation => ("exclude_from_sim", true),
        Setting::InPositionFiles => ("in_pos_files", false),
    }
}

/// Reads the variants in one `(path ...)` of an item.
pub(crate) fn differences(doc: &Doc, path: NodeId, version: u32) -> Vec<Difference> {
    let text = |n: NodeId, name: &str| {
        let a = doc.find(n, name).and_then(|n| doc.arg(n, 0));
        a.map_or(String::new(), |a| doc.text(a).into_owned())
    };
    let read = |n: NodeId| {
        let flag = |name: &str| doc.find(n, name).map(|_| yes(doc, n, name));
        let mut fields: Vec<(String, String)> = Vec::new();
        for f in doc.find_all(n, "field") {
            let (name, value) = (text(f, "name"), text(f, "value"));
            fields.retain(|(n, _)| *n != name);
            fields.push((name, value));
        }
        let symbol = doc.find(n, "symbol_override").and_then(|s| doc.arg(s, 0));
        Difference {
            variant: text(n, "name"),
            on_board: flag("on_board"),
            in_bom: flag("in_bom").map(|on| on == (version >= PLAIN_IN_BOM)),
            in_simulation: flag("exclude_from_sim").map(|out| !out),
            in_position_files: flag("in_pos_files"),
            dnp: flag("dnp"),
            fields,
            symbol: symbol.map(|a| doc.text(a).into_owned()),
            pin_map: doc.find(n, "pin_map_override").map(|o| crate::read::pin_map(doc, version, o)),
        }
    };
    // The last of several with the same name counts.
    let mut all: Vec<Difference> = Vec::new();
    for d in doc.find_all(path, "variant").map(read).filter(|d| !d.variant.is_empty()) {
        all.retain(|o| o.variant != d.variant);
        all.push(d);
    }
    all
}

/// The same for each use of an item, by its path.
pub(crate) fn by_path(doc: &Doc, item: NodeId, version: u32) -> Vec<(String, Vec<Difference>)> {
    let read = |p: NodeId| {
        let path = doc.arg(p, 0).map_or(String::new(), |a| doc.text(a).into_owned());
        (path, differences(doc, p, version))
    };
    instances(doc, item).into_iter().map(read).filter(|(_, all)| !all.is_empty()).collect()
}

fn named<'a>(all: &'a [Difference], variant: &str) -> Option<&'a Difference> {
    all.iter().find(|d| d.variant == variant)
}

fn put(fields: &mut [Field], new: &[(String, String)]) {
    for f in fields {
        if let Some((_, value)) = new.iter().find(|(name, _)| *name == f.name) {
            f.value.clone_from(value);
        }
    }
}

impl Design {
    /// The variants there are, by name.
    pub fn variants(&self) -> Vec<Variant> {
        let mut all: BTreeMap<&str, &str> = BTreeMap::new();
        for v in &self.project.variants {
            all.insert(&v.name, &v.description);
        }
        let symbols = self.pages.iter().flat_map(|(_, p)| &p.symbols);
        let on_symbols = symbols.flat_map(|s| &s.instances).flat_map(|i| &i.variants);
        let sheets = self.pages.iter().flat_map(|(_, p)| &p.sheets);
        let on_sheets = sheets.flat_map(|s| &s.variants).flat_map(|(_, v)| v);
        for d in on_symbols.chain(on_sheets) {
            all.entry(&d.variant).or_insert("");
        }
        let variant = |(name, description): (&str, &str)| Variant {
            name: name.to_owned(),
            description: description.to_owned(),
        };
        all.into_iter().map(variant).collect()
    }

    /// The name of the chosen variant, or nothing.
    pub fn variant(&self) -> &str {
        &self.variant
    }

    /// What its author wrote about the chosen variant.
    pub fn variant_description(&self) -> &str {
        let chosen = self.project.variants.iter().find(|v| v.name == self.variant);
        chosen.map_or("", |v| &v.description)
    }

    /// Shows the design as it is in a variant, or without one if `name` is empty. Tells whether
    /// there is such a variant. If not, nothing changes.
    pub fn choose_variant(&mut self, name: &str) -> bool {
        if name == self.variant {
            return true;
        }
        if !name.is_empty() && !self.variants().iter().any(|v| v.name == name) {
            return false;
        }
        self.variant = name.to_owned();
        self.arrange();
        true
    }

    /// Adds an empty variant, or changes what is written about one. The names are kept in the
    /// project, see [`Design::save_variants`].
    pub fn describe_variant(&mut self, name: &str, description: &str) {
        let all = &mut self.project.variants;
        match all.iter_mut().find(|v| v.name == name) {
            Some(v) => description.clone_into(&mut v.description),
            None => {
                all.push(Variant { name: name.to_owned(), description: description.to_owned() })
            }
        }
    }

    /// Takes a variant out of the project and off all pages.
    pub fn delete_variant(&mut self, name: &str) -> Result<(), EditError> {
        self.edit_all(format!("Delete variant {name}"), |all| {
            all.each_variant(name, |doc, path, v| {
                doc.remove(path, v);
                Ok(())
            })
        })?;
        self.project.variants.retain(|v| v.name != name);
        if self.variant == name {
            self.choose_variant("");
        }
        Ok(())
    }

    /// Fails if there is already a variant of the new name.
    pub fn rename_variant(&mut self, name: &str, new: &str) -> Result<(), EditError> {
        self.is_free(new)?;
        self.edit_all(format!("Rename variant {name}"), |all| {
            all.each_variant(name, |doc, _, v| set_value(doc, v, "name", &quoted(new)))
        })?;
        match self.project.variants.iter_mut().find(|v| v.name == name) {
            Some(v) => new.clone_into(&mut v.name),
            None => self.describe_variant(new, ""),
        }
        if self.variant == name {
            self.choose_variant(new);
        }
        Ok(())
    }

    /// Makes a variant that differs in the same way as another. Fails if the name is taken.
    pub fn copy_variant(&mut self, name: &str, new: &str) -> Result<(), EditError> {
        self.is_free(new)?;
        self.edit_all(format!("Copy variant {name}"), |all| {
            all.each_variant(name, |doc, _, v| {
                let copy = doc.copy(v);
                doc.insert_after(v, copy);
                set_value(doc, copy, "name", &quoted(new))
            })
        })?;
        let old = self.project.variants.iter().find(|v| v.name == name);
        let description = old.map_or(String::new(), |v| v.description.clone());
        self.describe_variant(new, &description);
        Ok(())
    }

    fn is_free(&self, name: &str) -> Result<(), EditError> {
        let taken = self.variants().iter().any(|v| v.name.to_lowercase() == name.to_lowercase());
        let why = match () {
            _ if name.trim().is_empty() => "a variant needs a name",
            _ if taken => "there is a variant of this name already",
            _ => return Ok(()),
        };
        Err(EditError::Unsupported(self.pages[0].1.doc.root(), why))
    }

    /// Writes the names and descriptions of the variants to the project file.
    pub fn save_variants(&self) -> io::Result<()> {
        let Some((page, _)) = self.pages.first() else { return Ok(()) };
        self.project.save_variants(page)
    }

    /// What is different about a part in a variant.
    pub fn difference(&self, part: &Part, variant: &str) -> Option<&Difference> {
        let symbol = &self.page(part.sheet).symbols[part.symbol];
        let path = self.listed_path(part);
        named(&symbol.instances.iter().find(|i| i.path == path)?.variants, variant)
    }

    /// The path under which the page lists a part. Some files name another sheet than there is.
    fn listed_path(&self, part: &Part) -> &str {
        let path = &self.sheets[part.sheet].path;
        match &self.page(part.sheet).symbols[part.symbol].instances[..] {
            [only] if !self.is_shared(part.sheet) => &only.path,
            _ => path,
        }
    }

    /// What is different about the box that stands for a sheet.
    pub fn sheet_difference(&self, sheet: usize, variant: &str) -> Option<&Difference> {
        let (above, symbol) = self.sheets[sheet].parent?;
        self.box_difference(above, symbol, variant)
    }

    pub(crate) fn box_difference(
        &self,
        above: usize,
        symbol: usize,
        variant: &str,
    ) -> Option<&Difference> {
        let path = &self.sheets[above].path;
        let all = &self.page(above).sheets[symbol].variants;
        named(&all.iter().find(|(p, _)| p == path)?.1, variant)
    }

    /// The box on the page above that stands for a sheet, as it is in the chosen variant.
    pub fn sheet_symbol(&self, sheet: usize) -> Option<&SheetSymbol> {
        let Sheet { parent, own, .. } = &self.sheets[sheet];
        let (above, symbol) = (*parent)?;
        Some(own.as_deref().unwrap_or(&self.page(above).sheets[symbol]))
    }

    /// A symbol as it is in a variant.
    pub(crate) fn varied(&self, sheet: usize, symbol: &Symbol, d: &Difference) -> Symbol {
        let page = self.page(sheet);
        let mut s = symbol.clone();
        if let Some(other) = &d.symbol
            && let Some(lib) = page.library.iter().position(|l| l.name == *other)
            && s.lib != Some(lib)
        {
            let filled = page.lib_fields(&page.library[lib]).into_iter();
            let filled = filled.filter(|f| f.name != "Reference" && !f.value.is_empty());
            let filled: Vec<_> = filled.map(|f| (f.name, f.value)).collect();
            put(&mut s.fields, &filled);
            s.lib = Some(lib);
        }
        put(&mut s.fields, &d.fields);
        s.on_board = d.on_board.unwrap_or(s.on_board);
        s.in_bom = d.in_bom.unwrap_or(s.in_bom);
        s.in_simulation = d.in_simulation.unwrap_or(s.in_simulation);
        s.in_position_files = d.in_position_files.unwrap_or(s.in_position_files);
        s.dnp = d.dnp.unwrap_or(s.dnp);
        if let Some(map) = &d.pin_map {
            s.pin_map = map.clone();
        }
        s
    }

    /// Works out the boxes of the sheets in the chosen variant.
    pub(crate) fn vary_sheets(&mut self) {
        for i in 0..self.sheets.len() {
            let varied = self.sheet_difference(i, &self.variant).and_then(|d| {
                let mut s = self.sheet_symbol(i)?.clone();
                put(&mut s.fields, &d.fields);
                s.on_board = d.on_board.unwrap_or(s.on_board);
                s.in_bom = d.in_bom.unwrap_or(s.in_bom);
                s.in_simulation = d.in_simulation.unwrap_or(s.in_simulation);
                s.dnp = d.dnp.unwrap_or(s.dnp);
                Some(Box::new(s))
            });
            self.sheets[i].own = varied;
        }
    }
}

impl EditAll<'_> {
    /// Changes all symbols of a part, named by its reference, in a variant.
    pub fn vary(&mut self, reference: &str, variant: &str, to: Vary) -> Result<(), EditError> {
        let design = self.design();
        let is_it = |p: &&Part| p.reference.eq_ignore_ascii_case(reference);
        let on = |p: &Part| {
            let sheet = &design.sheets[p.sheet];
            let node = design.page(p.sheet).symbols[p.symbol].node;
            (sheet.page, node, design.listed_path(p).to_owned(), p.reference.clone(), p.unit)
        };
        let symbols: Vec<_> = design.parts.iter().filter(is_it).map(on).collect();
        if symbols.is_empty() {
            let root = design.pages[0].1.doc.root();
            return Err(EditError::Unsupported(root, "there is no part of this name"));
        }
        for (page, node, path, reference, unit) in symbols {
            if !self.page(page).knows_sheet(node, &path) {
                self.page(page).name_on_sheet(node, &path, &reference, unit)?;
            }
            self.page(page).vary(node, &path, variant, to)?;
        }
        Ok(())
    }

    /// Calls `f` for all differences of a variant with the file, the use they are in, and the node.
    fn each_variant(
        &mut self,
        name: &str,
        f: impl Fn(&mut Doc, NodeId, NodeId) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        for page in 0..self.design().pages.len() {
            let doc = &self.design().pages[page].1.doc;
            let found = doc.args(doc.root()).flat_map(|item| {
                let uses = instances(doc, item).into_iter();
                uses.flat_map(|path| doc.find_all(path, "variant").map(move |v| (path, v)))
            });
            let is_it = |v: NodeId| {
                let a = doc.find(v, "name").and_then(|n| doc.arg(n, 0));
                a.is_some_and(|a| doc.text(a) == name)
            };
            let found: Vec<_> = found.filter(|&(_, v)| is_it(v)).collect();
            if found.is_empty() {
                continue;
            }
            let edit = self.page(page);
            for (path, v) in found {
                f(&mut edit.page.doc, path, v)?;
            }
        }
        Ok(())
    }
}

impl Edit<'_> {
    /// Changes what is different about a symbol or the box of a sheet in a variant, on the sheet
    /// with this path. For a box it is the sheet that the box is on.
    ///
    /// A page of KiCad 8 or 9 becomes one of KiCad 10, because older files have no variants.
    pub fn vary(
        &mut self,
        item: NodeId,
        path: &str,
        variant: &str,
        to: Vary,
    ) -> Result<(), EditError> {
        self.whole(item)?;
        if variant.is_empty() {
            return Err(EditError::Unsupported(item, "a variant needs a name"));
        }
        self.raise_for_variants(item)?;
        let version = self.page.version;
        // What does not exist without a variant is not in any list.
        if let Vary::Field(name, Some(_)) = to {
            let doc = &self.page.doc;
            let known = doc
                .find_all(item, "property")
                .any(|p| crate::edit::field_name(doc, p).is_some_and(|a| doc.text(a) == name));
            if !known {
                self.set_field(item, name, "")?;
            }
        }
        let doc = &mut self.page.doc;
        let is_here = |&p: &NodeId| doc.arg(p, 0).is_some_and(|a| doc.text(a) == path);
        let Some(here) = instances(doc, item).into_iter().find(is_here) else {
            return Err(EditError::Unsupported(item, "this is not on that sheet"));
        };
        let is_it = |doc: &Doc, n: NodeId, name: &str| {
            let a = doc.find(n, "name").and_then(|n| doc.arg(n, 0));
            a.is_some_and(|a| doc.text(a) == name)
        };
        let known = doc.find_all(here, "variant").find(|&v| is_it(doc, v, variant));
        let v = match known {
            Some(v) => v,
            None => {
                let v = doc.new_from_text(&format!("(variant (name {}))", quoted(variant)))?;
                doc.append(here, v);
                v
            }
        };
        match to {
            Vary::Same => doc.remove_where(v, |doc, n| doc.head(n).is_some_and(|h| h != "name")),
            Vary::Setting(setting, on) => {
                let (word, opposite) = word(setting);
                let is_box = doc.head(item) == Some("sheet");
                if is_box && matches!(setting, Setting::OnBoard | Setting::InPositionFiles) {
                    let why = "files cannot say this about a sheet in a variant";
                    return Err(EditError::Unsupported(item, why));
                }
                // What is not in the file is yes, but for the opposites.
                let usual = match doc.find(item, word) {
                    Some(_) => yes(doc, item, word) != opposite,
                    None => true,
                };
                doc.remove_where(v, |doc, n| doc.head(n) == Some(word));
                if let Some(on) = on.filter(|on| *on != usual) {
                    let written = on != opposite;
                    let written = written == (word != "in_bom" || version >= PLAIN_IN_BOM);
                    let written = if written { "yes" } else { "no" };
                    let new = doc.new_from_text(&format!("({word} {written})"))?;
                    let after = doc.args(v).take_while(|&n| doc.head(n) != Some("field")).last();
                    match after {
                        Some(after) => doc.insert_after(after, new),
                        None => doc.append(v, new),
                    }
                }
            }
            Vary::Field(name, _) if name == "Reference" => {
                return Err(EditError::Unsupported(item, "parts have one name in all variants"));
            }
            Vary::Field(name, value) => {
                doc.remove_where(v, |doc, n| doc.head(n) == Some("field") && is_it(doc, n, name));
                if let Some(value) = value {
                    let text = format!("(field (name {}) (value {}))", quoted(name), quoted(value));
                    let new = doc.new_from_text(&text)?;
                    let last = doc.find_all(v, "field").last();
                    match last.or_else(|| {
                        doc.args(v).filter(|&n| !doc.head(n).is_some_and(is_last)).last()
                    }) {
                        Some(after) => doc.insert_after(after, new),
                        None => doc.append(v, new),
                    }
                }
            }
        }
        if doc.args(v).all(|n| doc.head(n) == Some("name")) {
            doc.remove(here, v);
        }
        Ok(())
    }

    fn raise_for_variants(&mut self, item: NodeId) -> Result<(), EditError> {
        match self.page.version {
            VARIANTS.. => return Ok(()),
            ..OLDEST_TO_RAISE => {
                let why = "variants need a file of KiCad 8 or newer: save it there once";
                return Err(EditError::Unsupported(item, why));
            }
            _ => {}
        }
        crate::convert::raise(self.page, PLAIN_IN_BOM)
    }
}

/// What stands behind the fields of a variant.
fn is_last(head: &str) -> bool {
    matches!(head, "symbol_override" | "pin_map_override")
}
