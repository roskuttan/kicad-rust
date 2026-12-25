//! Puts symbols from a library on a page.

use crate::convert::{
    self, BODY_STYLES, DESCRIPTION, DNP, EXCLUDE_FROM_SIM, POSITION_FILES, TILDE_IS_TEXT,
};
use crate::edit::{Edit, field_name};
use ecad_edit::values::{children, point, quoted, set_point, yes};
use ecad_edit::{EditError, new_id};
use ecad_geom::{Pt, format_mm, parse_mm, pt};
use ecad_sexpr::markup::unescape;
use ecad_sexpr::{Doc, Kind, NodeId};
use std::fmt::Write;

/// Before this version, pins on a page had no ids.
const PIN_IDS: u32 = 20210126;

impl Edit<'_> {
    /// Adds a symbol from a library to the page, not turned. `source` is a library with this one
    /// symbol, as `ecad_library::Symbol` has it, and `lib_id` is `Library:Name`.
    ///
    /// It has no number yet: its reference is `R?` on all sheets that show this page.
    pub fn add_symbol(
        &mut self,
        source: &Doc,
        lib_id: &str,
        at: Pt,
        unit: u32,
    ) -> Result<NodeId, EditError> {
        self.add_symbol_with_body(source, lib_id, at, unit, 1)
    }

    /// [`Edit::add_symbol`] for symbols that can be drawn in more than one way.
    pub fn add_symbol_with_body(
        &mut self,
        source: &Doc,
        lib_id: &str,
        at: Pt,
        unit: u32,
        body: u32,
    ) -> Result<NodeId, EditError> {
        let (definition, lib_name) = self.define(source, lib_id)?;
        let text = self.symbol_text(definition, lib_id, lib_name.as_deref(), at, (unit, body));
        let node = self.page.doc.new_from_text(&text)?;
        self.add_fields(definition, node, at);
        self.insert(node);
        Ok(node)
    }

    /// Makes sure that the page's own library has this symbol. Gives the name it has there, if
    /// that is not the usual one because the page has another symbol under that.
    fn define(
        &mut self,
        source: &Doc,
        lib_id: &str,
    ) -> Result<(NodeId, Option<String>), EditError> {
        let version = |doc: &Doc| {
            let v = doc.find(doc.root(), "version").and_then(|v| doc.arg(v, 0));
            v.and_then(|a| doc.raw(a).parse().ok()).unwrap_or(0)
        };
        let (from, to) = (version(source), self.page.version);
        let library = self.library()?;
        let doc = &mut self.page.doc;
        let Some(symbol) = source.find(source.root(), "symbol") else {
            return Err(EditError::NotAnItem(source.root()));
        };
        let new = doc.import(source, symbol);
        convert::convert(doc, new, from, to);
        let item = lib_id.split_once(':').map_or(lib_id, |(_, item)| item);
        let form = shape(doc, new);
        let name_of =
            |doc: &Doc, n| doc.arg(n, 0).map_or(String::new(), |a| doc.text(a).into_owned());
        let known: Vec<(String, NodeId)> =
            doc.find_all(library, "symbol").map(|n| (name_of(doc, n), n)).collect();
        let same = known.iter().find(|(name, _)| name == lib_id);
        let Some((_, same)) = same else {
            rename(doc, new, lib_id, item);
            doc.append(library, new);
            return Ok((new, None));
        };
        if shape(doc, *same) == form {
            return Ok((*same, None));
        }
        let numbered = |name: &str| {
            name.strip_prefix(item)
                .and_then(|r| r.strip_prefix('_'))
                .is_some_and(|r| r.parse::<u32>().is_ok())
        };
        let others = known.iter().filter(|(name, _)| numbered(name));
        for (name, node) in others {
            if shape(doc, *node) == form {
                return Ok((*node, Some(name.clone())));
            }
        }
        let free = (1..).map(|i| format!("{item}_{i}")).find(|n| known.iter().all(|(k, _)| k != n));
        let name = free.unwrap_or_default();
        rename(doc, new, &name, &name);
        doc.append(library, new);
        Ok((new, Some(name)))
    }

    /// The list of the page with its own copies of symbols.
    fn library(&mut self) -> Result<NodeId, EditError> {
        let doc = &mut self.page.doc;
        let root = doc.root();
        if let Some(library) = doc.find(root, "lib_symbols") {
            return Ok(library);
        }
        let library = doc.new_from_text("(lib_symbols)")?;
        let before = |&n: &NodeId| {
            matches!(
                doc.head(n),
                Some(
                    "version"
                        | "generator"
                        | "generator_version"
                        | "uuid"
                        | "paper"
                        | "page"
                        | "title_block"
                )
            )
        };
        let last = doc.args(root).filter(before).last();
        match last {
            Some(last) => doc.insert_after(last, library),
            None => doc.append(root, library),
        }
        Ok(library)
    }

    fn symbol_text(
        &self,
        definition: NodeId,
        lib_id: &str,
        lib_name: Option<&str>,
        at: Pt,
        (unit, body): (u32, u32),
    ) -> String {
        let (doc, version) = (&self.page.doc, self.page.version);
        let mut s = String::from("(symbol ");
        if let Some(name) = lib_name {
            let _ = write!(s, "(lib_name {})", quoted(name));
        }
        let _ = write!(
            s,
            "(lib_id {}) (at {} {} 0) (unit {unit})",
            quoted(lib_id),
            format_mm(at.x),
            format_mm(at.y)
        );
        if version >= BODY_STYLES {
            let _ = write!(s, "(body_style {body})");
        } else if body != 1 {
            let _ = write!(s, "(convert {body})");
        }
        let says =
            |name| doc.find(definition, name).and_then(|n| doc.arg(n, 0)).map(|a| doc.raw(a));
        for (name, usual, since) in [
            ("exclude_from_sim", "no", EXCLUDE_FROM_SIM),
            ("in_bom", "yes", 0),
            ("on_board", "yes", 0),
            ("in_pos_files", "yes", POSITION_FILES),
            ("dnp", "no", DNP),
        ] {
            if version >= since {
                let _ = write!(s, "({name} {})", says(name).unwrap_or(usual));
            }
        }
        let _ = write!(s, "(uuid \"{}\")", new_id());

        if version >= PIN_IDS {
            let style = |part| {
                let name = doc.arg(part, 0).map_or(String::new(), |a| doc.text(a).into_owned());
                name.rsplit('_').next().and_then(|b| b.parse().ok()).unwrap_or(0)
            };
            let parts =
                doc.find_all(definition, "symbol").filter(|&p| [0, body].contains(&style(p)));
            for pin in std::iter::once(definition).chain(parts).flat_map(|p| doc.find_all(p, "pin"))
            {
                let number = doc.find(pin, "number").and_then(|n| doc.arg(n, 0));
                let number = number.map_or(String::new(), |a| doc.text(a).into_owned());
                let _ = write!(s, "(pin {} (uuid \"{}\"))", quoted(&number), new_id());
            }
        }

        let reference = quoted(&self.first_reference(definition));
        let mut projects: Vec<&str> = Vec::new();
        for (project, _) in self.uses {
            if !projects.contains(&project.as_str()) {
                projects.push(project);
            }
        }
        if !projects.is_empty() {
            s.push_str("(instances");
            for project in projects {
                let _ = write!(s, "(project {}", quoted(project));
                for (_, path) in self.uses.iter().filter(|(p, _)| p == project) {
                    let _ =
                        write!(s, "(path {} (reference {reference}) (unit {unit}))", quoted(path));
                }
                s.push(')');
            }
            s.push(')');
        }
        s.push(')');
        s
    }

    /// `R?` for a symbol whose library has `R`.
    fn first_reference(&self, definition: NodeId) -> String {
        let doc = &self.page.doc;
        let field = doc.find_all(definition, "property").find_map(|p| {
            let (name, value) = name_and_value(doc, p)?;
            (doc.text(name) == "Reference").then(|| doc.text(value).into_owned())
        });
        let field = field.unwrap_or_default();
        let prefix = field.trim_end_matches(|c: char| c.is_ascii_digit() || c == '?' || c == '*');
        format!("{}?", if prefix.is_empty() { "U" } else { prefix })
    }

    /// Copies the fields of the definition, which are around the symbol's origin.
    fn add_fields(&mut self, definition: NodeId, symbol: NodeId, at: Pt) {
        let version = self.page.version;
        let reference = self.first_reference(definition);
        let doc = &mut self.page.doc;
        let mut last = doc.find(symbol, "uuid");
        let fields: Vec<NodeId> = doc.find_all(definition, "property").collect();
        for field in fields {
            let Some((name, _)) = name_and_value(doc, field) else { continue };
            let name = doc.text(name).into_owned();
            if name.starts_with("ki_") || (name == "Description" && version < DESCRIPTION) {
                continue;
            }
            let new = doc.copy(field);
            if let Some(place) = doc.find(new, "at") {
                let p = point(doc, place);
                set_point(doc, place, at + pt(p.x, p.y.saturating_neg()));
            }
            if let Some((_, value)) = name_and_value(doc, new) {
                match &*name {
                    "Reference" => doc.set_str(value, &reference),
                    "Value" => {
                        let plain = unescape(&doc.text(value));
                        doc.set_str(value, &plain);
                    }
                    "Datasheet" if version < TILDE_IS_TEXT && doc.text(value).is_empty() => {
                        doc.set_str(value, "~");
                    }
                    _ => {}
                }
            }
            if let Some(before) = last {
                doc.insert_after(before, new);
                last = Some(new);
            }
        }
    }
}

