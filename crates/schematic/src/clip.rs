//! Taking a part of a page to another place, or another schematic, as text in the form that KiCad
//! has on its clipboard: the symbols of the library, then the items, one after the other.

use crate::edit::{is_setting, reference_value};
use crate::place::PIN_IDS;
use crate::{Design, Edit, Page, ReadError};
use ecad_edit::values::quoted;
use ecad_edit::{EditError, id, new_id, renew_ids, with_members};
use ecad_sexpr::{Doc, Kind, NodeId, Style};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

/// The oldest version with instances in symbols, and the first with the word that follows it.
const INSTANCES: u32 = 20230121;
const LATEST: u32 = 20250114;

impl Design {
    /// These items of the page behind a sheet, with the references that symbols have there.
    pub fn excerpt(&self, sheet: usize, nodes: &[NodeId]) -> String {
        let page = self.page(sheet);
        let mut doc = page.doc.clone();
        let root = doc.root();
        let wanted = with_members(&doc, nodes);
        let head = doc.children(root).next();
        doc.remove_where(root, |doc, n| {
            Some(n) != head && !wanted.contains(&n) && doc.head(n) != Some("lib_symbols")
        });
        let text_of = |doc: &Doc, n| doc.arg(n, 0).map(|a| doc.text(a).into_owned());
        let mut used = HashSet::new();
        for part in self.parts.iter().filter(|p| p.sheet == sheet) {
            let node = page.symbols[part.symbol].node;
            if !wanted.contains(&node) {
                continue;
            }
            let name = doc.find(node, "lib_name").or_else(|| doc.find(node, "lib_id"));
            used.extend(name.and_then(|n| text_of(&doc, n)));
            if let Some(a) = reference_value(&doc, node) {
                doc.set_str(a, &part.reference);
            }
            if let Some(a) = doc.find(node, "unit").and_then(|u| doc.arg(u, 0)) {
                doc.set_atom(a, &part.unit.max(1).to_string());
            }
        }
        if let Some(library) = doc.find(root, "lib_symbols") {
            // One symbol can be made from another.
            let all: Vec<NodeId> = doc.find_all(library, "symbol").collect();
            for &n in &all {
                if text_of(&doc, n).is_some_and(|name| used.contains(&name)) {
                    let base = doc.find(n, "extends").and_then(|e| text_of(&doc, e));
                    used.extend(base);
                }
            }
            let head = doc.children(library).next();
            doc.remove_where(library, |doc, n| {
                Some(n) != head && !text_of(doc, n).is_some_and(|name| used.contains(&name))
            });
        }
        let text = doc.write(Style::Normal);
        let inner = text.trim().strip_prefix("(kicad_sch").and_then(|t| t.strip_suffix(')'));
        inner.unwrap_or(&text).trim().to_owned()
    }
}

impl Page {
    /// Reads what [`Design::excerpt`] or KiCad put on the clipboard. A whole page will do, too.
    pub fn from_excerpt(text: &str) -> Result<Page, ReadError> {
        let text = text.trim();
        if text.starts_with("(kicad_sch") {
            return Page::parse(text);
        }
        let version = match () {
            _ if text.contains("(exclude_from_sim") => LATEST,
            _ if text.contains("(instances") => INSTANCES,
            _ => 20211123,
        };
        Page::parse(format!("(kicad_sch (version {version}) (generator \"clipboard\") {text})"))
    }
}

impl Edit<'_> {
    /// Adds everything on another page except sheets, with ids of its own. Symbols keep their
    /// references. Gives the new items.
    pub fn paste(&mut self, from: &Page) -> Result<Vec<NodeId>, EditError> {
        let mut new_ids = HashMap::new();
        let mut nodes = Vec::new();
        let library = from.doc.find(from.doc.root(), "lib_symbols");
        let text_of = |doc: &Doc, n: NodeId, name: &str| {
            let a = doc.arg(doc.find(n, name)?, 0)?;
            Some(doc.text(a).into_owned())
        };
        for item in from.doc.args(from.doc.root()) {
            let Some(head) = from.doc.head(item).filter(|h| !is_setting(h) && *h != "sheet") else {
                continue;
            };
            let is_symbol = head == "symbol";
            // Its definition comes along.
            let mut lib_name = None;
            if is_symbol && let Some(lib_id) = text_of(&from.doc, item, "lib_id") {
                let name = text_of(&from.doc, item, "lib_name").unwrap_or(lib_id.clone());
                let is_it =
                    |&n: &NodeId| from.doc.arg(n, 0).is_some_and(|a| *from.doc.text(a) == *name);
                let mut known = library.into_iter().flat_map(|l| from.doc.find_all(l, "symbol"));
                if let Some(definition) = known.find(is_it) {
                    let mut source =
                        Doc::parse(format!("(kicad_symbol_lib (version {}))", from.version))?;
                    let definition = source.import(&from.doc, definition);
                    source.append(source.root(), definition);
                    lib_name = self.define(&source, &lib_id)?.1;
                }
            }
            let version = self.page.version;
            let doc = &mut self.page.doc;
            let node = doc.import(&from.doc, item);
            if id(doc, node).is_none() {
                let new = doc.new_from_text(&format!("(uuid \"{}\")", new_id()))?;
                doc.append(node, new);
            }
            renew_ids(doc, node, &mut new_ids);
            if is_symbol {
                let reference = reference_value(doc, node).map(|a| doc.text(a).into_owned());
                let unit = doc.find(node, "unit").and_then(|u| doc.arg(u, 0));
                let unit = unit.and_then(|a| doc.raw(a).parse().ok()).unwrap_or(1);
                doc.remove_where(node, |doc, n| {
                    matches!(doc.head(n), Some("instances" | "lib_name"))
                        || (version < PIN_IDS && doc.head(n) == Some("pin"))
                });
                if let Some(name) = lib_name {
                    let name = doc.new_from_text(&format!("(lib_name {})", quoted(&name)))?;
                    match doc.children(node).next() {
                        Some(head) => doc.insert_after(head, name),
                        None => doc.append(node, name),
                    }
                }
                if let Some(text) = self.instances_text(&reference.unwrap_or_default(), unit) {
                    let doc = &mut self.page.doc;
                    let instances = doc.new_from_text(&text)?;
                    doc.append(node, instances);
                }
            }
            self.insert(node);
            nodes.push(node);
        }
        let doc = &mut self.page.doc;
        for &node in &nodes {
            let members: Vec<NodeId> =
                doc.find(node, "members").into_iter().flat_map(|m| doc.args(m)).collect();
            for m in members.into_iter().filter(|&m| doc.kind(m) != Kind::List).collect::<Vec<_>>()
            {
                if let Some(new) = new_ids.get(&*doc.text(m)) {
                    doc.set_str(m, new);
                }
            }
        }
        Ok(nodes)
    }

    /// What a symbol is called on each sheet that shows this page. `None` for pages that are not
    /// part of a design.
    pub(crate) fn instances_text(&self, reference: &str, unit: u32) -> Option<String> {
        let mut projects: Vec<&str> = Vec::new();
        for (project, _) in self.uses {
            if !projects.contains(&project.as_str()) {
                projects.push(project);
            }
        }
        let reference = quoted(reference);
        let mut s = String::from("(instances");
        for project in &projects {
            let _ = write!(s, "(project {}", quoted(project));
            for (_, path) in self.uses.iter().filter(|(p, _)| p == project) {
                let _ = write!(s, "(path {} (reference {reference}) (unit {unit}))", quoted(path));
            }
            s.push(')');
        }
        s.push(')');
        (!projects.is_empty()).then_some(s)
    }
}
