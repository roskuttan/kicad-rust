//! Makes one of our boards out of a design.

mod dims;
mod draw;
mod layers;
mod pads;
mod parts;
mod rules;
mod stackup;
#[cfg(test)]
mod tests;
mod zones;

use crate::design::{self, Design, ItemKind, LAST, LayerKind, Owner, PieceKind, Point, UNROUTED};
use draw::{length, place};
use ecad_geom::{Arc, Geometry, Nm, Pt};
use ecad_import::board::{Board, Drawing, Layer, LayerDef, LayerSet, Net, Track, Via};
use ecad_import::{Counts, Level, Models, Report, Rules};
use layers::{Layers, What};
use pads::Openings;
use std::collections::{HashMap, HashSet};

pub struct Converted {
    pub board: Board,
    pub rules: Rules,
    pub models: Models,
    pub report: Report,
}

struct Converter<'a> {
    design: &'a Design,
    layers: Layers,
    board: Board,
    models: Models,
    report: Report,
    /// Our nets by their names there.
    nets: HashMap<&'a str, Net>,
    /// The nets of pins, by the names of the part and the pin.
    pins: HashMap<(&'a str, &'a str), Net>,
    values: HashMap<&'a Owner, Vec<(&'a str, &'a str)>>,
    /// The solder mask and the paste of the side that a part is on, and of the other one.
    masks: [Openings; 2],
    pastes: [Openings; 2],
    /// Some pads have openings of different sizes on the two sides.
    uneven: bool,
    /// How wide the pads at a place are, and on which layers.
    pads_at: HashMap<Pt, Vec<(LayerSet, Nm)>>,
    /// Our groups by the names of theirs.
    groups: HashMap<String, usize>,
}

pub fn convert(design: &Design) -> Converted {
    let mut c = Converter::new(design);
    c.parts();
    c.routes();
    c.tests();
    c.items();
    c.texts();
    c.pours();
    c.planes();
    c.board.merge_zones();
    c.rank();
    if c.uneven {
        let text = "Openings in the solder mask that differ between front and back. KiCad has one distance for both sides, so the smaller one is used";
        c.report.add(Level::Changed, text);
    }
    for (what, n) in &design.skipped {
        let text = "Things in the file that are not known, so they are missing";
        c.report.item(Level::Lost, text, format!("{n} {what}"));
    }
    let defs = c.layers.defs(design, &mut c.report);
    c.board.layers = defs;
    let rules = c.rules();
    Converted { board: c.board, rules, models: c.models, report: c.report }
}

