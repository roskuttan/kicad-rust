//! Turns a footprint from a library into one that a board of another version can hold.

use crate::read::{arc_around, since};
use ecad_edit::values::*;
use ecad_edit::{id, is_group, new_id};
use ecad_geom::{Angle, Arc, format_mm, parse_mm};
use ecad_sexpr::markup::modern_overbars;
use ecad_sexpr::{Doc, Kind, NodeId};

/// From this date reference, value and all other fields are items of the same kind.
pub(crate) const FIELD_ITEMS: u32 = 20230620;
/// From this date flags are `(hide yes)` instead of `hide`, and ids are called `uuid`.
pub(crate) const PLAIN_FLAGS: u32 = 20231014;
/// Until then the id of a group is called `id`.
const GROUP_UUID: u32 = 20231215;
const FOOTPRINT_WORD: u32 = 20201115;
const LAST_VERSION_WITHOUT_ATTRIBUTES: u32 = 20200825;
/// Arcs up to this date have a centre, a start and an angle.
const LAST_ARCS_BY_CENTER: u32 = 20210925;
const LAST_NET_TIES_BY_KEYWORD: u32 = 20220815;
pub(crate) const TRANSFORM: u32 = 20260616;

/// Parts of a footprint that came with a version. Older ones would not open the file.
const NEW_PARTS: [(&str, u32); 18] = [
    ("group", 20200811),
    ("private_layers", 20220427),
    ("net_tie_pad_groups", 20220815),
    ("table", 20240202),
    ("embedded_fonts", 20240706),
    ("embedded_files", 20240706),
    ("component_classes", 20240928),
    ("duplicate_pad_numbers_are_jumpers", 20250324),
    ("jumper_pad_groups", 20250324),
    ("stackup", 20250818),
    ("point", 20250901),
    ("units", 20250909),
    ("barcode", 20250914),
    ("variant", 20260101),
    ("fp_ellipse", 20260508),
    ("fp_ellipse_arc", 20260508),
    ("constraint", 20260624),
    ("height", 20261017),
];

/// The same for what is deeper inside.
const NEW_VALUES: [(&str, u32); 9] = [
    ("padstack", 20240929),
    ("tenting", 20240609),
    ("radius", 20250829),
    ("backdrill", 20251101),
    ("tertiary_drill", 20251101),
    ("die_delay", 20250401),
    ("sim_electrical_type", 20260521),
    ("start_shape", 20260818),
    ("end_shape", 20260818),
];

const NEW_WORDS: [(&str, u32); 3] =
    [("allow_soldermask_bridges", 20220606), ("dnp", 20230410), ("exclude_from_sim", 20260828)];

/// Whether a board of this version can hold a part or an attribute of a footprint.
pub(crate) fn knows(version: u32, name: &str) -> bool {
    let mut all = NEW_PARTS.iter().chain(&NEW_VALUES).chain(&NEW_WORDS);
    all.find(|(n, _)| *n == name).is_none_or(|(_, from)| version >= *from)
}

/// Lists in a footprint that are items with an id.
pub(crate) fn is_part(doc: &Doc, n: NodeId) -> bool {
    match doc.head(n) {
        Some("property") => doc.find(n, "at").is_some(),
        Some("pad" | "zone" | "table" | "dimension" | "barcode" | "point" | "image" | "group") => {
            true
        }
        Some(h) => h.starts_with("fp_"),
        None => false,
    }
}

/// The name of a field, whichever way the file keeps it.
pub(crate) fn field_name(doc: &Doc, n: NodeId) -> Option<String> {
    let name = doc.text(doc.arg(n, 0)?);
    match (doc.head(n)?, &*name) {
        ("property", _) => Some(name.into_owned()),
        ("fp_text", "reference") => Some("Reference".to_owned()),
        ("fp_text", "value") => Some("Value".to_owned()),
        _ => None,
    }
}

/// A new field of a footprint, hidden on a fabrication layer, as a board of this version has it.
pub(crate) fn field_text(version: u32, name: &str, value: &str, layer: &str) -> String {
    let (name, value) = (quoted(name), quoted(value));
    if version < FIELD_ITEMS {
        return format!("(property {name} {value})");
    }
    let (hide, id) =
        if version < PLAIN_FLAGS { ("hide", "tstamp") } else { ("(hide yes)", "uuid") };
    format!(
        "(property {name} {value} (at 0 0 0) (layer {}) {hide} ({id} \"{}\") \
         (effects (font (size 1 1) (thickness 0.15))))",
        quoted(layer),
        new_id()
    )
}

