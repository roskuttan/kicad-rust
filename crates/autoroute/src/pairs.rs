//! Differential pairs that are routed as one wide track.
//!
//! For each two places where both nets of a pair have pads next to each other, there is an extra net
//! with a track as wide as both lines and the gap between them. It starts at a gate: a place in front
//! of the pads that both lines can reach. Once all ways are found, [`split`](crate::split) makes two
//! lines of each.

use crate::solid::{Part, Solid, side_to_side};
use crate::task::{Net, Pin, SLACK, Task, ViaSize};
use crate::world::{Piece, World};
use ecad_board::{Board, Layer, NetId, Track};
use ecad_geom::{Nm, Rect, Vec2};
use ecad_intent::Intent;
use ecad_rules::{Checker, Item, Kind, Size};
use ecad_signal::{Lines, Place, Stack};
use std::collections::HashMap;
use std::sync::Arc;

/// What corners need more than the lines and the gap between them.
const CORNER: f64 = 1.0824;
/// Pads further apart than this do not belong together.
const FARTHEST: f64 = 6_000_000.0;
/// See [`Task::join_pairs`].
const MUCH_WIDER: f64 = 1.1;
/// Pairs that are shorter gain nothing.
const SHORTEST: f64 = 2_000_000.0;

/// How long the straight ends in front of gates are, in pitches. They leave room for a corner there.
pub const STRAIGHT: f64 = 0.75;

/// Two nets that carry one signal, the positive one first, and the sizes for each layer.
#[derive(Clone, PartialEq, Debug)]
pub struct Pair {
    pub nets: [u32; 2],
    pub width: Vec<f64>,
    pub gap: Vec<f64>,
    /// How far apart its tracks have to be at least.
    pub clearance: f64,
    /// The same between a track and a pad of the other line.
    pub pad_clearance: f64,
    /// Whether its impedance and equal lengths matter. Other pairs should only lie together.
    pub is_fast: bool,
    /// The width and gap to take on each layer where the lines above find no room.
    pub narrow: Vec<(f64, f64)>,
}

impl Pair {
    /// Takes thinner lines, if there are any.
    pub fn slim(&mut self) -> bool {
        let old = self.clone();
        (self.width, self.gap) = self.narrow.iter().copied().unzip();
        *self != old
    }

    /// From the middle of one line to that of the other.
    pub fn pitch(&self, layer: usize) -> f64 {
        self.width[layer] + self.gap[layer]
    }
}

/// A place where the two lines are side by side, coming from two pads.
#[derive(Clone, Debug)]
pub struct Gate {
    pub layer: usize,
    pub at: Vec2,
    /// Away from the pads.
    pub way: Vec2,
    /// From the middle of one line to that of the other, towards the positive one.
    pub across: Vec2,
    /// From the pads to a bit before this place, see [`STRAIGHT`].
    pub fans: [Vec<Vec2>; 2],
    /// The parts of them that are not on their pads. Another track of the pair may start there.
    pub outside: [Vec<Vec2>; 2],
    pub half: f64,
    /// Half of the width of both lines side by side.
    pub both: f64,
}

impl Gate {
    /// What is needed in front of the place itself: pieces with half of their widths.
    pub fn pieces(&self) -> impl Iterator<Item = (Vec2, Vec2, f64)> {
        let ends = self.fans.each_ref().map(|f| f[f.len() - 1]);
        let start = (ends[0] + ends[1]).scaled(0.5);
        let fans = self.outside.iter().flat_map(|f| f.windows(2)).map(|p| (p[0], p[1], self.half));
        fans.chain([(start, self.at, self.both)])
    }

    /// Whether two gates cannot be used at the same time. `gap` has to be between their lines. Lines
    /// of the same pair may touch where they are the same net.
    fn is_rival(&self, other: &Gate, is_same_pair: bool, gap: f64) -> bool {
        let lines = |g: &Gate| -> Vec<(Option<usize>, Vec2, Vec2, f64)> {
            let fans = g.outside.iter().enumerate().flat_map(|(k, f)| f.windows(2).map(move |p| (Some(k), p[0], p[1])));
            let mut out: Vec<_> = fans.map(|(k, a, b)| (k, a, b, g.half)).collect();
            let ends = g.fans.each_ref().map(|f| f[f.len() - 1]);
            out.push((None, (ends[0] + ends[1]).scaled(0.5), g.at, g.both));
            out
        };
        let others = lines(other);
        self.layer == other.layer && lines(self).iter().any(|a| {
            others.iter().any(|b| {
                let is_same = is_same_pair && a.0.is_some() && a.0 == b.0;
                !is_same && side_to_side(a.1, a.2, b.1, b.2) < a.3 + b.3 + gap - SLACK
            })
        })
    }

