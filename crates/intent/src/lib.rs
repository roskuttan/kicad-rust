//! What each net of a board carries, and what its tracks have to be like: which nets are a USB
//! pair, a clock or a supply, which impedance they want, how quick their edges are, and how much
//! current they may carry.
//!
//! Nothing has to be set up. All of it comes from the names of nets and pins, from the parts, and
//! from net classes that name an impedance, such as `90ohm`.

mod amps;
mod bus;
mod chain;
mod feeds;
mod find;
mod memory;
mod words;

pub use bus::{Bus, Needs, Ohms};
pub use chain::Chain;
pub use memory::{Duty, Lane, Memory, MemoryKind, MemoryPin};
pub use feeds::{fuse_amps, is_load_switch, regulator_amps};
pub use words::{is_clock, volts};

use ecad_board::{Board, NetId};
use ecad_roles::{BondKind, Kind, NetKind, PadRef, Roles};
use ecad_rules::Rules;
use find::Pins;
use std::collections::HashMap;
use std::sync::Arc;
use words::Words;

#[derive(Clone, PartialEq, Debug)]
pub enum Source {
    /// A net class whose name says it.
    Class(Arc<str>),
    /// What the bus asks for.
    Bus(Bus),
}

/// An impedance that tracks should have. For a net with a partner it is that of the pair.
#[derive(Clone, PartialEq, Debug)]
pub struct Wanted {
    pub ohms: Ohms,
    pub source: Source,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Amps {
    pub amps: f64,
    pub from: AmpsFrom,
}

#[derive(Clone, PartialEq, Debug)]
pub enum AmpsFrom {
    /// The rating of a fuse in the way.
    Fuse(u32),
    /// The most that a regulator gives.
    Regulator(u32),
    /// The person said so.
    Told,
}

/// A place where a known current comes into a net or leaves it.
#[derive(Clone, PartialEq, Debug)]
pub struct Feed {
    /// Pads of one part, which share the current.
    pub pads: Vec<PadRef>,
    /// At most.
    pub amps: f64,
    pub from: AmpsFrom,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Net {
    pub kind: NetKind,
    /// Of signals. [`Bus::Slow`] for supplies and grounds.
    pub bus: Bus,
    /// The other net of a pair.
    pub partner: Option<NetId>,
    /// Whether it is the positive line of its pair.
    pub is_positive: bool,
    /// Nets that series parts join carry one signal. This is the place in [`Intent::lines`].
    pub line: u32,
    pub ohms: Option<Wanted>,
    pub volts: Option<f64>,
    /// The most that the whole net may carry, if anything tells.
    pub amps: Option<Amps>,
    pub feeds: Vec<Feed>,
}

#[derive(Clone, Debug)]
pub struct Intent {
    /// By [`NetId`].
    pub nets: Vec<Net>,
    /// Nets that carry one signal, joined by resistors, capacitors and the like.
    pub lines: Vec<Vec<NetId>>,
    /// Memory chips and the sockets of modules, and what each of their pins does.
    pub memories: Vec<Memory>,
    /// How the commands of memories should go from chip to chip.
    pub chains: Vec<Chain>,
    /// What looks like a memory, but could not be taken for one, so that its lines get no lengths and no
    /// order.
    pub doubts: Vec<Doubt>,
}

/// Something that looks like a memory and has no pins that say so.
#[derive(Clone, PartialEq, Debug)]
pub enum Doubt {
    /// A chip with the name of a memory, by its place among the parts.
    Chip(u32, MemoryKind),
    /// So many nets are named like those of a memory, one of them this one. They join these parts.
    Nets(NetId, usize, Vec<u32>),
}

/// Larger resistors than this end a signal rather than pass it on, in ohms.
const SERIES: f64 = 200.0;
/// A net with more pads than this is no line from one chip to another.
const BRANCHES: usize = 8;

impl Intent {
    pub fn of(board: &Board, roles: &Roles, rules: &Rules) -> Intent {
        Finder { board, roles, rules }.find()
    }

