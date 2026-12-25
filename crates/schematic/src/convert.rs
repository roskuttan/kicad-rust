//! Turns a symbol from a library into one that a page of another version can hold.

use crate::model::Page;
use ecad_edit::EditError;
use ecad_edit::values::{children, yes};
use ecad_geom::{format_mm, parse_mm};
use ecad_sexpr::markup::modern_overbars;
use ecad_sexpr::{Doc, Kind, NodeId};

pub(crate) const DNP: u32 = 20220914;
pub(crate) const EXCLUDE_FROM_SIM: u32 = 20230409;
pub(crate) const DESCRIPTION: u32 = 20230620;
pub(crate) const BODY_STYLES: u32 = 20250827;
pub(crate) const POSITION_FILES: u32 = 20251012;
pub(crate) const TILDE_IS_TEXT: u32 = 20250318;
/// From this date `(hide yes)` stands beside the effects of a field, not in them.
const FIELD_FLAGS: u32 = 20251028;
/// From this date flags are `(hide yes)` instead of `hide`.
const PLAIN_FLAGS: u32 = 20241004;
const OVERBAR_BRACES: u32 = 20210606;
const REGULAR_WIDTH: u32 = 20260826;
const LOCAL_POWER: u32 = 20250227;
const NO_PROPERTY_IDS: u32 = 20220929;

/// What came with a version. Older ones would not open the file.
const NEW_PARTS: [(&str, u32); 21] = [
    ("text_box", 20220126),
    ("unit_name", 20220914),
    ("show_name", 20220903),
    ("do_not_autoplace", 20220904),
    ("exclude_from_sim", EXCLUDE_FROM_SIM),
    ("embedded_fonts", 20240620),
    ("embedded_files", 20240620),
    ("jumper_pin_groups", 20250324),
    ("duplicate_pin_numbers_are_jumpers", 20250324),
    ("body_styles", BODY_STYLES),
    // Of rectangles.
    ("radius", 20250829),
    ("in_pos_files", POSITION_FILES),
    ("ellipse", 20260508),
    ("ellipse_arc", 20260508),
    ("pin_maps", 20260629),
    ("associated_footprints", 20260629),
    ("start_shape", 20260818),
    ("end_shape", 20260818),
    ("custom_property", 20260830),
    ("number_display", 20261123),
    ("private", 20241209),
];

/// Changes everything in `n`, which is written as in version `from`, to the form of version `to`.
pub(crate) fn convert(doc: &mut Doc, n: NodeId, from: u32, to: u32) {
    let mut stack = vec![n];
    while let Some(list) = stack.pop() {
        doc.remove_where(list, |doc, c| {
            let word = match doc.kind(c) {
                Kind::List => doc.head(c),
                Kind::Atom => Some(doc.raw(c)),
                Kind::Str => None,
            };
            if word == Some("radius") && doc.head(list) != Some("rectangle") {
                return false;
            }
            let is_new =
                word.is_some_and(|w| NEW_PARTS.iter().any(|(p, first)| *p == w && to < *first));
            is_new
                || (to >= NO_PROPERTY_IDS
                    && doc.head(list) == Some("property")
                    && doc.head(c) == Some("id"))
        });
        match doc.head(list) {
            Some("power") if to < LOCAL_POWER => {
                let head = doc.children(list).next();
                doc.remove_where(list, |_, c| Some(c) != head);
            }
            Some("font") => bold_width(doc, list, from, to),
            Some("property") => {
                hide(doc, list, to);
                texts(doc, list, 1, from, to);
                let field = doc.args(list).find(|&a| doc.kind(a) == Kind::Str);
                if let Some(name) =
                    field.filter(|&a| from < DESCRIPTION && doc.text(a) == "ki_description")
                    && to >= DESCRIPTION
                {
                    doc.set_str(name, "Description");
                }
            }
            Some("name" | "number") => texts(doc, list, 0, from, to),
            _ => {}
        }
        for c in children(doc, list) {
            if doc.kind(c) == Kind::List {
                stack.push(c);
            }
        }
    }
    if to < PLAIN_FLAGS {
        bare_flags(doc, n);
    }
}