    /// How far it is from the pads, and more where that differs between the lines.
    pub fn cost(&self) -> f64 {
        let long = self.fans.each_ref().map(|f| f.windows(2).map(|w| (w[1] - w[0]).length()).sum::<f64>());
        (long[0] + long[1]) / 2.0 + (long[0] - long[1]).abs()
    }

    /// On which side the positive line is, seen from the pads.
    pub fn side(&self) -> bool {
        self.way.cross(self.across) > 0.0
    }
}

/// Two places of a pair that an extra net connects.
#[derive(Clone, Debug)]
pub struct Link {
    pub pair: usize,
    pub net: u32,
}

/// Finds the pairs of a board, and how wide and how far apart their lines should be.
pub fn find(board: &Board, intent: &Intent, checker: &Checker<'_>, layers: &[Layer], stack: Stack, plane_layers: u32) -> Vec<Pair> {
    let lines = Lines::new(stack);
    let mut known: HashMap<(Place, u64, Nm), Option<Nm>> = HashMap::new();
    let mut out = Vec::new();
    for (p, n) in intent.pairs() {
        let class = checker.rules.net_class(p);
        let net = &intent.nets[p.0 as usize];
        let is_fast = net.ohms.is_some() || net.bus.is_fast();
        // What KiCad gives to all classes is not anyone's choice.
        let is_chosen = (class.get(Size::PairWidth), class.get(Size::PairGap)) != (Some(200_000), Some(250_000));
        let mut pair = Pair { nets: [p.0, n.0], width: Vec::new(), gap: Vec::new(), clearance: 0.0, pad_clearance: 0.0, is_fast, narrow: Vec::new() };
        let pads: Vec<Item<'_>> = Item::all(board).filter(|i| matches!(i, Item::Pad(..)) && (i.net() == Some(p) || i.net() == Some(n))).collect();
        for (l, &layer) in layers.iter().enumerate() {
            let track = |net: NetId| Track {
                node: board.doc.root(), start: Default::default(), end: Default::default(), mid: None,
                width: class.get(Size::PairWidth).unwrap_or(200_000), layer, net, locked: false, mask_opening: false, mask_margin: None,
            };
            let (a, b) = (track(p), track(n));
            let width = checker.eval(Kind::TrackWidth, Item::Track(&a), None, Some(layer)).map(|l| l.range);
            let gap = checker.eval(Kind::PairGap, Item::Track(&a), Some(Item::Track(&b)), Some(layer)).map(|l| l.range);
            let clearance = checker.eval(Kind::Clearance, Item::Track(&a), Some(Item::Track(&b)), Some(layer)).map_or(0, |l| l.min());
            let least = width.as_ref().and_then(|w| w.min).unwrap_or(100_000).max(75_000);
            let most = width.as_ref().and_then(|w| w.max).unwrap_or(Nm::MAX);
            let own_gap = class.get(Size::PairGap).unwrap_or(clearance);
            let wish = gap.as_ref().and_then(|g| g.opt).unwrap_or(own_gap);
            let limit = |g: Nm| g.max(gap.as_ref().and_then(|g| g.min).unwrap_or(0)).min(gap.as_ref().and_then(|g| g.max).unwrap_or(Nm::MAX)).max(clearance);
            let gap = limit(wish);
            let ruled = width.as_ref().and_then(|w| w.opt);
            let own = class.get(Size::PairWidth);
            let is_ruled = checker.rules.has_custom(Kind::TrackWidth) && ruled.is_some() && ruled != own;
            let mut best = (ruled.or(own).unwrap_or(200_000), gap);
            if let Some(ohms) = intent.nets[p.0 as usize].ohms.as_ref().map(|o| o.ohms.ohms).filter(|_| !is_ruled) {
                let place = place_of(layers, l, plane_layers, clearance);
                // Lines far wider than the gap between them hardly couple.
                let good = |gap: Nm, known: &mut HashMap<_, _>| {
                    let width = known.entry((place, ohms.to_bits(), gap)).or_insert_with(|| lines.pair_width_for(&place, ohms, gap, least..=1_000_000));
                    width.filter(|&w| w <= 4 * gap.max(200_000)).map(|w| (w, gap))
                };
                if let Some(found) = good(gap, &mut known).or_else(|| good(limit(clearance), &mut known)) {
                    best = found;
                }
            }
            if !is_fast && !is_chosen && !is_ruled {
                best = (class.get(Size::TrackWidth).unwrap_or(best.0).min(best.0), limit(clearance));
            }
            pair.width.push(best.0.clamp(least, most) as f64);
            pair.gap.push(best.1 as f64);
            let usual = own.into_iter().chain(class.get(Size::TrackWidth)).min().unwrap_or(best.0);
            let slim = usual.min(best.0).clamp(least, most);
            pair.narrow.push((slim as f64, limit(own_gap.min(best.1)) as f64));
            pair.clearance = pair.clearance.max(clearance as f64);
            for &item in &pads {
                let other = if item.net() == Some(p) { &b } else { &a };
                let gap = checker.eval(Kind::Clearance, Item::Track(other), Some(item), Some(layer)).map_or(0, |l| l.min());
                pair.pad_clearance = pair.pad_clearance.max(gap as f64);
            }
        }
        if std::env::var("SIZES").is_ok() { eprintln!("{} {:?} {}", board.nets[p.0 as usize], pair, intent.nets[p.0 as usize].ohms.is_some()); }
        out.push(pair);
    }
    out
}

