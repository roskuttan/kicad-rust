//! What touches what on a board: pads, tracks, vias, copper drawings, and the pieces of zones.
//!
//! [`settle_nets`] gives tracks and vias the nets of what they touch, as KiCad does when it opens
//! a board. [`Contacts`] then answers what is connected, and [`Network`] adds the zones and knows
//! which connections are still missing.

mod delaunay;
mod groups;
mod length;
mod lost;
mod nets;
mod network;
mod open;
mod path;
mod ratsnest;
mod sort;

pub use groups::Groups;
pub use length::{Delay, Length, Lengths, track_delay};
pub use nets::{is_free_pad, is_real_pad, settle_nets};
pub use network::{Network, Part};
pub use open::{Anchor, Place, anchors, anchors_in, missing};
pub use path::{Paths, Ways, WithPaths};
pub use ratsnest::{Gap, GapEnd};

use ecad_board::{Board, Fill, Layer, LayerSet, NetId, Pad, PadKind, PadShape, Unconnected, Zone};
use ecad_geom::{Geometry, Nm, Pt, Rect};
use ecad_poly::PolySet;
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::item::{Outlines, hole, poured};
use ecad_shape::{Area, Machining, Shape, Tree};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

/// Something that conducts by itself.
#[derive(Clone, Copy, Debug)]
pub struct Conductor<'a> {
    pub item: Item<'a>,
    pub net: NetId,
    /// Its net does not follow from what it touches. Such items only connect within one net.
    pub fixed: bool,
    layers: LayerSet,
    /// First and last copper layer, counted from the front.
    span: (u32, u32),
    bounds: Rect,
}

impl<'a> Conductor<'a> {
    fn new(board: &Board, item: Item<'a>, net: NetId, fixed: bool, span: LayerSet) -> Conductor<'a> {
        let depths = span.iter().filter_map(Layer::copper_depth);
        let span = depths.fold((u32::MAX, 0), |s, d| (s.0.min(d), s.1.max(d)));
        Conductor { item, net, fixed, layers: item.layers(board), span, bounds: Rect::EMPTY }
    }

    /// Its first copper layer, counted from the front.
    pub fn first_layer(&self) -> u32 {
        self.span.0
    }
}

/// One connected piece of a zone's copper on one layer.
#[derive(Clone, Debug)]
pub struct Piece {
    /// The zone's place in the board's list.
    pub zone: usize,
    pub net: NetId,
    pub layer: Layer,
    /// Its place among the zone's pieces on this layer.
    pub index: usize,
    pub copper: Arc<Area>,
}

/// Whether zones join holes that only have copper where something is connected.
#[derive(Clone, Debug, Default)]
pub struct Joins(HashMap<NodeId, Join>);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Join {
    /// Layers where a zone keeps the copper around the hole.
    pub copper: LayerSet,
    /// Layers where zones stay away from the hole.
    pub none: LayerSet,
}

impl Joins {
    /// As the last fill left them.
    pub fn of(board: &Board) -> Joins {
        let vias = board.vias.iter().map(|v| (v.node, &v.unconnected, v.zone_layers));
        let pads = board.footprints.iter().flat_map(|f| &f.pads);
        let pads = pads.map(|p| (p.node, &p.unconnected, p.zone_layers));
        let open = vias.chain(pads).filter(|h| *h.1 != Unconnected::Keep);
        let join = |(node, _, copper): (NodeId, _, Option<LayerSet>)| {
            let copper = copper?;
            let none = LayerSet::ALL_COPPER.iter().filter(|&l| !copper.contains(l)).collect();
            Some((node, Join { copper, none }))
        };
        Joins(open.filter_map(join).collect())
    }

    pub fn of_hole(&self, hole: NodeId) -> Join {
        self.0.get(&hole).copied().unwrap_or_default()
    }

    pub fn set(&mut self, hole: NodeId, join: Join) {
        self.0.insert(hole, join);
    }
}

/// Whether a hole's copper on a layer depends on what is connected there.
pub fn may_lose_copper(item: Item<'_>, layer: Layer) -> bool {
    let (rule, ends) = match item {
        Item::Pad(_, p) => (&p.unconnected, (Layer::F_CU, Layer::B_CU)),
        Item::Via(v) => (&v.unconnected, (v.top, v.bottom)),
        _ => return false,
    };
    match rule {
        Unconnected::Keep => false,
        Unconnected::KeepEnds | Unconnected::EndsOnly => layer != ends.0 && layer != ends.1,
        Unconnected::Remove => true,
    }
}

/// The items of a board and what they touch.
pub struct Contacts<'a> {
    pub outlines: &'a Outlines<'a>,
    pub items: Vec<Conductor<'a>>,
    /// For each item, the places of those it touches in `items`, in rising order.
    pub links: Vec<Vec<u32>>,
    pub machining: Machining,
    /// Every layer the board has.
    enabled: LayerSet,
    tree: Tree,
}

