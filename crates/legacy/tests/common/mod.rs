//! Brings files of different versions into one form.

use ecad_sexpr::{Doc, NodeId};

/// Tokens that are newer than the version we write. KiCad adds them with these values.
const NEWER: [&str; 7] = [
    "(body_style 1)",
    "(body_styles demorgan)",
    "(show_name no)",
    "(do_not_autoplace no)",
    "(in_pos_files yes)",
    "(duplicate_pin_numbers_are_jumpers no)",
    "(embedded_fonts no)",
];

/// A piece of a file as one line. The order of the parts of a drawing does not matter.
pub fn flat(doc: &Doc, n: NodeId) -> String {
    let Some(head) = doc.head(n) else { return doc.raw(n).to_owned() };
    let mut parts: Vec<String> = doc.children(n).map(|c| flat(doc, c)).collect();
    // Ids differ, and with them the paths and the lists of pins that are only there for ids.
    let own = |p: &String| p.starts_with("(uuid") || (p.starts_with("(pin ") && !p.contains("(at"));
    parts.retain(|p| !own(p));
    if head == "path" || head == "project" {
        parts.remove(1);
    }
    if head == "convert" {
        parts[0] = "body_style".to_owned();
    }
    parts.retain(|p| !NEWER.contains(&p.as_str()) && !p.ends_with("_0_0\")"));
    // Fields had this in the look of their text.
    let inside = |p: &str| p.starts_with("(effects") && p.ends_with(" (hide yes))");
    if let Some(look) = parts.iter_mut().find(|p| inside(p)) {
        *look = look.replace(" (hide yes)", "");
        parts.push("(hide yes)".to_owned());
    }
    // An empty text in old files, which KiCad 11 takes as it is.
    if head == "property" {
        parts.iter_mut().filter(|p| *p == "~").for_each(String::clear);
    }
    // KiCad shows fields that old files do not have. They are empty, so nobody sees it.
    if head == "property" && parts.iter().any(String::is_empty) {
        parts.retain(|p| p != "(hide yes)");
    }
    // The order counts for points, but not for the parts of a drawing.
    if parts[0] != "pts" && parts.iter().skip(1).any(|p| p.starts_with('(')) {
        parts[1..].sort();
    }
    if parts == ["power", "global"] {
        parts.pop();
    }
    format!("({})", parts.join(" "))
}