/// The planes around a layer, or its neighbours where there are none.
fn place_of(layers: &[Layer], l: usize, plane_layers: u32, clearance: Nm) -> Place {
    let is_plane = |l: &usize| plane_layers >> l & 1 == 1;
    let mut front = (0..l).rev().find(is_plane);
    let mut back = (l + 1..layers.len()).find(is_plane);
    if front.is_none() && back.is_none() {
        front = l.checked_sub(1);
        back = (l + 1 < layers.len()).then_some(l + 1);
    }
    let beside = (layers.len() == 2).then_some(clearance);
    Place { layer: layers[l], front: front.map(|l| layers[l]), back: back.map(|l| layers[l]), beside }
}

/// A pad of each net, next to each other.
struct Station {
    pins: [u32; 2],
    middle: Vec2,
    gates: Vec<Gate>,
}

impl Station {
    /// How many links can start here.
    fn exits(&self) -> usize {
        let mut ways: Vec<(usize, ecad_geom::Pt)> = self.gates.iter().map(|g| (g.layer, g.way.scaled(100.0).round())).collect();
        ways.sort_unstable();
        ways.dedup();
        ways.len().min(2 * self.layers())
    }

    fn layers(&self) -> usize {
        self.gates.iter().fold(0u32, |l, g| l | 1 << g.layer).count_ones() as usize
    }
}