fn name_and_value(doc: &Doc, field: NodeId) -> Option<(NodeId, NodeId)> {
    let name = field_name(doc, field)?;
    Some((name, doc.args(field).skip_while(|&a| a != name).nth(1)?))
}

/// The parts of a symbol are named after the symbol, followed by their unit and body style.
fn rename(doc: &mut Doc, symbol: NodeId, name: &str, part_name: &str) {
    if let Some(a) = doc.arg(symbol, 0) {
        doc.set_str(a, name);
    }
    let parts: Vec<NodeId> = doc.find_all(symbol, "symbol").collect();
    for part in parts {
        if let Some(a) = doc.arg(part, 0) {
            let new = format!("{part_name}{}", part_end(&doc.text(a)));
            doc.set_str(a, &new);
        }
    }
}

/// `_1_1` of `LM358_1_1`.
fn part_end(name: &str) -> &str {
    let start = name.rmatch_indices('_').nth(1).map_or(0, |(i, _)| i);
    &name[start..]
}

/// Everything about a definition except its name, in a form that is the same for all ways to write
/// the same thing.
fn shape(doc: &Doc, symbol: NodeId) -> String {
    let mut out = String::new();
    let name = doc.arg(symbol, 0);
    write_shape(doc, symbol, name, &mut out);
    out
}

