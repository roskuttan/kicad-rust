//! Changes to a board. Every change is made to the file's own tree, so what the model does not
//! know survives, and undo gives back exactly the bytes from before.

use crate::convert::PLAIN_FLAGS;
use crate::items::is_setting;
use crate::layer::{Layer, LayerSet};
use crate::model::*;
use crate::motion::{Frame, Motion};
use crate::read::{Names, since};
use ecad_edit::values::*;
use ecad_edit::{EditError, History, Step, id, is_group, new_id, renew_ids, with_members};
use ecad_geom::{Angle, Nm, Pt, format_mm};
use ecad_project::Image;
use ecad_sexpr::{Changes, Doc, Kind, NodeId};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::Arc;

/// Curves in the copper of a zone become lines that stay this close to them.
const TOLERANCE: f64 = 500.0;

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
        let (result, nodes, items) = self.attempt(f, true);
        if result.is_ok() && !nodes.is_empty() {
            self.history.push(label.into(), nodes, items);
            self.swaps.after = None;
        }
        result
    }

    /// Like [`Board::edit`], but the change becomes a part of the last one, and is taken back with
    /// it. This is for what follows from a change, such as copper that flows around a part that was
    /// moved. `label` counts only if there is no change that it could belong to.
    pub fn edit_along<R>(
        &mut self,
        label: impl Into<String>,
        f: impl FnOnce(&mut Edit) -> Result<R, EditError>,
    ) -> Result<R, EditError> {
        let (result, nodes, items) = self.attempt(f, true);
        if result.is_ok() && !nodes.is_empty() {
            // What follows from taking the place of another board goes with it anyway.
            let is_of_swap = self.history.is_empty()
                && self.history.next_redo().is_none()
                && self.swaps.before.is_some();
            if !is_of_swap {
                self.history.extend(label.into(), nodes, items);
            }
            self.swaps.after = None;
        }
        result
    }

    /// Finds out what a change would do. The board stays as it is, whatever `f` does.
    pub fn try_out<R>(
        &mut self,
        f: impl FnOnce(&mut Edit) -> Result<R, EditError>,
    ) -> Result<R, EditError> {
        self.attempt(f, false).0
    }

    /// Gives also what changed in the file, and the items that did. If `f` fails, or if the change
    /// is not to be kept, the board is as before.
    fn attempt<R>(
        &mut self,
        f: impl FnOnce(&mut Edit) -> Result<R, EditError>,
        keep: bool,
    ) -> (Result<R, EditError>, Changes, HashSet<NodeId>) {
        self.doc.record_changes();
        let mut e = Edit {
            board: self,
            changed: HashSet::new(),
            read: HashSet::new(),
            before: None,
            known: Known::default(),
        };
        let result = f(&mut e);
        let Edit { changed, read: mut items, before, .. } = e;
        let mut nodes = self.doc.take_changes();
        if keep && result.is_ok() {
            if !nodes.is_empty() {
                self.refresh(&changed);
            }
            items.extend(changed);
        } else {
            self.doc.exchange(&mut nodes);
            self.read_head();
            if let Some(Before { names, nets, warnings }) = before {
                items.extend(changed);
                (self.names, self.nets) = (names, nets);
                self.refresh(&items);
                self.warnings.truncate(warnings);
            }
        }
        (result, nodes, items)
    }

    /// Takes the last change back and gives its name.
    pub fn undo(&mut self) -> Option<String> {
        if self.history.is_empty()
            && let Some(swap) = self.swaps.before.take()
        {
            let Swap { label, board } = Arc::unwrap_or_clone(swap);
            let new = std::mem::replace(self, board);
            self.swaps.after = Some(Arc::new(Swap { label: label.clone(), board: new }));
            return Some(label);
        }
        self.step(History::undo)
    }

    /// Makes the last undone change again and gives its name.
    pub fn redo(&mut self) -> Option<String> {
        if self.history.next_redo().is_none()
            && let Some(swap) = self.swaps.after.take()
        {
            let Swap { label, board } = Arc::unwrap_or_clone(swap);
            let old = std::mem::replace(self, board);
            self.swaps.before = Some(Arc::new(Swap { label: label.clone(), board: old }));
            return Some(label);
        }
        self.step(History::redo)
    }

    /// This board as what became of `old` in one change named `label`, however it was made. One undo
    /// leads back to the old one. Nodes of the two have nothing to do with each other.
    pub fn in_place_of(mut self, mut old: Board, label: impl Into<String>) -> Board {
        old.history.forget_undone();
        old.swaps.after = None;
        self.history = History::default();
        self.swaps =
            Swaps { before: Some(Arc::new(Swap { label: label.into(), board: old })), after: None };
        self
    }

    fn step(
        &mut self,
        step: for<'a> fn(&'a mut History, &mut Doc) -> Option<Step<'a>>,
    ) -> Option<String> {
        let mut history = std::mem::take(&mut self.history);
        let label = step(&mut history, &mut self.doc).map(|(label, items)| {
            self.refresh(items);
            label
        });
        self.history = history;
        label
    }

    /// The pictures on the board, with their layers. Those in footprints are for whoever edits
    /// the footprint, and not among them.
    pub fn images(&self) -> Vec<(Layer, Image)> {
        let doc = &self.doc;
        let all = self.others.iter().filter(|(kind, _)| kind == "image");
        let read = |(_, n): &(String, NodeId)| {
            let name = doc.text(doc.arg(doc.find(*n, "layer")?, 0)?);
            let layer = self.layers.iter().find(|l| l.layer.name() == name)?.layer;
            Some((layer, self.pictures.image(doc, *n, self.version, true)?))
        };
        all.filter_map(read).collect()
    }

    /// The name of the change that [`Board::undo`] would take back.
    pub fn next_undo(&self) -> Option<&str> {
        self.history.next_undo().or(self.swaps.before.as_ref().map(|s| s.label.as_str()))
    }

    pub fn next_redo(&self) -> Option<&str> {
        self.history.next_redo().or(self.swaps.after.as_ref().map(|s| s.label.as_str()))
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
        let users: Vec<&LayerDef> =
            self.layers.iter().filter(|d| d.layer.is_user() && side(d).is_some()).collect();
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
/// still show the state from before the edit, until [`Edit::refresh`].
pub struct Edit<'a> {
    pub(crate) board: &'a mut Board,
    /// Items that the lists do not show as they are now.
    pub(crate) changed: HashSet<NodeId>,
    /// Items that changed and are up to date in the lists.
    read: HashSet<NodeId>,
    /// Set once the lists were brought up to date.
    before: Option<Before>,
    known: Known,
}

