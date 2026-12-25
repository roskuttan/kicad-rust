//! The copper of a board, layer by layer, ready to find what is near.

use crate::site::Site;
use crate::sizes::wide_hole;
use ecad_board::{Board, Layer, NetId, Pad, PadKind};
use ecad_connect::Network;
use ecad_geom::{Nm, Pt, Rect};
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::item::{Outlines, hole, poured};
use ecad_shape::{Area, Hit, Shape, Tree};
use rayon::prelude::*;
use std::sync::Arc;

/// Anything on a copper layer but zones.
pub(crate) struct Thing<'a> {
    pub item: Item<'a>,
    /// Its id in the file, for an order that does not change.
    pub id: Id,
    /// `None` for things that cannot conduct, such as texts.
    pub net: Option<NetId>,
    /// Pads and vias may have only a hole there.
    pub has_copper: bool,
    /// Whether it is part of a table that is a thing, too.
    pub is_cell: bool,
    pub shape: Shape,
    /// With the hole.
    pub bounds: Rect,
}

pub(crate) type Id = (u128, Option<NodeId>);

/// The copper of a zone on one layer.
pub(crate) struct Pour<'a> {
    pub zone: Item<'a>,
    pub net: NetId,
    pub is_teardrop: bool,
    pub parts: Vec<Arc<Area>>,
    pub bounds: Rect,
}

/// One copper layer.
pub(crate) struct Sheet<'a> {
    pub layer: Layer,
    pub things: Vec<Thing<'a>>,
    /// Zones of the board, then those of footprints.
    pub pours: Vec<Pour<'a>>,
    tree: Tree,
}

/// Ids are numbers that are written with dashes between some digits.
pub(crate) fn id_of(board: &Board, item: Item) -> Id {
    let id = item.id(board).unwrap_or_default();
    let digits = id.chars().filter_map(|c| c.to_digit(16));
    (digits.fold(0, |all, d| all << 4 | u128::from(d)), item.node())
}

impl<'a> Sheet<'a> {
    pub fn new(outlines: &Outlines<'a>, network: &Network<'a>, layer: Layer) -> Sheet<'a> {
        let board = outlines.board;
        let items = Item::all(board).flat_map(with_cells).filter(|i| is_on(board, i.0, layer));
        let items: Vec<(Item, bool)> = items.collect();
        let things = items.into_par_iter().map(|(item, is_cell)| Thing::new(outlines, item, is_cell, layer));
        let things: Vec<Thing> = things.collect();
        let boxes: Vec<Rect> = things.iter().map(|t| t.bounds).collect();
        let pieces = &network.pieces;
        let own = board.zones.iter().enumerate().map(|(i, z)| {
            let first = pieces.partition_point(|p| p.zone < i);
            let parts = pieces[first..].iter().take_while(|p| p.zone == i).filter(|p| p.layer == layer);
            (Item::Zone(None, z), parts.map(|p| p.copper.clone()).collect::<Vec<_>>())
        });
        let parts = board.footprints.iter().flat_map(|f| f.zones.iter().map(move |z| (f, z)));
        let parts = parts.filter(|(_, z)| z.layers.contains(layer)).map(|(f, z)| {
            (Item::Zone(Some(f), z), vec![Arc::new(poured(z, layer).into())])
        });
        let pours = own.chain(parts).filter_map(|(zone, parts)| Pour::new(zone, parts)).collect();
        Sheet { layer, tree: Tree::new(&boxes), things, pours }
    }

    /// The things that may touch something with these bounds.
    pub fn within(&self, bounds: &Rect) -> impl Iterator<Item = &Thing<'a>> {
        self.tree.find(bounds).into_iter().map(|i| &self.things[i])
    }

    /// The things whose bounds are closer than `reach` to a point.
    pub fn at(&self, p: Pt, reach: Nm) -> impl Iterator<Item = &Thing<'a>> {
        self.tree.find(&Rect::of([p]).grown(reach)).into_iter().map(|i| &self.things[i])
    }

    /// The things closer than `reach` to one of them.
    pub fn near<'s>(&'s self, one: &'s Thing<'a>, reach: Nm) -> impl Iterator<Item = &'s Thing<'a>> {
        let near = self.tree.find(&one.bounds.grown(reach)).into_iter().map(|i| &self.things[i]);
        near.filter(|t| !std::ptr::eq(*t, one))
    }
}