impl Task {
    /// Adds nets for the pairs, and takes the nets of the pairs themselves out.
    pub fn join_pairs(&mut self) -> Vec<Link> {
        let mut links = Vec::new();
        let mut classes: HashMap<(usize, u64, u64), usize> = HashMap::new();
        let mut plans: Vec<(usize, u32, Vec<Station>)> = Vec::new();
        for (i, pair) in self.pairs.clone().iter().enumerate() {
            let stations = self.stations(pair);
            if stations.len() < 2 {
                if std::env::var("PAIRDBG").is_ok() { eprintln!("FEW {:?} {:?}", pair.nets, pair.nets.map(|n| self.nets[n as usize].pins.iter().map(|&p| self.pins[p as usize].center).collect::<Vec<_>>())); }
                continue;
            }
            let base = self.nets[pair.nets[0] as usize].class;
            // Layers where the lines would have to be much wider than on the outer ones are left out.
            let fat_on = |l: usize| CORNER * pair.pitch(l) + pair.width[l];
            let last = self.layers.len() - 1;
            let limit = MUCH_WIDER * fat_on(0).min(fat_on(last));
            let good: Vec<usize> = (0..=last).filter(|&l| l == 0 || l == last || fat_on(l) <= limit).collect();
            let barred = (0..=last).filter(|l| !good.contains(l)).fold(0, |b, l| b | 1 << l);
            let fat = good.iter().map(|&l| fat_on(l)).fold(0.0, f64::max);
            let pitch = good.iter().map(|&l| pair.pitch(l)).fold(0.0, f64::max);
            let class = *classes.entry((base, fat.to_bits(), pitch.to_bits())).or_insert_with(|| self.add_class(base, fat, pitch));
            let net = self.nets.len() as u32;
            self.nets.push(Net { class, width: fat, neck: fat, narrow: 1.5, barred, of_pair: Some(i), ..Default::default() });
            plans.push((i, net, stations));
        }
        let world = World::new(self);
        for (i, net, stations) in &mut plans {
            for s in stations.iter_mut() {
                s.gates = self.gates(&world, &self.pairs[*i], *net, s.pins);
            }
            if std::env::var("PAIRDBG").is_ok() {
                for s in stations.iter() {
                    eprintln!("STATION {:?} {:?} {:?} gates {:?}", self.pairs[*i].nets, s.middle, s.pins.map(|p| self.pins[p as usize].center), s.gates.iter().map(|g| (g.layer, g.at, g.side())).collect::<Vec<_>>());
                }
            }
            stations.retain(|s| !s.gates.is_empty());
        }
        for (pair, first, stations) in plans {
            // A tree of the shortest links.
            let far = |a: usize, b: usize| (stations[a].middle - stations[b].middle).length();
            let mut left: Vec<usize> = (1..stations.len()).collect();
            let mut done = vec![0];
            let mut tree: Vec<(f64, usize, usize)> = Vec::new();
            while !left.is_empty() && !stations.is_empty() {
                let nearest = |b: usize| done.iter().map(|&a| (far(a, b), a)).min_by(|x, y| x.partial_cmp(y).unwrap()).unwrap();
                let k = (0..left.len()).min_by(|&x, &y| nearest(left[x]).0.total_cmp(&nearest(left[y]).0)).unwrap();
                let (long, a) = nearest(left[k]);
                let b = left.swap_remove(k);
                let is_joined = (0..2).any(|k| self.pins[stations[a].pins[k] as usize].group == self.pins[stations[b].pins[k] as usize].group);
                if long >= SHORTEST && !is_joined {
                    tree.push((long, a, b));
                }
                done.push(b);
            }
            // Each side of the pads has room for one. The longest links matter most.
            tree.sort_by(|a, b| b.0.total_cmp(&a.0).then((a.1, a.2).cmp(&(b.1, b.2))));
            let mut free: Vec<usize> = stations.iter().map(|s| s.exits()).collect();
            tree.retain(|&(_, a, b)| {
                let has_room = free[a] > 0 && free[b] > 0;
                if has_room {
                    free[a] -= 1;
                    free[b] -= 1;
                }
                has_room
            });
            for (i, (_, a, b)) in tree.into_iter().enumerate() {
                let net = if i == 0 { first } else {
                    self.nets.push(Net { pins: Vec::new(), ..self.nets[first as usize].clone() });
                    self.nets.len() as u32 - 1
                };
                let pins = [gate_pin(net, &stations[a]), gate_pin(net, &stations[b])];
                self.nets[net as usize].pins = vec![self.pins.len() as u32, self.pins.len() as u32 + 1];
                self.pins.extend(pins);
                links.push(Link { pair, net });
            }
        }
        for l in &links {
            for n in self.pairs[l.pair].nets {
                self.nets[n as usize].pins.clear();
            }
        }
        links
    }

    fn add_class(&mut self, base: usize, fat: f64, pitch: f64) -> usize {
        let mut class = self.classes[base].clone();
        let gap = self.between[base][base].via;
        // Both vias in a circle, whichever way they lie.
        let both = |v: ViaSize| {
            let apart = via_pitch(v, gap, self.hole_gap, pitch);
            ViaSize { width: v.width + apart, drill: v.drill + apart }
        };
        (class.via, class.small_via) = (both(class.via), class.small_via.map(both));
        (class.width, class.thinnest) = (fat, fat);
        class.name += " pair";
        self.classes.push(class);
        self.between.iter_mut().for_each(|row| row.push(row[base]));
        self.between.push(self.between[base].clone());
        self.gaps.iter_mut().for_each(|row| row.push(row[base]));
        self.classes.len() - 1
    }