    pub fn net(&self, net: NetId) -> &Net {
        &self.nets[net.0 as usize]
    }

    /// The nets that carry the same signal as this one, itself among them.
    pub fn line(&self, net: NetId) -> &[NetId] {
        &self.lines[self.net(net).line as usize]
    }

    /// Each pair once, the positive net first.
    pub fn pairs(&self) -> impl Iterator<Item = (NetId, NetId)> {
        let nets = self.nets.iter().enumerate();
        nets.filter(|(_, n)| n.is_positive).filter_map(|(i, n)| Some((NetId(i as u32), n.partner?)))
    }

    /// Says how much current a net carries, where the person knows better.
    pub fn tell_amps(&mut self, net: NetId, amps: f64) {
        self.nets[net.0 as usize].amps = Some(Amps { amps, from: AmpsFrom::Told });
    }
}

struct Finder<'a> {
    board: &'a Board,
    roles: &'a Roles,
    rules: &'a Rules,
}

impl Finder<'_> {
    fn is_signal(&self, net: NetId) -> bool {
        self.roles.kind(net) == NetKind::Signal
    }

    fn pads(&self, net: NetId) -> &[PadRef] {
        self.roles.nets.get(net.0 as usize).map_or(&[], |n| &n.pads)
    }

    fn find(&self) -> Intent {
        let count = self.board.nets.len();
        let ids = || (0..count as u32).map(NetId);
        let memories = self.memories();
        let mut partner = self.partners(&memories);
        let switching = self.switching();
        let (line, lines) = self.lines(&partner, &switching);
        self.pass_partners_on(&mut partner, &line, &lines);

        let pins: Vec<Pins> = ids().map(|n| self.pins(n)).collect();
        let words: Vec<Words> = self.board.nets.iter().map(|n| Words::of_net(n)).collect();
        let mut bus: Vec<Option<Bus>> = vec![None; count];
        for net in ids().filter(|&n| self.is_signal(n)) {
            let i = net.0 as usize;
            bus[i] = match partner[i] {
                Some(_) => find::pair_bus(&words[i], &pins[i])
                    .or_else(|| find::single_bus(&words[i], &pins[i]).filter(|b| *b == Bus::Slow)),
                None => find::single_bus(&words[i], &pins[i]),
            };
        }
        for (i, crystal) in self.crystals() {
            bus[i.0 as usize] = Some(crystal);
        }
        switching.iter().for_each(|n| bus[n.0 as usize] = Some(Bus::Switching));
        for memory in &memories {
            for pin in &memory.pins {
                bus[pin.net.0 as usize] = Some(match (pin.duty, memory.kind) {
                    (Duty::Slow, _) => Bus::Slow,
                    (_, MemoryKind::Octal) => Bus::Qspi,
                    (_, kind) => Bus::Memory(kind),
                });
            }
        }
        // Nets with a name that only says DDR go to the memory that is there.
        if let Some(first) = memories.first().filter(|f| memories.iter().all(|m| m.kind == f.kind)) {
            let unknown = bus.iter_mut().filter(|b| **b == Some(Bus::Memory(MemoryKind::Unknown)));
            unknown.for_each(|b| *b = Some(Bus::Memory(first.kind)));
        }
        self.share(&mut bus, &partner, &lines);

        let doubts = self.doubts(&memories);
        let chains = self.chains(&memories, &partner);
        let feeds = self.feeds();
        let nets = ids().map(|net| {
            let i = net.0 as usize;
            let kind = self.roles.kind(net);
            let bus =
                if kind == NetKind::Signal { bus[i].unwrap_or(Bus::Unknown) } else { Bus::Slow };
            let is_positive = partner[i].is_some_and(|p| p.1);
            let partner = partner[i].map(|p| p.0);
            Net {
                kind,
                bus,
                partner,
                is_positive,
                line: line[i],
                ohms: (kind == NetKind::Signal)
                    .then(|| self.wanted(net, bus, partner.is_some()))
                    .flatten(),
                volts: (kind == NetKind::Supply)
                    .then(|| words::volts(&self.board.nets[i]))
                    .flatten(),
                amps: feeds::most(&feeds[i]),
                feeds: feeds[i].iter().map(|f| f.0.clone()).collect(),
            }
        });
        Intent { nets: nets.collect(), lines, memories, chains, doubts }
    }

