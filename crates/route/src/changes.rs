//! What a route or a drag does to the board.

use crate::drag::Moved;
use crate::item::{Item, Kinds, Origin};
use crate::places::Place;
use crate::router::{Action, Router};
use crate::world::{ItemId, NodeId};
use ecad_board::{Edit, EditError, Layer, NetId, Track, Via, ViaKind};
use ecad_edit::values::{quoted, set_point, set_value};
use ecad_geom::{Pt, format_mm};
use ecad_rules::Item as Thing;
use ecad_sexpr::{Doc, NodeId as Node};
use ecad_shape::Shape;
use std::collections::BTreeMap;
use std::fmt::Write;

/// Files from this version on can say that a via is filled.
pub(crate) const KNOWS_FILLED: u32 = 20250228;

/// A track or via as it would be on the board. Its node is that of the whole board.
#[derive(Clone, PartialEq, Debug)]
pub enum Copper {
    Track(Track),
    Via(Box<Via>),
}

/// Something new.
#[derive(Clone, PartialEq, Debug)]
pub struct Added {
    pub copper: Copper,
    /// What it takes its looks from, such as the solder mask.
    pub like: Option<Place>,
    /// It is a part of `like`, which goes away or has become another part. So it also takes its
    /// place in a group.
    pub is_part: bool,
    /// A via in a small pad. The factory has to fill and cap it, or it draws the solder away.
    pub is_filled: bool,
}

/// How the board differs from what it was when the router was made.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Changes {
    pub removed: Vec<Place>,
    /// What stays the same thing in another place or size.
    pub moved: Vec<(Place, Copper)>,
    pub added: Vec<Added>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.moved.is_empty() && self.added.is_empty()
    }

    /// Everything on the board that is no longer there as it was.
    pub fn hidden(&self) -> impl Iterator<Item = Place> + '_ {
        self.removed.iter().copied().chain(self.moved.iter().map(|m| m.0))
    }

    /// Everything that is new, or in a new place.
    pub fn shown(&self) -> impl Iterator<Item = &Copper> + '_ {
        self.moved.iter().map(|m| &m.1).chain(self.added.iter().map(|a| &a.copper))
    }

    /// Makes the changes to the board. It has to be the one that the router was made for. Gives
    /// what is new.
    pub fn apply(&self, e: &mut Edit) -> Result<Vec<Node>, EditError> {
        let node_of = |e: &Edit, p: Place| p.on(e.board()).node();
        let mut new = Vec::with_capacity(self.added.len());
        for a in &self.added {
            let like = a.like.and_then(|p| node_of(e, p));
            let node = match (&a.copper, a.like, like) {
                (Copper::Via(via), Some(Place::Via(_)), Some(like)) => {
                    let node = e.duplicate(&[like])?[0];
                    move_via(e, node, via)?;
                    node
                }
                (copper, ..) => {
                    let mut text = copper.text(e);

                    if a.is_filled && e.board().version >= KNOWS_FILLED {
                        text.truncate(text.len() - 1);
                        text += " (capping yes) (filling yes))";
                    }
                    let node = e.add(&text)?;
                    let net = copper.net();
                    let name = e.board().nets.get(net.0 as usize).cloned().unwrap_or_default();
                    e.set_net(node, &name)?;
                    if copper.is_locked() {
                        e.set_locked(node, true)?;
                    }
                    node
                }
            };
            if let Some(like) = like.filter(|_| a.is_part) {
                e.join_group(node, like)?;
            }
            new.push(node);
        }
        for (place, copper) in &self.moved {
            let Some(node) = node_of(e, *place) else { continue };
            match copper {
                Copper::Track(t) => move_track(e, node, t)?,
                Copper::Via(v) => move_via(e, node, v)?,
            }
        }
        let gone: Vec<Node> = self.removed.iter().filter_map(|&p| node_of(e, p)).collect();
        if !gone.is_empty() {
            e.delete(&gone)?;
        }
        Ok(new)
    }
}