    /// The pads of both nets that lie next to each other.
    fn stations(&self, pair: &Pair) -> Vec<Station> {
        let pads = |net: u32| -> Vec<u32> {
            let pins = self.nets[net as usize].pins.iter().copied();
            pins.filter(|&p| self.pins[p as usize].is_pad).collect()
        };
        let [ps, ns] = pair.nets.map(pads);
        let far = |a: u32, b: u32| (self.pins[a as usize].center - self.pins[b as usize].center).length();
        let mut all: Vec<(f64, u32, u32)> = ps.iter().flat_map(|&p| ns.iter().map(move |&n| (p, n))).map(|(p, n)| (far(p, n), p, n)).collect();
        all.retain(|&(d, p, n)| d < FARTHEST && self.pins[p as usize].layers() & self.pins[n as usize].layers() != 0);
        all.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        let mut out: Vec<Station> = Vec::new();
        for (_, p, n) in all {
            if out.iter().all(|s| s.pins[0] != p && s.pins[1] != n) {
                let middle = (self.pins[p as usize].center + self.pins[n as usize].center).scaled(0.5);
                out.push(Station { pins: [p, n], middle, gates: Vec::new() });
            }
        }
        out
    }

    /// Places around two pads where a pair can start.
    fn gates(&self, world: &World<'_>, pair: &Pair, net: u32, pins: [u32; 2]) -> Vec<Gate> {
        let [p, n] = pins.map(|i| &self.pins[i as usize]);
        let apart = p.center - n.center;
        let long = apart.length();
        if long == 0.0 {
            return Vec::new();
        }
        let unit = apart.scaled(1.0 / long);
        let aside = Vec2::new(-unit.y, unit.x);
        let mut out = Vec::new();
        for layer in (0..self.layers.len()).filter(|&l| (p.layers() & n.layers()) >> l & 1 == 1) {
            let look = GateLook { task: self, world, pair, net, pins: [p, n], layer };
            out.extend([aside, aside.scaled(-1.0)].into_iter().filter_map(|way| look.beside(way)));
            for way in [unit, unit.scaled(-1.0)] {
                out.extend([aside, aside.scaled(-1.0)].into_iter().filter_map(|side| look.behind(way, side)));
            }
        }
        out
    }
}

/// A gate by the numbers of its pin and in there.
pub type GateId = (u32, u32);

/// For each gate, the nets and gates that cannot be used at the same time.
pub fn rivals(task: &Task) -> HashMap<GateId, Vec<(u32, GateId)>> {
    let mut all: Vec<(u32, GateId, &Gate, Rect)> = Vec::new();
    for (i, p) in task.pins.iter().enumerate() {
        for (k, g) in p.gates.iter().enumerate() {
            let points = g.outside.iter().flatten().chain([&g.at]).map(|p| p.round());
            all.push((p.net, (i as u32, k as u32), g, Rect::of(points).grown(g.both as Nm)));
        }
    }
    let mut out: HashMap<GateId, Vec<(u32, GateId)>> = HashMap::new();
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            if a.0 == b.0 || a.2.layer != b.2.layer {
                continue;
            }
            let gap = task.between[task.nets[a.0 as usize].class][task.nets[b.0 as usize].class].track;
            let is_same_pair = task.nets[a.0 as usize].of_pair == task.nets[b.0 as usize].of_pair;
            if a.3.grown(gap as Nm).touches(&b.3) && a.2.is_rival(b.2, is_same_pair, gap) {
                out.entry(a.1).or_default().push((b.0, b.1));
                out.entry(b.1).or_default().push((a.0, a.1));
            }
        }
    }
    out
}

/// Looks for gates of two pads on one layer.
struct GateLook<'a> {
    task: &'a Task,
    world: &'a World<'a>,
    pair: &'a Pair,
    net: u32,
    pins: [&'a Pin; 2],
    layer: usize,
}

