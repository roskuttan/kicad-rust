//! Finds which parts belong together, pad by pad.

use crate::{Drawn, Kind, NetKind, PadRef, Part, Roles};
use ecad_board::NetId;
use ecad_geom::{MM, Pt};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum BondKind {
    /// A small capacitor at the supply pin of a chip.
    Decoupling,
    /// A large capacitor where a supply comes from, or where much of it is used.
    Bulk,
    /// The capacitor or diode through which the current of a switching regulator jumps. Its loop
    /// has to be as small as can be.
    HotLoop,
    /// The inductor at the switching pin of its regulator.
    Switching,
    /// Between two pins of one chip, such as the capacitor of a charge pump.
    Bridge,
    /// A crystal or oscillator with its chip.
    Clock,
    /// A capacitor with its crystal.
    ClockLoad,
    /// The divider and the like at a pin that listens to a weak signal.
    Sensitive,
    /// A capacitor from another pin of a chip to ground.
    Filter,
    /// Surge protection at a connector.
    Protection,
}

/// Two pads that should be near each other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Bond {
    pub kind: BondKind,
    /// On the part that goes where the other one is.
    pub from: PadRef,
    pub to: PadRef,
    /// Where the current comes back, for parts that form a loop: a pad of each part, both on the
    /// same net, usually ground.
    pub back: Option<(PadRef, PadRef)>,
}

/// Supply pads of a chip closer than this share their capacitors.
const SAME_PIN: f64 = 1.3 * MM as f64;
/// Capacitors from here on hold energy for a whole supply rather than for one pin.
const LARGE: f64 = 3.9e-6;
/// How much it counts for a capacitor where it is drawn, against how many the pins have already.
/// Example `owners` of `ecad-finish` says how often the chip is the one that people chose.
const DRAWN: f64 = 4.0;

/// Something on a supply net that wants capacitors.
struct Sink {
    pad: PadRef,
    /// Where the supply comes from, rather than where it goes.
    is_source: bool,
    count: f64,
}

pub(crate) fn find(roles: &Roles, drawn: &Drawn) -> Vec<Bond> {
    let mut finder = Finder { roles, drawn, bonds: Vec::new(), taken: HashSet::new() };
    finder.clocks();
    finder.regulators();
    finder.bridges();
    finder.capacitors();
    finder.filters();
    finder.protection();
    finder.bonds
}

struct Finder<'a> {
    roles: &'a Roles,
    drawn: &'a Drawn,
    bonds: Vec<Bond>,
    /// Parts that have found their place.
    taken: HashSet<u32>,
}

fn distance(a: Pt, b: Pt) -> f64 {
    a.distance(b)
}