fn set_points(doc: &mut Doc, node: Node, points: &[(&str, Pt)]) {
    for &(name, p) in points {
        if let Some(n) = doc.find(node, name) {
            set_point(doc, n, p);
        }
    }
}

fn move_track(e: &mut Edit, node: Node, t: &Track) -> Result<(), EditError> {
    let mid = t.mid.map(|p| ("mid", p));
    let points: Vec<_> = [("start", t.start), ("end", t.end)].into_iter().chain(mid).collect();
    e.change(node, |doc| {
        set_points(doc, node, &points);
        set_value(doc, node, "width", &format_mm(t.width))
    })?
}

fn move_via(e: &mut Edit, node: Node, v: &Via) -> Result<(), EditError> {
    e.change(node, |doc| set_points(doc, node, &[("at", v.position)]))
}

impl Copper {
    pub fn net(&self) -> NetId {
        match self {
            Copper::Track(t) => t.net,
            Copper::Via(v) => v.net,
        }
    }

    fn is_locked(&self) -> bool {
        match self {
            Copper::Track(t) => t.locked,
            Copper::Via(v) => v.locked,
        }
    }

    /// As in a board file, without the net.
    fn text(&self, e: &Edit) -> String {
        let name = |l: Layer| quoted(&e.layer_name(l));
        let at = |p: Pt| format!("{} {}", format_mm(p.x), format_mm(p.y));
        let mut out = String::new();
        match self {
            Copper::Track(t) => {
                let mid = t.mid.map(|p| format!(" (mid {})", at(p))).unwrap_or_default();
                let head = if t.mid.is_some() { "arc" } else { "segment" };
                let (start, end, width) = (at(t.start), at(t.end), format_mm(t.width));
                let _ = write!(out, "({head} (start {start}){mid} (end {end}) (width {width})");
                let mask = if t.layer == Layer::B_CU { Layer::B_MASK } else { Layer::F_MASK };
                if t.mask_opening {
                    let _ = write!(out, " (layers {} {})", name(t.layer), name(mask));
                    if let Some(margin) = t.mask_margin {
                        let _ = write!(out, " (solder_mask_margin {})", format_mm(margin));
                    }
                } else {
                    let _ = write!(out, " (layer {})", name(t.layer));
                }
            }
            Copper::Via(v) => {
                let kind = match v.kind {
                    ViaKind::Through => "",
                    ViaKind::Blind => " blind",
                    ViaKind::Buried => " buried",
                    ViaKind::Micro => " micro",
                };
                let (size, drill) = (format_mm(v.size_on(v.top)), format_mm(v.drill));
                let _ = write!(
                    out,
                    "(via{kind} (at {}) (size {size}) (drill {drill}) (layers {} {})",
                    at(v.position),
                    name(v.top),
                    name(v.bottom)
                );
            }
        }
        out.push(')');
        out
    }
}

