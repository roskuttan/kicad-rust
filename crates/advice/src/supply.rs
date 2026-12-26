//! Whether chips have a capacitor near enough to live from.
//!
//! A chip takes its current in bursts of a few nanoseconds. What counts is the inductance of the
//! loop from its supply pin through the capacitor and back over ground, so this is worked out rather
//! than a distance looked up: with planes some centimetres do no harm, and with two layers one
//! centimetre does.

use crate::Advisor;
use crate::mm;
use crate::text::{count, number};
use ecad_board::{Board, NetId};
use ecad_geom::{MM, Nm, Pt, pt};
use ecad_guide::{Basis, Fix, Level, Mark, Tip};
use ecad_roles::{BondKind, Kind, NetKind, Pad, PadRef};
use ecad_schematic::PinKind;
use ecad_sexpr::NodeId;
use ecad_signal::current::{Barrel, loop_over_plane};
use std::collections::HashMap;

/// From here on, in nanohenries, a capacitor no longer helps with quick bursts. 0.1 A within 3 ns
/// then takes a tenth of 3 V.
pub(crate) const FAR: f64 = 9.0;
/// The same for the input of a switching regulator, where amperes jump.
pub(crate) const FAR_FOR_SWITCHING: f64 = 5.0;
/// A usual track to a supply pin, in millimetres.
const WIDTH: f64 = 0.4;
/// Copper around a hole and the hole itself.
const HOLE: f64 = 0.3;
const PLATING: f64 = 0.02;

/// A supply of a chip with its nearest capacitor.
pub(crate) struct Rail {
    pub net: NetId,
    pub pin: PadRef,
    pub is_switching: bool,
    pub nearest: Option<Nearest>,
}

pub(crate) struct Nearest {
    /// Its pad on the supply.
    pub pad: PadRef,
    pub away: f64,
    /// Of the loop, in nanohenries.
    pub inductance: f64,
}

impl Nearest {
    /// Whether that is too much, by more than the estimate can be off.
    pub fn is_far(&self, is_switching: bool) -> bool {
        self.excess(is_switching) > 1.1
    }

    /// How many times more than is good.
    pub fn excess(&self, is_switching: bool) -> f64 {
        self.inductance / if is_switching { FAR_FOR_SWITCHING } else { FAR }
    }
}

impl Advisor {
    /// Tips about where parts are. `board` is the one that this was made for.
    pub fn places(&self, board: &Board) -> Vec<Tip> {
        let at = |r: PadRef| board.footprints[r.part as usize].pads[r.pad as usize].position;
        let mut far: Vec<(f64, Rail)> = Vec::new();
        let mut without: Vec<Rail> = Vec::new();
        for rail in self.rails(board, &at) {
            match &rail.nearest {
                Some(n) if n.is_far(rail.is_switching) => {
                    far.push((n.excess(rail.is_switching), rail));
                }
                Some(_) => {}
                None => without.push(rail),
            }
        }
        far.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut tips: Vec<Tip> = self.without(&without).into_iter().collect();
        let mut rest = Vec::new();
        for (_, rail) in far {
            match self.move_nearer(board, &rail, &at) {
                Some(fix) => tips.push(self.far_away(&rail, 0, &at).fix(fix)),
                None => rest.push(rail),
            }
        }
        // What takes work is told once, for the worst of them.
        if let Some(worst) = rest.first() {
            let nodes = rest.iter().map(|r| self.roles.part(r.pin).node);
            let nodes: Vec<NodeId> = nodes.collect();
            tips.push(self.far_away(worst, rest.len() - 1, &at).about(nodes));
        }
        tips.extend(self.crystals(board));
        tips.extend(crate::names::names(board, &self.roles));
        tips
    }

    /// One tip for all chips that have nothing to live from.
    fn without(&self, rails: &[Rail]) -> Option<Tip> {
        let first = rails.first()?;
        let (part, pad) = (self.roles.part(first.pin), self.roles.pad(first.pin));
        let supply = self.name(first.net);
        let mut says = format!(
            "Chips take current in quick bursts, and the supply itself is too far away for them. Put 100 nF between {supply} and ground, right at pin {}.",
            pad.number
        );
        let mut nodes: Vec<NodeId> = rails.iter().map(|r| self.roles.part(r.pin).node).collect();
        nodes.dedup();
        if nodes.len() > 1 {
            says += &format!(" The same goes for {}.", count(nodes.len() - 1, "more chip"));
        }
        let title = format!("{} has no capacitor on {supply}", part.reference);
        let tip = Tip::new("no-capacitor", Level::Advice, title).says(says).about(nodes);
        Some(tip.basis(Basis::RuleOfThumb).lesson("decoupling"))
    }

