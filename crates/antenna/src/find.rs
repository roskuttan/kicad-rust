//! Which antennas a board has, and where a signal goes into them.

use crate::band::Band;
use ecad_advice::Advisor;
use ecad_advice::wiring::{Spot, Wiring};
use ecad_board::{Board, NetId};
use ecad_geom::{MM, Pt};
use ecad_intent::Bus;
use ecad_roles::{Kind, NetKind};
use ecad_signal::Place;
use std::collections::{HashMap, HashSet, VecDeque};

/// What was found where a line for radio ends.
#[derive(Clone, Debug)]
pub enum Found {
    /// Made of the copper of the board.
    Copper(Antenna),
    /// A part to buy. Its shape is not in the board, only its maker knows it.
    Part { net: NetId, part: u32 },
    /// A plug or socket for one outside.
    Plug { net: NetId, part: u32 },
}

/// An antenna made of copper.
#[derive(Clone, Debug)]
pub struct Antenna {
    pub net: NetId,
    /// The footprint it is drawn in. Others are made of tracks.
    pub part: Option<u32>,
    pub feed: Feed,
    /// The stretches of the net's wiring that belong to it.
    pub(crate) own: Vec<usize>,
    pub(crate) wiring: Wiring,
    /// What it is most likely for, told by the names around it.
    pub band: Option<Band>,
}

impl Antenna {
    /// Where it begins.
    pub fn start(&self) -> Spot {
        self.wiring.spots[self.feed.spot]
    }

    /// The tracks that it is made of, if there are some, as their ends.
    pub fn stretches(&self) -> Vec<[Pt; 2]> {
        let bare = |s: &&usize| {
            let p = &self.wiring.stretches[**s].place;
            self.part.is_none() && p.front.is_none() && p.back.is_none()
        };
        self.own.iter().filter(bare).map(|&s| self.wiring.stretches[s].points[0]).collect()
    }
}

/// Where a network analyzer would be joined to it: at the line just before it.
#[derive(Clone, Debug)]
pub struct Feed {
    pub at: Pt,
    /// Counted from the front.
    pub layer: usize,
    /// The way that the line goes there, away from the antenna, one long.
    pub along: [f64; 2],
    /// Of the line, in millimetres.
    pub width: f64,
    /// The planes there.
    pub place: Place,
    /// From there to where the antenna begins, in millimetres. That is taken off the result again.
    pub before: f64,
    /// The spot of the wiring where the antenna begins.
    pub spot: usize,
}

/// How far over the ground a line has come before its field is that of a line, in millimetres.
const SETTLED: f64 = 0.8;
/// Copper of a part that is longer than this radiates by itself, in millimetres. Pads of parts are shorter.
const LONG: f64 = 5.0;
/// Tracks without any ground that are longer than this are meant as an antenna, in millimetres.
const BARE: f64 = 5.0;

/// So near to the middle of a pad, a track that ends there is joined to it, in nanometres.
const NEAR: f64 = 1.5e6;

const NAMES: [&str; 5] = ["ANTENNA", "_IFA", "MIFA", "PIFA", "ANT_"];
const PLUGS: [&str; 10] = ["U.FL", "UFL", "IPEX", "MHF", "SMA", "COAX", "MMCX", "MCX", "BNC", "W.FL"];

fn long_side(points: impl Iterator<Item = Pt>) -> f64 {
    let r = ecad_geom::Rect::of(points);
    if r.min.x > r.max.x {
        return 0.0;
    }
    f64::from((r.max.x - r.min.x).max(r.max.y - r.min.y)) / f64::from(MM)
}

/// Whether a footprint has copper that is more than the pads of a part.
fn has_shape(board: &Board, part: usize) -> bool {
    let f = &board.footprints[part];
    let outlines = ecad_shape::item::Outlines::without_rules(board, 5000);
    let layer = f.side;
    let drawn = f.shapes.iter().filter(|s| s.layers.contains(layer)).map(|s| ecad_rules::Item::Shape(Some(f), s));
    let pads = f.pads.iter().filter(|p| p.layers.contains(layer)).map(|p| ecad_rules::Item::Pad(f, p));
    let reach = |i| {
        let all = outlines.polygons(i, layer, 0, ecad_poly::Fit::Inside);
        long_side(all.rings().flatten().copied().collect::<Vec<_>>().into_iter())
    };
    drawn.chain(pads).any(|i| reach(i) > LONG)
}

