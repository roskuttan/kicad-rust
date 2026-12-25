//! Footprints from libraries: onto a board, or in the place of another one.

use crate::Edit;
use crate::convert::{self, FIELD_ITEMS, TRANSFORM, field_name, field_text, id_name, knows};
use crate::layer::Layer;
use crate::model::*;
use crate::read::Reader;
use ecad_edit::values::*;
use ecad_edit::{EditError, id, new_id, renew_ids};
use ecad_geom::{Angle, Pt, Transform, pt};
use ecad_sexpr::{Doc, Kind, NodeId};
use std::collections::HashMap;

/// Pads that match may be this far from each other, in nanometres.
const SAME_PLACE: f64 = 10.0;

fn version_of(doc: &Doc) -> u32 {
    let version = doc.find(doc.root(), "version").and_then(|n| doc.arg(n, 0));
    version.and_then(|a| doc.raw(a).parse().ok()).unwrap_or(0)
}

impl Footprint {
    /// Reads a footprint from its file in a library. It stands at the origin.
    pub fn of_library(doc: &Doc) -> Footprint {
        let mut r = Reader::resume(doc, version_of(doc), Default::default(), vec![String::new()]);
        r.footprint(doc.root())
    }
}

impl Edit<'_> {
    /// Reads a footprint as it is now, within the edit.
    pub fn footprint(&self, node: NodeId) -> Footprint {
        let b = &*self.board;
        Reader::resume(&b.doc, b.version, b.names.clone(), b.nets.clone()).footprint(node)
    }

    /// Whether the board's version of the file format has a place for this part or attribute of a
    /// footprint, such as `units` or `dnp`.
    pub fn can_hold(&self, name: &str) -> bool {
        knows(self.board.version, name)
    }

    /// Adds a footprint from a library, given as its file. `lib_id` is `Library:Name`. It gets
    /// the front side of the board, at the origin, and its pads are not connected.
    pub fn add_footprint(&mut self, source: &Doc, lib_id: &str) -> Result<NodeId, EditError> {
        let node = self.import_footprint(source, lib_id)?;
        let doc = &mut self.board.doc;
        doc.append(doc.root(), node);
        self.changed.insert(node);
        self.know(node);
        Ok(node)
    }

    fn import_footprint(&mut self, source: &Doc, lib_id: &str) -> Result<NodeId, EditError> {
        let (from, to) = (version_of(source), self.board.version);
        let doc = &mut self.board.doc;
        let node = doc.import(source, source.root());
        if !matches!(doc.head(node), Some("footprint" | "module")) {
            return Err(EditError::NotAnItem(node));
        }
        if let Some(name) = doc.arg(node, 0) {
            doc.set_str(name, lib_id);
        }
        convert::convert(doc, node, from, to);
        for name in ["uuid", "tstamp"] {
            doc.remove_where(node, |doc, n| doc.head(n) == Some(name));
        }
        let every_layer = doc.find(node, "stackup").is_none();
        for pad in children(doc, node) {
            if doc.head(pad) == Some("pad") {
                doc.remove_where(pad, |doc, n| {
                    matches!(doc.head(n), Some("net" | "pinfunction" | "pintype"))
                });
                if every_layer && doc.arg(pad, 1).is_some_and(|k| doc.raw(k) == "thru_hole") {
                    through_all(doc, pad);
                }
            }
        }
        convert::add_ids(doc, node, to);
        let mut new_ids = HashMap::new();
        renew_ids(doc, node, &mut new_ids);
        rename_members(doc, node, &new_ids);

        let place = if to >= TRANSFORM {
            "(transform (translate 0 0) (rotate 0) (scale 1 1))"
        } else {
            "(at 0 0)"
        };
        let place = doc.new_from_text(place)?;
        let own_id = doc.new_from_text(&format!("({} \"{}\")", id_name(to), new_id()))?;
        let layer = match doc.find(node, "layer") {
            Some(layer) => layer,
            None => {
                let layer = doc.new_from_text("(layer \"F.Cu\")")?;
                let name = doc.arg(node, 0).ok_or(EditError::NotAnItem(node))?;
                doc.insert_after(name, layer);
                layer
            }
        };
        doc.insert_after(layer, own_id);
        doc.insert_after(own_id, place);
        if let Some(a) = doc.arg(layer, 0)
            && doc.text(a) == "B.Cu"
        {
            // Not something KiCad's editor makes, but files can have it.
            self.board.doc.append(self.board.doc.root(), node);
            self.flip_upright(&[node], Pt::default())?;
            self.forget(node);
            let doc = &mut self.board.doc;
            doc.remove(doc.root(), node);
        }
        Ok(node)
    }

    /// Puts a footprint from a library in the place of `old`, so that pads with the same number
    /// land where they were. It keeps the id, the reference and value, the link to the schematic,
    /// and what its pads are connected to. Texts and attributes are those of the library.
    pub fn replace_footprint(
        &mut self,
        old: NodeId,
        source: &Doc,
        lib_id: &str,
    ) -> Result<NodeId, EditError> {
        self.touch(old)?;
        let was = self.footprint(old);
        if self.board.doc.head(old).is_none_or(|h| !matches!(h, "footprint" | "module")) {
            return Err(EditError::NotAnItem(old));
        }
        let new = self.import_footprint(source, lib_id)?;
        let flipped = was.side == Layer::B_CU;
        let (shift, turn) = shift(&self.board.doc, old, new, flipped);
        let doc = &mut self.board.doc;
        doc.insert_after(old, new);
        self.changed.insert(new);
        self.know(new);

        if flipped {
            self.flip_upright(&[new], Pt::default())?;
        }
        let Transform { translate, rotate, scale } = was.transform;
        self.rotate(&[new], Pt::default(), rotate + turn)?;
        self.translate(&[new], translate + shift.rotated(rotate))?;
        let doc = &mut self.board.doc;
        if scale != (1.0, 1.0)
            && let Some(t) = doc.find(new, "transform")
        {
            set_value(doc, t, "scale", &format!("{} {}", scale.0, scale.1))?;
        }

        let mut kept = Vec::new();
        for n in doc.args(old) {
            let keeps = match doc.head(n) {
                Some(h) => matches!(
                    h,
                    "locked"
                        | "path"
                        | "sheetname"
                        | "sheetfile"
                        | "units"
                        | "component_classes"
                        | "variant"
                ),
                None => doc.kind(n) == Kind::Atom && doc.raw(n) == "locked",
            };
            let filters = doc.head(n) == Some("property")
                && field_name(doc, n).is_some_and(|name| name == "ki_fp_filters");
            if keeps || filters {
                kept.push(n);
            }
        }
        doc.remove_where(new, |doc, n| {
            matches!(doc.head(n), Some("variant" | "units" | "component_classes"))
                || (doc.head(n) == Some("property")
                    && field_name(doc, n).is_some_and(|name| name == "ki_fp_filters"))
        });
        let mut last = doc.find(new, "transform").or_else(|| doc.find(new, "at"));
        for n in kept {
            let copy = doc.copy(n);
            if doc.head(n) == Some("variant") {
                doc.append(new, copy);
            } else if let Some(before) = last {
                doc.insert_after(before, copy);
                last = Some(copy);
            }
        }
        take_id(doc, old, new);
        let old_name = was.lib_id.rsplit(':').next().unwrap_or("").to_owned();
        for n in children(doc, old) {
            let doc = &mut self.board.doc;
            let Some(name) = field_name(doc, n) else { continue };
            let found = doc.args(new).find(|&m| field_name(doc, m).as_ref() == Some(&name));
            let Some(field) = found else { continue };
            take_id(doc, n, field);
            // A value that only repeats the footprint's name follows it.
            let value = doc.arg(n, 1).map_or(String::new(), |a| doc.text(a).into_owned());
            if name == "Reference" || (name == "Value" && value != old_name) {
                self.set_field(new, &name, &value)?;
            }
        }
        let doc = &mut self.board.doc;
        for (from, to) in matching_pads(doc, old, new) {
            take_id(doc, from, to);
            for name in ["net", "pinfunction", "pintype"] {
                if let Some(value) = doc.find(from, name)
                    && (name != "net" || is_on_copper(doc, to))
                {
                    let copy = doc.copy(value);
                    doc.append(to, copy);
                }
            }
        }
        doc.remove(doc.root(), old);
        self.forget(old);
        self.know(new);
        Ok(new)
    }

    /// Gives a field of a footprint this text. A field that is not there yet is added, hidden.
    pub fn set_field(
        &mut self,
        footprint: NodeId,
        name: &str,
        value: &str,
    ) -> Result<(), EditError> {
        self.touch(footprint)?;
        let version = self.board.version;
        let doc = &mut self.board.doc;
        let fields = doc.args(footprint).filter(|&n| field_name(doc, n).is_some());
        let last = fields.last();
        let found = doc.args(footprint).find(|&n| field_name(doc, n).as_deref() == Some(name));
        if let Some(field) = found {
            let Some(a) = doc.arg(field, 1) else { return Err(EditError::NotAnItem(field)) };
            doc.set_str(a, value);
            doc.remove_where(field, |doc, n| doc.head(n) == Some("render_cache"));
            return Ok(());
        }
        let side = doc.find(footprint, "layer").and_then(|l| doc.arg(l, 0));
        let back = side.is_some_and(|l| doc.text(l) == "B.Cu");
        let text = field_text(version, name, value, if back { "B.Fab" } else { "F.Fab" });
        let new = doc.new_from_text(&text)?;
        if version >= FIELD_ITEMS {
            if let Some(at) = doc.find(new, "at") {
                let turn = self.footprint_transform(footprint).rotate;
                set_at_angle(&mut self.board.doc, at, full(turn));
            }
            if back && let Some(effects) = self.board.doc.find(new, "effects") {
                let doc = &mut self.board.doc;
                let mirror = doc.new_from_text("(justify mirror)")?;
                doc.append(effects, mirror);
            }
        }
        let doc = &mut self.board.doc;
        match last
            .or_else(|| doc.find(footprint, "at"))
            .or_else(|| doc.find(footprint, "transform"))
        {
            Some(before) => doc.insert_after(before, new),
            None => doc.append(footprint, new),
        }
        Ok(())
    }
}

