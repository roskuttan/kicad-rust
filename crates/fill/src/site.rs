//! What a fill reads about a board, worked out once.

use crate::plot::Plot;
use ecad_board::{Board, Footprint, Layer, LayerSet, NetId, Pad, PadKind, PadShape, Unconnected, Via};
use ecad_connect::{Contacts, Joins};
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::PolySet;
use ecad_rules::{Checker, Item, Kind, Part, Rules, Setup, Shapes};
use ecad_sexpr::NodeId;
use ecad_shape::closed::board_area_or;
use ecad_shape::item::{Outlines, hole};
use ecad_shape::{Machining, Shape, Tree};
use std::collections::HashMap;

pub(crate) struct Site<'a> {
    pub board: &'a Board,
    pub outlines: &'a Outlines<'a>,
    pub rules: &'a Rules,
    pub check: &'a Checker<'a>,
    pub setup: &'a Setup,
    pub max_error: Nm,
    /// No two things on the board must be further apart than this.
    pub worst_clearance: Nm,
    /// The largest cut or rounded corner of a zone.
    pub widest_corner: Nm,
    /// The copper layers that the board has.
    pub copper: LayerSet,
    /// The zones of the board, then those of footprints.
    pub plots: Vec<Plot<'a>>,
    /// The board's area, or a guess if its outline is not closed.
    pub board_area: PolySet,
    /// The same, but only if the outline is closed.
    pub edge: Option<PolySet>,
    pub contacts: Contacts<'a>,
    numbers: HashMap<NodeId, usize>,
    pub pads: Crowd<'a>,
    /// Tracks and vias in the order of the file.
    pub tracks: Crowd<'a>,
    /// Footprints, each followed by its texts and drawings, then the drawings of the board.
    pub drawings: Crowd<'a>,
    plots_near: Tree,
}

/// Items that can be found by their place, in the order in which KiCad looks at them.
pub(crate) struct Crowd<'a> {
    items: Vec<(Item<'a>, Rect)>,
    tree: Tree,
}