impl<'a> Contacts<'a> {
    pub fn new(outlines: &'a Outlines<'a>) -> Contacts<'a> {
        let board = outlines.board;
        let enabled = board.layers.iter().map(|l| l.layer).collect();
        let mut items: Vec<Conductor> = conductors(board).collect();
        let machining = Machining::new(board);
        items.par_iter_mut().for_each(|c| c.bounds = bounds(outlines, &machining, c));
        let boxes: Vec<Rect> = items.iter().map(|c| c.bounds).collect();
        let tree = Tree::new(&boxes);
        let mut all = Contacts { outlines, items, links: Vec::new(), machining, enabled, tree };
        let found: Vec<Vec<u32>> = (0..all.items.len()).into_par_iter().map(|i| all.touched_later(i)).collect();
        let mut links = vec![Vec::new(); all.items.len()];
        for (i, later) in found.iter().enumerate() {
            for &j in later {
                links[i].push(j);
                links[j as usize].push(i as u32);
            }
        }
        jumpers(&all.items, board, &mut links);
        links.par_iter_mut().for_each(|l| {
            l.sort_unstable();
            l.dedup();
        });
        all.links = links;
        all
    }

    /// The items after `i` that touch it.
    fn touched_later(&self, i: usize) -> Vec<u32> {
        let a = &self.items[i];
        let near = self.tree.find(&a.bounds).into_iter().filter(|&j| j > i);
        // The order matters for arcs. This is how KiCad usually asks.
        near.filter(|&j| self.touch(&self.items[j], a)).map(|j| j as u32).collect()
    }

    fn touch(&self, a: &Conductor, b: &Conductor) -> bool {
        if (a.fixed && b.fixed && a.net != b.net) || a.span.0 > b.span.1 || b.span.0 > a.span.1 {
            return false;
        }
        (a.layers & b.layers & self.enabled).iter().any(|l| self.touch_on(a.item, b.item, l))
    }

    /// Whether two items touch on a layer. Copper that is only there if something is connected
    /// does not count, only its hole.
    pub fn touch_on(&self, a: Item<'_>, b: Item<'_>, layer: Layer) -> bool {
        let shape = |i| self.outlines.shape_with(i, layer, !may_lose_copper(i, layer));
        shape(a).touches(&shape(b), 0)
    }

    /// The items that a piece of a zone touches, in rising order.
    pub fn touched_by(&self, piece: &Piece, joins: &Joins) -> Vec<u32> {
        let depth = piece.layer.copper_depth().unwrap_or(0);
        let near = self.tree.find(&piece.copper.bounds()).into_iter();
        let touched = near.filter(|&i| {
            let c = &self.items[i];
            (c.span.0..=c.span.1).contains(&depth)
                && c.layers.contains(piece.layer)
                && (!c.fixed || c.net == piece.net)
                && self.joined(c.item, piece, joins)
        });
        touched.map(|i| i as u32).collect()
    }

    fn joined(&self, item: Item<'_>, piece: &Piece, joins: &Joins) -> bool {
        let layer = piece.layer;
        let middle = match item {
            Item::Pad(..) | Item::Via(_) => {
                let Some(hole) = item.node() else { return false };
                let away = may_lose_copper(item, layer) && joins.of_hole(hole).none.contains(layer);
                if away || self.machining.width(hole, layer) > 0 {
                    return false;
                }
                match item {
                    Item::Pad(_, p) => Some(p.position),
                    _ => None,
                }
            }
            Item::Shape(_, s) if s.fill == Fill::Solid => middle(&s.geometry),
            _ => None,
        };
        let copper = &piece.copper;
        middle.is_some_and(|p| holds(copper, p))
            || copper.touches(&self.outlines.shape_with(item, layer, true), 0)
    }

    /// Whether an item is connected on a layer to a track, via or pad of its net.
    pub fn is_connected_on(&self, item: usize, layer: Layer) -> bool {
        let own = &self.items[item];
        let Some(depth) = layer.copper_depth() else { return false };
        let footprint = |i: Item<'_>| match i {
            Item::Pad(f, _) => Some(f.node),
            _ => None,
        };
        let removes = |i: Item<'_>| match i {
            Item::Pad(_, p) => matches!(p.unconnected, Unconnected::Remove | Unconnected::KeepEnds),
            _ => false,
        };
        self.links[item].iter().map(|&j| &self.items[j as usize]).any(|c| {
            let same_part = footprint(c.item).is_some_and(|f| footprint(own.item) == Some(f));
            (c.span.0..=c.span.1).contains(&depth)
                && c.net == own.net
                && !same_part
                && !(removes(own.item) && removes(c.item))
                && match c.item {
                    Item::Pad(..) | Item::Via(_) => self.touch_on(own.item, c.item, layer),
                    Item::Track(_) => true,
                    _ => false,
                }
        })
    }
}