/// Whether a pad has copper, going by its list of layers.
fn is_on_copper(doc: &Doc, pad: NodeId) -> bool {
    let layers = doc.find(pad, "layers");
    layers.is_some_and(|l| doc.args(l).any(|a| doc.text(a).ends_with(".Cu")))
}

/// A plated hole goes through all layers of this board, not only those of the library.
fn through_all(doc: &mut Doc, pad: NodeId) {
    let Some(layers) = doc.find(pad, "layers") else { return };
    if doc.args(layers).any(|a| doc.text(a) == "*.Cu") {
        return;
    }
    let head = doc.children(layers).next();
    doc.remove_where(layers, |doc, a| Some(a) != head && doc.text(a).ends_with(".Cu"));
    if let Some(head) = head {
        let all = doc.new_str("*.Cu");
        doc.insert_after(head, all);
    }
}

fn rename_members(doc: &mut Doc, node: NodeId, new_ids: &HashMap<String, String>) {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if matches!(doc.head(n), Some("members" | "member")) {
            for a in children(doc, n) {
                if let Some(new) = new_ids.get(&*doc.text(a)) {
                    doc.set_str(a, new);
                }
            }
            continue;
        }
        if n == node || matches!(doc.head(n), Some("group" | "constraint")) {
            stack.extend(doc.args(n).filter(|&c| doc.kind(c) == Kind::List));
        }
    }
}