impl<'a> Crowd<'a> {
    fn new(items: Vec<(Item<'a>, Rect)>) -> Crowd<'a> {
        let boxes: Vec<Rect> = items.iter().map(|i| i.1).collect();
        Crowd { items, tree: Tree::new(&boxes) }
    }

    pub fn near(&self, place: &Rect) -> impl Iterator<Item = Item<'a>> + '_ {
        self.tree.find(place).into_iter().map(|i| self.items[i].0)
    }

    pub fn all(&self) -> impl Iterator<Item = (Item<'a>, Rect)> + '_ {
        self.items.iter().copied()
    }
}


impl<'a> Site<'a> {
    pub fn new(outlines: &'a Outlines<'a>, check: &'a Checker<'a>, rules: &'a Rules) -> Site<'a> {
        let board = outlines.board;
        let setup = &rules.settings.setup;
        let zones = board.zones.iter().map(|z| (None, z));
        let zones = zones.chain(board.footprints.iter().flat_map(|f| f.zones.iter().map(move |z| (Some(f), z))));
        let enabled: LayerSet = board.layers.iter().map(|l| l.layer).collect();
        let plots: Vec<Plot> = zones
            .map(|(f, z)| Plot::new(f, z, &Item::Zone(f, z).id(board).unwrap_or_default(), enabled))
            .collect();
        let edge = board_area_or(board, setup.max_error, || {
            let is_edge = |i: &Item| matches!(i, Item::Shape(_, s) if s.layers.contains(Layer::EDGE));
            let edges = Item::all(board).filter(is_edge).map(|i| outlines.shape(i, Layer::EDGE).bounds());
            let r = edges.fold(Rect::EMPTY, Rect::union);
            let is_flat = r.min.x >= r.max.x || r.min.y >= r.max.y;
            if is_flat { plots.iter().map(|p| p.bounds).fold(Rect::EMPTY, Rect::union) } else { r }
        });
        let contacts = Contacts::new(outlines);
        let numbers = contacts.items.iter().enumerate();
        let numbers = numbers.filter_map(|(i, c)| Some((c.item.node()?, i))).collect();
        let boxes: Vec<Rect> = plots.iter().map(|p| p.bounds).collect();
        let boxed = |i: Item<'a>| (i, bounds(outlines, i));
        let pads = board.footprints.iter().flat_map(|f| f.pads.iter().map(move |p| Item::Pad(f, p)));
        let mut tracks: Vec<Item> = board.tracks.iter().map(Item::Track).collect();
        tracks.extend(board.vias.iter().map(Item::Via));
        tracks.sort_by_key(|t| t.node());
        Site {
            board,
            outlines,
            check,
            setup,
            max_error: setup.max_error,
            worst_clearance: rules.worst_clearance(board),
            rules,
            copper: enabled & LayerSet::ALL_COPPER,
            plots_near: Tree::new(&boxes),
            widest_corner: plots.iter().map(Plot::corner_size).max().unwrap_or(0),
            plots,
            edge: edge.is_good.then(|| edge.area.clone()),
            board_area: edge.area,
            contacts,
            numbers,
            pads: Crowd::new(pads.map(boxed).collect()),
            tracks: Crowd::new(tracks.into_iter().map(boxed).collect()),
            drawings: Crowd::new(drawings(board).into_iter().map(boxed).collect()),
        }
    }

    /// The zones and areas near a place that are on a layer.
    pub fn plots_near(&self, place: Rect, layer: Layer) -> impl Iterator<Item = (usize, &Plot<'a>)> + '_ {
        let near = self.plots_near.find(&place).into_iter().map(|i| (i, &self.plots[i]));
        near.filter(move |(_, p)| p.layers.contains(layer))
    }

    /// Whether a pad or via may have copper on a layer if something is connected there.
    pub fn can_have_copper(&self, item: Item<'_>, layer: Layer) -> bool {
        self.copper_there(item, layer, |_| true)
    }

    /// Whether a pad or via has copper on a layer when zones join holes in these places.
    pub fn has_copper(&self, item: Item<'_>, layer: Layer, joins: &Joins) -> bool {
        self.copper_there(item, layer, |node| {
            joins.of_hole(node).copper.contains(layer)
                || self.numbers.get(&node).is_some_and(|&i| self.contacts.is_connected_on(i, layer))
        })
    }

    fn copper_there(&self, item: Item<'_>, layer: Layer, is_joined: impl Fn(NodeId) -> bool) -> bool {
        let (rule, ends, node) = match item {
            Item::Pad(_, p) => {
                if !p.layers.contains(layer) || is_only_hole(p, layer) {
                    return false;
                }
                if p.kind != PadKind::ThroughHole {
                    return true;
                }
                (&p.unconnected, (Layer::F_CU, Layer::B_CU), p.node)
            }
            Item::Via(v) => {
                if !v.layers().contains(layer) {
                    return false;
                }
                (&v.unconnected, (v.top, v.bottom), v.node)
            }
            _ => return false,
        };
        let is_end = layer == ends.0 || layer == ends.1;
        match rule {
            Unconnected::Keep => true,
            Unconnected::EndsOnly => is_end,
            Unconnected::KeepEnds if is_end => true,
            Unconnected::KeepEnds | Unconnected::Remove => is_joined(node),
        }
    }

    /// A box around an item.
    pub fn place(&self, item: Item<'_>) -> Rect {
        bounds(self.outlines, item)
    }

    /// Whether an item belongs to the net of a zone. Zones without a net keep away from all.
    pub fn is_own_net(&self, plot: &Plot, net: NetId) -> bool {
        net == plot.zone.net && (net != NetId::NONE || plot.is_teardrop())
    }

    /// The smallest distance that a rule asks for between a zone and an item, -1 without a rule.
    pub fn gap(&self, kind: Kind, plot: &Plot<'a>, item: Item<'a>, layer: Layer) -> Nm {
        self.check.eval(kind, plot.item, Some(item), Some(layer)).map_or(-1, |l| l.min())
    }

    pub fn machining(&self) -> &Machining {
        &self.contacts.machining
    }
}

/// Answers for the rules while the zones of the board have no copper yet. Rules about the copper of
/// a zone in some area do not hold then.
pub(crate) struct Unpoured<'s>(pub &'s dyn Shapes);

impl Shapes for Unpoured<'_> {
    fn in_area(&self, item: Item<'_>, part: Part, area: Item<'_>, layers: LayerSet, poured: bool) -> bool {
        !(poured && matches!(item, Item::Zone(None, _))) && self.0.in_area(item, part, area, layers, poured)
    }

    fn enclosed(&self, item: Item<'_>, area: Item<'_>, layer: Option<Layer>) -> bool {
        self.0.enclosed(item, area, layer)
    }

    fn in_courtyard(&self, item: Item<'_>, of: &Footprint, side: Layer, layer: Option<Layer>) -> bool {
        self.0.in_courtyard(item, of, side, layer)
    }

    fn has_courtyard(&self, of: &Footprint, side: Layer) -> bool {
        self.0.has_courtyard(of, side)
    }

    fn touch(&self, a: Item<'_>, b: Item<'_>, layer: Layer) -> bool {
        self.0.touch(a, b, layer)
    }

    fn is_stacked(&self, via: &Via) -> bool {
        self.0.is_stacked(via)
    }

    fn on_path(&self, item: Item<'_>, from: &str, to: &str) -> bool {
        self.0.on_path(item, from, to)
    }
}

/// Whether a hole without copper is as wide as its pad.
fn is_only_hole(p: &Pad, layer: Layer) -> bool {
    let copper = p.stack.on(layer);
    p.kind == PadKind::Mechanical
        && copper.offset == Pt::default()
        && match (&copper.shape, p.drill) {
            (PadShape::Circle, Some(d)) => !d.slot && d.size.x >= copper.size.x,
            (PadShape::Oval, Some(d)) => d.slot && d.size.x >= copper.size.x && d.size.y >= copper.size.y,
            _ => false,
        }
}

fn drawings(board: &Board) -> Vec<Item<'_>> {
    let mut out = Vec::new();
    let is_drawn = |i: &Item| {
        !matches!(i, Item::Pad(..) | Item::Zone(..) | Item::Footprint(_) | Item::Track(_) | Item::Via(_) | Item::Other(..))
    };
    let is_field = |i: &Item| matches!(i, Item::Text(_, t) if t.field.is_some());
    for f in &board.footprints {
        out.push(Item::Footprint(f));
        let mut parts: Vec<Item> = Item::parts(f).filter(is_drawn).collect();
        parts.sort_by_key(|i| (!is_field(i), i.node()));
        out.extend(parts);
    }
    let own = Item::all(board).take_while(|i| !matches!(i, Item::Footprint(_)));
    let mut own: Vec<Item> = own.filter(is_drawn).collect();
    own.sort_by_key(|i| i.node());
    out.extend(own);
    out
}

/// A box around an item, at least as large as KiCad's.
fn bounds(outlines: &Outlines, item: Item<'_>) -> Rect {
    match item {
        Item::Pad(..) | Item::Via(_) => {
            let mut layers: Vec<Layer> = item.layers(outlines.board).iter().filter(|l| l.is_copper()).collect();
            if layers.is_empty() {
                layers.push(Layer::F_CU);
            }
            let copper = layers.into_iter().map(|l| outlines.shape_with(item, l, true).bounds());
            let hole = hole(item).map_or(Rect::EMPTY, |(s, w)| Shape::track(s.a, s.b, w).bounds());
            copper.fold(hole, Rect::union)
        }
        Item::Track(t) => {
            let shape = outlines.shape(item, t.layer);
            // KiCad counts the width of an arc twice.
            let more = if matches!(shape, Shape::Arc(_)) { (t.width + 1) / 2 } else { 0 };
            let r = shape.bounds().grown(more);
            Rect { max: r.max + pt(1, 1), ..r }
        }
        Item::Footprint(f) => {
            let courtyards = [Layer::F_COURTYARD, Layer::B_COURTYARD];
            let parts = Item::parts(f).filter(|i| !matches!(i, Item::Zone(..) | Item::Other(..)));
            let parts = parts.map(|i| bounds(outlines, i));
            let yards = courtyards.map(|l| ecad_shape::closed::courtyard(f, l).area.bounds());
            parts.chain(yards).fold(Rect::EMPTY, Rect::union)
        }
        _ => {
            let layer = item.layers(outlines.board).iter().next().unwrap_or(Layer::F_CU);
            outlines.shape(item, layer).bounds()
        }
    }
}
