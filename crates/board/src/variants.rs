//! Versions of one board that do not have the same parts on them.
//!
//! Footprints say what is different about them in which variant. One variant can be chosen for the
//! whole [`Board`]. Then the attributes and fields of the footprints are those of it, and so is
//! everything made from them, such as position files and drawings. The board as such is the
//! variant with the empty name.

use crate::edit::Edit;
use crate::model::{Board, Footprint};
use crate::read::since;
use ecad_edit::EditError;
use ecad_edit::values::{number, quoted, set_value, yes};
use ecad_project::{Setting, Variant, Vary};
use ecad_sexpr::{Doc, NodeId};
use std::collections::{BTreeMap, HashSet};

const VARIANTS: u32 = 20260101;
/// The files of KiCad 10.
const RAISED: u32 = 20260206;
/// The files of KiCad 8. Older ones differ in more than what is put right here.
const OLDEST_TO_RAISE: u32 = 20240108;
const LAST_SMALL_DELAYS: u32 = 20250926;

/// What is different about a footprint in one variant. `None` leaves it as it is without one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Difference {
    pub variant: String,
    pub dnp: Option<bool>,
    pub in_bom: Option<bool>,
    pub in_simulation: Option<bool>,
    pub in_position_files: Option<bool>,
    pub fields: Vec<(String, String)>,
}

fn text(doc: &Doc, n: NodeId, name: &str) -> String {
    let a = doc.find(n, name).and_then(|n| doc.arg(n, 0));
    a.map_or(String::new(), |a| doc.text(a).into_owned())
}

/// Reads the list at the top of the file.
pub(crate) fn listed(doc: &Doc, n: NodeId) -> Vec<Variant> {
    let read = |v| Variant { name: text(doc, v, "name"), description: text(doc, v, "description") };
    let mut all: Vec<Variant> = Vec::new();
    for v in doc.find_all(n, "variant").map(read).filter(|v| !v.name.is_empty()) {
        if !all.iter().any(|o| is_same(&o.name, &v.name)) {
            all.push(v);
        }
    }
    all
}

/// Boards do not tell capital letters from others in these names.
fn is_same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub(crate) fn difference(doc: &Doc, n: NodeId) -> Option<Difference> {
    let flag = |name: &str| doc.find(n, name).map(|_| yes(doc, n, name));
    let field = |f| (text(doc, f, "name"), text(doc, f, "value"));
    let d = Difference {
        variant: text(doc, n, "name"),
        dnp: flag("dnp"),
        in_bom: flag("exclude_from_bom").map(|out| !out),
        in_simulation: flag("exclude_from_sim").map(|out| !out),
        in_position_files: flag("exclude_from_pos_files").map(|out| !out),
        fields: doc.find_all(n, "field").map(field).filter(|(name, _)| !name.is_empty()).collect(),
    };
    Some(d).filter(|d| !d.variant.is_empty())
}

/// What a footprint says about variants, as the file has it now, also in the middle of an edit.
pub fn differences(doc: &Doc, footprint: NodeId) -> Vec<Difference> {
    doc.find_all(footprint, "variant").filter_map(|n| difference(doc, n)).collect()
}

/// How boards name a setting. All of them say what is left out.
fn word(setting: Setting) -> Option<&'static str> {
    match setting {
        Setting::Fitted => Some("dnp"),
        Setting::InPartsList => Some("exclude_from_bom"),
        Setting::InSimulation => Some("exclude_from_sim"),
        Setting::InPositionFiles => Some("exclude_from_pos_files"),
        Setting::OnBoard => None,
    }
}

impl Footprint {
    /// What is different about it in a variant.
    pub fn difference(&self, variant: &str) -> Option<&Difference> {
        self.variants.iter().find(|d| is_same(&d.variant, variant))
    }

    /// Takes on what a variant changes.
    pub(crate) fn vary(&mut self, variant: &str) {
        let Some(d) = self.difference(variant).cloned() else { return };
        for (word, on) in [
            ("dnp", d.dnp),
            ("exclude_from_bom", d.in_bom.map(|on| !on)),
            ("exclude_from_sim", d.in_simulation.map(|on| !on)),
            ("exclude_from_pos_files", d.in_position_files.map(|on| !on)),
        ] {
            let Some(on) = on.filter(|&on| on != self.has_attribute(word)) else { continue };
            match on {
                true => self.attributes.push(word.to_owned()),
                false => self.attributes.retain(|a| a != word),
            }
        }
        for (name, value) in &d.fields {
            let field = self.texts.iter_mut().find(|t| t.field.as_ref() == Some(name));
            if let Some(t) = field.filter(|t| t.text != *value) {
                t.text.clone_from(value);
                t.drawn.clear();
            }
        }
    }
}