    fn far_away(&self, rail: &Rail, others: usize, at: &impl Fn(PadRef) -> Pt) -> Tip {
        let chip = &self.roles.part(rail.pin).reference;
        let Some(near) = &rail.nearest else { unreachable!("only for rails that have one") };
        let capacitor = &self.roles.part(near.pad).reference;
        let supply = self.name(rail.net);
        let why = match rail.is_switching {
            true => "The current of this regulator jumps on and off through it",
            false => "Chips take current in quick bursts, which have to come from there",
        };
        let mut says = format!(
            "{capacitor}, the nearest on {supply}, is {} mm away: about {} nH in the way. {why}.",
            number(near.away, 0),
            number(near.inductance, 0),
        );
        if others > 0 {
            says += &format!(" The same goes for {}.", count(others, "more supply pin"));
        }
        let title = format!("{chip} needs a capacitor closer to its supply pin");
        Tip::new("far-capacitor", Level::Advice, title)
            .says(says)
            .basis(Basis::Calculated)
            .lesson("decoupling")
            .about([self.roles.part(rail.pin).node, self.roles.part(near.pad).node])
            .marks(vec![Mark::line(vec![at(rail.pin), at(near.pad)])])
    }

    /// The supplies of all chips on the board, as far as their capacitors are there as well.
    pub(crate) fn rails(&self, board: &Board, at: &impl Fn(PadRef) -> Pt) -> Vec<Rail> {
        let mut out = Vec::new();
        // The capacitors on each net, and where their other ends are.
        let mut of_nets: HashMap<NetId, Vec<(PadRef, PadRef)>> = HashMap::new();
        let is_there = |r: PadRef| self.room.is_inside(at(r));
        for (i, part) in self.roles.parts.iter().enumerate() {
            // Whole boards such as an Arduino bring their own.
            let is_board = board.footprints[i].lib_id.starts_with("Module:");
            if !part.kind.is_chip() || is_board {
                continue;
            }
            let pads = || {
                let one = |(j, pad)| (PadRef { part: i as u32, pad: j as u32 }, pad);
                let all = part.pads.iter().enumerate().map(one);
                all.filter(|(_, pad)| self.roles.kind(pad.net) == NetKind::Supply)
            };
            let takes_power = |pad: &Pad| pad.pin == Some(PinKind::PowerIn);
            let is_supply = |pad: &Pad| NetKind::of_name(&pad.function) == Some(NetKind::Supply);
            let mut pins: Vec<(NetId, PadRef)> =
                pads().filter(|p| takes_power(p.1)).map(|(r, pad)| (pad.net, r)).collect();
            if pins.is_empty() {
                // Boards that come from other programs often don't say what pins do.
                pins = pads().filter(|p| is_supply(p.1)).map(|(r, pad)| (pad.net, r)).collect();
            }
            pins.sort_unstable();
            let is_ground = |pad: &&Pad| NetKind::of_name(&pad.function) == Some(NetKind::Ground);
            let grounds = part.pads.iter().filter(is_ground).map(|p| p.net);
            let grounds: Vec<NetId> = grounds.filter(|&n| n != NetId::NONE).collect();
            for of_net in pins.chunk_by(|a, b| a.0 == b.0) {
                let net = of_net[0].0;
                let capacitors = of_nets.entry(net).or_insert_with(|| {
                    let all = self.roles.nets[net.0 as usize].pads.iter();
                    all.filter_map(|&r| Some((r, self.other_pad(r)?))).collect()
                });
                // What counts is the ground of this chip. That of a battery's guard is the battery,
                // which it can cut off from the ground of the board.
                let is_back = |r: PadRef| {
                    let n = self.net_of(r);
                    self.roles.kind(n) == NetKind::Ground || (n != net && grounds.contains(&n))
                };
                let capacitors = capacitors.iter().filter(|c| is_back(c.1)).map(|c| c.0);
                let capacitors: Vec<PadRef> = capacitors.collect();
                // While some still wait beside the board, nothing is said.
                if !is_there(of_net[0].1) || !capacitors.iter().all(|&r| is_there(r)) {
                    continue;
                }
                let input = self.roles.bonds.iter().find(|b| {
                    b.kind == BondKind::HotLoop && b.to.part == i as u32 && self.net_of(b.to) == net
                });
                let pins = of_net.iter().map(|p| p.1);
                let pins: Vec<PadRef> = match input {
                    Some(b) => vec![b.to],
                    None => pins.collect(),
                };
                let away = |p: &(PadRef, PadRef)| mm(at(p.0), at(p.1));
                let pairs = pins.iter().flat_map(|&pin| capacitors.iter().map(move |&c| (pin, c)));
                let nearest = pairs.min_by(|a, b| away(a).total_cmp(&away(b)).then(a.cmp(b)));
                let nearest_to = |(pin, pad): (PadRef, PadRef)| {
                    let across = self.other_pad(pad).map_or(0.0, |g| mm(at(g), at(pad)));
                    let inductance = self.loop_through(net, [at(pin), at(pad)], across);
                    Nearest { pad, away: away(&(pin, pad)), inductance }
                };
                out.push(Rail {
                    net,
                    pin: nearest.map_or(pins[0], |n| n.0),
                    is_switching: input.is_some(),
                    nearest: nearest.map(nearest_to),
                });
            }
        }
        out
    }

    fn net_of(&self, r: PadRef) -> NetId {
        self.roles.pad(r).net
    }

