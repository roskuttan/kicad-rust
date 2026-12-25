//! Reads and writes what a footprint says about its component, directly in the file's tree.

use ecad_board::{Edit, EditError};
use ecad_edit::values::quoted;
use ecad_sexpr::{Doc, Kind, NodeId};

/// The text behind a word, `F.Cu` for `(layer "F.Cu")`. Empty if there is none.
pub fn text_of(doc: &Doc, node: NodeId, name: &str) -> String {
    let value = doc.find(node, name).and_then(|n| doc.arg(n, 0));
    value.map_or(String::new(), |a| doc.text(a).into_owned())
}

/// All fields with their text, also those that are not items yet in old files.
pub fn fields(doc: &Doc, footprint: NodeId) -> Vec<(NodeId, String, String)> {
    let mut out = Vec::new();
    for n in doc.args(footprint) {
        let Some(head) = doc.head(n) else { continue };
        let text = |i| doc.arg(n, i).map_or(String::new(), |a| doc.text(a).into_owned());
        let name = match (head, &*text(0)) {
            ("property", "ki_fp_filters") => continue,
            ("property", name) => name.to_owned(),
            ("fp_text", "reference") => "Reference".to_owned(),
            ("fp_text", "value") => "Value".to_owned(),
            _ => continue,
        };
        out.push((n, name, text(1)));
    }
    out
}

pub fn filters(doc: &Doc, footprint: NodeId) -> (Option<NodeId>, String) {
    let found = doc
        .find_all(footprint, "property")
        .find(|&n| doc.arg(n, 0).is_some_and(|a| doc.text(a) == "ki_fp_filters"));
    let text =
        found.and_then(|n| doc.arg(n, 1)).map_or(String::new(), |a| doc.text(a).into_owned());
    (found, text)
}

pub fn has_attribute(doc: &Doc, footprint: NodeId, name: &str) -> bool {
    doc.find(footprint, "attr").is_some_and(|n| doc.args(n).any(|a| doc.text(a) == name))
}

pub fn set_attribute(
    e: &mut Edit,
    footprint: NodeId,
    name: &str,
    on: bool,
) -> Result<(), EditError> {
    e.change(footprint, |doc| {
        let list = match doc.find(footprint, "attr") {
            Some(list) => list,
            None if !on => return,
            None => {
                let head = doc.new_atom("attr");
                let list = doc.new_list(&[head]);
                insert(
                    doc,
                    footprint,
                    list,
                    &[
                        "at",
                        "transform",
                        "descr",
                        "tags",
                        "property",
                        "fp_text",
                        "path",
                        "sheetname",
                        "sheetfile",
                    ],
                );
                list
            }
        };
        if on {
            let word = doc.new_atom(name);
            doc.append(list, word);
            return;
        }
        let head = doc.children(list).next();
        doc.remove_where(list, |doc, a| {
            Some(a) != head && doc.kind(a) != Kind::List && doc.text(a) == name
        });
        if doc.args(list).next().is_none() {
            doc.remove(footprint, list);
        }
    })
}

/// Puts a list into a footprint, behind the last of the lists named in `after`.
pub fn insert(doc: &mut Doc, footprint: NodeId, list: NodeId, after: &[&str]) {
    let before =
        doc.args(footprint).filter(|&n| doc.head(n).is_some_and(|h| after.contains(&h))).last();
    match before {
        Some(before) => doc.insert_after(before, list),
        None => doc.append(footprint, list),
    }
}

/// What stands before the link to the schematic in a footprint.
const HEAD: [&str; 14] = [
    "layer",
    "uuid",
    "tstamp",
    "at",
    "transform",
    "descr",
    "tags",
    "height",
    "property",
    "fp_text",
    "component_classes",
    "path",
    "sheetname",
    "sheetfile",
];

/// Replaces a list of a footprint by `text`, or takes it out if that is empty.
pub fn set_list(e: &mut Edit, footprint: NodeId, name: &str, text: &str) -> Result<(), EditError> {
    e.change(footprint, |doc| {
        if text.is_empty() {
            doc.remove_where(footprint, |doc, n| doc.head(n) == Some(name));
            return Ok(());
        }
        let new = doc.new_from_text(text)?;
        if let Some(old) = doc.find(footprint, name) {
            doc.insert_after(old, new);
            doc.remove(footprint, old);
            return Ok(());
        }
        let end = HEAD.iter().position(|h| *h == name).unwrap_or(HEAD.len());
        // Titles may stand after the drawings in old files.
        let after: Vec<&str> = HEAD[..end].iter().copied().filter(|h| *h != "fp_text").collect();
        insert(doc, footprint, new, &after);
        Ok(())
    })?
}

pub fn set_text(e: &mut Edit, footprint: NodeId, name: &str, text: &str) -> Result<(), EditError> {
    let list = if text.is_empty() { String::new() } else { format!("({name} {})", quoted(text)) };
    set_list(e, footprint, name, &list)
}

/// The names in `(component_classes (class "A") (class "B"))`.
pub fn classes(doc: &Doc, footprint: NodeId) -> Vec<String> {
    let list = doc.find(footprint, "component_classes");
    let names =
        list.into_iter().flat_map(|l| doc.find_all(l, "class")).filter_map(|c| doc.arg(c, 0));
    names.map(|a| doc.text(a).into_owned()).collect()
}

pub fn units(doc: &Doc, footprint: NodeId) -> Vec<(String, Vec<String>)> {
    let list = doc.find(footprint, "units");
    let units = list.into_iter().flat_map(|l| doc.find_all(l, "unit"));
    units
        .map(|u| {
            let pins = doc.find(u, "pins").into_iter().flat_map(|p| doc.args(p));
            (text_of(doc, u, "name"), pins.map(|a| doc.text(a).into_owned()).collect())
        })
        .collect()
}

pub fn jumpers(doc: &Doc, footprint: NodeId) -> Vec<Vec<String>> {
    let groups = doc.find(footprint, "jumper_pad_groups").into_iter().flat_map(|l| doc.args(l));
    groups.map(|g| doc.children(g).map(|a| doc.text(a).into_owned()).collect()).collect()
}

pub fn quoted_all(words: &[String]) -> String {
    words.iter().map(|w| quoted(w)).collect::<Vec<_>>().join(" ")
}

pub struct Pad {
    pub node: NodeId,
    pub number: String,
    pub net: String,
    pub function: String,
    pub kind: String,
    pub on_copper: bool,
    pub id: String,
}

pub fn pads(doc: &Doc, footprint: NodeId) -> Vec<Pad> {
    let read = |n| {
        let layers = doc.find(n, "layers");
        let net = doc.find(n, "net").and_then(|l| doc.args(l).last());
        Pad {
            node: n,
            number: doc.arg(n, 0).map_or(String::new(), |a| doc.text(a).into_owned()),
            net: net.map_or(String::new(), |a| doc.text(a).into_owned()),
            function: text_of(doc, n, "pinfunction"),
            kind: text_of(doc, n, "pintype"),
            on_copper: layers.is_some_and(|l| doc.args(l).any(|a| doc.text(a).ends_with(".Cu"))),
            id: ecad_edit::id(doc, n).unwrap_or_default(),
        }
    };
    doc.find_all(footprint, "pad").map(read).collect()
}