/// Everything in the footprint `n`, which is written as in version `from`, gets the form of
/// version `to`. The footprint stands at the origin.
pub(crate) fn convert(doc: &mut Doc, n: NodeId, from: u32, to: u32) {
    let word = if to < FOOTPRINT_WORD { "module" } else { "footprint" };
    if let Some(head) = doc.children(n).next() {
        set_atom(doc, head, word);
    }
    doc.remove_where(n, |doc, c| {
        let own = [
            "version",
            "generator",
            "generator_version",
            "tedit",
            "path",
            "sheetname",
            "sheetfile",
        ];
        doc.head(c).is_some_and(|h| own.contains(&h) || !knows(to, h))
            || (doc.kind(c) == Kind::Atom && matches!(doc.raw(c), "locked" | "placed"))
            || matches!(doc.head(c), Some("locked" | "placed" | "at" | "transform"))
    });
    old_attributes(doc, n, from, to);
    let mut stack = vec![n];
    while let Some(list) = stack.pop() {
        doc.remove_where(list, |doc, c| {
            doc.head(c).is_some_and(|h| {
                h == "filled_polygon" || NEW_VALUES.iter().any(|(v, first)| *v == h && to < *first)
            })
        });
        if from <= since::LAST_ZERO_IS_UNSET && to > since::LAST_ZERO_IS_UNSET {
            unset_zeroes(doc, list);
        }
        if doc.head(list) == Some("font") {
            bold_width(doc, list, from, to);
        }
        if doc.head(list) == Some("layer")
            && let Some(a) = doc.arg(list, 0)
            && doc.text(a) == "Rescue"
        {
            // What was on a layer that is gone. KiCad saves it, but does not open a board with it.
            doc.set_str(a, "Cmts.User");
        }
        if matches!(doc.head(list), Some("fp_arc" | "gr_arc")) {
            arc(doc, list, to);
        }
        stack.extend(doc.args(list).filter(|&c| doc.kind(c) == Kind::List).collect::<Vec<_>>());
    }
    if from <= since::LAST_TILDE_PAIRS && to > since::LAST_TILDE_PAIRS {
        overbars(doc, n);
    }
    if from < FIELD_ITEMS {
        plain_fields(doc, n);
    }
    fields(doc, n, to);
    if from < GROUP_UUID || to < GROUP_UUID {
        rename_ids(doc, n, to);
    }
    if to < PLAIN_FLAGS {
        bare_flags(doc, n);
    }
}

/// The groups of pads that a footprint joins on purpose, each as text such as `1, 2`. `version` is
/// that of the file it is in.
pub fn net_tie_groups(doc: &Doc, footprint: NodeId, version: u32) -> Vec<String> {
    let groups = doc.find(footprint, "net_tie_pad_groups").into_iter().flat_map(|t| doc.args(t));
    let mut groups: Vec<String> = groups.map(|t| doc.text(t).into_owned()).collect();
    groups.extend(tie_by_keyword(doc, footprint, version));
    groups
}

/// All pads, if the footprint is from the time when a keyword made it a net tie.
fn tie_by_keyword(doc: &Doc, footprint: NodeId, version: u32) -> Option<String> {
    let tags = doc.find(footprint, "tags").and_then(|t| doc.arg(t, 0))?;
    if version > LAST_NET_TIES_BY_KEYWORD || !doc.text(tags).to_lowercase().starts_with("net tie") {
        return None;
    }
    let pads = doc.find_all(footprint, "pad").filter_map(|p| doc.arg(p, 0));
    let numbers: Vec<_> = pads.map(|p| doc.text(p)).filter(|n| !n.is_empty()).collect();
    (!numbers.is_empty()).then(|| numbers.join(", "))
}

fn old_attributes(doc: &mut Doc, n: NodeId, from: u32, to: u32) {
    if let Some(attr) = doc.find(n, "attr") {
        let head = doc.children(attr).next();
        doc.remove_where(attr, |doc, w| Some(w) != head && !knows(to, doc.raw(w)));
    } else if from <= LAST_VERSION_WITHOUT_ATTRIBUTES && to > LAST_VERSION_WITHOUT_ATTRIBUTES {
        let (head, word) = (doc.new_atom("attr"), doc.new_atom("through_hole"));
        let list = doc.new_list(&[head, word]);
        doc.append(n, list);
    }
    if to > LAST_NET_TIES_BY_KEYWORD
        && let Some(group) = tie_by_keyword(doc, n, from)
    {
        let (head, group) = (doc.new_atom("net_tie_pad_groups"), doc.new_str(&group));
        let list = doc.new_list(&[head, group]);
        doc.append(n, list);
    }
}