impl Router<'_> {
    /// How the board differs from what it was at the start, with what was fixed before and what
    /// has been pushed aside. The track that is being laid is not part of it, see [`Router::head`].
    pub fn changes(&self) -> Changes {
        self.changes_at(self.node())
    }

    pub(crate) fn changes_at(&self, node: NodeId) -> Changes {
        let (mut lost, mut new) = self.world.since_start(node);
        // Others move the parts themselves.
        let is_given = |origin: Option<Origin>| match &self.action {
            Action::Carry(carry) => carry.is_given(origin),
            _ => false,
        };
        lost.retain(|&o| {
            let is_copper = matches!(self.places[o as usize], Place::Track(_) | Place::Via(_));
            is_copper && !is_given(Some(o))
        });
        new.retain(|&id| !is_given(self.world.item(id).parent));
        // One part of what changed stays the same thing, so it keeps its id and whatever else the
        // file says about it. At best that is one that was not even taken off the board.
        let mut first: BTreeMap<Origin, (bool, ItemId)> = BTreeMap::new();
        for &id in &new {
            let item = self.world.item(id);
            let Some(origin) = item.parent.or(item.source).filter(|o| lost.contains(o)) else {
                continue;
            };
            if item.parent.is_none() && !self.is_alike(item, origin) {
                continue;
            }
            let own = (item.parent.is_none(), id);
            first.entry(origin).and_modify(|best| *best = own.min(*best)).or_insert(own);
        }
        let mut out = Changes::default();
        for &origin in &lost {
            let place = self.places[origin as usize];
            let part = first.get(&origin).map(|(_, id)| self.world.item(*id));
            match part.and_then(|item| self.copper(item, true)) {
                Some(copper) => out.moved.push((place, copper)),
                None => out.removed.push(place),
            }
        }
        for &id in &new {
            let item = self.world.item(id);
            let origin = item.parent.or(item.source);
            let is_part = origin.is_some_and(|o| lost.contains(&o));
            if origin.is_some_and(|o| first.get(&o).is_some_and(|f| f.1 == id)) {
                continue;
            }
            let Some(copper) = self.copper(item, is_part) else { continue };
            out.added.push(Added {
                copper,
                like: origin.map(|o| self.places[o as usize]),
                is_part,
                is_filled: false,
            });
        }
        out
    }

    /// Whether a new track can stand for one on the board, which it is a part of.
    fn is_alike(&self, item: &Item, origin: Origin) -> bool {
        match self.places[origin as usize].on(self.checker.board) {
            Thing::Track(t) => {
                item.is_track()
                    && t.mid.is_some() == (item.kind == Kinds::ARC)
                    && self.layers.number(t.layer) == Some(item.layers.start)
            }
            _ => false,
        }
    }

    /// The track that is being laid, or what is being dragged.
    pub fn head(&self) -> Vec<Copper> {
        self.head_parts().iter().filter_map(|i| self.copper(i, false)).collect()
    }

    pub(crate) fn head_parts(&self) -> Vec<Item> {
        let mut parts: Vec<Item> = Vec::new();
        for moved in self.heads() {
            match moved {
                Moved::Line(line) => {
                    parts.extend(line.tracks());
                    parts.extend(self.world.via_of(&line).cloned());
                }
                Moved::Via(via) => parts.push(*via),
            }
        }
        parts
    }

    /// None for marks and for what is no track or via. A part of something locked is locked.
    fn copper(&self, item: &Item, is_part: bool) -> Option<Copper> {
        if item.traits.is_virtual {
            return None;
        }
        let node = self.checker.board.doc.root();
        let net = NetId(item.net.code().unwrap_or(0));
        let like = self.thing_of(item);
        if item.is_track() {
            let ends = item.ends();
            let old = if let Some(Thing::Track(t)) = like { Some(t) } else { None };
            return Some(Copper::Track(Track {
                node,
                start: ends.a,
                end: ends.b,
                mid: if let Shape::Arc(a) = &item.shape { Some(a.arc.mid) } else { None },
                width: item.width(),
                layer: self.layers.layer(item.layers.start)?,
                net,
                locked: item.is_locked() || (is_part && old.is_some_and(|t| t.locked)),
                mask_opening: old.is_some_and(|t| t.mask_opening),
                mask_margin: old.and_then(|t| t.mask_margin),
            }));
        }
        let own = item.via.as_ref()?;
        let mut via = match like {
            Some(Thing::Via(old)) => old.clone(),
            _ => {
                let mut via = Via::new(node);
                via.set_size(item.diameter(item.layers.start));
                via.locked = item.is_locked();
                via
            }
        };
        (via.node, via.position, via.net) = (node, item.pos, net);
        (via.kind, via.drill) = (own.kind, own.drill);
        via.top = self.layers.layer(item.layers.start)?;
        via.bottom = self.layers.layer(item.layers.end)?;
        Some(Copper::Via(Box::new(via)))
    }
}