impl<'a> Finder<'a> {
    fn on(&self, net: NetId) -> &'a [PadRef] {
        self.roles.nets.get(net.0 as usize).map_or(&[], |n| &n.pads)
    }

    fn pads(&self, part: u32) -> impl Iterator<Item = PadRef> + use<> {
        (0..self.roles.parts[part as usize].pads.len() as u32).map(move |pad| PadRef { part, pad })
    }

    fn net(&self, r: PadRef) -> NetId {
        self.roles.pad(r).net
    }

    fn net_kind(&self, r: PadRef) -> NetKind {
        self.roles.kind(self.net(r))
    }

    fn kind(&self, part: u32) -> Kind {
        self.roles.parts[part as usize].kind
    }

    fn pads_on(&self, part: u32, kind: NetKind) -> Vec<PadRef> {
        self.pads(part).filter(|&p| self.net_kind(p) == kind).collect()
    }

    fn parts(&self, kind: impl Fn(Kind) -> bool) -> Vec<u32> {
        (0..self.roles.parts.len() as u32).filter(|&i| kind(self.kind(i))).collect()
    }

    /// The pads of two parts on a net they share, preferably ground, nearest to `near`.
    fn back(&self, from: PadRef, to: PadRef) -> Option<(PadRef, PadRef)> {
        let own = self.pads(from.part).filter(|&p| {
            let kind = self.net_kind(p);
            self.net(p) != self.net(from) && matches!(kind, NetKind::Ground | NetKind::Supply)
        });
        let near = self.roles.pad(to).at;
        let mut best: Option<(bool, f64, PadRef, PadRef)> = None;
        for p in own {
            for q in self.pads(to.part).filter(|&q| self.net(q) == self.net(p)) {
                let d = distance(self.roles.pad(q).at, near);
                let is_supply = self.net_kind(p) == NetKind::Supply;
                if best.is_none_or(|b| (is_supply, d) < (b.0, b.1)) {
                    best = Some((is_supply, d, p, q));
                }
            }
        }
        best.map(|b| (b.2, b.3))
    }

    fn join(&mut self, kind: BondKind, from: PadRef, to: PadRef) {
        let back = self.back(from, to);
        self.bonds.push(Bond { kind, from, to, back });
        self.taken.insert(from.part);
    }

    /// How unlikely it is that two parts belong together, from where they are drawn: about 0 for
    /// neighbours, 1.5 for a large page's other end, more for other sheets.
    fn strangeness(&self, a: u32, b: u32) -> f64 {
        let (a, b) = (&self.roles.parts[a as usize], &self.roles.parts[b as usize]);
        if a.reference.is_empty() || b.reference.is_empty() {
            return 0.0;
        }
        match self.drawn.distance(&a.reference, &b.reference) {
            Some(d) => (d / 100.0).min(1.5),
            None if a.sheet != b.sheet => 2.0,
            None if self.drawn.is_empty() => 0.0,
            None => 2.0,
        }
    }

    fn clocks(&mut self) {
        for crystal in self.parts(|k| k == Kind::Crystal) {
            let mut chips: HashMap<u32, Vec<(PadRef, PadRef)>> = HashMap::new();
            for own in self.pads_on(crystal, NetKind::Signal) {
                for net in self.reach(own) {
                    for &other in self.on(net).iter().filter(|r| r.part != crystal && self.kind(r.part).is_chip()) {
                        chips.entry(other.part).or_default().push((own, other));
                    }
                }
            }
            let best = chips.into_iter().max_by_key(|(part, pins)| (pins.len(), std::cmp::Reverse(*part)));
            let Some((_, pins)) = best else { continue };
            let mut joined = HashSet::new();
            for (own, chip) in pins {
                if joined.insert(own) {
                    self.join(BondKind::Clock, own, chip);
                }
            }
            for own in self.pads_on(crystal, NetKind::Signal) {
                for net in self.reach(own) {
                    for &r in self.on(net) {
                        let part = self.kind(r.part);
                        if self.taken.contains(&r.part) || r.part == crystal {
                            continue;
                        }
                        if self.roles.is_to_ground(r.part) || (part == Kind::Resistor && self.on(net).len() <= 5) {
                            self.join(BondKind::ClockLoad, r, own);
                        }
                    }
                }
            }
        }
    }

    /// The net of a pad, and those behind a series resistor on it if no chip is on the net itself.
    fn reach(&self, pad: PadRef) -> Vec<NetId> {
        let net = self.net(pad);
        let mut out = vec![net];
        if self.on(net).iter().any(|r| r.part != pad.part && self.kind(r.part).is_chip()) {
            return out;
        }
        for &r in self.on(net) {
            if r.part != pad.part && self.kind(r.part) == Kind::Resistor && self.on(net).len() <= 5 {
                let other = self.roles.other_side(r).map(|o| self.net(o));
                out.extend(other.filter(|&n| self.roles.kind(n) == NetKind::Signal && !out.contains(&n)));
            }
        }
        out
    }

    fn regulators(&mut self) {
        for chip in self.parts(|k| k == Kind::Regulator) {
            let mut switching = Vec::new();
            for own in self.pads_on(chip, NetKind::Signal) {
                let net = self.net(own);
                if switching.contains(&net) || self.on(net).len() > 12 {
                    continue;
                }
                let coil = self.on(net).iter().copied().find(|r| {
                    let far = self.roles.other_side(*r).map(|o| self.net_kind(o));
                    self.kind(r.part) == Kind::Inductor && far == Some(NetKind::Supply)
                });
                let Some(coil) = coil else { continue };
                switching.push(net);
                if !self.taken.contains(&coil.part) {
                    self.join(BondKind::Switching, coil, own);
                }
                for &r in self.on(net) {
                    if matches!(self.kind(r.part), Kind::Diode | Kind::Transistor) && !self.taken.contains(&r.part) {
                        self.join(BondKind::HotLoop, r, own);
                    }
                }
            }
            self.input_capacitor(chip, !switching.is_empty());
            for own in self.pads_on(chip, NetKind::Signal) {
                if !is_sensitive(&self.roles.pad(own).function) {
                    continue;
                }
                let net = self.net(own);
                if switching.contains(&net) || self.on(net).len() > 7 {
                    continue;
                }
                for &r in self.on(net) {
                    let near = matches!(self.kind(r.part), Kind::Resistor | Kind::Capacitor);
                    if near && !self.taken.contains(&r.part) {
                        self.join(BondKind::Sensitive, r, own);
                    }
                }
            }
        }
    }

    /// The input of a switching regulator jumps between nothing and full current. Its capacitor
    /// comes before all others.
    fn input_capacitor(&mut self, chip: u32, switches: bool) {
        if !switches {
            return;
        }
        let inputs = ["IN", "VI", "VIN", "PVIN", "VCC", "VS", "V+", "VM", "AVIN"];
        let supplies = self.pads_on(chip, NetKind::Supply);
        let is_input = |p: &&PadRef| {
            let name = plain(&self.roles.pad(**p).function);
            inputs.contains(&name.trim_end_matches(|c: char| c.is_ascii_digit()))
        };
        let Some(&input) = supplies.iter().find(is_input).or(supplies.first()) else { return };
        let net = self.net(input);
        let free = self.on(net).iter().copied().filter(|r| {
            self.roles.is_to_ground(r.part) && !self.taken.contains(&r.part)
        });
        let nearest = free.min_by(|a, b| {
            let cost = |r: &PadRef| self.strangeness(r.part, chip);
            cost(a).total_cmp(&cost(b)).then(a.cmp(b))
        });
        if let Some(c) = nearest.filter(|c| self.strangeness(c.part, chip) < 2.0) {
            self.join(BondKind::HotLoop, c, input);
        }
    }

    /// Parts between two pins of the same chip.
    fn bridges(&mut self) {
        for part in self.parts(|k| matches!(k, Kind::Capacitor | Kind::Resistor)) {
            if self.taken.contains(&part) {
                continue;
            }
            let pads: Vec<PadRef> = self.pads(part).filter(|&p| self.net(p) != NetId::NONE).collect();
            let &[a, b] = pads.as_slice() else { continue };
            if self.net_kind(a) != NetKind::Signal || self.net_kind(b) != NetKind::Signal {
                continue;
            }
            let few = |r: PadRef| self.on(self.net(r)).len() <= 3;
            let chips = |r: PadRef| self.on(self.net(r)).iter().copied().filter(|r| self.kind(r.part).is_chip());
            let both = chips(a).find_map(|p| Some((p, chips(b).find(|q| q.part == p.part)?)));
            if let Some((p, q)) = both.filter(|_| few(a) && few(b)) {
                self.bonds.push(Bond { kind: BondKind::Bridge, from: a, to: p, back: Some((b, q)) });
                self.taken.insert(part);
            }
        }
    }

    /// Gives each capacitor between a supply and ground a pin to serve.
    fn capacitors(&mut self) {
        for net in (0..self.roles.nets.len() as u32).map(NetId) {
            if self.roles.kind(net) != NetKind::Supply {
                continue;
            }
            let sinks = self.sinks(net);
            if sinks.is_empty() {
                continue;
            }
            self.share_out(net, sinks);
        }
    }

    fn sinks(&self, net: NetId) -> Vec<Sink> {
        let mut out: Vec<Sink> = Vec::new();
        let served = |r: PadRef| self.bonds.iter().filter(|b| b.to == r).count() as f64;
        for &r in self.on(net) {
            let part = self.roles.part(r);
            let gives = self.roles.pad(r).pin == Some(ecad_schematic::PinKind::PowerOut);
            let is_source = match part.kind {
                Kind::Chip | Kind::Regulator | Kind::Crystal | Kind::Relay => gives,
                Kind::Connector | Kind::Battery | Kind::Fuse | Kind::Ferrite => true,
                Kind::Inductor => true,
                Kind::Transistor => true,
                _ => continue,
            };
            // Some chips are simply switched on by their supply.
            let is_switch = |r: PadRef| is_enable(&self.roles.pad(r).function);
            if is_switch(r) && self.on(net).iter().any(|&o| o.part == r.part && !is_switch(o)) {
                continue;
            }
            let near = out.iter_mut().find(|s| {
                s.pad.part == r.part && distance(self.roles.pad(s.pad).at, self.roles.pad(r).at) < SAME_PIN
            });
            match near {
                Some(s) => s.count += served(r),
                None => out.push(Sink { pad: r, is_source, count: served(r) }),
            }
        }
        out
    }

    fn share_out(&mut self, net: NetId, mut sinks: Vec<Sink>) {
        let free = |r: &PadRef| self.roles.is_to_ground(r.part) && !self.taken.contains(&r.part);
        let mut capacitors: Vec<PadRef> = self.on(net).iter().copied().filter(free).collect();
        let farads = |r: PadRef| self.roles.part(r).value.filter(|v| *v < 0.1).unwrap_or(1e-7);
        capacitors.sort_by(|a, b| farads(*a).total_cmp(&farads(*b)).then(a.cmp(b)));
        let cost = |c: PadRef, s: &Sink| {
            let large = farads(c) >= LARGE;
            let kind = self.kind(s.pad.part);
            let fits = match (large, s.is_source, kind) {
                (_, _, Kind::Regulator) => 0.0,
                (true, true, _) | (false, false, _) => 0.0,
                (true, false, _) => 0.6,
                (false, true, _) => 1.2,
            };
            let size = self.roles.part(s.pad).pads.len() as f64;
            fits + s.count * (s.count + 1.0) * 0.35 - (size.ln() * 0.05).min(0.3) + DRAWN * self.strangeness(c.part, s.pad.part)
        };
        let choose = |c: PadRef, sinks: &[Sink]| {
            let costs = sinks.iter().enumerate().map(|(i, s)| (i, cost(c, s)));
            costs.min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |c| c.0)
        };
        let mut chosen = Vec::new();
        for &c in &capacitors {
            let best = choose(c, &sinks);
            sinks[best].count += 1.0;
            chosen.push(best);
        }
        // The first ones chose before they could know how full it gets.
        for _ in 0..3 {
            for (i, &c) in capacitors.iter().enumerate() {
                sinks[chosen[i]].count -= 1.0;
                chosen[i] = choose(c, &sinks);
                sinks[chosen[i]].count += 1.0;
            }
        }
        let made: Vec<_> = capacitors.iter().zip(&chosen).map(|(&c, &s)| (c, sinks[s].pad, farads(c))).collect();
        for (c, pad, farads) in made {
            self.join(if farads >= LARGE { BondKind::Bulk } else { BondKind::Decoupling }, c, pad);
        }
    }

    /// Capacitors from a signal pin of a chip to ground, on nets that end there.
    fn filters(&mut self) {
        for part in self.parts(|k| k == Kind::Capacitor) {
            if self.taken.contains(&part) || !self.roles.is_to_ground(part) {
                continue;
            }
            let signal = self.pads(part).find(|&p| self.net_kind(p) == NetKind::Signal);
            let Some(own) = signal.filter(|&p| self.on(self.net(p)).len() <= 6) else { continue };
            let chips = self.on(self.net(own)).iter().copied().filter(|r| self.kind(r.part).is_chip());
            let nearest = chips.min_by(|a, b| {
                self.strangeness(part, a.part).total_cmp(&self.strangeness(part, b.part)).then(a.cmp(b))
            });
            if let Some(chip) = nearest {
                self.join(BondKind::Filter, own, chip);
            }
        }
    }

    fn protection(&mut self) {
        let guards = self.parts(|k| matches!(k, Kind::Protection | Kind::Diode));
        for part in guards.into_iter().filter(|p| !self.taken.contains(p)).collect::<Vec<_>>() {
            let grounded = self.pads(part).any(|p| self.net_kind(p) == NetKind::Ground);
            if !grounded {
                continue;
            }
            let mut found: HashMap<u32, Vec<(PadRef, PadRef)>> = HashMap::new();
            for own in self.pads(part).filter(|&p| matches!(self.net_kind(p), NetKind::Signal | NetKind::Supply)) {
                // Large supplies reach every connector, which says nothing.
                let pads = self.on(self.net(own));
                if pads.len() > 40 && self.kind(part) == Kind::Diode {
                    continue;
                }
                for &r in pads.iter().filter(|r| self.kind(r.part) == Kind::Connector) {
                    found.entry(r.part).or_default().push((own, r));
                }
            }
            let score = |(connector, pins): &(u32, Vec<(PadRef, PadRef)>)| {
                (pins.len() as f64 - 2.0 * self.strangeness(part, *connector), std::cmp::Reverse(*connector))
            };
            let mut found: Vec<_> = found.into_iter().collect();
            found.sort_by(|a, b| score(b).0.total_cmp(&score(a).0).then(score(b).1.cmp(&score(a).1)));
            let Some((_, pins)) = found.into_iter().next() else { continue };
            let mut nets = HashSet::new();
            for (own, r) in pins {
                if nets.insert(self.net(own)) {
                    self.join(BondKind::Protection, own, r);
                }
            }
        }
    }
}

/// The name of a pin without marks and overbars, in capitals.
fn plain(function: &str) -> String {
    let marks = |c: char| matches!(c, '~' | '{' | '}' | '_' | ' ');
    function.chars().filter(|c| !marks(*c)).collect::<String>().to_uppercase()
}

fn is_enable(function: &str) -> bool {
    matches!(&*plain(function), "EN" | "ENABLE" | "CE" | "SHDN" | "ON" | "ON/OFF" | "MODE" | "CS" | "NC")
}

fn is_sensitive(function: &str) -> bool {
    let name = plain(function);
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit());
    matches!(name, "FB" | "VFB" | "ADJ" | "COMP" | "VC" | "RT" | "SS" | "ISET" | "ILIM" | "VSENSE" | "SENSE" | "ITH")
}

impl Part {
    /// The pad with a number, for tests and messages.
    pub fn find(&self, number: &str) -> Option<u32> {
        self.pads.iter().position(|p| p.number == number).map(|i| i as u32)
    }
}