fn take_id(doc: &mut Doc, from: NodeId, to: NodeId) {
    let Some(value) = id(doc, from) else { return };
    let list = ["uuid", "tstamp"].into_iter().find_map(|name| doc.find(to, name));
    if let Some(a) = list.and_then(|l| doc.arg(l, 0)) {
        doc.set_str(a, &value);
    }
}

/// Number and place of each pad, seen in the footprint's own frame.
fn pads(doc: &Doc, footprint: NodeId) -> Vec<(NodeId, String, Pt)> {
    let read = |n| {
        let number = doc.arg(n, 0).map_or(String::new(), |a| doc.text(a).into_owned());
        (n, number, doc.find(n, "at").map_or(Pt::default(), |at| point(doc, at)))
    };
    doc.find_all(footprint, "pad").map(read).collect()
}

/// Pads with the same number, the nearest first. Then those that are at the same place.
fn matching_pads(doc: &Doc, old: NodeId, new: NodeId) -> Vec<(NodeId, NodeId)> {
    let mut by_number: HashMap<String, Vec<(NodeId, Pt)>> = HashMap::new();
    for (n, number, at) in pads(doc, old) {
        by_number.entry(number).or_default().push((n, at));
    }
    let mut out = Vec::new();
    for (n, number, at) in pads(doc, new) {
        let Some(same) = by_number.get_mut(&number) else { continue };
        let near = (0..same.len())
            .min_by(|&a, &b| same[a].1.distance(at).total_cmp(&same[b].1.distance(at)));
        if let Some(i) = near {
            out.push((same.remove(i).0, n));
        }
    }
    out
}