    /// What looks like a memory without being one of `memories`.
    fn doubts(&self, memories: &[Memory]) -> Vec<Doubt> {
        /// Fewer nets than this could be anything.
        const FEW: usize = 8;
        let mut out = Vec::new();
        for (i, part) in self.roles.parts.iter().enumerate().filter(|(_, p)| p.kind == Kind::Chip) {
            let is_used = part.pads.iter().filter(|p| self.is_signal(p.net)).count() >= FEW;
            let is_found = memories.iter().any(|m| m.part == i as u32);
            if let Some(kind) = self.called(i).filter(|_| is_used && !is_found) {
                out.push(Doubt::Chip(i as u32, kind));
            }
        }
        let is_named = |n: &NetId| self.is_signal(*n) && Words::of_net(&self.board.nets[n.0 as usize]).is_ddr();
        let named: Vec<NetId> = (0..self.board.nets.len() as u32).map(NetId).filter(is_named).collect();
        if out.is_empty() && memories.is_empty() && named.len() >= FEW {
            let mut count: HashMap<u32, usize> = HashMap::new();
            for &net in &named {
                let mut parts: Vec<u32> = self.pads(net).iter().map(|r| r.part).collect();
                parts.sort_unstable();
                parts.dedup();
                parts.into_iter().for_each(|p| *count.entry(p).or_default() += 1);
            }
            let mut parts: Vec<u32> = count.into_iter().filter(|c| 3 * c.1 > named.len()).map(|c| c.0).collect();
            parts.sort_unstable();
            out.push(Doubt::Nets(named[0], named.len(), parts));
        }
        out
    }

    /// The kind of memory that a part is by its own name.
    fn called(&self, part: usize) -> Option<MemoryKind> {
        let f = &self.board.footprints[part];
        find::memory_chip(&Words::of(&format!("{} {}", f.lib_id, f.value())))
    }

    /// Memories that have a net of their own at enough of their pins.
    fn memories(&self) -> Vec<Memory> {
        let parts = self.roles.parts.iter().enumerate();
        let parts = parts.filter(|(_, p)| matches!(p.kind, Kind::Chip | Kind::Connector));
        let found = parts.filter_map(|(i, part)| {
            let pins: Vec<(u32, &str, NetId)> = part.pads.iter().zip(0..).map(|(p, pad)| {
                let net = if self.is_signal(p.net) { p.net } else { NetId::NONE };
                (pad, p.function.as_str(), net)
            }).collect();
            memory::find(i as u32, &pins, self.called(i).is_some())
        });
        found.collect()
    }