/// All antennas of a board, each with the net that leads to it.
pub fn find(advisor: &Advisor, board: &Board) -> Vec<Found> {
    let mut out = Vec::new();
    let mut seen: HashSet<NetId> = HashSet::new();
    for (i, part) in advisor.roles.parts.iter().enumerate() {
        let f = &board.footprints[i];
        let words = [f.lib_id.to_uppercase(), f.field("Value").unwrap_or_default().to_uppercase()];
        let is_named = |all: &[&str]| all.iter().any(|w| words.iter().any(|n| n.contains(w)));
        let is_antenna = part.reference.starts_with("AE") || is_named(&NAMES);
        let is_plug = part.kind == Kind::Connector && is_named(&PLUGS);
        if !(is_antenna || is_plug) || part.pads.len() > 12 {
            continue;
        }
        let mut nets: Vec<NetId> = part.pads.iter().map(|p| p.net).collect();
        nets.retain(|&n| n != NetId::NONE && !holds(advisor, n));
        nets.sort_unstable();
        nets.dedup();
        let Some(&net) = nets.iter().max_by_key(|&&n| advisor.intent.net(n).bus == Bus::Radio) else { continue };
        if is_plug && advisor.intent.net(net).bus != Bus::Radio {
            continue;
        }
        seen.extend(&nets);
        let part = i as u32;
        let is_copper = is_antenna && has_shape(board, i);
        match is_copper.then(|| from_part(advisor, board, net, part)).flatten() {
            Some(a) => out.push(Found::Copper(a)),
            None if is_plug => out.push(Found::Plug { net, part }),
            None => out.push(Found::Part { net, part }),
        }
    }
    for n in 0..advisor.intent.nets.len() {
        let net = NetId(n as u32);
        let is_radio = advisor.intent.net(net).bus == Bus::Radio || is_alone(board, net);
        if is_radio && !seen.contains(&net) {
            out.extend(from_tracks(advisor, board, net).map(Found::Copper));
        }
    }
    out
}

/// Whether a net has only the pin of a radio on it. Such a net seems to lead nowhere.
fn is_alone(board: &Board, net: NetId) -> bool {
    let name = board.nets[net.0 as usize].to_uppercase();
    let is_radio = |w: &str| ["ANT", "ANTENNA", "RF", "RFIO", "RFOUT", "LNA"].contains(&w);
    let mut pads = board.footprints.iter().flat_map(|f| &f.pads).filter(|p| p.net == net);
    name.split(|c: char| !c.is_ascii_alphanumeric()).any(is_radio) && pads.next().is_some() && pads.next().is_none()
}

fn holds(advisor: &Advisor, net: NetId) -> bool {
    matches!(advisor.roles.kind(net), NetKind::Ground | NetKind::Supply)
}

fn names(advisor: &Advisor, board: &Board, net: NetId) -> Option<Band> {
    let mut words: Vec<&str> = vec![&board.nets[net.0 as usize]];
    for &n in advisor.intent.line(net) {
        words.push(&board.nets[n.0 as usize]);
        for (part, f) in advisor.roles.parts.iter().zip(&board.footprints) {
            if part.pads.iter().any(|p| p.net == n) {
                words.extend([&*f.lib_id, f.field("Value").unwrap_or_default()]);
            }
        }
    }
    Band::of(&words)
}

/// The way over the stretches of a wiring.
struct Ways<'a> {
    wiring: &'a Wiring,
    /// The stretches at each spot, with their other end.
    at: HashMap<usize, Vec<(usize, usize)>>,
}