/// Whether two pieces of different zones on the same layer are joined.
pub fn pieces_touch(a: &Piece, b: &Piece) -> bool {
    let corner = |a: &Piece, b: &Piece| {
        let near = b.copper.bounds();
        let corners = a.copper.polygons().polygons.iter().flat_map(|p| &p.outline);
        corners.filter(|&&p| near.contains(p)).any(|&p| holds(&b.copper, p))
    };
    a.zone != b.zone
        && a.net == b.net
        && a.layer == b.layer
        && a.copper.bounds().touches(&b.copper.bounds())
        && (corner(a, b) || corner(b, a))
}

/// The copper of a board's zones as last poured.
pub fn pieces(board: &Board) -> Vec<Piece> {
    let enabled: LayerSet = board.layers.iter().map(|l| l.layer).collect();
    let each = |(zone, z): (usize, &Zone)| {
        let layers = z.layers & enabled & LayerSet::ALL_COPPER;
        let net = z.net;
        let pieces = layers.iter().flat_map(|layer| {
            let fill = poured(z, layer).polygons.into_iter().enumerate();
            fill.map(move |(index, p)| {
                let copper = Arc::new(PolySet { polygons: vec![p] }.into());
                Piece { zone, net, layer, index, copper }
            })
        });
        pieces.collect::<Vec<_>>()
    };
    board.zones.par_iter().enumerate().flat_map_iter(each).collect()
}

fn holds(copper: &Area, p: Pt) -> bool {
    let point = Shape::Circle { center: p, radius: 0 };
    copper.touches(&point, 0)
}

/// The middle of a filled drawing, which counts even if it lies outside.
fn middle(g: &Geometry) -> Option<Pt> {
    Some(match g {
        Geometry::Circle { center, .. } | Geometry::Ellipse { center, .. } => *center,
        Geometry::Polygon(c) => center_of(&Rect::of(c.points().iter().copied())),
        Geometry::Rect { a, b, .. } => center_of(&Rect::of([*a, *b])),
        _ => return None,
    })
}

fn center_of(r: &Rect) -> Pt {
    let half = |a: i32, b: i32| (a as i64 + (b as i64 - a as i64) / 2) as i32;
    Pt { x: half(r.min.x, r.max.x), y: half(r.min.y, r.max.y) }
}

/// Everything that conducts, zones aside: tracks and vias in the order of the file, pads, drawings.
fn conductors(board: &Board) -> impl Iterator<Item = Conductor<'_>> {
    let doc = &board.doc;
    let new = move |item, net, fixed, span| Conductor::new(board, item, net, fixed, span);
    let tracks = board.tracks.iter().map(|t| (t.node, Item::Track(t)));
    let mut tracks: Vec<_> = tracks.chain(board.vias.iter().map(|v| (v.node, Item::Via(v)))).collect();
    tracks.sort_by_key(|t| t.0);
    let tracks = tracks.into_iter().map(move |(node, item)| match item {
        Item::Via(v) => {
            let free = doc.find(node, "free");
            let free = free.is_some_and(|n| doc.arg(n, 0).is_none_or(|a| doc.raw(a) != "no"));
            new(item, v.net, free, LayerSet::copper_span(v.top, v.bottom))
        }
        Item::Track(t) => new(item, t.net, false, LayerSet::of(&[t.layer])),
        _ => new(item, NetId::NONE, false, LayerSet::EMPTY),
    });
    let pads = board.footprints.iter().flat_map(|f| f.pads.iter().map(move |p| (f, p)));
    let pads = pads.filter(|(_, p)| conducts(p)).map(move |(f, p)| {
        let mut copper: Vec<Layer> = p.layers.iter().filter(|l| l.is_copper()).collect();
        copper.sort_by_key(|l| l.copper_depth());
        // KiCad looks at only the first layer of a pad without a plated hole.
        let span = match p.kind {
            PadKind::ThroughHole => LayerSet::ALL_COPPER,
            _ => copper.first().copied().into_iter().collect(),
        };
        new(Item::Pad(f, p), p.net, true, span)
    });
    let shapes = board.shapes.iter().filter_map(move |s| {
        let layer = s.layers.iter().find(|l| l.is_copper())?;
        Some(new(Item::Shape(None, s), s.net, false, LayerSet::of(&[layer])))
    });
    tracks.chain(pads).chain(shapes)
}