/// Makes a page of KiCad 8 or 9 one of a later version.
pub(crate) fn raise(page: &mut Page, to: u32) -> Result<(), EditError> {
    let from = page.version;
    let doc = &mut page.doc;
    let root = doc.root();
    convert(doc, root, from, to);
    if from < BODY_STYLES {
        // A second body needed no words before. It was always called De Morgan.
        let library = doc.find(root, "lib_symbols");
        let symbols: Vec<_> = library.into_iter().flat_map(|l| doc.find_all(l, "symbol")).collect();
        for s in symbols {
            let second = |u: NodeId| {
                doc.arg(u, 0).is_some_and(|a| doc.text(a).ends_with("_2")) && doc.args(u).nth(1).is_some()
            };
            let has_second = doc.find_all(s, "symbol").any(second);
            let name = doc.arg(s, 0).filter(|_| has_second && doc.find(s, "body_styles").is_none());
            if let Some(name) = name {
                let styles = doc.new_from_text("(body_styles demorgan)")?;
                doc.insert_after(name, styles);
            }
        }
    }
    ecad_edit::values::set_value(doc, root, "version", &to.to_string())?;
    page.version = to;
    Ok(())
}

/// The old ways to write a bar over a text, and to write no text at all.
fn texts(doc: &mut Doc, list: NodeId, at: usize, from: u32, to: u32) {
    let mut words = doc.args(list).filter(|&a| doc.kind(a) != Kind::List && doc.raw(a) != "private");
    let Some(a) = words.nth(at) else { return };
    let mut text = doc.text(a).into_owned();
    if from < OVERBAR_BRACES && to >= OVERBAR_BRACES {
        text = modern_overbars(&text);
    }
    if from < TILDE_IS_TEXT && to >= TILDE_IS_TEXT && text == "~" {
        text.clear();
    }
    if *text != *doc.text(a) {
        doc.set_str(a, &text);
    }
}

/// Puts the word that hides a field where this version has it.
fn hide(doc: &mut Doc, field: NodeId, to: u32) {
    let is_hide = |doc: &Doc, c: NodeId| {
        doc.head(c) == Some("hide") || (doc.kind(c) == Kind::Atom && doc.raw(c) == "hide")
    };
    let Some(effects) = doc.find(field, "effects") else { return };
    let mut hidden = false;
    for list in [field, effects] {
        let bare = doc.args(list).any(|a| doc.kind(a) == Kind::Atom && doc.raw(a) == "hide");
        hidden |= bare || yes(doc, list, "hide");
        doc.remove_where(list, is_hide);
    }
    if hidden && let Ok(new) = doc.new_from_text("(hide yes)") {
        match doc.find(field, "at").filter(|_| to >= FIELD_FLAGS) {
            Some(at) => doc.insert_after(at, new),
            None => doc.append(effects, new),
        }
    }
}

/// Bold letters of the stroke font are 1.6 times as wide. What the file has is the width before
/// or after that.
fn bold_width(doc: &mut Doc, font: NodeId, from: u32, to: u32) {
    let was_drawn = from < REGULAR_WIDTH;
    if was_drawn == (to < REGULAR_WIDTH) || doc.find(font, "face").is_some() {
        return;
    }
    let bold = doc.args(font).any(|a| doc.kind(a) == Kind::Atom && doc.raw(a) == "bold");
    if !bold && !yes(doc, font, "bold") {
        return;
    }
    if let Some(a) = doc.find(font, "thickness").and_then(|t| doc.arg(t, 0))
        && let Some(width) = parse_mm(doc.raw(a))
    {
        let factor = if was_drawn { 1.0 / 1.6 } else { 1.6 };
        doc.set_atom(a, &format_mm(ecad_geom::round(width as f64 * factor)));
    }
}

/// `(hide yes)` becomes `hide`, and `(hide no)` nothing.
fn bare_flags(doc: &mut Doc, n: NodeId) {
    let mut stack = vec![n];
    while let Some(list) = stack.pop() {
        for c in children(doc, list) {
            if doc.kind(c) != Kind::List {
                continue;
            }
            let flag =
                doc.head(c).filter(|h| matches!(*h, "hide" | "bold" | "italic")).map(str::to_owned);
            let word = doc.arg(c, 0).map(|a| doc.raw(a).to_owned());
            match (flag, word.as_deref()) {
                (Some(flag), Some("yes")) => {
                    let new = doc.new_atom(&flag);
                    doc.insert_after(c, new);
                    doc.remove(list, c);
                }
                (Some(_), Some("no")) => {
                    doc.remove(list, c);
                }
                _ => stack.push(c),
            }
        }
    }
}