/// How the new footprint has to move and turn, in the frame of the old one, so that its pads
/// come to lie where the old ones are. Port of KiCad's `ComputeFootprintShift`.
fn shift(doc: &Doc, old: NodeId, new: NodeId, flipped: bool) -> (Pt, Angle) {
    let unique = |f: NodeId| {
        let mut places: HashMap<String, Option<Pt>> = HashMap::new();
        for (_, number, at) in pads(doc, f) {
            places.entry(number).and_modify(|p| *p = None).or_insert(Some(at));
        }
        places
    };
    let fresh = unique(new);
    let mut pairs: Vec<(String, Pt, Pt)> = Vec::new();
    for (number, at) in unique(old) {
        if let (Some(a), Some(Some(b))) = (at, fresh.get(&number)) {
            let b = if flipped { pt(b.x, -b.y) } else { *b };
            pairs.push((number, a, b));
        }
    }
    pairs.sort();
    let far = |a: Pt, b: Pt| a.distance(b) >= SAME_PLACE;
    let baseline = pairs.iter().enumerate().find_map(|(i, p)| {
        pairs[i + 1..]
            .iter()
            .find(|q| far(p.1, q.1) && far(p.2, q.2))
            .map(|q| (q.1 - p.1, q.2 - p.2))
    });
    let Some((a, b)) = baseline else {
        return Default::default();
    };
    let direction = |p: Pt| (p.y as f64).atan2(p.x as f64).to_degrees();
    let turn = Angle(((direction(b) - direction(a)) / 90.0).round() * 90.0).normalized();
    pairs.iter_mut().for_each(|p| p.2 = p.2.rotated(turn));
    // If most pads fit exactly when one of them does, the others are what changed.
    let fits = |by: Pt| pairs.iter().filter(|p| !far(p.1, p.2 + by)).count();
    let best = pairs.iter().map(|p| p.1 - p.2).max_by_key(|&by| fits(by));
    let best = best.filter(|&by| fits(by) > pairs.len() / 2);
    let by = best.unwrap_or_else(|| {
        let sum =
            |get: &dyn Fn(Pt) -> i32| pairs.iter().map(|p| i64::from(get(p.1 - p.2))).sum::<i64>();
        let mean = |total: i64| (total / pairs.len() as i64) as i32;
        pt(mean(sum(&|p| p.x)), mean(sum(&|p| p.y)))
    });
    (by, turn)
}