/// Whether a pad has any copper. A mechanical hole as wide as its pad has none.
fn conducts(p: &Pad) -> bool {
    let round = |shape: &PadShape| matches!(shape, PadShape::Circle | PadShape::Oval);
    let bare = p.kind == PadKind::Mechanical && {
        let copper = p.stack.on(Layer::F_CU);
        let hole = p.drill.map_or(Pt::default(), |d| if d.slot { d.size } else { Pt { y: d.size.x, ..d.size } });
        round(&copper.shape)
            && copper.offset == Pt::default()
            && copper.size.x <= hole.x
            && (copper.size.y <= hole.y || matches!(copper.shape, PadShape::Circle))
    };
    !bare && p.layers.iter().any(Layer::is_copper)
}

/// The box within which KiCad looks for neighbours. It decides what touches on mask layers, where
/// items are larger, and for arcs, whose distance is not always right.
fn bounds(outlines: &Outlines, machining: &Machining, c: &Conductor) -> Rect {
    let shapes = (c.layers & LayerSet::ALL_COPPER).iter().map(|l| outlines.shape_with(c.item, l, true));
    let copper = shapes.fold(Rect::EMPTY, |all, s| all.union(s.bounds()));
    let around = |p: Pt, width: Nm| Rect { min: p, max: p }.grown((width + 1) / 2);
    let open = |r: Rect| Rect { max: r.max + Pt { x: 1, y: 1 }, ..r };
    match c.item {
        Item::Track(t) if t.arc().is_some() => open(copper.grown((t.width + 1) / 2)),
        Item::Track(t) => open(Rect::of([t.start, t.end]).grown((t.width + 1) / 2)),
        Item::Via(v) => open(copper.union(around(v.position, machining.widest(v.node, v.drill)))),
        Item::Pad(_, p) => {
            let hole = hole(c.item).map_or(Rect::EMPTY, |(s, w)| Shape::track(s.a, s.b, w).bounds());
            let round = p.drill.filter(|d| !d.slot);
            let widest = round.map_or(Rect::EMPTY, |d| around(p.position, machining.widest(p.node, d.size.x)));
            copper.union(hole).union(widest)
        }
        _ => copper,
    }
}

