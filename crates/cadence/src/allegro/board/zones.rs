//! Copper areas, and areas that forbid something.

use super::draw::{self, ERROR};
use super::layers::class;
use super::{Converter, code};
use crate::allegro::blocks::{Area, Block, Key};
use ecad_geom::{Chain, Geometry, Nm};
use ecad_import::board::*;
use ecad_import::{Level, NO_COPPER, outline};
use ecad_poly::PolySet;
use std::collections::HashMap;

pub const ROUTE_KEEPIN: &str = "Route keepin";

/// How much smaller areas without copper are made, so that they do not touch it.
const ROOM: Nm = 10_000;

/// Nothing thinner than this is poured, if an area is poured again.
const THINNEST: Nm = 100_000;

impl Converter<'_> {
    /// The net of a copper area and the keys of the copper that was poured for it.
    fn poured(&self, a: &Area) -> (Net, Vec<Key>) {
        let mut key = a.table;
        // It can be a member of groups, too.
        for _ in 0..8 {
            match self.file.get(key) {
                Some(Block::Member(m)) => key = m.of,
                _ => break,
            }
        }
        let Some(Block::Table(t)) = self.file.get(key) else { return (0, Vec::new()) };
        let (mut net, mut shapes) = (0, Vec::new());
        let list = match self.file.get(t.list) {
            Some(Block::List(_, all)) => &all[..],
            _ => &[],
        };
        for key in list {
            match self.file.get(*key) {
                Some(Block::Net(_)) => net = self.nets.get(key).copied().unwrap_or(0),
                Some(Block::Area(_)) => shapes.push(*key),
                _ => {}
            }
        }
        (net, shapes)
    }

    /// Which boundary each poured shape belongs to, if the shape says so itself.
    pub fn owners(&self) -> HashMap<Key, Key> {
        let tables: HashMap<Key, Key> = self
            .file
            .all()
            .filter_map(|(key, b)| match b {
                Block::Area(a) if a.on.class == class::BOUNDARY => Some((self.table(a)?, key)),
                _ => None,
            })
            .collect();
        let shapes = self.file.all().filter_map(|(key, b)| match b {
            Block::Area(a) if a.on.class == class::COPPER => Some((key, a)),
            _ => None,
        });
        shapes
            .filter_map(|(key, a)| match self.file.get(a.table) {
                Some(Block::Member(m)) => Some((key, *tables.get(&m.group)?)),
                _ => None,
            })
            .collect()
    }

    fn table(&self, a: &Area) -> Option<Key> {
        let mut key = a.table;
        for _ in 0..8 {
            match self.file.get(key)? {
                Block::Member(m) => key = m.of,
                Block::Table(_) => return Some(key),
                _ => return None,
            }
        }
        None
    }

    /// An area in which copper is poured.
    pub fn copper_area(&mut self, key: Key, b: &Block) {
        let Block::Area(a) = b else { return };
        let Some(layer) = self.layers.copper(a.on.sub.into()) else { return };
        let outline = draw::outlines(self.file, key, a);
        if outline.is_empty() {
            let text = "Copper areas without an outline";
            self.report.item(Level::Lost, text, layer.name());
            return;
        }
        let (mut net, mut shapes) = self.poured(a);
        shapes.extend(self.owned.remove(&key).into_iter().flatten());
        shapes.sort_unstable();
        shapes.dedup();
        let is_copper = |k: &Key| {
            let on = self.file.get(*k).and_then(Block::on);
            on.is_some_and(|on| on.class == class::COPPER)
        };
        if !shapes.is_empty() && !shapes.iter().any(is_copper) {
            let text = "Areas without a net that made no copper";
            self.report.item(Level::Info, text, layer.name());
            return;
        }
        let nets: Vec<Net> = shapes.iter().filter_map(|k| self.items.get(k)).copied().collect();
        if let Some(first) = nets.first().filter(|n| net == 0 && nets.iter().all(|m| m == *n)) {
            net = *first;
        }
        let mut copper = PolySet::new();
        for key in shapes {
            self.drawn.insert(key);
            if let Some(Block::Area(own)) = self.file.get(key) {
                copper.append(self.copper_of(key, own));
            }
        }
        copper.fracture();
        self.board.zones.push(Zone {
            net,
            clearance: 0,
            min_thickness: THINNEST,
            islands: Islands::Remove,
            empty: copper.is_empty(),
            fills: copper.polygons.into_iter().map(|p| (layer, p.outline)).collect(),
            ..Zone::new(outline, LayerSet::of(&[layer]))
        });
    }

    /// The copper of a shape, with the line around it.
    fn copper_of(&self, key: Key, a: &Area) -> PolySet {
        let mut all = draw::solid(&draw::outlines(self.file, key, a));
        let pen = draw::strokes(self.file, a.first, key).map(|s| s.width).max().unwrap_or(0);
        if pen > 0 {
            all.inflate(pen / 2, ecad_poly::Corners::RoundAll, ERROR as Nm);
        }
        all
    }

    /// Copper that was not poured: ends of tracks, areas on planes, and drawings.
    pub fn copper_shape(&mut self, key: Key, b: &Block) {
        let Some(on) = b.on() else { return };
        let Some(layer) = self.layers.copper(on.sub.into()) else { return };
        let net = self.items.get(&key).copied().unwrap_or(0);
        if let Block::Area(a) = b {
            if a.is_teardrop() {
                let outline = draw::outlines(self.file, key, a);
                if !outline.is_empty() {
                    let zone = Zone::teardrop(outline, self.copper_of(key, a), layer, net);
                    self.board.zones.push(zone);
                }
                return;
            }
            if self.layers.is_plane(on.sub.into()) && net != 0 {
                let outline = draw::outlines(self.file, key, a);
                let zone = Zone {
                    net,
                    clearance: 0,
                    min_thickness: THINNEST,
                    ..Zone::new(outline, LayerSet::of(&[layer]))
                };
                self.planes.push((self.board.zones.len(), self.copper_of(key, a)));
                self.board.zones.push(zone);
                return;
            }
        }
        let all = draw::drawings(self.file, key, b, layer);
        self.board.drawings.extend(all.into_iter().map(|d| Drawing { net, ..d }));
    }

    /// Planes that keep away from all others are as they will be made. The others are only what is
    /// there before holes are cut into them, so they are poured.
    pub fn planes(&mut self) {
        let mut others: HashMap<Layer, Vec<(Net, PolySet)>> = HashMap::new();
        let b = &self.board;
        let mut add = |layer: Layer, net: Net, at: PolySet| {
            others.entry(layer).or_default().push((net, at));
        };
        let layers: Vec<Layer> =
            self.planes.iter().flat_map(|(z, _)| b.zones[*z].layers.iter()).collect();
        if layers.is_empty() {
            return;
        }
        let spot = |at, size| outline::filled(&Geometry::Circle { center: at, radius: size / 2 });
        for v in &b.vias {
            let through = LayerSet::copper_span(v.top, v.bottom);
            layers
                .iter()
                .filter(|l| through.contains(**l))
                .for_each(|l| add(*l, v.net, spot(v.position, v.hole)));
        }
        for f in &b.footprints {
            for p in &f.pads {
                if let Some(h) = p.hole {
                    let at = f.global(p.position);
                    layers.iter().for_each(|l| add(*l, p.net, spot(at, h.size.x.min(h.size.y))));
                }
            }
        }
        for (z, copper) in std::mem::take(&mut self.planes) {
            let zone = &mut self.board.zones[z];
            let Some(layer) = zone.layers.iter().next() else { continue };
            let bounds = copper.bounds();
            let near = |p: &PolySet| {
                let q = p.bounds();
                q.min.x <= bounds.max.x
                    && q.max.x >= bounds.min.x
                    && q.min.y <= bounds.max.y
                    && q.max.y >= bounds.min.y
            };
            let own = others.get(&layer).into_iter().flatten();
            let hit = own
                .filter(|(net, at)| *net != zone.net && near(at))
                .any(|(_, at)| at.polygons.iter().any(|p| copper.contains(p.outline[0])));
            if !hit {
                let mut copper = copper;
                copper.fracture();
                zone.fills = copper.polygons.into_iter().map(|p| (layer, p.outline)).collect();
            }
        }
    }

    /// Lines and areas without copper on planes.
    pub fn anti_copper(&mut self, key: Key, b: &Block) {
        let Some(on) = b.on() else { return };
        let Some(layer) = self.layers.copper(on.sub.into()) else { return };
        let area = match b {
            Block::Area(a) => draw::solid(&draw::outlines(self.file, key, a)),
            Block::Rect(r) => PolySet::from(draw::rect(self.file, r).to_vec()),
            Block::Track(_) | Block::Graphic(_) => {
                let mut all = PolySet::new();
                for d in draw::drawings(self.file, key, b, layer) {
                    all.append(outline::stroke(&d.geometry, d.width));
                }
                all
            }
            _ => return,
        };
        self.voids.entry(layer).or_default().append(area);
    }

    pub fn void_areas(&mut self) {
        for (layer, mut all) in std::mem::take(&mut self.voids) {
            // Areas that were poured later can lie across them, so only what is free counts.
            all.simplify();
            let mut copper = PolySet::new();
            let fills = self.board.zones.iter().flat_map(|z| &z.fills);
            fills.filter(|f| f.0 == layer).for_each(|f| copper.push(f.1.clone()));
            all.subtract(&copper);
            all.inflate(-ROOM, ecad_poly::Corners::ChamferAcute, ERROR as Nm);
            for p in &all.polygons {
                self.board.zones.push(Zone {
                    name: "Plane void".to_owned(),
                    keepout: Some(NO_COPPER),
                    ..Zone::new(outline::chains(p), LayerSet::of(&[layer]))
                });
            }
        }
    }

    /// Areas that forbid something, or in which other rules hold.
    pub fn keepout(&mut self, key: Key, b: &Block) -> Vec<Zone> {
        let Some((on, outline)) = draw::shape(self.file, key, b) else { return Vec::new() };
        let none = Keepout { copper: false, ..NO_COPPER };
        let fields = match b {
            Block::Area(a) => a.fields,
            Block::Rect(r) => r.fields,
            _ => 0,
        };
        let allows = |code: u16| self.file.fields(fields, key).any(|f| f.code == code);
        let (name, keepout) = match on.class {
            class::ROUTE_KEEPOUT => {
                let (tracks, vias) = (!allows(code::TRACKS_ALLOWED), !allows(code::VIAS_ALLOWED));
                ("", Keepout { tracks, vias, copper: true, ..none })
            }
            class::VIA_KEEPOUT => ("", Keepout { vias: true, ..none }),
            class::PACKAGE_KEEPOUT => ("", Keepout { footprints: true, ..none }),
            class::ROUTE_KEEPIN => (ROUTE_KEEPIN, none),
            class::PACKAGE_KEEPIN => ("Package keepin", none),
            _ => ("Constraint region", none),
        };
        let layers = self.layers.copper_of(on.sub);
        if layers.is_empty() {
            return Vec::new();
        }
        let name = self.region_name(key).unwrap_or_else(|| name.to_owned());
        vec![Zone { name, keepout: Some(keepout), ..Zone::new(outline, layers) }]
    }

    /// Zones with the same outline and net on several layers become one.
    pub fn merge_zones(&mut self) {
        let mut all: Vec<Zone> = Vec::new();
        let mut known: HashMap<Vec<Vec<ecad_geom::Pt>>, Vec<usize>> = HashMap::new();
        for z in std::mem::take(&mut self.board.zones) {
            if z.teardrop {
                all.push(z);
                continue;
            }
            let shape = z.outline.iter().map(|c: &Chain| c.points().to_vec()).collect();
            let same = known.entry(shape).or_default();
            let fits = |at: &&usize| {
                let o = &all[**at];
                let share = o.layers.iter().any(|l| z.layers.contains(l));
                (o.net, &o.name, o.keepout, o.empty) == (z.net, &z.name, z.keepout, z.empty)
                    && !share
                    && o.fills.is_empty() == z.fills.is_empty()
            };
            match same.iter().find(fits).copied() {
                Some(at) => {
                    all[at].layers = all[at].layers | z.layers;
                    all[at].fills.extend(z.fills);
                }
                None => {
                    same.push(all.len());
                    all.push(z);
                }
            }
        }
        self.board.zones = all;
    }

    /// Of areas that overlap, those whose copper is there come before those that made room.
    pub fn rank_zones(&mut self) {
        let zones = &self.board.zones;
        let is_copper =
            |z: &&(usize, &Zone)| z.1.keepout.is_none() && !z.1.teardrop && z.1.net != 0;
        let own: Vec<(usize, &Zone)> = zones.iter().enumerate().collect();
        let own: Vec<(usize, &Zone)> = own.iter().filter(is_copper).copied().collect();
        let areas: Vec<PolySet> = own.iter().map(|(_, z)| draw::solid(&z.outline)).collect();
        // For each zone, those that have to come before it.
        let mut before: Vec<Vec<usize>> = vec![Vec::new(); own.len()];
        for i in 0..own.len() {
            for j in i + 1..own.len() {
                let (a, b) = (own[i].1, own[j].1);
                let common = a.layers.iter().find(|l| b.layers.contains(*l));
                let Some(layer) = common.filter(|_| a.net != b.net) else { continue };
                let (p, q) = (areas[i].bounds(), areas[j].bounds());
                if p.max.x <= q.min.x
                    || q.max.x <= p.min.x
                    || p.max.y <= q.min.y
                    || q.max.y <= p.min.y
                {
                    continue;
                }
                let mut both = areas[i].clone();
                both.intersect(&areas[j]);
                if both.area() < 1e8 {
                    continue;
                }
                let share = |z: &Zone| {
                    let mut copper = PolySet::new();
                    z.fills.iter().filter(|f| f.0 == layer).for_each(|f| copper.push(f.1.clone()));
                    copper.intersect(&both);
                    copper.area()
                };
                // The one with more than half of it wins. Ask the simpler one first.
                let points = |z: &Zone| z.fills.iter().map(|f| f.1.len()).sum::<usize>();
                let is_simpler = points(a) < points(b);
                let own = share(if is_simpler { a } else { b });
                let first = if own > both.area() / 2.0 {
                    is_simpler
                } else {
                    let other = share(if is_simpler { b } else { a });
                    let (x, y) = if is_simpler { (own, other) } else { (other, own) };
                    if x == y { areas[i].area() < areas[j].area() } else { x > y }
                };
                if first { before[j].push(i) } else { before[i].push(j) }
            }
        }
        let mut rank = vec![0_u32; own.len()];
        // Each one is stronger than all that come after it.
        for _ in 0..own.len() {
            let mut changed = false;
            for i in 0..own.len() {
                for j in &before[i] {
                    if rank[*j] <= rank[i] && rank[i] < own.len() as u32 {
                        rank[*j] = rank[i] + 1;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let numbers: Vec<usize> = own.iter().map(|o| o.0).collect();
        for (at, rank) in numbers.into_iter().zip(rank) {
            self.board.zones[at].priority = rank;
        }
    }
}