    /// The other end of a capacitor.
    fn other_pad(&self, end: PadRef) -> Option<PadRef> {
        let p = &self.roles.parts[end.part as usize];
        let is_one = p.kind == Kind::Capacitor && p.pads.len() == 2;
        is_one.then(|| PadRef { pad: 1 - end.pad, ..end })
    }

    /// The pad of a capacitor that is on ground.
    pub(crate) fn ground_pad(&self, part: u32) -> Option<PadRef> {
        let p = &self.roles.parts[part as usize];
        if p.kind != Kind::Capacitor || p.pads.len() != 2 {
            return None;
        }
        let i = p.pads.iter().position(|p| self.roles.kind(p.net) == NetKind::Ground)?;
        Some(PadRef { part, pad: i as u32 })
    }

    /// The least inductance that the loop from a pin through a capacitor can have on this board.
    /// `across` is from one pad of the capacitor to the other.
    pub(crate) fn loop_through(&self, supply: NetId, ends: [Pt; 2], across: f64) -> f64 {
        let stack = &self.lines.stack;
        let layers = &self.picture.layers;
        let away = mm(ends[0], ends[1]);
        // The current runs through the capacitor itself as well.
        let own = across * loop_over_plane(1.0, 0.5);
        // Ground is on the next layer, or will be once it is poured.
        let height = match layers.len() {
            0..=2 => stack.height(),
            _ => stack.distance(layers[0], layers[1]).unwrap_or(1.0),
        };
        let by_track = own + away * loop_over_plane(WIDTH, height);
        if by_track < FAR_FOR_SWITCHING {
            return by_track;
        }
        // Around a pin the copper of a plane often has a gap, so look beside it as well.
        let has = |layer: usize, holds: &dyn Fn(NetId) -> bool| {
            ends.iter().all(|&at| {
                let beside = [0.0, 1.0, 1.8].into_iter().flat_map(|d| {
                    let turn = move |i: i32| f64::from(i) * std::f64::consts::FRAC_PI_4;
                    let off = move |v: f64| (v * d * f64::from(MM)) as Nm;
                    (0..8).map(move |i| pt(off(turn(i).cos()), off(turn(i).sin())))
                });
                let sheet = &self.picture.sheets[layer];
                beside.map(|by| at + by).any(|p| sheet.net_at(p).is_some_and(holds))
            })
        };
        let layers_with = |holds: &dyn Fn(NetId) -> bool| -> Vec<usize> {
            (0..layers.len()).filter(|&l| has(l, holds)).collect()
        };
        let on = layers_with(&|n| n == supply);
        if on.is_empty() {
            return by_track;
        }
        let below = layers_with(&|n| self.roles.kind(n) == NetKind::Ground);
        let between = |a: usize, b: usize| stack.distance(layers[a], layers[b]).unwrap_or(1.0);
        let apart = on.iter().flat_map(|&a| below.iter().map(move |&b| between(a, b)));
        let Some(apart) = apart.filter(|h| *h > 0.0).min_by(f64::total_cmp) else {
            return by_track;
        };
        // Between two areas of copper the current spreads out. Two holes lead there at each end.
        let hole = Barrel { hole: HOLE, plating: PLATING, length: stack.height() / 2.0 };
        let spread = 0.4 * apart * (away / HOLE).max(1.0).ln();
        by_track.min(own + spread + 2.0 * hole.loop_inductance(1.0))
    }

    /// Moves the capacitor that is meant for a pin there, if it is still free to go.
    pub(crate) fn move_nearer(&self, board: &Board, rail: &Rail, at: &impl Fn(PadRef) -> Pt) -> Option<Fix> {
        let kinds = [BondKind::HotLoop, BondKind::Decoupling];
        let is_for_this = |b: &&ecad_roles::Bond| {
            kinds.contains(&b.kind)
                && b.to.part == rail.pin.part
                && self.net_of(b.to) == rail.net
                && self.ground_pad(b.from.part).is_some()
        };
        let own = self.roles.bonds.iter().filter(is_for_this).map(|b| b.from);
        let free = own.filter(|r| self.is_free(board, r.part));
        let capacitor = free.min_by(|a, b| {
            mm(at(*a), at(rail.pin)).total_cmp(&mm(at(*b), at(rail.pin))).then(a.cmp(b))
        })?;
        let target = at(rail.pin);
        let shift = self.bring(board, capacitor, target)?;
        let moved = shift.moved(at(capacitor));
        let across = self.ground_pad(capacitor.part).map_or(0.0, |g| mm(at(g), at(capacitor)));
        let inductance = self.loop_through(rail.net, [target, moved], across);
        let better = Nearest { pad: capacitor, away: mm(moved, target), inductance };
        if better.excess(rail.is_switching) > 0.8 {
            return None;
        }
        let label = format!(
            "Move {} to {}",
            self.roles.part(capacitor).reference,
            self.roles.part(rail.pin).reference
        );
        let change = move |e: &mut ecad_board::Edit| shift.apply(e);
        Some(Fix::board(&label, change).with_ghost(vec![Mark::point(moved)]))
    }
}