impl Board {
    /// The variants there are, in the order of the file, then those that only footprints name.
    pub fn variants(&self) -> Vec<Variant> {
        let mut all = self.listed_variants.clone();
        let mut more = BTreeMap::new();
        for d in self.footprints.iter().flat_map(|f| &f.variants) {
            if !all.iter().any(|v| is_same(&v.name, &d.variant)) {
                more.entry(d.variant.to_lowercase()).or_insert(&d.variant);
            }
        }
        all.extend(more.into_values().map(|n| Variant { name: n.clone(), ..Variant::default() }));
        all
    }

    /// Those of them that the file lists.
    pub fn listed_variants(&self) -> &[Variant] {
        &self.listed_variants
    }

    /// The name of the chosen variant, or nothing.
    pub fn variant(&self) -> &str {
        &self.variant
    }

    /// What its author wrote about the chosen variant.
    pub fn variant_description(&self) -> &str {
        let chosen = self.listed_variants.iter().find(|v| v.name == self.variant);
        chosen.map_or("", |v| &v.description)
    }

    /// Shows the board as it is in a variant, or without one if `name` is empty. Tells whether
    /// there is such a variant. If not, nothing changes.
    pub fn choose_variant(&mut self, name: &str) -> bool {
        if !name.is_empty() {
            let Some(known) = self.variants().into_iter().find(|v| is_same(&v.name, name)) else {
                return false;
            };
            self.variant = known.name;
        } else {
            self.variant.clear();
        }
        let differ = self.footprints.iter().filter(|f| !f.variants.is_empty());
        let differ: HashSet<NodeId> = differ.map(|f| f.node).collect();
        if !differ.is_empty() {
            self.refresh(&differ);
        }
        true
    }

    /// Reads again what an edit can change besides the items.
    pub(crate) fn read_head(&mut self) {
        let root = self.doc.root();
        if let Some(v) = self.doc.find(root, "version").and_then(|n| self.doc.arg(n, 0)) {
            self.version = self.doc.raw(v).parse().unwrap_or(self.version);
        }
        let general = self.doc.find(root, "general");
        let thickness = general.and_then(|n| self.doc.find(n, "thickness"));
        if let Some(t) = thickness.and_then(|n| self.doc.arg(n, 0)) {
            self.thickness = ecad_geom::parse_mm(self.doc.raw(t)).unwrap_or(self.thickness);
        }
        let list = self.doc.find(root, "variants");
        self.listed_variants = list.map_or(Vec::new(), |n| listed(&self.doc, n));
    }
}

