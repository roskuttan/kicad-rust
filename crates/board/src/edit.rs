//! Changes to a board. Every change is made to the file's own tree, so what the model does not
//! know survives, and undo gives back exactly the bytes from before.

use crate::items::is_setting;
use crate::layer::Layer;
use crate::model::*;
use crate::motion::{Frame, Motion};
use crate::read::ReadError;
use ecad_geom::{Angle, Nm, Pt, format_mm};
use ecad_sexpr::{Changes, Doc, Kind, NodeId};
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Debug)]
pub enum EditError {
    /// The node is not an item of the board or of one of its footprints.
    NotAnItem(NodeId),
    /// Only the whole footprint can do this.
    PartOfFootprint(NodeId),
    /// This cannot be done to this kind of item.
    Unsupported(NodeId, &'static str),
    Syntax(ecad_sexpr::Error),
    Read(ReadError),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::NotAnItem(_) => f.write_str("this is not an item of the board"),
            EditError::PartOfFootprint(_) => f.write_str("only the whole footprint can do this"),
            EditError::Unsupported(_, why) => f.write_str(why),
            EditError::Syntax(e) => e.fmt(f),
            EditError::Read(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for EditError {}

impl From<ecad_sexpr::Error> for EditError {
    fn from(e: ecad_sexpr::Error) -> Self {
        EditError::Syntax(e)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct History {
    undo: Vec<Change>,
    redo: Vec<Change>,
}

#[derive(Clone, Debug)]
struct Change {
    label: String,
    nodes: Changes,
    items: HashSet<NodeId>,
}

impl Board {
    /// Makes one change that can be undone, named `label`. If `f` fails, nothing changes.
    ///
    /// Items that did not change keep their place and their nodes, so a selection of nodes stays
    /// good. The lists of items are brought up to date once `f` is done.
    pub fn edit<R>(
        &mut self,
        label: impl Into<String>,
        f: impl FnOnce(&mut Edit) -> Result<R, EditError>,
    ) -> Result<R, EditError> {
        self.doc.record_changes();
        let mut e = Edit {
            board: self,
            changed: HashSet::new(),
        };
        let result = f(&mut e);
        let items = std::mem::take(&mut e.changed);
        let mut nodes = self.doc.take_changes();
        if result.is_err() {
            self.doc.exchange(&mut nodes);
        } else if !nodes.is_empty() {
            self.refresh(&items);
            self.history.undo.push(Change {
                label: label.into(),
                nodes,
                items,
            });
            self.history.redo.clear();
        }
        result
    }

    /// Takes the last change back and gives its name.
    pub fn undo(&mut self) -> Option<String> {
        let change = self.history.undo.pop()?;
        let change = self.swap(change);
        let label = change.label.clone();
        self.history.redo.push(change);
        Some(label)
    }

    /// Makes the last undone change again and gives its name.
    pub fn redo(&mut self) -> Option<String> {
        let change = self.history.redo.pop()?;
        let change = self.swap(change);
        let label = change.label.clone();
        self.history.undo.push(change);
        Some(label)
    }

    fn swap(&mut self, mut change: Change) -> Change {
        self.doc.exchange(&mut change.nodes);
        self.refresh(&change.items);
        change
    }

    /// The name of the change that [`Board::undo`] would take back.
    pub fn next_undo(&self) -> Option<&str> {
        self.history.undo.last().map(|c| c.label.as_str())
    }

    pub fn next_redo(&self) -> Option<&str> {
        self.history.redo.last().map(|c| c.label.as_str())
    }

    /// The layer in the same place on the other side of the board.
    pub fn opposite(&self, layer: Layer) -> Layer {
        let copper = self.layers.iter().filter(|l| l.layer.is_copper()).count() as u32;
        if let Some(l) = layer.opposite(copper) {
            return l;
        }
        // User layers can be made a pair by their type and name.
        let side = |d: &LayerDef| match d.kind.as_str() {
            "front" => Some(false),
            "back" => Some(true),
            _ => None,
        };
        let name = |d: &LayerDef| {
            let name = d.user_name.as_deref()?.split_once('.')?.1;
            (!name.is_empty()).then(|| name.to_owned())
        };
        let users: Vec<&LayerDef> = self
            .layers
            .iter()
            .filter(|d| d.layer.is_user() && side(d).is_some())
            .collect();
        let Some(me) = users.iter().find(|d| d.layer == layer) else {
            return layer;
        };
        let namesake = |a: &LayerDef, b: &LayerDef| {
            side(a) != side(b) && name(a).is_some() && name(a) == name(b)
        };
        if let Some(other) = users.iter().find(|d| namesake(me, d)) {
            return other.layer;
        }
        let paired = |d: &LayerDef| users.iter().any(|o| namesake(d, o));
        users
            .windows(2)
            .filter(|w| w[0].layer.next_user() == Some(w[1].layer))
            .filter(|w| side(w[0]) == Some(false) && side(w[1]) == Some(true))
            .filter(|w| w.iter().all(|d| !paired(d) && d.user_name.is_some()))
            .find_map(|w| match layer {
                l if l == w[0].layer => Some(w[1].layer),
                l if l == w[1].layer => Some(w[0].layer),
                _ => None,
            })
            .unwrap_or(layer)
    }
}

/// An item named in a call, with the footprint it is part of.
pub(crate) struct Found {
    pub node: NodeId,
    pub footprint: Option<NodeId>,
}

/// The ways to change a board, inside [`Board::edit`].
///
/// Items are named by their nodes. A group stands for everything in it. The lists of the board
/// still show the state from before the edit.
pub struct Edit<'a> {
    pub(crate) board: &'a mut Board,
    changed: HashSet<NodeId>,
}

impl Edit<'_> {
    pub fn board(&self) -> &Board {
        self.board
    }

    pub fn translate(&mut self, nodes: &[NodeId], by: Pt) -> Result<(), EditError> {
        self.place(nodes, Motion::Slide(by))
    }

    /// Turns items around a point, counterclockwise as seen on the screen.
    pub fn rotate(&mut self, nodes: &[NodeId], about: Pt, angle: Angle) -> Result<(), EditError> {
        self.place(nodes, Motion::Turn { about, angle })
    }

    /// Puts items on the other side of the board, turned over left to right.
    pub fn flip(&mut self, nodes: &[NodeId], about: Pt) -> Result<(), EditError> {
        self.flip_upright(nodes, about)?;
        self.place(
            nodes,
            Motion::Turn {
                about,
                angle: Angle(180.0),
            },
        )
    }

    /// Puts items on the other side of the board, turned over top to bottom.
    pub fn flip_upright(&mut self, nodes: &[NodeId], about: Pt) -> Result<(), EditError> {
        self.place(nodes, Motion::Mirror { y: about.y })
    }

    fn place(&mut self, nodes: &[NodeId], motion: Motion) -> Result<(), EditError> {
        for Found { node, footprint } in self.find(nodes)? {
            let Some(parent) = footprint else {
                self.changed.insert(node);
                self.move_item(node, &Frame::board(motion))?;
                continue;
            };
            if matches!(motion, Motion::Mirror { .. }) {
                return Err(EditError::PartOfFootprint(node));
            }
            let transform = self.footprint_transform(parent);
            self.changed.insert(parent);
            self.move_item(node, &Frame::part(motion, transform))?;
        }
        Ok(())
    }

    pub fn delete(&mut self, nodes: &[NodeId]) -> Result<(), EditError> {
        let found = self.find(nodes)?;
        let gone: HashSet<NodeId> = found.iter().map(|f| f.node).collect();
        let doc = &mut self.board.doc;
        let ids: HashSet<String> = gone.iter().filter_map(|&n| id(doc, n)).collect();
        let parents: HashSet<NodeId> = found.iter().filter_map(|f| f.footprint).collect();
        for &parent in &parents {
            doc.remove_where(parent, |_, n| gone.contains(&n));
        }
        let root = doc.root();
        doc.remove_where(root, |_, n| gone.contains(&n));
        let groups: Vec<NodeId> = doc.args(root).filter(|&n| is_group(doc, n)).collect();
        for group in groups {
            let Some(members) = doc.find(group, "members") else {
                continue;
            };
            if doc.args(members).any(|m| ids.contains(&*doc.text(m))) {
                let head = doc.children(members).next();
                doc.remove_where(members, |doc, m| {
                    Some(m) != head && ids.contains(&*doc.text(m))
                });
                self.changed.insert(group);
            }
        }
        self.changed.extend(gone);
        self.changed.extend(parents);
        Ok(())
    }

    /// Makes copies in the same place, with ids of their own. Gives the copies.
    pub fn duplicate(&mut self, nodes: &[NodeId]) -> Result<Vec<NodeId>, EditError> {
        let found = self.find(nodes)?;
        if let Some(part) = found.iter().find(|f| f.footprint.is_some()) {
            return Err(EditError::PartOfFootprint(part.node));
        }
        let mut new_ids = HashMap::new();
        let mut copies = Vec::with_capacity(found.len());
        for Found { node, .. } in found {
            let copy = self.board.doc.copy(node);
            self.renew_ids(copy, &mut new_ids);
            self.board.doc.insert_after(node, copy);
            self.changed.insert(copy);
            copies.push(copy);
        }
        for &copy in &copies {
            let doc = &mut self.board.doc;
            let members: Vec<NodeId> = doc
                .find(copy, "members")
                .into_iter()
                .flat_map(|m| doc.args(m))
                .collect();
            for m in members {
                if let Some(new) = new_ids.get(&*doc.text(m)) {
                    doc.set_str(m, new);
                }
            }
        }
        Ok(copies)
    }

    fn renew_ids(&mut self, node: NodeId, new_ids: &mut HashMap<String, String>) {
        let doc = &mut self.board.doc;
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            if matches!(doc.head(n), Some("uuid" | "tstamp" | "id"))
                && let Some(a) = doc.arg(n, 0)
            {
                let old = doc.text(a).into_owned();
                let new = new_ids.entry(old).or_insert_with(new_id).clone();
                match doc.kind(a) {
                    Kind::Str => doc.set_str(a, &new),
                    _ => doc.set_atom(a, &new),
                }
                continue;
            }
            stack.extend(doc.args(n).filter(|&c| doc.kind(c) == Kind::List));
        }
    }

    /// Adds an item written as in a board file, such as `(segment (start 1 2) ...)`.
    pub fn add(&mut self, text: &str) -> Result<NodeId, EditError> {
        let doc = &mut self.board.doc;
        let node = doc.new_from_text(text)?;
        if doc.head(node).is_none_or(is_setting) {
            return Err(EditError::NotAnItem(node));
        }
        if id(doc, node).is_none() {
            let id = format!("(uuid \"{}\")", new_id());
            let id = doc.new_from_text(&id)?;
            doc.append(node, id);
        }
        doc.append(doc.root(), node);
        self.changed.insert(node);
        Ok(node)
    }

    // ---- values ----------------------------------------------------------------------------

    /// The width of a track or of a drawing's line.
    pub fn set_width(&mut self, node: NodeId, width: Nm) -> Result<(), EditError> {
        self.touch(node)?;
        let doc = &self.board.doc;
        let within = doc.find(node, "stroke").unwrap_or(node);
        let has_width = doc.find(within, "width").is_some();
        if !has_width && !matches!(doc.head(node), Some("segment" | "arc")) {
            return Err(EditError::Unsupported(node, "this item has no line width"));
        }
        self.set(within, "width", &format_mm(width))
    }

    pub fn set_layer(&mut self, node: NodeId, layer: Layer) -> Result<(), EditError> {
        self.touch(node)?;
        let name = self.layer_name(layer);
        let doc = &mut self.board.doc;
        if let Some(a) = doc.find(node, "layer").and_then(|l| doc.arg(l, 0)) {
            set_same_kind(doc, a, &name);
            return Ok(());
        }
        Err(EditError::Unsupported(
            node,
            "this item is not on one layer",
        ))
    }

    pub fn set_locked(&mut self, node: NodeId, locked: bool) -> Result<(), EditError> {
        self.touch(node)?;
        let doc = &mut self.board.doc;
        let head = doc.children(node).next();
        doc.remove_where(node, |doc, n| {
            let bare = doc.kind(n) == Kind::Atom && doc.raw(n) == "locked";
            Some(n) != head && (bare || doc.head(n) == Some("locked"))
        });
        if locked {
            self.set(node, "locked", "yes")
        } else {
            Ok(())
        }
    }

    /// The words of a text, a text box, or a field of a footprint.
    pub fn set_text(&mut self, node: NodeId, text: &str) -> Result<(), EditError> {
        self.touch(node)?;
        let doc = &mut self.board.doc;
        let index = match doc.head(node) {
            Some("property" | "fp_text") => 1,
            Some("gr_text" | "gr_text_box" | "fp_text_box") => 0,
            Some("barcode") => {
                return self.set(node, "text", &quoted(text));
            }
            _ => return Err(EditError::Unsupported(node, "this item has no text")),
        };
        let words = doc.args(node).filter(|&a| {
            doc.kind(a) == Kind::Str || (doc.kind(a) == Kind::Atom && doc.raw(a) != "locked")
        });
        let Some(word) = words.take(index + 1).nth(index) else {
            return Err(EditError::Unsupported(node, "this item has no text"));
        };
        doc.set_str(word, text);
        // The letters stored in the file are those of the old text.
        doc.remove_where(node, |doc, n| doc.head(n) == Some("render_cache"));
        Ok(())
    }

    /// Connects a track, via, zone, pad or drawing to a net. An empty name connects it to none.
    pub fn set_net(&mut self, node: NodeId, net: &str) -> Result<(), EditError> {
        self.touch(node)?;
        let coded = !self.board.names.codes.is_empty();
        let doc = &self.board.doc;
        let head = doc.head(node).unwrap_or("").to_owned();
        let drawing = head.starts_with("gr_") && !head.starts_with("gr_text");
        if !drawing && !matches!(&*head, "segment" | "arc" | "via" | "zone" | "pad") {
            return Err(EditError::Unsupported(node, "this item cannot be on a net"));
        }
        let doc = &mut self.board.doc;
        if net.is_empty() && !(coded && matches!(&*head, "segment" | "arc" | "via" | "zone")) {
            doc.remove_where(node, |doc, n| {
                matches!(doc.head(n), Some("net" | "net_name"))
            });
            return Ok(());
        }
        let name = quoted(net);
        if !coded {
            return self.set(node, "net", &name);
        }
        let code = self.net_code(net)?;
        if head == "pad" {
            self.set(node, "net", &format!("{code} {name}"))
        } else {
            self.set(node, "net", &code.to_string())?;
            if head == "zone" {
                self.set(node, "net_name", &name)
            } else {
                Ok(())
            }
        }
    }

    /// The number of a net in files that number them. Declares the net if it is new.
    fn net_code(&mut self, net: &str) -> Result<i64, EditError> {
        let doc = &mut self.board.doc;
        let root = doc.root();
        let mut last = None;
        let mut highest = 0;
        for n in doc.find_all(root, "net") {
            let code = doc
                .arg(n, 0)
                .and_then(|a| doc.raw(a).parse().ok())
                .unwrap_or(0);
            if doc.arg(n, 1).is_some_and(|a| doc.text(a) == net) {
                return Ok(code);
            }
            highest = highest.max(code);
            last = Some(n);
        }
        let code = highest + 1;
        let new = doc.new_from_text(&format!("(net {code} {})", quoted(net)))?;
        match last {
            Some(last) => doc.insert_after(last, new),
            None => doc.append(root, new),
        }
        self.changed.insert(new);
        Ok(code)
    }

    /// Changes anything else about an item, directly in the file's tree.
    pub fn change<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut Doc) -> R,
    ) -> Result<R, EditError> {
        self.touch(node)?;
        Ok(f(&mut self.board.doc))
    }