    /// The other net of each pair, and whether the net itself is the positive one.
    fn partners(&self, memories: &[Memory]) -> Vec<Option<(NetId, bool)>> {
        let names = &self.board.nets;
        let by_name: HashMap<&str, u32> =
            names.iter().enumerate().map(|(i, n)| (n.as_str(), i as u32)).collect();
        let mut out = vec![None; names.len()];
        let at_memories: HashMap<NetId, (NetId, bool)> = memories.iter().flat_map(|m| {
            m.pins.iter().filter_map(|p| Some((p.net, (m.partner(p)?.net, p.is_positive?))))
        }).collect();
        for (i, name) in names.iter().enumerate() {
            let net = NetId(i as u32);
            if !self.is_signal(net) {
                continue;
            }
            let as_kicad = self.rules.coupled_net(net).map(|other| (other, is_positive(name)));
            let found = as_kicad.or_else(|| {
                let (_, other, positive) = words::pair_name(name)?;
                Some((NetId(*by_name.get(other.as_str())?), positive))
            });
            let found = at_memories.get(&net).copied().or(found);
            out[i] = found.filter(|(other, _)| self.is_signal(*other));
        }
        // Nets that KiCad named after a pin have the partner that the pin has.
        for part in &self.roles.parts {
            if !matches!(part.kind, Kind::Chip | Kind::Connector) {
                continue;
            }
            for a in &part.pads {
                if a.function.is_empty()
                    || !self.is_signal(a.net)
                    || out[a.net.0 as usize].is_some()
                {
                    continue;
                }
                let kicad = ecad_rules::pair_name(&a.function);
                let Some((_, other, positive)) = words::pair_name(&a.function).or(kicad) else {
                    continue;
                };
                let is_known = find::pair_bus(&Words::of(&a.function), &Pins::default())
                    .is_some_and(|b| b != Bus::Slow);
                let b = part.pads.iter().find(|b| b.function == other && b.net != a.net);
                let Some(b) = b.filter(|b| {
                    is_known && self.is_signal(b.net) && out[b.net.0 as usize].is_none()
                }) else {
                    continue;
                };
                out[a.net.0 as usize] = Some((b.net, positive));
                out[b.net.0 as usize] = Some((a.net, !positive));
            }
        }
        // A partner must see it the same way.
        for i in 0..out.len() {
            if let Some((other, _)) = out[i]
                && out[other.0 as usize].map(|p: (NetId, bool)| p.0) != Some(NetId(i as u32))
            {
                out[i] = None;
            }
        }
        out
    }

    /// Nets at the switching pins of regulators.
    fn switching(&self) -> Vec<NetId> {
        let bonds = self.roles.bonds.iter().filter(|b| b.kind == BondKind::Switching);
        let mut nets: Vec<NetId> =
            bonds.map(|b| self.roles.pad(b.to).net).filter(|&n| self.is_signal(n)).collect();
        nets.sort_unstable();
        nets.dedup();
        nets
    }

    /// Joins nets that carry the same signal. Gives the line of each net, and the nets of each line.
    fn lines(
        &self,
        partner: &[Option<(NetId, bool)>],
        switching: &[NetId],
    ) -> (Vec<u32>, Vec<Vec<NetId>>) {
        let count = self.board.nets.len();
        let mut root: Vec<u32> = (0..count as u32).collect();
        fn top(root: &mut [u32], mut i: u32) -> u32 {
            while root[i as usize] != i {
                root[i as usize] = root[root[i as usize] as usize];
                i = root[i as usize];
            }
            i
        }
        let passes = |net: NetId| {
            self.is_signal(net) && self.pads(net).len() <= BRANCHES && !switching.contains(&net)
        };
        for (i, part) in self.roles.parts.iter().enumerate() {
            let is_series = match part.kind {
                Kind::Resistor => part.value.is_some_and(|v| v <= SERIES),
                Kind::Capacitor
                | Kind::Ferrite
                | Kind::Jumper
                | Kind::NetTie
                | Kind::Fuse
                | Kind::Transformer
                | Kind::Inductor => true,
                _ => false,
            };
            if !is_series {
                continue;
            }
            for pad in 0..part.pads.len() as u32 {
                let r = PadRef { part: i as u32, pad };
                let Some(o) = self.roles.other_side(r) else { continue };
                let (a, b) = (self.roles.pad(r).net, self.roles.pad(o).net);
                // A resistor between the lines of a pair ends it.
                let ends_pair = partner[a.0 as usize].is_some_and(|p| p.0 == b);
                if a < b && passes(a) && passes(b) && !ends_pair {
                    let (a, b) = (top(&mut root, a.0), top(&mut root, b.0));
                    root[a.max(b) as usize] = a.min(b);
                }
            }
        }
        let mut place = vec![u32::MAX; count];
        let mut line = vec![0; count];
        let mut lines: Vec<Vec<NetId>> = Vec::new();
        for i in 0..count as u32 {
            let t = top(&mut root, i) as usize;
            if place[t] == u32::MAX {
                place[t] = lines.len() as u32;
                lines.push(Vec::new());
            }
            line[i as usize] = place[t];
            lines[place[t] as usize].push(NetId(i));
        }
        (line, lines)
    }

