//! Reads and writes values in the tree of a file. Nothing is written if the value stays the same,
//! so its spelling stays too.

use crate::EditError;
use ecad_geom::{Angle, Pt, format_mm, parse_mm, pt};
use ecad_sexpr::{Doc, Kind, NodeId};

/// An angle from 0 up to 360.
pub fn full(a: Angle) -> Angle {
    a.normalized()
}

/// An angle over -180 and up to 180.
pub fn half(a: Angle) -> Angle {
    let a = a.normalized().0;
    Angle(if a > 180.0 { a - 360.0 } else { a })
}

/// As KiCad writes it: at most ten digits.
pub fn format_angle(a: Angle) -> String {
    let digits = if a.0.abs() >= 100.0 { 7 } else { 8 };
    let s = format!("{:.digits$}", a.0);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_owned() } else { s.to_owned() }
}

pub fn children(doc: &Doc, n: NodeId) -> Vec<NodeId> {
    doc.args(n).collect()
}

/// Finds a list, or adds an empty one.
pub fn child(doc: &mut Doc, n: NodeId, name: &str) -> NodeId {
    doc.find(n, name).unwrap_or_else(|| {
        let head = doc.new_atom(name);
        let list = doc.new_list(&[head]);
        doc.append(n, list);
        list
    })
}

pub fn yes(doc: &Doc, n: NodeId, name: &str) -> bool {
    doc.find(n, name).is_some_and(|c| !doc.arg(c, 0).is_some_and(|a| doc.raw(a) == "no"))
}

pub fn point(doc: &Doc, n: NodeId) -> Pt {
    let get = |i| doc.arg(n, i).and_then(|a| parse_mm(doc.raw(a))).unwrap_or(0);
    pt(get(0), get(1))
}

/// Writes a point. A value that stays the same keeps its spelling.
pub fn set_point(doc: &mut Doc, n: NodeId, p: Pt) {
    for (i, v) in [p.x, p.y].into_iter().enumerate() {
        if let Some(a) = doc.arg(n, i)
            && parse_mm(doc.raw(a)).is_some_and(|old| old != v)
        {
            doc.set_atom(a, &format_mm(v));
        }
    }
}

pub fn set_atom(doc: &mut Doc, a: NodeId, value: &str) {
    if doc.raw(a) != value {
        doc.set_atom(a, value);
    }
}

pub fn degrees(doc: &Doc, a: Option<NodeId>) -> Option<Angle> {
    doc.raw(a?).parse().ok().map(Angle)
}

pub fn number(doc: &Doc, n: NodeId, name: &str) -> Angle {
    let value = doc.find(n, name).and_then(|c| degrees(doc, doc.arg(c, 0)));
    value.unwrap_or_default()
}

pub fn set_number(doc: &mut Doc, n: NodeId, name: &str, value: Angle) {
    let list = child(doc, n, name);
    match doc.arg(list, 0) {
        Some(a) => set_atom(doc, a, &format_angle(value)),
        None => {
            let a = doc.new_atom(&format_angle(value));
            doc.append(list, a);
        }
    }
}

pub fn at_angle(doc: &Doc, at: NodeId) -> Angle {
    degrees(doc, doc.arg(at, 2)).unwrap_or_default()
}

pub fn set_at_angle(doc: &mut Doc, at: NodeId, value: Angle) {
    let value = format_angle(value);
    if let Some(a) = doc.arg(at, 2)
        && degrees(doc, Some(a)).is_some()
    {
        return set_atom(doc, a, &value);
    }
    if value != "0"
        && let Some(y) = doc.arg(at, 1)
    {
        let a = doc.new_atom(&value);
        doc.insert_after(y, a);
    }
}

/// Replaces a token, quoted if it was quoted.
pub fn set_same_kind(doc: &mut Doc, a: NodeId, value: &str) {
    if doc.text(a) == value {
        return;
    }
    match doc.kind(a) {
        Kind::Atom if ecad_sexpr::is_atom(value) => doc.set_atom(a, value),
        _ => doc.set_str(a, value),
    }
}

/// Text in quotes, as a file has it.
pub fn quoted(text: &str) -> String {
    format!("\"{}\"", ecad_sexpr::escape(text))
}

/// Gives `(name value)` in `parent` this value, written as in the file.
pub fn set_value(doc: &mut Doc, parent: NodeId, name: &str, value: &str) -> Result<(), EditError> {
    let new = doc.new_from_text(&format!("({name} {value})"))?;
    match doc.find(parent, name) {
        Some(old) => {
            doc.insert_after(old, new);
            doc.remove(parent, old);
        }
        None => doc.append(parent, new),
    }
    Ok(())
}