    // ---- help ------------------------------------------------------------------------------

    /// Notes that an item changes.
    fn touch(&mut self, node: NodeId) -> Result<(), EditError> {
        for f in self.locate(HashSet::from([node]))? {
            self.changed.insert(f.footprint.unwrap_or(f.node));
        }
        Ok(())
    }

    /// Gives `(name value)` in `parent` this value, written as in the file.
    fn set(&mut self, parent: NodeId, name: &str, value: &str) -> Result<(), EditError> {
        let doc = &mut self.board.doc;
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

    /// The name of a layer in this file, which may be one of the user's own in old files.
    pub(crate) fn layer_name(&self, layer: Layer) -> String {
        let official = layer.name();
        let layers = &self.board.names.layers;
        if layers.get(&official) == Some(&layer) {
            return official;
        }
        let own = layers
            .iter()
            .filter(|(_, l)| **l == layer)
            .map(|(name, _)| name)
            .min();
        own.cloned().unwrap_or(official)
    }

    /// Finds items with the members of groups. Parts of a footprint that is there itself are left
    /// out, so nothing moves twice.
    fn find(&self, nodes: &[NodeId]) -> Result<Vec<Found>, EditError> {
        let doc = &self.board.doc;
        let mut wanted: HashSet<NodeId> = nodes.iter().copied().collect();
        let mut groups: Vec<NodeId> = nodes
            .iter()
            .copied()
            .filter(|&n| is_group(doc, n))
            .collect();
        if !groups.is_empty() {
            let by_id: HashMap<String, NodeId> = doc
                .args(doc.root())
                .filter_map(|n| Some((id(doc, n)?, n)))
                .collect();
            while let Some(g) = groups.pop() {
                for m in doc.find(g, "members").into_iter().flat_map(|m| doc.args(m)) {
                    if let Some(&n) = by_id.get(&*doc.text(m))
                        && wanted.insert(n)
                        && is_group(doc, n)
                    {
                        groups.push(n);
                    }
                }
            }
        }
        self.locate(wanted)
    }

    fn locate(&self, mut wanted: HashSet<NodeId>) -> Result<Vec<Found>, EditError> {
        let doc = &self.board.doc;
        let mut found = Vec::with_capacity(wanted.len());
        for n in doc.args(doc.root()) {
            if wanted.is_empty() {
                break;
            }
            let head = doc.head(n).unwrap_or("");
            let whole = wanted.remove(&n);
            if whole && is_setting(head) {
                return Err(EditError::NotAnItem(n));
            }
            if whole {
                found.push(Found {
                    node: n,
                    footprint: None,
                });
            }
            if matches!(head, "footprint" | "module") && !wanted.is_empty() {
                for part in doc.args(n) {
                    if wanted.remove(&part) && !whole {
                        found.push(Found {
                            node: part,
                            footprint: Some(n),
                        });
                    }
                }
            }
        }
        match wanted.into_iter().next() {
            Some(lost) => Err(EditError::NotAnItem(lost)),
            None => Ok(found),
        }
    }
}

fn is_group(doc: &Doc, n: NodeId) -> bool {
    matches!(doc.head(n), Some("group" | "generated"))
}

fn id(doc: &Doc, n: NodeId) -> Option<String> {
    let id = ["uuid", "tstamp", "id"]
        .into_iter()
        .find_map(|name| doc.find(n, name))?;
    Some(doc.text(doc.arg(id, 0)?).into_owned())
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", ecad_sexpr::escape(text))
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Replaces a token, quoted if it was quoted.
pub(crate) fn set_same_kind(doc: &mut Doc, a: NodeId, value: &str) {
    if doc.text(a) == value {
        return;
    }
    match doc.kind(a) {
        Kind::Atom if ecad_sexpr::is_atom(value) => doc.set_atom(a, value),
        _ => doc.set_str(a, value),
    }
}