    /// Behind series resistors a pair is still a pair, even if the nets there have no such names.
    fn pass_partners_on(
        &self,
        partner: &mut [Option<(NetId, bool)>],
        line: &[u32],
        lines: &[Vec<NetId>],
    ) {
        for i in 0..partner.len() {
            let Some((other, positive)) = partner[i] else { continue };
            let (here, there) = (line[i], line[other.0 as usize]);
            if !positive || here == there {
                continue;
            }
            for &a in &lines[here as usize] {
                if partner[a.0 as usize].is_some() {
                    continue;
                }
                let free = lines[there as usize].iter().filter(|b| partner[b.0 as usize].is_none());
                let shared = |b: NetId| {
                    let on = |n: NetId, part: u32| self.pads(n).iter().any(|r| r.part == part);
                    self.pads(a)
                        .iter()
                        .filter(|r| on(b, r.part) && !self.roles.part(**r).kind.is_passive())
                        .count()
                };
                let best = free.map(|&b| (shared(b), b)).max_by_key(|b| b.0).filter(|b| b.0 > 0);
                if let Some((_, b)) = best {
                    partner[a.0 as usize] = Some((b, true));
                    partner[b.0 as usize] = Some((a, false));
                }
            }
        }
    }

    fn pins(&self, net: NetId) -> Pins {
        let mut out = Pins::default();
        if !self.is_signal(net) {
            return out;
        }
        for &r in self.pads(net) {
            let part = self.roles.part(r);
            let f = &self.board.footprints[r.part as usize];
            let about = || Words::of(&format!("{} {}", f.lib_id, f.value()));
            // Pins of FPGAs such as `IO_L3P_T0_DQS_34` tell what they could be used for, not what they are.
            let function = &self.roles.pad(r).function;
            let function = Words::of(if function.starts_with("IO_") { "" } else { function });
            match part.kind {
                Kind::Chip => {
                    out.chips.push(function);
                    out.chip_parts.push(about());
                }
                Kind::Connector => {
                    out.sockets.push(function);
                    out.socket_parts.push(about());
                }
                _ => {}
            }
        }
        out
    }

    /// Nets at crystals, and those that oscillators drive.
    fn crystals(&self) -> Vec<(NetId, Bus)> {
        let mut out = Vec::new();
        for (i, part) in
            self.roles.parts.iter().enumerate().filter(|(_, p)| p.kind == Kind::Crystal)
        {
            let is_oscillator = part.pads.iter().any(|p| self.roles.kind(p.net) == NetKind::Supply);
            let value = self.board.footprints[i].value().to_uppercase();
            let is_slow =
                value.contains("KHZ") || value.contains("32.768") || value.contains("32768");
            let bus = match is_oscillator {
                true if is_slow => Bus::Slow,
                true => Bus::Clock,
                false => Bus::Crystal,
            };
            let drives = |p: &&ecad_roles::Pad| {
                let f = Words::of(&p.function);
                self.is_signal(p.net)
                    && !(is_oscillator
                        && f.any(&["EN", "OE", "ST", "STBY", "VCTL", "VC", "VCON", "TRI"]))
            };
            out.extend(part.pads.iter().filter(drives).map(|p| (p.net, bus)));
        }
        out
    }

    /// The nets of a line, and both lines of a pair, carry the same.
    fn share(
        &self,
        bus: &mut [Option<Bus>],
        partner: &[Option<(NetId, bool)>],
        lines: &[Vec<NetId>],
    ) {
        for line in lines {
            let mut all: Vec<NetId> = line.clone();
            all.extend(line.iter().filter_map(|n| partner[n.0 as usize]).map(|p| p.0));
            let known = all.iter().filter_map(|n| bus[n.0 as usize]);
            let rank = |b: &Bus| (b.is_general(), b.needs().edge as u32);
            let Some(mut best) = known.min_by_key(rank) else { continue };
            if best == Bus::Usb2 && all.iter().any(|&n| self.has_full_speed_chip(n)) {
                best = Bus::UsbFull;
            }
            if best == Bus::Clock && all.iter().any(|n| partner[n.0 as usize].is_some()) {
                best = Bus::ClockPair;
            }
            all.iter().for_each(|n| bus[n.0 as usize] = Some(best));
        }
    }