impl GateLook<'_> {
    const STEP: f64 = 50_000.0;
    /// How far from the edges of the pads a gate may be.
    const FAR: f64 = 4_000_000.0;

    fn farthest(&self) -> f64 {
        let size = |p: &Pin| p.copper.iter().map(|c| c.1.bounds.size()).map(|s| s.0.max(s.1) as f64 / 2.0).fold(0.0, f64::max);
        GateLook::FAR + size(self.pins[0]).max(size(self.pins[1]))
    }

    /// Both lines leave to the same side of the pads and come together there.
    fn beside(&self, way: Vec2) -> Option<Gate> {
        let [p, n] = self.pins;
        let apart = p.center - n.center;
        let long = apart.length();
        let middle = (p.center + n.center).scaled(0.5);
        let pitch = self.pair.pitch(self.layer);
        let across = apart.scaled(pitch / 2.0 / long);
        let slant = (long / 2.0 - pitch / 2.0).abs();
        let end = STRAIGHT * pitch;
        let first = slant + end;
        (0..((self.farthest() - first) / GateLook::STEP).max(0.0) as usize).find_map(|i| {
            let far = first + i as f64 * GateLook::STEP;
            let at = middle + way.scaled(far);
            self.gate(at, way, across, || [(p, 1.0), (n, -1.0)].map(|(pin, side)| {
                vec![pin.center, pin.center + way.scaled(far - slant - end), at + across.scaled(side) - way.scaled(end)]
            }))
        })
    }

    /// One pad is behind the other one, and its line goes past that on a side.
    fn behind(&self, way: Vec2, side: Vec2) -> Option<Gate> {
        /// How far it may have to go aside, and in which steps. Between pads there is often hardly room.
        const ASIDE: f64 = 2_500_000.0;
        const FINE: f64 = 10_000.0;
        let [p, n] = self.pins;
        let is_first = (p.center - n.center).dot(way) > 0.0;
        let (front, back) = if is_first { (p, n) } else { (n, p) };
        let long = (front.center - back.center).length();
        let pitch = self.pair.pitch(self.layer);
        let end = STRAIGHT * pitch;
        let net = self.pair.nets[is_first as usize];
        let past = front.on(self.layer)?.bounds.size();
        let past = (past.0.max(past.1) / 2) as f64;
        let fits = |o: f64, half: f64| {
            let from = back.center + way.scaled(o) + side.scaled(o);
            let to = front.center + way.scaled(past) + side.scaled(o);
            (to - from).dot(way) > 0.0 && [(from, to), (back.center, from)].into_iter().all(|(a, b)| {
                self.world.fits(&Piece { net, layers: 1 << self.layer, a, b, half, drill: 0.0 })
            })
        };
        let offs = || (0..((ASIDE - pitch) / FINE) as usize).map(|i| pitch + i as f64 * FINE);
        let off = self.halves().into_iter().find_map(|half| offs().find(|&o| fits(o, half)))?;
        let across = side.scaled(if is_first { -pitch / 2.0 } else { pitch / 2.0 });
        let slant = off - pitch;
        let first = (slant + end).max(end + past);
        (0..((self.farthest() - first) / GateLook::STEP).max(0.0) as usize).find_map(|i| {
            let far = first + i as f64 * GateLook::STEP;
            let at = front.center + way.scaled(far) + side.scaled(off - pitch / 2.0);
            self.gate(at, way, across, || {
                let of_front = vec![front.center, front.center + way.scaled(far - slant - end), front.center + way.scaled(far - end) + side.scaled(slant)];
                let of_back = vec![back.center, back.center + (way + side).scaled(off), back.center + way.scaled(long + far - end) + side.scaled(off)];
                if is_first { [of_front, of_back] } else { [of_back, of_front] }
            })
        })
    }

    /// The widths that lines may have at the pads, halved, the best first.
    fn halves(&self) -> Vec<f64> {
        let width = self.pair.width[self.layer];
        let thinnest = self.task.classes[self.task.nets[self.pair.nets[0] as usize].class].thinnest;
        let mut out = vec![width / 2.0, width.min(self.pins[0].width).min(self.pins[1].width).max(thinnest) / 2.0, thinnest / 2.0];
        out.dedup();
        out
    }

    /// A gate at a place, if there is room for it.
    fn gate(&self, at: Vec2, way: Vec2, across: Vec2, fans: impl Fn() -> [Vec<Vec2>; 2]) -> Option<Gate> {
        let (layer, pair, world) = (self.layer, self.pair, self.world);
        let (layers, pitch) = (1 << layer, pair.pitch(layer));
        let half = self.task.nets[self.net as usize].width / 2.0;
        if !world.fits(&Piece { net: self.net, layers, a: at, b: at + way.scaled(GateLook::STEP), half, drill: 0.0 }) {
            return None;
        }
        let is_straight = [1.0, -1.0].iter().zip(pair.nets).all(|(&side, net)| {
            let to = at + across.scaled(side);
            world.fits(&Piece { net, layers, a: to - way.scaled(STRAIGHT * pitch), b: to, half: pair.width[layer] / 2.0, drill: 0.0 })
        });
        if !is_straight {
            return None;
        }
        let fans = fans().map(|f| f.iter().map(|p| p.round().vec()).collect::<Vec<_>>());
        let apart = {
            let both = fans[0].windows(2).flat_map(|a| fans[1].windows(2).map(move |b| (a, b)));
            both.map(|(a, b)| side_to_side(a[0], a[1], b[0], b[1])).fold(f64::INFINITY, f64::min)
        };
        let fits = |half: f64| {
            (0..2).all(|k| fans[k].windows(2).filter(|w| w[0] != w[1]).all(|w| {
                world.fits(&Piece { net: pair.nets[k], layers, a: w[0], b: w[1], half, drill: 0.0 })
            }))
        };
        let half = self.halves().into_iter().find(|&h| apart - 2.0 * h >= pair.clearance - 1.0 && fits(h))?;
        let fans = fans.map(crate::route::straightened);
        let outside = [0, 1].map(|k| {
            let pad = self.pins[k].on(layer);
            far_part(&fans[k], |q| pad.is_none_or(|s| s.distance(q, 1.0) > 0.0))
        });
        Some(Gate { layer, at, way, across, fans, outside, half, both: (pitch + pair.width[layer]) / 2.0 })
    }
}