fn write_shape(doc: &Doc, n: NodeId, name: Option<NodeId>, out: &mut String) {
    let head = doc.head(n).unwrap_or("");
    // The order of points says something, that of properties, pins and drawings does not.
    let any_order =
        matches!(head, "symbol" | "property" | "pin" | "effects" | "font" | "stroke" | "fill");
    let hides = |list: NodeId| {
        yes(doc, list, "hide")
            || doc.args(list).any(|a| doc.kind(a) == Kind::Atom && doc.raw(a) == "hide")
    };
    let mut lists = Vec::new();
    out.push('(');
    out.push_str(head);
    let hidden = match head {
        "effects" => false,
        "property" => hides(n) || doc.find(n, "effects").is_some_and(hides),
        _ => hides(n),
    };
    if hidden {
        out.push_str(" hide");
    }
    for c in children(doc, n) {
        if doc.kind(c) != Kind::List {
            let word = doc.text(c);
            if Some(c) == name {
                continue;
            }
            if doc.kind(c) == Kind::Atom && (word == "hide" || word == "global") {
                continue;
            }
            out.push(' ');
            match parse_mm(&word).filter(|_| doc.kind(c) == Kind::Atom) {
                Some(number) => _ = write!(out, "{number}"),
                None => _ = write!(out, "{word:?}"),
            }
            continue;
        }
        let head = doc.head(c).unwrap_or("");
        let word = doc.arg(c, 0).map_or("", |a| doc.raw(a));
        let usual = match head {
            "in_bom" | "on_board" | "in_pos_files" => word == "yes",
            "hide" | "uuid" | "id" => true,
            _ => word == "no",
        };
        if usual {
            continue;
        }
        let mut text = String::new();
        if head == "symbol" {
            text.push_str(part_end(
                &doc.arg(c, 0).map_or(String::new(), |a| doc.text(a).into_owned()),
            ));
            write_shape(doc, c, doc.arg(c, 0), &mut text);
        } else {
            write_shape(doc, c, None, &mut text);
        }
        lists.push(text);
    }
    if any_order {
        lists.sort();
    }
    out.extend(lists);
    out.push(')');
}