impl<'a> Ways<'a> {
    fn new(wiring: &'a Wiring) -> Ways<'a> {
        let mut at: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        for (i, s) in wiring.stretches.iter().enumerate() {
            let [a, b] = s.ends[0];
            at.entry(a).or_default().push((i, b));
            at.entry(b).or_default().push((i, a));
        }
        Ways { wiring, at }
    }

    fn from(&self, spot: usize) -> &[(usize, usize)] {
        self.at.get(&spot).map_or(&[], |v| v)
    }

    fn is_bare(&self, stretch: usize) -> bool {
        let p = &self.wiring.stretches[stretch].place;
        p.front.is_none() && p.back.is_none()
    }

    /// Along the line from where the antenna begins until it is well over ground. Gives the feed, and the
    /// stretches up to there.
    fn feed(&self, spot: usize, taken: &HashSet<usize>) -> Option<(Feed, Vec<usize>)> {
        let mut own: Vec<usize> = Vec::new();
        let (mut here, mut length, mut over) = (spot, 0.0, 0.0);
        let mut best: Option<Feed> = None;
        loop {
            let next: Vec<_> = self.from(here).iter().filter(|n| !own.contains(&n.0) && !taken.contains(&n.0)).collect();
            // Where the line forks, a part is joined to it.
            let &[&(number, far)] = next.as_slice() else { return best.map(|b| (b, own)) };
            let s = &self.wiring.stretches[number];
            let points = if s.ends[0][0] == here { s.points[0] } else { [s.points[0][1], s.points[0][0]] };
            own.push(number);
            let is_over = !self.is_bare(number);
            let part = if is_over { ((SETTLED - over) / s.length.max(1e-6)).clamp(0.0, 1.0) } else { 1.0 };
            let [a, b] = points.map(|p| [f64::from(p.x), f64::from(p.y)]);
            let whole = (b[0] - a[0]).hypot(b[1] - a[1]).max(1.0);
            let at = [0, 1].map(|d| a[d] + part * (b[d] - a[d]));
            length += part * s.length;
            if is_over {
                over += part * s.length;
                best = Some(Feed {
                    at: Pt { x: at[0] as i32, y: at[1] as i32 },
                    layer: self.wiring.spots[here].layer,
                    along: [0, 1].map(|d| (b[d] - a[d]) / whole),
                    width: f64::from(s.sizes[0]) / f64::from(MM),
                    place: s.place,
                    before: length,
                    spot,
                });
            }
            if over >= SETTLED - 1e-6 || length > 20.0 {
                return best.map(|b| (b, own));
            }
            here = far;
        }
    }
}

/// One that is drawn as a footprint.
fn from_part(advisor: &Advisor, board: &Board, net: NetId, part: u32) -> Option<Antenna> {
    let wiring = advisor.wiring(board, &[net]);
    let pad = wiring.joints.iter().find(|j| j.pad.part == part)?.spot;
    let ways = Ways::new(&wiring);
    let here = wiring.spots[pad];
    // The track may end beside the pad's middle, and only its round end touches the pad.
    let far = |i: &usize| wiring.spots[*i].at.distance(here.at);
    let on_track = |i: &usize| wiring.spots[*i].layer == here.layer && !ways.from(*i).is_empty();
    let near = (0..wiring.spots.len()).filter(on_track).min_by(|a, b| far(a).total_cmp(&far(b)))?;
    let spot = if ways.from(pad).is_empty() { Some(near).filter(|n| far(n) < NEAR)? } else { pad };
    let (feed, own) = ways.feed(spot, &HashSet::new())?;
    Some(Antenna { net, part: Some(part), feed, own, band: names(advisor, board, net), wiring })
}

/// One made of tracks: where the net goes on without any ground, and no part follows.
fn from_tracks(advisor: &Advisor, board: &Board, net: NetId) -> Option<Antenna> {
    let wiring = advisor.wiring(board, &[net]);
    let ways = Ways::new(&wiring);
    let joints: HashSet<usize> = wiring.joints.iter().map(|j| j.spot).collect();
    let mut known: HashSet<usize> = HashSet::new();
    let mut best: Option<(f64, Feed, Vec<usize>)> = None;
    for first in (0..wiring.stretches.len()).filter(|&s| ways.is_bare(s)) {
        if known.contains(&first) {
            continue;
        }
        let (mut all, mut spots) = (HashSet::from([first]), HashSet::new());
        let mut open = VecDeque::from(wiring.stretches[first].ends[0]);
        while let Some(spot) = open.pop_front() {
            if spots.insert(spot) {
                for &(s, far) in ways.from(spot).iter().filter(|n| ways.is_bare(n.0)) {
                    all.insert(s);
                    open.push_back(far);
                }
            }
        }
        known.extend(&all);
        let length: f64 = all.iter().map(|&s| wiring.stretches[s].length).sum();
        if length < BARE || spots.iter().any(|s| joints.contains(s)) {
            continue;
        }
        let edges = spots.iter().filter(|&&s| ways.from(s).iter().any(|n| !ways.is_bare(n.0)));
        let feeds = edges.filter_map(|&s| ways.feed(s, &all));
        let Some((feed, own)) = feeds.min_by_key(|f| f.0.spot) else { continue };
        if best.as_ref().is_none_or(|b| b.0 < length) {
            best = Some((length, feed, all.into_iter().chain(own).collect()));
        }
    }
    let (_, feed, own) = best?;
    Some(Antenna { net, part: None, feed, own, band: names(advisor, board, net), wiring })
}