/// Tables with their cells, anything else alone. The flag tells which are cells.
pub(crate) fn with_cells(item: Item<'_>) -> impl Iterator<Item = (Item<'_>, bool)> {
    let (footprint, cells) = match item {
        Item::Table(f, t) => (f, &t.cells[..]),
        _ => (None, &[][..]),
    };
    let shown = cells.iter().filter(|c| c.span.0 > 0 && c.span.1 > 0);
    std::iter::once((item, false)).chain(shown.map(move |c| (Item::TextBox(footprint, &c.content), true)))
}

/// Whether an item puts something on a layer, not only a hole through it.
pub(crate) fn is_drawn(board: &Board, item: Item, layer: Layer) -> bool {
    match item {
        Item::Pad(_, p) => p.layers.contains(layer),
        Item::Zone(_, z) => z.keepout.is_none() && z.layers.contains(layer),
        _ => is_on(board, item, layer),
    }
}

fn is_on(board: &Board, item: Item, layer: Layer) -> bool {
    match item {
        // A hole goes through all layers.
        Item::Pad(_, p) => p.layers.contains(layer) || item.has_hole(),
        // Values and names of parts vanish with their layer.
        Item::Text(Some(_), t) if t.field.is_some() && !board.layers.iter().any(|l| l.layer == layer) => false,
        Item::Text(Some(_), t) => t.visible && t.layer == layer,
        Item::Footprint(_) | Item::Zone(..) | Item::Target(_) | Item::Other(..) | Item::Board => false,
        _ => item.layers(board).contains(layer),
    }
}

impl<'a> Thing<'a> {
    pub fn new(outlines: &Outlines<'a>, item: Item<'a>, is_cell: bool, layer: Layer) -> Thing<'a> {
        let is_plain = !matches!(item, Item::Pad(..) | Item::Via(_));
        let has_copper = is_plain || outlines.has_copper(item, layer);
        let shape = outlines.shape_with(item, layer, has_copper);
        let hole = hole(item).map(|(line, width)| Shape::Track { line, width }.bounds());
        let bounds = shape.bounds().union(hole.unwrap_or(Rect::EMPTY));
        let id = id_of(outlines.board, item);

        Thing { item, id, net: item.net(), has_copper, is_cell, shape, bounds }
    }

    /// The hole on a layer, as wide as it is there.
    pub fn hole(&self, site: &Site, layer: Layer) -> Option<Shape> {
        let is_there = match self.item {
            Item::Via(v) => v.layers().contains(layer),
            _ => self.item.has_hole(),
        };
        let (line, width) = wide_hole(site, self.item, Some(layer)).filter(|_| is_there)?;
        Some(Shape::Track { line, width })
    }

    pub fn pad(&self) -> Option<&'a Pad> {
        match self.item {
            Item::Pad(_, p) => Some(p),
            _ => None,
        }
    }

    /// Whether it is a hole that never had copper on this layer.
    pub fn is_bare_hole(&self) -> bool {
        !self.has_copper && self.pad().is_some_and(|p| p.kind == PadKind::Mechanical)
    }
}

impl<'a> Pour<'a> {
    pub fn new(zone: Item<'a>, parts: Vec<Arc<Area>>) -> Option<Pour<'a>> {
        let Item::Zone(_, z) = zone else { return None };
        let bounds = parts.iter().map(|p| p.bounds()).fold(Rect::EMPTY, Rect::union);
        let is_copper = z.keepout.is_none() && parts.iter().any(|p| !p.is_empty());
        is_copper.then(|| Pour { zone, net: z.net, is_teardrop: z.teardrop.is_some(), parts, bounds })
    }

    pub fn touches(&self, shape: &Shape, clearance: Nm) -> bool {
        self.parts.iter().any(|p| p.touches(shape, clearance))
    }

    /// Where a shape is closest, if that is closer than `clearance`.
    pub fn hit(&self, shape: &Shape, clearance: Nm) -> Option<Hit> {
        self.parts.iter().filter_map(|p| p.hit(shape, clearance)).min_by_key(|h| h.distance)
    }

    /// The same copper as a single thing.
    pub fn thing(&self, board: &Board) -> Thing<'a> {
        let shape = Shape::Group(self.parts.iter().map(|p| Shape::Area((**p).clone())).collect());
        let (item, bounds) = (self.zone, self.bounds);
        let (id, net) = (id_of(board, item), Some(self.net));
        Thing { item, id, net, has_copper: true, is_cell: false, shape, bounds }
    }
}