    fn has_full_speed_chip(&self, net: NetId) -> bool {
        self.pads(net).iter().any(|r| {
            let f = &self.board.footprints[r.part as usize];
            self.roles.part(*r).kind == Kind::Chip && find::is_full_speed(f.value(), &f.lib_id)
        })
    }

    fn wanted(&self, net: NetId, bus: Bus, is_pair: bool) -> Option<Wanted> {
        let class = self.rules.net_class(net);
        for part in &class.parts {
            // `50ohm` on a pair is meant for each line on its own.
            if let Some(ohms) = ohms_in(part).filter(|&o| (o >= 70.0) == is_pair) {
                // Makers promise ten per cent. A bus may take more.
                let bus = if is_pair { bus.needs().pair } else { bus.needs().single };
                let from = bus.map_or(f64::MAX, |b| b.from).min(ohms * 0.9);
                let to = bus.map_or(0.0, |b| b.to).max(ohms * 1.1);
                let ohms = Ohms { ohms, from, to };
                return Some(Wanted { ohms, source: Source::Class(part.clone()) });
            }
        }
        let needs = bus.needs();
        let mut ohms = if is_pair { needs.pair } else { needs.single };
        // Lines of a pair that each have 50 ohms make up to 100 together.
        let alone = class.parts.iter().filter_map(|part| ohms_in(part)).find(|&o| is_pair && o < 70.0);
        if let (Some(ohms), Some(alone)) = (&mut ohms, alone) {
            ohms.to = ohms.to.max(2.2 * alone);
        }
        ohms.map(|ohms| Wanted { ohms, source: Source::Bus(bus) })
    }

}

fn is_positive(name: &str) -> bool {
    ecad_rules::pair_name(name).is_some_and(|p| p.2)
}

/// The impedance in the name of a net class: `90Ohm-diff_USB`, `zse_50r`, `DIFF100`.
fn ohms_in(class: &str) -> Option<f64> {
    let name = class.to_uppercase();
    let is_digit = |c: char| c.is_ascii_digit();
    let mut rest = name.as_str();
    while let Some(at) = rest.find(is_digit) {
        let before = rest[..at].trim_end_matches(['_', '-', ' ', '=']);
        let digits = rest[at..].len() - rest[at..].trim_start_matches(is_digit).len();
        let number: f64 = rest[at..at + digits].parse().ok()?;
        let after = rest[at + digits..].trim_start_matches(['_', '-', ' ']);
        let ends = |w: &str| {
            after
                .strip_prefix(w)
                .is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_alphanumeric()))
        };
        let says_ohms = after.starts_with("OHM") || after.starts_with('Ω') || ends("R");
        let says_kind =
            ["DIFF", "Z", "Z0", "ZDIFF", "ZSE", "IMP", "SE"].iter().any(|w| before.ends_with(w));
        if (25.0..=150.0).contains(&number) && (says_ohms || says_kind) {
            return Some(number);
        }
        rest = &rest[at + digits..];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_impedances() {
        for (name, ohms) in [
            ("90Ohm-diff_USB_2.0", Some(90.0)),
            ("zse_50r", Some(50.0)),
            ("100ohm", Some(100.0)),
            ("DIFF_90", Some(90.0)),
            ("USB 90 Ω", Some(90.0)),
            ("DDR4_BYTE0", None),
            ("Default", None),
            ("5V", None),
            ("pwr", None),
            ("Z50", Some(50.0)),
        ] {
            assert_eq!(ohms_in(name), ohms, "{name}");
        }
    }
}