/// Joins the pads that footprints say are connected inside the part.
fn jumpers(items: &[Conductor], board: &Board, links: &mut [Vec<u32>]) {
    let doc = &board.doc;
    let mut pads: HashMap<NodeId, Vec<(u32, &str)>> = HashMap::new();
    for (i, c) in items.iter().enumerate() {
        if let Item::Pad(f, p) = c.item {
            pads.entry(f.node).or_default().push((i as u32, &p.number));
        }
    }
    let mut join = |group: &[u32]| {
        for &a in group {
            links[a as usize].extend(group.iter().filter(|&&b| b != a));
        }
    };
    for f in &board.footprints {
        let Some(pads) = pads.get(&f.node) else { continue };
        let numbered = |names: &[String]| -> Vec<u32> {
            pads.iter().filter(|p| names.iter().any(|n| n == p.1)).map(|p| p.0).collect()
        };
        let same = doc.find(f.node, "duplicate_pad_numbers_are_jumpers").and_then(|n| doc.arg(n, 0));
        if same.is_some_and(|a| doc.raw(a) == "yes") {
            let mut names: Vec<String> = pads.iter().map(|p| p.1.to_owned()).collect();
            names.sort_unstable();
            names.dedup();
            names.into_iter().for_each(|n| join(&numbered(&[n])));
        }
        if let Some(groups) = doc.find(f.node, "jumper_pad_groups") {
            for group in doc.args(groups) {
                let names = doc.children(group).map(|n| doc.text(n).into_owned());
                join(&numbered(&names.filter(|n| !n.is_empty()).collect::<Vec<_>>()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(items: &str) -> Board {
        let layers = r#"(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (2 "B.Cu" signal))"#;
        Board::parse(format!("(kicad_pcb (version 20260206) {layers} {items})")).unwrap()
    }

    /// A round pad on the front.
    fn pad(number: &str, x: f64, net: &str) -> String {
        let shape = r#"(size 1 1) (layers "F.Cu")"#;
        format!(r#"(pad "{number}" smd circle (at {x} 0) {shape} (net "{net}"))"#)
    }

    fn part(x: f64, content: &str) -> String {
        format!(r#"(footprint "x" (layer "F.Cu") (at {x} 0) {content})"#)
    }

    fn track(from: f64, to: f64, layer: &str, net: &str) -> String {
        let ends = format!("(start {from} 0) (end {to} 0)");
        format!(r#"(segment {ends} (width 0.2) (layer "{layer}") (net "{net}"))"#)
    }

    fn via(x: f64, net: &str) -> String {
        format!(r#"(via (at {x} 0) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net "{net}"))"#)
    }

    /// A zone on the back that is poured from 10 to 20 mm.
    fn zone(net: &str) -> String {
        let square = "(pts (xy 10 -5) (xy 20 -5) (xy 20 5) (xy 10 5))";
        let fill = format!(r#"(fill yes) (polygon {square}) (filled_polygon (layer "B.Cu") {square})"#);
        format!(r#"(zone (net "{net}") (layer "B.Cu") {fill})"#)
    }

    fn net(board: &Board, id: NetId) -> &str {
        &board.nets[id.0 as usize]
    }

    #[test]
    fn copper_takes_the_net_of_its_pad() {
        let items = [
            part(0.0, &pad("1", 0.0, "A")),
            track(0.0, 4.0, "F.Cu", "B"),
            via(4.0, "B"),
            track(4.0, 8.0, "B.Cu", ""),
            // Crosses below without touching.
            track(1.0, 3.0, "B.Cu", "C"),
        ];
        let mut b = board(&items.concat());
        settle_nets(&mut b);
        let nets: Vec<&str> = b.tracks.iter().map(|t| net(&b, t.net)).collect();
        assert_eq!(nets, ["A", "A", "C"]);
        assert_eq!(net(&b, b.vias[0].net), "A");
    }

    #[test]
    fn copper_between_pads_that_disagree_stays() {
        let items = [
            part(0.0, &pad("1", 0.0, "A")),
            part(4.0, &pad("1", 0.0, "B")),
            track(0.0, 4.0, "F.Cu", "C"),
        ];
        let mut b = board(&items.concat());
        settle_nets(&mut b);
        assert_eq!(net(&b, b.tracks[0].net), "C");
    }

    #[test]
    fn lonely_vias_take_the_net_of_a_zone() {
        // The first is in the zone alone, the second on a track, the third outside.
        let items = [via(12.0, ""), via(16.0, "B"), track(16.0, 17.0, "F.Cu", "B"), via(4.0, "B"), zone("GND")];
        let mut b = board(&items.concat());
        settle_nets(&mut b);
        let nets: Vec<&str> = b.vias.iter().map(|v| net(&b, v.net)).collect();
        assert_eq!(nets, ["GND", "B", "B"]);
    }

    #[test]
    fn zones_touch_what_has_their_net() {
        let items = [
            part(12.0, r#"(pad "1" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net "GND"))"#),
            part(14.0, r#"(pad "1" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net "A"))"#),
            part(16.0, &pad("1", 0.0, "GND")),
            zone("GND"),
        ];
        let b = board(&items.concat());
        let outlines = Outlines::without_rules(&b, 5000);
        let contacts = Contacts::new(&outlines);
        let pieces = pieces(&b);
        assert_eq!(pieces.len(), 1);
        assert_eq!(contacts.touched_by(&pieces[0], &Joins::of(&b)), [0]);
    }

    #[test]
    fn parts_can_join_their_own_pads() {
        let pads = [pad("1", 0.0, "A"), pad("1", 3.0, "A"), pad("2", 6.0, "A"), pad("3", 9.0, "A")].concat();
        let links = |extra: &str| {
            let b = board(&part(0.0, &format!("{extra} {pads}")));
            Contacts::new(&Outlines::without_rules(&b, 5000)).links
        };
        assert!(links("").iter().all(Vec::is_empty));
        assert_eq!(links("(duplicate_pad_numbers_are_jumpers yes)"), [vec![1], vec![0], vec![], vec![]]);
        assert_eq!(links(r#"(jumper_pad_groups ("2" "3"))"#), [vec![], vec![], vec![3], vec![2]]);
    }

    /// The missing connections, with the net and the ends in micrometres.
    fn gaps(b: &Board) -> Vec<(String, [(i32, i32); 2])> {
        let outlines = Outlines::without_rules(b, 5000);
        let at = |e: GapEnd| (e.at.x / 1000, e.at.y / 1000);
        let new = |g: Gap| (net(b, g.net).to_owned(), g.ends.map(at));
        Network::new(&outlines).gaps().into_iter().map(new).collect()
    }

    #[test]
    fn the_shortest_lines_join_what_is_apart() {
        // Three pads, a track from the second towards the third, and one pad of another net.
        let items = [
            part(0.0, &pad("1", 0.0, "A")),
            part(5.0, &pad("1", 0.0, "A")),
            part(20.0, &pad("1", 0.0, "A")),
            part(30.0, &pad("1", 0.0, "B")),
            track(5.0, 12.0, "F.Cu", "A"),
        ];
        let b = board(&items.concat());
        let a = |x: i32, y: i32| ("A".to_owned(), [(x * 1000, 0), (y * 1000, 0)]);
        assert_eq!(gaps(&b), [a(0, 5), a(12, 20)]);
        let joined = board(&[items.concat(), track(12.0, 20.0, "F.Cu", ""), track(0.0, 5.0, "F.Cu", "A")].concat());
        // A track without a net joins nothing.
        assert_eq!(gaps(&joined), [a(12, 20)]);
    }

    #[test]
    fn things_above_each_other_can_be_apart() {
        let back = r#"(pad "1" smd circle (at 0 0) (size 1 1) (layers "B.Cu") (net "A"))"#;
        let apart = [part(0.0, &pad("1", 0.0, "A")), part(0.0, back)].concat();
        assert_eq!(gaps(&board(&apart)), [("A".to_owned(), [(0, 0), (0, 0)])]);
        assert_eq!(gaps(&board(&(apart + &via(0.0, "A")))), []);
    }

    #[test]
    fn lines_end_at_the_nearest_corner_of_a_zone() {
        // The via is inside the zone, but nothing else reaches its middle.
        let b = board(&[part(0.0, &pad("1", 0.0, "GND")), via(19.0, "GND"), zone("GND")].concat());
        let outlines = Outlines::without_rules(&b, 5000);
        let network = Network::new(&outlines);
        assert_eq!(network.clusters(), [vec![Part::Piece(0), Part::Item(0)], vec![Part::Item(1)]]);
        // The front pad has no layer in common with the zone, so its line goes to the via.
        assert_eq!(gaps(&b), [("GND".to_owned(), [(0, 0), (19000, 0)])]);
        let through = r#"(pad "1" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net "GND"))"#;
        let b = board(&[part(0.0, through), via(19.0, "GND"), zone("GND")].concat());
        assert_eq!(gaps(&b), [("GND".to_owned(), [(0, 0), (10000, -5000)])]);
    }

    #[test]
    fn unconnected_copper_is_only_a_hole() {
        let hole = |x: f64, y: f64, more: &str| {
            let size = "(size 2 2) (drill 0.4)";
            format!(r#"(via (at {x} {y}) {size} (layers "F.Cu" "B.Cu") {more} (net "A"))"#)
        };
        let lean = "(remove_unused_layers yes) (keep_end_layers no)";
        let across = r#"(segment (start 0.8 -3) (end 0.8 3) (width 0.2) (layer "In1.Cu") (net "A"))"#;
        let b = board(&[hole(0.0, 0.0, ""), hole(0.0, 5.0, lean), across.to_owned()].concat());
        let b2 = board(&[hole(0.0, 0.0, lean), across.to_owned()].concat());
        let inner = Layer::inner(1).unwrap();
        let connected = |b: &Board| {
            let outlines = Outlines::without_rules(b, 5000);
            Contacts::new(&outlines).is_connected_on(0, inner)
        };
        assert!(connected(&b));
        assert!(!connected(&b2));
    }
}