impl Edit<'_> {
    /// Changes what is different about a footprint in a variant.
    ///
    /// A board of KiCad 8 or 9 becomes one of KiCad 10, because older files have no variants.
    pub fn vary(&mut self, footprint: NodeId, variant: &str, to: Vary) -> Result<(), EditError> {
        self.touch(footprint)?;
        if self.board.doc.head(footprint) != Some("footprint") {
            return Err(EditError::NotAnItem(footprint));
        }
        if variant.is_empty() {
            return Err(EditError::Unsupported(footprint, "a variant needs a name"));
        }
        self.raise_for_variants()?;
        let has_simulation = self.can_hold("exclude_from_sim");
        let doc = &mut self.board.doc;
        let named = |doc: &Doc, v: NodeId| is_same(&text(doc, v, "name"), variant);
        let known = doc.find_all(footprint, "variant").find(|&v| named(doc, v));
        let v = match known {
            Some(v) => v,
            None => {
                let v = doc.new_from_text(&format!("(variant (name {}))", quoted(variant)))?;
                // Behind them stand only settings of fonts, files and models.
                let is_later = |&n: &NodeId| {
                    matches!(doc.head(n), Some("embedded_fonts" | "embedded_files" | "model"))
                };
                let before = doc.args(footprint).take_while(|n| !is_later(n)).last();
                let before = doc.find_all(footprint, "variant").last().or(before);
                match before {
                    Some(before) => doc.insert_after(before, v),
                    None => doc.append(footprint, v),
                }
                v
            }
        };
        match to {
            Vary::Same => {
                doc.remove_where(v, |doc, n| doc.head(n) != Some("name") && doc.head(n).is_some())
            }
            Vary::Setting(setting, on) => {
                let Some(word) = word(setting) else {
                    let why = "only the schematic can leave a part off the board";
                    return Err(EditError::Unsupported(footprint, why));
                };
                if setting == Setting::InSimulation && !has_simulation {
                    let why = "this file cannot say what is left out of simulations";
                    return Err(EditError::Unsupported(footprint, why));
                }
                let attributes = doc.find(footprint, "attr");
                let is_out = attributes.is_some_and(|a| doc.args(a).any(|w| doc.raw(w) == word));
                doc.remove_where(v, |doc, n| doc.head(n) == Some(word));
                if let Some(on) = on.filter(|on| *on == is_out) {
                    let out = if on { "no" } else { "yes" };
                    let new = doc.new_from_text(&format!("({word} {out})"))?;
                    match doc.args(v).take_while(|&n| doc.head(n) != Some("field")).last() {
                        Some(last) => doc.insert_after(last, new),
                        None => doc.append(v, new),
                    }
                }
            }
            Vary::Field(name, _) if name == "Reference" => {
                let why = "parts have one name in all variants";
                return Err(EditError::Unsupported(footprint, why));
            }
            Vary::Field(name, value) => {
                let is_it = |doc: &Doc, n: NodeId| text(doc, n, "name") == name;
                doc.remove_where(v, |doc, n| doc.head(n) == Some("field") && is_it(doc, n));
                if let Some(value) = value {
                    let text = format!("(field (name {}) (value {}))", quoted(name), quoted(value));
                    let new = doc.new_from_text(&text)?;
                    doc.append(v, new);
                }
            }
        }
        if doc.args(v).all(|n| doc.head(n) == Some("name")) {
            doc.remove(footprint, v);
        }
        Ok(())
    }

    /// Whether the file can say something about variants, if need be as one of a newer version.
    pub fn can_vary(&self) -> bool {
        self.board.version >= OLDEST_TO_RAISE
    }

    /// Changes which variants the board lists. What footprints say about others stays.
    pub fn list_variants(&mut self, all: &[Variant]) -> Result<(), EditError> {
        let root = self.board.doc.root();
        if !all.is_empty() {
            self.raise_for_variants()?;
        }
        let doc = &mut self.board.doc;
        let old = doc.find(root, "variants");
        if !all.is_empty() {
            let one = |v: &Variant| {
                let about = match v.description.is_empty() {
                    true => String::new(),
                    false => format!(" (description {})", quoted(&v.description)),
                };
                format!("(variant (name {}){about})", quoted(&v.name))
            };
            let list: Vec<String> = all.iter().map(one).collect();
            let new = doc.new_from_text(&format!("(variants {})", list.join(" ")))?;
            let is_head = |&n: &NodeId| {
                doc.head(n).is_some_and(|h| h != "net" && crate::items::is_setting(h))
            };
            match old.or_else(|| doc.args(root).filter(is_head).last()) {
                Some(before) => doc.insert_after(before, new),
                None => doc.append(root, new),
            }
        }
        if let Some(old) = old {
            doc.remove(root, old);
        }
        Ok(())
    }

    /// Makes the file one that can hold variants.
    fn raise_for_variants(&mut self) -> Result<(), EditError> {
        let from = self.board.version;
        let root = self.board.doc.root();
        if from >= VARIANTS {
            return Ok(());
        }
        if from < OLDEST_TO_RAISE {
            let why = "variants need a file of KiCad 8 or newer: save it there once";
            return Err(EditError::Unsupported(root, why));
        }
        let doc = &self.board.doc;
        let mut delays = Vec::new();
        for n in doc.args(root) {
            match doc.head(n) {
                Some("footprint") => {
                    let pads = doc.find_all(n, "pad");
                    delays.extend(pads.filter(|&p| number(doc, p, "die_delay").0 != 0.0));
                }
                _ => continue,
            }
        }
        if let Some(&pad) = delays.first().filter(|_| from <= LAST_SMALL_DELAYS) {
            let why = "this file has delays in an old form: save it with KiCad 10 once";
            return Err(EditError::Unsupported(pad, why));
        }
        if from < since::NO_FILL_PEN {
            // Copper that was drawn with a pen would come out too thin. It has to be poured again.
            let is_drawn = |&z: &NodeId| {
                doc.find(z, "filled_polygon").is_some()
                    && doc
                        .find(z, "filled_areas_thickness")
                        .is_none_or(|_| yes(doc, z, "filled_areas_thickness"))
            };
            let footprints = doc.find_all(root, "footprint");
            let zones = footprints.chain([root]).flat_map(|n| doc.find_all(n, "zone"));
            let drawn: Vec<NodeId> = zones.filter(is_drawn).collect();
            for z in drawn {
                self.touch(z)?;
                self.board.doc.remove_where(z, |doc, n| doc.head(n) == Some("filled_polygon"));
            }
        }
        let doc = &mut self.board.doc;
        if from <= since::LAST_ZERO_IS_UNSET {
            for f in doc.find_all(root, "footprint").collect::<Vec<_>>() {
                crate::convert::unset_zeroes(doc, f);
                for p in doc.find_all(f, "pad").collect::<Vec<_>>() {
                    crate::convert::unset_zeroes(doc, p);
                }
            }
        }
        set_value(doc, root, "version", &RAISED.to_string())?;
        if doc.find(root, "generator_version").is_some() {
            set_value(doc, root, "generator_version", "\"10.0\"")?;
        }
        self.board.version = RAISED;
        Ok(())
    }
}