/// What a board knows beside its items, to go back to if an edit fails.
struct Before {
    names: Names,
    nets: Vec<String>,
    warnings: usize,
}

/// What an edit of many items would otherwise look up again for each of them.
#[derive(Default)]
struct Known {
    /// How often an item was looked for in the whole file.
    searches: u32,
    /// The item that each item is, or is a part of.
    items: HashMap<NodeId, NodeId>,
    net_codes: HashMap<String, i64>,
    last_net: Option<NodeId>,
    /// The item that was added last.
    last_item: Option<NodeId>,
    /// The group that each id is in, and its place there.
    members: Option<HashMap<String, (NodeId, NodeId)>>,
}

/// From this many searches on it is faster to make a list.
const FEW_SEARCHES: u32 = 4;

impl Edit<'_> {
    pub fn board(&self) -> &Board {
        self.board
    }

    /// Brings the lists of the board up to date, for an edit that goes on from what it did. Costs
    /// nothing if they are.
    pub fn refresh(&mut self) -> &Board {
        if !self.changed.is_empty() {
            let board = &mut *self.board;
            self.before.get_or_insert_with(|| Before {
                names: board.names.clone(),
                nets: board.nets.clone(),
                warnings: board.warnings.len(),
            });
            board.refresh(&self.changed);
            self.read.extend(self.changed.drain());
        }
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
        self.place(nodes, Motion::Turn { about, angle: Angle(180.0) })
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
                return Err(EditError::PartOfAnother(node));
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
        self.known.items.clear();
        self.known.searches = 0;
        self.known.last_item = None;
        self.known.members = None;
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
                doc.remove_where(members, |doc, m| Some(m) != head && ids.contains(&*doc.text(m)));
                self.changed.insert(group);
            }
        }
        self.changed.extend(gone);
        self.changed.extend(parents);
        Ok(())
    }

    /// Makes copies in the same place, with ids of their own. Gives the copies.
    pub fn duplicate(&mut self, nodes: &[NodeId]) -> Result<Vec<NodeId>, EditError> {
        self.known.members = None;
        let found = self.find(nodes)?;
        if let Some(part) = found.iter().find(|f| f.footprint.is_some()) {
            return Err(EditError::PartOfAnother(part.node));
        }
        let mut new_ids = HashMap::new();
        let mut copies = Vec::with_capacity(found.len());
        for Found { node, .. } in found {
            let copy = self.board.doc.copy(node);
            renew_ids(&mut self.board.doc, copy, &mut new_ids);
            self.board.doc.insert_after(node, copy);
            self.changed.insert(copy);
            copies.push(copy);
        }
        for &copy in &copies {
            let doc = &mut self.board.doc;
            let members: Vec<NodeId> =
                doc.find(copy, "members").into_iter().flat_map(|m| doc.args(m)).collect();
            for m in members {
                if let Some(new) = new_ids.get(&*doc.text(m)) {
                    doc.set_str(m, new);
                }
            }
        }
        Ok(copies)
    }

    /// Adds an item written as in a board file, such as `(segment (start 1 2) ...)`.
    pub fn add(&mut self, text: &str) -> Result<NodeId, EditError> {
        let doc = &mut self.board.doc;
        let node = doc.new_from_text(text)?;
        if doc.head(node).is_none_or(is_setting) {
            return Err(EditError::NotAnItem(node));
        }
        if id(doc, node).is_none() {
            // KiCad 7 and older know it by another name.
            let id = match self.board.version {
                ..20231231 => format!("(tstamp {})", new_id()),
                _ => format!("(uuid \"{}\")", new_id()),
            };
            let id = doc.new_from_text(&id)?;
            doc.append(node, id);
        }
        match self.known.last_item {
            Some(last) => doc.insert_after(last, node),
            None => doc.append(doc.root(), node),
        }
        self.known.last_item = Some(node);
        if is_group(doc, node) {
            self.known.members = None;
        }
        self.changed.insert(node);
        self.know(node);
        Ok(node)
    }

    /// Puts an item into the group that `like` is in, if there is one.
    pub fn join_group(&mut self, node: NodeId, like: NodeId) -> Result<(), EditError> {
        let doc = &mut self.board.doc;
        let (Some(new), Some(old)) = (id(doc, node), id(doc, like)) else { return Ok(()) };
        let members = self.known.members.get_or_insert_with(|| {
            let groups = doc.args(doc.root()).filter(|&n| is_group(doc, n));
            let members = groups.filter_map(|g| Some((g, doc.find(g, "members")?)));
            let members = members.flat_map(|(g, all)| doc.args(all).map(move |m| (g, m)));
            let mut by_id = HashMap::new();
            for (group, member) in members {
                by_id.entry(doc.text(member).into_owned()).or_insert((group, member));
            }
            by_id
        });
        let Some(&(group, member)) = members.get(&*old) else { return Ok(()) };
        let copy = doc.copy(member);
        doc.set_str(copy, &new);
        doc.insert_after(member, copy);
        members.insert(new, (group, copy));
        self.changed.insert(group);
        Ok(())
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
        set_value(&mut self.board.doc, within, "width", &format_mm(width))
    }

    pub fn set_layer(&mut self, node: NodeId, layer: Layer) -> Result<(), EditError> {
        self.touch(node)?;
        let name = self.layer_name(layer);
        let doc = &mut self.board.doc;
        if let Some(a) = doc.find(node, "layer").and_then(|l| doc.arg(l, 0)) {
            set_same_kind(doc, a, &name);
            return Ok(());
        }
        Err(EditError::Unsupported(node, "this item is not on one layer"))
    }

    pub fn set_locked(&mut self, node: NodeId, locked: bool) -> Result<(), EditError> {
        self.touch(node)?;
        let doc = &mut self.board.doc;
        let head = doc.children(node).next();
        doc.remove_where(node, |doc, n| {
            let bare = doc.kind(n) == Kind::Atom && doc.raw(n) == "locked";
            Some(n) != head && (bare || doc.head(n) == Some("locked"))
        });
        if locked { set_value(doc, node, "locked", "yes") } else { Ok(()) }
    }

    /// The words of a text, a text box, or a field of a footprint.
    pub fn set_text(&mut self, node: NodeId, text: &str) -> Result<(), EditError> {
        self.touch(node)?;
        let doc = &mut self.board.doc;
        let index = match doc.head(node) {
            Some("property" | "fp_text") => 1,
            Some("gr_text" | "gr_text_box" | "fp_text_box") => 0,
            Some("barcode") => {
                return set_value(&mut self.board.doc, node, "text", &quoted(text));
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

    /// How high and wide the letters of a text are, and how thick their lines.
    pub fn set_text_size(&mut self, node: NodeId, size: Pt, thickness: Nm) -> Result<(), EditError> {
        self.touch(node)?;
        let doc = &mut self.board.doc;
        if !matches!(doc.head(node), Some("property" | "fp_text" | "gr_text")) {
            return Err(EditError::Unsupported(node, "this item has no letters"));
        }
        // A text in the usual size may say nothing about it.
        let effects = child(doc, node, "effects");
        let font = child(doc, effects, "font");
        // The file has the height first.
        set_value(doc, font, "size", &format!("{} {}", format_mm(size.y), format_mm(size.x)))?;
        set_value(doc, font, "thickness", &format_mm(thickness))?;
        doc.remove_where(node, |doc, n| doc.head(n) == Some("render_cache"));
        Ok(())
    }

    /// Hides a text of a footprint, so that it is not printed.
    pub fn hide_text(&mut self, node: NodeId) -> Result<(), EditError> {
        self.touch(node)?;
        let is_old = self.board.version < crate::convert::PLAIN_FLAGS;
        let doc = &mut self.board.doc;
        if !matches!(doc.head(node), Some("property" | "fp_text")) {
            return Err(EditError::Unsupported(node, "this item cannot be hidden"));
        }
        let layer = doc.find(node, "layer").filter(|_| is_old);
        match layer {
            Some(layer) => {
                let hide = doc.new_atom("hide");
                doc.insert_after(layer, hide);
                Ok(())
            }
            None => set_value(doc, node, "hide", "yes"),
        }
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
            doc.remove_where(node, |doc, n| matches!(doc.head(n), Some("net" | "net_name")));
            return Ok(());
        }
        let name = quoted(net);
        if !coded {
            return set_value(&mut self.board.doc, node, "net", &name);
        }
        let code = self.net_code(net)?;
        if head == "pad" {
            set_value(&mut self.board.doc, node, "net", &format!("{code} {name}"))
        } else {
            set_value(&mut self.board.doc, node, "net", &code.to_string())?;
            if head != "zone" {
                return Ok(());
            }
            set_value(&mut self.board.doc, node, "net_name", &name)
        }
    }

    /// The number of a net in files that number them. Declares the net if it is new.
    fn net_code(&mut self, net: &str) -> Result<i64, EditError> {
        let doc = &mut self.board.doc;
        let root = doc.root();
        let codes = &mut self.known.net_codes;
        if codes.is_empty() {
            for n in doc.find_all(root, "net") {
                let code = doc.arg(n, 0).and_then(|a| doc.raw(a).parse().ok()).unwrap_or(0);
                let name = doc.arg(n, 1).map_or(String::new(), |a| doc.text(a).into_owned());
                codes.entry(name).or_insert(code);
                self.known.last_net = Some(n);
            }
        }
        if let Some(&code) = codes.get(net) {
            return Ok(code);
        }
        let code = codes.values().max().unwrap_or(&0) + 1;
        let new = doc.new_from_text(&format!("(net {code} {})", quoted(net)))?;
        match self.known.last_net {
            Some(last) => doc.insert_after(last, new),
            None => doc.append(root, new),
        }
        codes.insert(net.to_owned(), code);
        self.known.last_net = Some(new);
        self.changed.insert(new);
        Ok(code)
    }

    /// Puts new copper into a zone, in the place of what it held.
    pub fn set_fills(&mut self, zone: NodeId, fills: &[ZoneFill]) -> Result<(), EditError> {
        self.touch(zone)?;
        if self.board.doc.head(zone) != Some("zone") {
            return Err(EditError::Unsupported(zone, "this item cannot be filled"));
        }
        let version = self.board.version;
        let island = if version < PLAIN_FLAGS { "(island)" } else { "(island yes)" };
        let mut copper = Vec::with_capacity(fills.len());
        for f in fills {
            let mut text = format!("(filled_polygon (layer {})", quoted(&self.layer_name(f.layer)));
            text.push_str(if f.island { island } else { "" });
            text.push_str("(pts");
            for p in f.outline.flat(TOLERANCE) {
                let _ = write!(text, "(xy {} {})", format_mm(p.x), format_mm(p.y));
            }
            text.push_str("))");
            copper.push(self.board.doc.new_from_text(&text)?);
        }
        let doc = &mut self.board.doc;
        // Very old files hold the copper as lines.
        let old = ["filled_polygon", "fill_segments"];
        doc.remove_where(zone, |doc, n| doc.head(n).is_some_and(|h| old.contains(&h)));
        if version < since::NO_FILL_PEN {
            set_value(doc, zone, "filled_areas_thickness", "no")?;
        }
        let fill = child(doc, zone, "fill");
        match doc.arg(fill, 0).filter(|&a| doc.kind(a) == Kind::Atom) {
            Some(word) => doc.set_atom(word, "yes"),
            None => {
                let (head, yes) = (doc.children(fill).next(), doc.new_atom("yes"));
                doc.insert_after(head.unwrap_or(fill), yes);
            }
        }
        let polygons = doc.find_all(zone, "polygon").last();
        let mut last = polygons.unwrap_or(fill);
        for c in copper {
            doc.insert_after(last, c);
            last = c;
        }
        Ok(())
    }

    /// Notes where zones join a pad or via that has no copper where nothing is connected. Files
    /// older than this note stay without it.
    pub fn set_zone_layers(&mut self, hole: NodeId, layers: LayerSet) -> Result<(), EditError> {
        self.touch(hole)?;
        if !self.board.can_have_zone_layers() {
            return Ok(());
        }
        let mut layers: Vec<Layer> = layers.iter().collect();
        layers.sort_by_key(|l| l.copper_depth());
        let names: Vec<String> = layers.into_iter().map(|l| quoted(&self.layer_name(l))).collect();
        set_value(&mut self.board.doc, hole, "zone_layer_connections", &names.join(" "))
    }

    /// Changes anything else about an item, directly in the file's tree.
    pub fn change<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut Doc) -> R,
    ) -> Result<R, EditError> {
        self.touch(node)?;
        if is_group(&self.board.doc, node) {
            self.known.members = None;
        }
        Ok(f(&mut self.board.doc))
    }

    // ---- help ------------------------------------------------------------------------------

    /// To be called when groups got other members.
    pub(crate) fn forget_groups(&mut self) {
        self.known.members = None;
    }

    /// Notes that an item changes.
    pub(crate) fn touch(&mut self, node: NodeId) -> Result<(), EditError> {
        if let Some(&item) = self.known.items.get(&node) {
            self.changed.insert(item);
            return Ok(());
        }
        self.known.searches += 1;
        if self.known.searches == FEW_SEARCHES {
            let doc = &self.board.doc;
            let is_item = |&n: &NodeId| !doc.head(n).is_none_or(is_setting);
            let items: Vec<NodeId> = doc.args(doc.root()).filter(is_item).collect();
            items.into_iter().for_each(|n| self.know(n));
        }
        for f in self.locate(HashSet::from([node]))? {
            let item = f.footprint.unwrap_or(f.node);
            self.changed.insert(item);
            // New items come after the list was made.
            if self.known.searches >= FEW_SEARCHES {
                self.know(item);
            }
        }
        Ok(())
    }

    /// Notes an item of the board with its parts, so that nobody has to look for them.
    pub(crate) fn know(&mut self, item: NodeId) {
        let doc = &self.board.doc;
        self.known.items.insert(item, item);
        if matches!(doc.head(item), Some("footprint" | "module")) {
            self.known.items.extend(doc.args(item).map(|part| (part, item)));
        }
    }

    /// Forgets an item that leaves the board.
    pub(crate) fn forget(&mut self, item: NodeId) {
        self.known.items.remove(&item);
        self.known.last_item = None;
        for part in self.board.doc.args(item) {
            self.known.items.remove(&part);
        }
    }

    /// The name of a layer in this file, which may be one of the user's own in old files.
    pub fn layer_name(&self, layer: Layer) -> String {
        let official = layer.name();
        let layers = &self.board.names.layers;
        if layers.get(&official) == Some(&layer) {
            return official;
        }
        let own = layers.iter().filter(|(_, l)| **l == layer).map(|(name, _)| name).min();
        own.cloned().unwrap_or(official)
    }

    /// Finds items with the members of groups. Parts of a footprint that is there itself are left
    /// out, so nothing moves twice.
    fn find(&self, nodes: &[NodeId]) -> Result<Vec<Found>, EditError> {
        self.locate(with_members(&self.board.doc, nodes))
    }

    fn locate(&self, mut wanted: HashSet<NodeId>) -> Result<Vec<Found>, EditError> {
        if wanted.len() == 1
            && let Some(&node) = wanted.iter().next()
            && let Some(&item) = self.known.items.get(&node)
        {
            return Ok(vec![Found { node, footprint: (item != node).then_some(item) }]);
        }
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
                found.push(Found { node: n, footprint: None });
            }
            if matches!(head, "footprint" | "module") && !wanted.is_empty() {
                for part in doc.args(n) {
                    if wanted.remove(&part) && !whole {
                        found.push(Found { node: part, footprint: Some(n) });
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