/// A path from where it is far enough from something.
fn far_part(path: &[Vec2], is_far: impl Fn(Vec2) -> bool) -> Vec<Vec2> {
    const STEP: f64 = 10_000.0;
    for (i, w) in path.windows(2).enumerate() {
        let count = ((w[1] - w[0]).length() / STEP).ceil().max(1.0) as usize;
        for k in 0..count {
            let at = w[0] + (w[1] - w[0]).scaled(k as f64 / count as f64);
            if is_far(at) {
                let mut out = vec![at];
                out.extend_from_slice(&path[i + 1..]);
                return out;
            }
        }
    }
    path[path.len() - 1..].to_vec()
}

/// How far apart the middles of the two vias of a pair are.
pub fn via_pitch(via: ViaSize, gap: f64, hole_gap: f64, pitch: f64) -> f64 {
    (via.width + gap).max(via.drill + hole_gap).max(pitch)
}

fn gate_pin(net: u32, s: &Station) -> Pin {
    /// Of the dots that stand for gates.
    const DOT: f64 = 1_000.0;
    let mut layers: Vec<usize> = s.gates.iter().map(|g| g.layer).collect();
    layers.dedup();
    let copper = layers.iter().map(|&l| {
        let own = s.gates.iter().filter(|g| g.layer == l);
        let parts: Vec<Part> = own.map(|g| Part::Bar { a: g.at, b: g.at, radius: DOT }).collect();
        let boxes: Vec<Rect> = s.gates.iter().filter(|g| g.layer == l).map(|g| Rect::of([g.at.round()]).grown(DOT as Nm)).collect();
        let bounds = boxes.iter().copied().fold(Rect::EMPTY, Rect::union);
        (1 << l, Arc::new(Solid { parts, boxes, bounds }))
    });
    Pin {
        net, node: None, copper: copper.collect(), center: s.middle, width: 2.0 * DOT, is_pad: false, middle: None,
        // No pad has these numbers.
        group: u32::MAX - s.pins[0], joints: Vec::new(), gates: s.gates.clone(),
    }
}