impl<'a> Converter<'a> {
    fn new(design: &'a Design) -> Converter<'a> {
        let mut report = Report::default();
        let layers = Layers::read(design, &mut report);
        let openings = |kind: LayerKind, on: [Layer; 2]| {
            [(1, on[0]), (design.copper, on[1])].map(|(copper, layer)| {
                let own = design.layers.keys().copied().chain(21..=30).filter(|n| {
                    *n > design.copper && layers.get(*n) == layer
                });
                Openings::read(layers.films.get(&layer), copper, kind, own.collect())
            })
        };
        let masks = openings(LayerKind::Mask, [Layer::F_MASK, Layer::B_MASK]);
        let pastes = openings(LayerKind::Paste, [Layer::F_PASTE, Layer::B_PASTE]);
        let copper = layers.copper_layers().into_iter();
        let copper = copper.map(|layer| LayerDef { layer, name: None, kind: ecad_import::board::LayerKind::Signal });
        let mut board = Board {
            layers: copper.collect(),
            nets: vec![String::new()],
            // Places are whole units of the file, which are smaller than ours.
            precision: 2_000,
            thickness: 1_600_000,
            mask_margin: masks[0].growth.min(masks[1].growth).max(0),
            tented: (!masks[0].vias, !masks[1].vias),
            origin: Some(Pt::default()),
            ..Board::default()
        };
        let mut nets = HashMap::new();
        let mut pins = HashMap::new();
        for n in &design.nets {
            let net = board.nets.len();
            board.nets.push(net_name(&n.name));
            nets.insert(n.name.as_str(), net);
            pins.extend(n.pins.iter().map(|(part, pin)| ((part.as_str(), pin.as_str()), net)));
        }
        let mut values: HashMap<&Owner, Vec<(&str, &str)>> = HashMap::new();
        for (owner, name, value) in &design.values {
            values.entry(owner).or_default().push((name, value));
        }
        let mut c = Converter {
            design,
            layers,
            board,
            models: Models::default(),
            report,
            nets,
            pins,
            values,
            masks,
            pastes,
            uneven: false,
            pads_at: HashMap::new(),
            groups: HashMap::new(),
        };
        c.stackup();
        c
    }

    /// The number of a net that something says it has.
    fn net(&self, name: Option<&String>) -> Net {
        name.and_then(|n| self.nets.get(n.as_str())).copied().unwrap_or(0)
    }

    /// Where a drawing goes: the layer that it is made on, or one of its own if no film has it.
    fn layer(&mut self, n: i32, what: What) -> Layer {
        self.layers.made(n, what).unwrap_or_else(|| self.layers.hidden())
    }

    /// Puts what is new since then into the group with this name.
    fn join(&mut self, name: &str, since: &Counts) {
        if self.board.counts() == *since {
            return;
        }
        let group = match self.groups.get(name) {
            Some(known) => *known,
            None => {
                let new = self.board.new_group(name);
                self.groups.insert(name.to_owned(), new);
                new
            }
        };
        self.board.group_since(group, since);
    }

    fn routes(&mut self) {
        let design = self.design;
        let vias: HashMap<&str, &design::ViaType> =
            design.vias.iter().map(|v| (v.name.as_str(), v)).collect();
        // Ways from pin to pin share their trunks, which are there once for each of them.
        let mut known: HashSet<(Pt, Pt, Option<Pt>, Layer)> = HashSet::new();
        let mut placed: HashSet<(Pt, &str)> = HashSet::new();
        for n in &design.nets {
            let net = self.nets[n.name.as_str()];
            for route in &n.routes {
                for (i, p) in route.iter().enumerate() {
                    if p.center.is_some() {
                        continue;
                    }
                    let since = self.board.counts();
                    if let Some(name) = &p.via
                        && placed.insert((place(p.at), name))
                    {
                        self.route_via(vias.get(name.as_str()).copied(), name, p, net);
                    }
                    let (center, next) = match route.get(i + 1..) {
                        Some([c, next, ..]) if c.center.is_some() => (Some(c), Some(next)),
                        Some([next, ..]) => (None, Some(next)),
                        _ => (None, None),
                    };
                    if let Some(next) = next {
                        self.way(p, center, next, net, &mut known);
                    }
                    if let Some(name) = &p.reuse {
                        self.join(name, &since);
                    }
                    if let Some(name) = &p.jumper {
                        let text = "Wire bridges, of which only the vias at their ends are there";
                        self.report.item(Level::Lost, text, name.as_str());
                    }
                }
            }
        }
    }

    fn route_via(&mut self, kind: Option<&design::ViaType>, name: &str, p: &Point, net: Net) {
        let Some(kind) = kind else {
            let text = "Vias of a kind that the file does not describe";
            self.report.item(Level::Lost, text, name);
            return;
        };
        match self.via(kind, place(p.at), net) {
            Some(v) => self.board.vias.push(Via { locked: p.fixed, ..v }),
            None => self.lone_pad(&kind.stack, place(p.at), net),
        }
    }

    /// Copper of a padstack without a hole, such as a test point.
    fn lone_pad(&mut self, stack: &design::Stack, at: Pt, net: Net) {
        for pad in self.pad(stack, "1", at, net, "") {
            let count = self.board.footprints.len();
            self.board.footprints.push(ecad_import::lone(pad, count));
        }
        self.report.add(Level::Changed, "Vias without a hole are pads now");
    }

    /// The way from one point of a route to the next.
    fn way(
        &mut self,
        from: &Point,
        center: Option<&Point>,
        to: &Point,
        net: Net,
        known: &mut HashSet<(Pt, Pt, Option<Pt>, Layer)>,
    ) {
        let (start, end) = (place(from.at), place(to.at));
        if matches!(from.layer, UNROUTED | LAST) || start == end {
            return;
        }
        let mid = center.and_then(|c| {
            let (a, b) = (from.at - c.at, to.at - c.at);
            let turn = a.cross(b).atan2(a.dot(b)).to_degrees();
            let sweep = if c.center == Some(true) {
                turn.rem_euclid(360.0)
            } else {
                -(-turn).rem_euclid(360.0)
            };
            let mid = place(draw::arc_middle(from.at, design::Arc { center: c.at, sweep }));
            (mid != start && mid != end).then_some(mid)
        });
        let width = length(from.width);
        let Some(layer) = self.layers.copper(from.layer) else {
            let g = match mid {
                Some(mid) => Geometry::Arc(Arc { start, mid, end }),
                None => Geometry::Line(start, end),
            };
            let layer = self.layer(from.layer, What::Lines);
            self.board.drawings.push(Drawing::line(g, width.max(1_000), layer));
            let text = "Tracks on layers without copper are drawings now";
            self.report.item(Level::Changed, text, self.board.nets[net].as_str());
            return;
        };
        let ends = if (start.x, start.y) <= (end.x, end.y) { (start, end) } else { (end, start) };
        if !known.insert((ends.0, ends.1, mid, layer)) {
            return;
        }
        if width <= 0 {
            let text = "Tracks without a width";
            self.report.item(Level::Lost, text, self.board.nets[net].as_str());
            return;
        }
        self.board.tracks.push(Track {
            start,
            mid,
            end,
            width,
            layer,
            net,
            locked: from.fixed,
            mask_opening: None,
            group: None,
        });
        if mid.is_none() {
            for (point, other, drop) in [(from, to, from.drops.1), (to, from, to.drops.0)] {
                if let Some(drop) = drop {
                    self.teardrop(point, other, drop, width, layer, net);
                }
            }
        }
    }

    /// Test points. Those on vias of their own have no route that leads to them.
    fn tests(&mut self) {
        let design = self.design;
        for t in &design.tests {
            let (at, net) = (place(t.at), self.net(Some(&t.net)));
            let side = if t.back { "back" } else { "front" };
            let near = |p: Pt| p.distance(at) <= 1_000.0;
            if t.via && !self.board.vias.iter().any(|v| near(v.position)) {
                match design.vias.iter().find(|v| v.name == t.symbol) {
                    Some(kind) => match self.via(kind, at, net) {
                        Some(v) => self.board.vias.push(v),
                        None => self.lone_pad(&kind.stack, at, net),
                    },
                    None => {
                        let text = "Test points of a kind that the file does not describe";
                        self.report.item(Level::Lost, text, t.symbol.as_str());
                        continue;
                    }
                }
            }
            let text = "KiCad does not mark vias and pins as places to test, so these are only known from this list";
            let mm = |v: Nm| ecad_geom::format_mm(v);
            let what = format!("{} at {}, {} from the {side}", t.net, mm(at.x), mm(-at.y));
            self.report.item(Level::Lost, text, what);
        }
    }

    fn texts(&mut self) {
        let design = self.design;
        for t in &design.texts {
            self.board_text(t);
        }
    }

    fn board_text(&mut self, t: &design::Text) {
        let layer = self.layer(t.layer, What::Text);
        self.board.texts.extend(draw::text(t, layer));
    }

    /// Drawings, copper and areas that lie on the board by themselves.
    fn items(&mut self) {
        let design = self.design;
        for item in &design.items {
            let since = self.board.counts();
            if item.kind != ItemKind::Lines || !self.dimension(item) {
                self.item(item);
                item.texts.iter().for_each(|t| self.board_text(t));
            }
            let count = self.board.counts().sum() - since.sum();
            if let Some(name) = &item.reuse {
                self.join(name, &since);
            } else if count > 1 && !matches!(item.kind, ItemKind::Board | ItemKind::Keepout) {
                self.join(&item.name, &since);
            }
        }
    }

    fn item(&mut self, item: &design::Item) {
        let net = self.net(item.net.as_ref());
        if net == 0
            && let Some(name) = item.net.as_ref().filter(|_| item.kind == ItemKind::Copper)
        {
            let text = "Copper with nets that no part has";
            self.report.item(Level::Info, text, name.as_str());
        }
        for (i, p) in item.pieces.iter().enumerate() {
            match (item.kind, p.kind) {
                (ItemKind::Board, _) | (_, PieceKind::BoardHole) => {
                    self.board.drawings.extend(draw::lines(p, Layer::EDGE));
                }
                (_, PieceKind::Keepout) => {
                    let zone = self.keepout(p, &item.name);
                    self.board.zones.extend(zone);
                }
                (ItemKind::CopperHole, _) => {
                    let zone = self.without_copper(p);
                    self.board.zones.extend(zone);
                }
                (_, PieceKind::Copper) => {
                    let layer = self.layer(p.layer, What::Copper);
                    let own = draw::with_holes(p, i, &item.pieces, layer);
                    self.board.drawings.extend(own.into_iter().map(|d| Drawing { net, ..d }));
                }
                // They are part of the area before them.
                (_, PieceKind::CopperHole) => {}
                _ => {
                    let layer = self.layer(p.layer, What::Lines);
                    self.board.drawings.extend(draw::lines(p, layer));
                }
            }
        }
    }
}

/// A wave in front stands for a bar over the whole name.
fn net_name(name: &str) -> String {
    match name.strip_prefix('~') {
        Some(rest) if !rest.is_empty() && !rest.starts_with('{') => format!("~{{{rest}}}"),
        _ => name.to_owned(),
    }
}