/// A margin of 0 used to mean that the item says nothing about it.
pub(crate) fn unset_zeroes(doc: &mut Doc, list: NodeId) {
    const MARGINS: [&str; 5] = [
        "solder_mask_margin",
        "solder_paste_margin",
        "solder_paste_ratio",
        "solder_paste_margin_ratio",
        "clearance",
    ];
    if !matches!(doc.head(list), Some("footprint" | "module" | "pad")) {
        return;
    }
    doc.remove_where(list, |doc, c| {
        doc.head(c).is_some_and(|h| MARGINS.contains(&h))
            && doc.arg(c, 0).and_then(|a| doc.raw(a).parse::<f64>().ok()) == Some(0.0)
    });
}

/// Bold letters of the stroke font are 1.6 times as wide. What the file has is the width before
/// or after that.
fn bold_width(doc: &mut Doc, font: NodeId, from: u32, to: u32) {
    let was_drawn = from < since::REGULAR_WIDTH;
    if was_drawn == (to < since::REGULAR_WIDTH) || doc.find(font, "face").is_some() {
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

/// Old files have the centre as the start of an arc, its start as the end, and an angle.
fn arc(doc: &mut Doc, n: NodeId, to: u32) {
    let (Some(first), Some(second)) = (doc.find(n, "start"), doc.find(n, "end")) else { return };
    let by_center = to <= LAST_ARCS_BY_CENTER;
    let (a, b) = (point(doc, first), point(doc, second));
    let new = match (doc.find(n, "angle"), doc.find(n, "mid")) {
        (Some(_), None) if !by_center => {
            let arc = arc_around(a, b, number(doc, n, "angle").0);
            set_point(doc, first, arc.start);
            set_point(doc, second, arc.end);
            format!("(mid {} {})", format_mm(arc.mid.x), format_mm(arc.mid.y))
        }
        (None, Some(mid)) if by_center => {
            let arc = Arc { start: a, mid: point(doc, mid), end: b };
            let Some(circle) = arc.circle() else {
                // Three points on a line.
                doc.remove(n, mid);
                let kind = doc.head(n).map(|h| h.replace("arc", "line"));
                if let (Some(head), Some(kind)) = (doc.children(n).next(), kind) {
                    doc.set_atom(head, &kind);
                }
                return;
            };
            set_point(doc, first, circle.center.round());
            set_point(doc, second, a);
            format!("(angle {})", format_angle(Angle(circle.sweep.to_degrees())))
        }
        _ => return,
    };
    doc.remove_where(n, |doc, c| matches!(doc.head(c), Some("angle" | "mid")));
    if let Ok(new) = doc.new_from_text(&new) {
        doc.insert_after(if by_center { second } else { first }, new);
    }
}

fn overbars(doc: &mut Doc, n: NodeId) {
    for c in children(doc, n) {
        let at = match doc.head(c) {
            Some("fp_text" | "property") => 1,
            _ => continue,
        };
        if let Some(a) = doc.arg(c, at) {
            let new = modern_overbars(&doc.text(a));
            set_same_kind(doc, a, &new);
        }
    }
}

/// Before fields were items, properties also held what now has a place of its own.
fn plain_fields(doc: &mut Doc, n: NodeId) {
    let gone = ["ki_keywords", "ki_locked", "Sheetfile", "Sheet file", "Sheetname", "Sheet name"];
    doc.remove_where(n, |doc, c| {
        doc.head(c) == Some("property")
            && doc.arg(c, 0).is_some_and(|a| gone.contains(&&*doc.text(a)))
    });
    for c in children(doc, n) {
        if doc.head(c) == Some("property")
            && let Some(a) = doc.arg(c, 0)
            && doc.text(a) == "ki_description"
        {
            doc.set_str(a, "Description");
        }
    }
}

/// Fields become items, or stop being items.
fn fields(doc: &mut Doc, n: NodeId, to: u32) {
    let layer = doc.find(n, "layer").and_then(|l| doc.arg(l, 0));
    let back = layer.is_some_and(|l| doc.text(l) == "B.Cu");
    for c in children(doc, n) {
        let (Some(name), Some(first)) = (field_name(doc, c), doc.arg(c, 0)) else { continue };
        let is_text = doc.head(c) == Some("fp_text");
        let is_item = doc.find(c, "at").is_some();
        if to >= FIELD_ITEMS && is_text {
            doc.set_str(first, &name);
            if let Some(head) = doc.children(c).next() {
                doc.set_atom(head, "property");
            }
        } else if to >= FIELD_ITEMS && !is_item && name != "ki_fp_filters" {
            let value = doc.arg(c, 1).map_or(String::new(), |a| doc.text(a).into_owned());
            let new = field_text(to, &name, &value, if back { "B.Fab" } else { "F.Fab" });
            replace(doc, n, c, &new);
        } else if to < FIELD_ITEMS && !is_text {
            let kind = match &*name {
                "Reference" => "reference",
                "Value" => "value",
                _ => {
                    let head = doc.children(c).next();
                    doc.remove_where(c, |doc, a| Some(a) != head && doc.kind(a) == Kind::List);
                    continue;
                }
            };
            if let Some(head) = doc.children(c).next() {
                doc.set_atom(head, "fp_text");
                doc.set_atom(first, kind);
            }
        }
    }
}

fn replace(doc: &mut Doc, parent: NodeId, old: NodeId, new: &str) {
    if let Ok(new) = doc.new_from_text(new) {
        doc.insert_after(old, new);
        doc.remove(parent, old);
    }
}

fn rename_ids(doc: &mut Doc, n: NodeId, to: u32) {
    let mut stack = vec![n];
    while let Some(list) = stack.pop() {
        let name = if is_group(doc, list) { group_id_name(to) } else { id_name(to) };
        for c in children(doc, list) {
            let is_id = match doc.head(c) {
                Some("uuid" | "tstamp") => true,
                Some("id") => is_group(doc, list),
                _ => false,
            };
            match doc.children(c).next() {
                Some(head) if is_id => set_atom(doc, head, name),
                Some(_) => stack.push(c),
                None => {}
            }
        }
    }
}

/// `(hide yes)` becomes `hide`, and `(hide no)` nothing. `unlocked` goes to the end of the place.
fn bare_flags(doc: &mut Doc, n: NodeId) {
    const FLAGS: [&str; 6] =
        ["hide", "locked", "unlocked", "bold", "italic", "remove_unused_layers"];
    let mut stack = vec![n];
    while let Some(list) = stack.pop() {
        for c in children(doc, list) {
            if doc.kind(c) != Kind::List {
                continue;
            }
            let flag = doc.head(c).filter(|h| FLAGS.contains(h)).map(str::to_owned);
            let word = doc.arg(c, 0).map(|a| doc.raw(a).to_owned());
            match (flag, word.as_deref()) {
                (Some(flag), Some("yes")) => {
                    let new =
                        if flag == "remove_unused_layers" { format!("({flag})") } else { flag };
                    let at = doc.find(list, "at").filter(|_| new == "unlocked");
                    if let Ok(new) = new_token(doc, &new) {
                        match at {
                            Some(at) => doc.append(at, new),
                            None => doc.insert_after(c, new),
                        }
                        doc.remove(list, c);
                    }
                }
                (Some(_), Some("no")) => {
                    doc.remove(list, c);
                }
                _ => stack.push(c),
            }
        }
    }
}

fn new_token(doc: &mut Doc, text: &str) -> Result<NodeId, ecad_sexpr::Error> {
    if text.starts_with('(') { doc.new_from_text(text) } else { Ok(doc.new_atom(text)) }
}

/// Every part gets an id if it has none.
pub(crate) fn add_ids(doc: &mut Doc, n: NodeId, version: u32) {
    for c in children(doc, n) {
        if is_part(doc, c) && id(doc, c).is_none() {
            let name = if is_group(doc, c) { group_id_name(version) } else { id_name(version) };
            let (head, value) = (doc.new_atom(name), doc.new_str(&new_id()));
            let list = doc.new_list(&[head, value]);
            doc.append(c, list);
        }
    }
}

fn group_id_name(version: u32) -> &'static str {
    if version < GROUP_UUID { "id" } else { "uuid" }
}

/// How an id is called in a file of this version.
pub(crate) fn id_name(version: u32) -> &'static str {
    if version < PLAIN_FLAGS { "tstamp" } else { "uuid" }
}

/// The place of a footprint at the origin.
pub(crate) fn origin(version: u32) -> &'static str {
    if version >= TRANSFORM {
        "(transform (translate 0 0) (rotate 0) (scale 1 1))"
    } else {
        "(at 0 0)"
    }
}
