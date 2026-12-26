//! Which nets belong together through copper and parts, which of these circuits carry the mains, and which
//! parts stand between two of them.
//!
//! Two nets are in one circuit if current can flow from one to the other. Parts that isolate join only the
//! pins of each side, so what is left apart in the end is what has to stay apart on the board.

use crate::{Kind, Need};
use ecad_board::{Board, Footprint, Layer, NetId};
use ecad_geom::{MM, Nm, Pt};
use ecad_intent::Intent;
use ecad_roles::{Kind as PartKind, Part, Roles};
use ecad_rules::{NoShapes, Rules};
use ecad_shape::Shape;
use std::collections::{BTreeMap, BTreeSet};

/// The voltage that the mains are taken for if nothing says another: 230 and 240 V.
pub(crate) const USUAL: f64 = 250.0;
/// Less than this between two circuits is no danger to people, IEC 62368-1 and others.
const HARMLESS: f64 = 50.0;
/// Transformers with less between their two sides are for signals: they isolate nothing on purpose.
const SIGNAL: Nm = 2 * MM;
/// Capacitors and resistors across an isolation have at least this between their pads (size 1206).
const SMALL: Nm = MM * 3 / 2;
/// What a project can say itself, as text variables: the volts of the mains, and those between other
/// isolated circuits.
pub const MAINS_VOLTS: &str = "MAINS_VOLTS";
pub const ISOLATION_VOLTS: &str = "ISOLATION_VOLTS";
/// Resistors above this bridge an isolation on purpose, to let charge flow off.
const BLEEDER: f64 = 0.9e6;

/// What a circuit carries.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Carries {
    /// The mains. `is_sure`: not if only a relay or the like switches something that nobody named.
    Mains { volts: f64, is_sure: bool },
    Earth,
    Low,
}

#[derive(Clone, Debug)]
pub struct Circuit {
    pub nets: BTreeSet<NetId>,
    pub carries: Carries,
}

/// A part that keeps two circuits apart.
#[derive(Clone, Debug)]
pub struct Barrier {
    /// Its place in the footprints of the board.
    pub part: u32,
    pub reference: String,
    pub what: &'static str,
    /// The pads of each side, by their places in the footprint.
    pub sides: [Vec<u32>; 2],
    /// A net of each side.
    pub nets: [NetId; 2],
}

/// The circuits of a board.
#[derive(Clone, Debug, Default)]
pub struct Circuits {
    pub all: Vec<Circuit>,
    pub barriers: Vec<Barrier>,
    /// Those that do not keep anything apart, as both sides are joined elsewhere.
    pub bridged: Vec<Barrier>,
    /// The wires of the mains, from where they come in to the first part that changes them: all nets of one
    /// wire together, as a fuse or a switch only opens it.
    pub wires: Vec<BTreeSet<NetId>>,
    /// The voltage between isolated circuits that are not on the mains. `None` if it is harmless.
    pub between: Option<f64>,
    /// Whether the project says it.
    pub is_told: bool,
    of_net: Vec<Option<u32>>,
}

impl Circuits {
    pub fn of(&self, net: NetId) -> Option<&Circuit> {
        self.index(net).map(|i| &self.all[i])
    }

    pub fn index(&self, net: NetId) -> Option<usize> {
        self.of_net.get(net.0 as usize).copied().flatten().map(|i| i as usize)
    }

    pub fn is_mains(&self, net: NetId) -> bool {
        self.of(net).is_some_and(|c| matches!(c.carries, Carries::Mains { .. }))
    }

    /// The circuits on both sides of a part.
    pub fn ends(&self, b: &Barrier) -> [Option<usize>; 2] {
        b.nets.map(|n| self.index(n))
    }

    /// What two nets need between them, if that is more than usual. The same as the rules of [`crate::gaps`].
    pub fn need(&self, a: NetId, b: NetId) -> Option<Need> {
        if a == b {
            return None;
        }
        let volts = self.mains().unwrap_or(USUAL);
        let wire = |n: NetId| self.wires.iter().position(|w| w.contains(&n));
        let is_earth = |n: NetId| self.of(n).is_some_and(|c| c.carries == Carries::Earth);
        let need = |kind: Kind, volts: f64| Some(Need::new(kind, volts));
        match (self.is_mains(a), self.is_mains(b)) {
            (true, true) if wire(a).is_some() && wire(b).is_some() && wire(a) != wire(b) => need(Kind::Lines, volts),
            (true, false) | (false, true) if is_earth(a) || is_earth(b) => need(Kind::Basic, volts),
            (true, false) | (false, true) => need(Kind::Reinforced, volts),
            _ => {
                let (a, b) = (self.index(a)?, self.index(b)?);
                let is_apart = a != b && self.apart().is_superset(&[a, b].into());
                let kind = if self.is_told { Kind::Told } else { Kind::Unknown };
                self.between.filter(|_| is_apart).and_then(|volts| need(kind, volts))
            }
        }
    }

    /// The circuits at the parts that isolate, and all on the mains.
    pub(crate) fn apart(&self) -> BTreeSet<usize> {
        let mut out: BTreeSet<usize> = self.barriers.iter().flat_map(|b| self.ends(b)).flatten().collect();
        out.extend((0..self.all.len()).filter(|&i| matches!(self.all[i].carries, Carries::Mains { .. })));
        out
    }

    /// The voltage of the mains, if there are any.
    pub fn mains(&self) -> Option<f64> {
        let volts = self.all.iter().filter_map(|c| match c.carries {
            Carries::Mains { volts, .. } => Some(volts),
            _ => None,
        });
        volts.reduce(f64::max)
    }
}

/// All that is written about a part, in capitals.
fn names(f: &Footprint) -> String {
    let fields = ["Description", "Sim.Name", "MPN", "Keywords"].iter().filter_map(|n| f.field(n));
    let all: Vec<&str> = [f.value(), f.lib_id.as_str()].into_iter().chain(fields).collect();
    all.join(" ").to_uppercase()
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty())
}

fn has(text: &str, parts: &[&str]) -> bool {
    parts.iter().any(|p| text.contains(p))
}

/// Whether a word of the text begins like one of these.
fn begins(text: &str, starts: &[&str]) -> bool {
    text.split([' ', ':', '_', ',', '/']).any(|w| starts.iter().any(|s| w.starts_with(s)))
}

/// The name of a net without its sheets. Names made up from a pin say nothing.
fn own_name(name: &str) -> Option<String> {
    let made_up = name.contains("Net-(") || name.starts_with("unconnected-(") || name.is_empty();
    (!made_up).then(|| name.rsplit('/').next().unwrap_or("").to_uppercase())
}

/// The volts in a word such as `230V`, `230VAC` or `AC230V`, if it can only be the mains.
fn mains_volts(text: &str) -> Option<f64> {
    words(text).find_map(|w| {
        let is_ac = w.contains("AC");
        let digits: String = w.trim_start_matches("AC").chars().take_while(char::is_ascii_digit).collect();
        let rest = w.trim_start_matches("AC").get(digits.len()..)?;
        let volts: f64 = digits.parse().ok()?;
        let is_one = matches!(rest, "V" | "VAC" | "VRMS") && ([100.0, 110.0, 115.0, 120.0, 220.0, 230.0, 240.0, 380.0, 400.0, 415.0].contains(&volts) || is_ac && volts >= 85.0);
        is_one.then_some(volts)
    })
}

/// Whether a name can only be that of a wire of the mains.
fn is_mains_name(name: &str) -> bool {
    let sure = ["MAINS", "NEUTRAL", "ACL", "ACN", "ACLINE", "HOTAC", "ACHOT"];
    let own: Vec<&str> = words(name).collect();
    let is_about = own.iter().any(|w| ["DET", "DETECT", "SENSE", "OK", "EN", "ZC", "ZERO", "FAIL", "GOOD", "ADC", "MEAS"].contains(w));
    let pair = own.windows(2).any(|w| w[0] == "AC" && ["L", "N", "LINE", "LIVE", "HOT", "IN"].contains(&w[1]) || w[1] == "AC" && ["L", "N", "LINE", "LIVE", "HOT"].contains(&w[0]));
    !is_about && (own.iter().any(|w| sure.contains(w)) || pair || mains_volts(name).is_some_and(|_| own.iter().any(|w| w.contains("AC")) || own.len() == 1))
}

/// Names that a wire of the mains has beside another one.
fn is_line(name: &str) -> bool {
    matches!(name, "L" | "L1" | "L2" | "L3" | "LINE" | "LIVE" | "PHASE" | "HOT")
}

fn is_neutral(name: &str) -> bool {
    matches!(name, "N" | "NEUTRAL" | "N_IN" | "N1")
}

fn is_earth(name: &str) -> bool {
    let own: Vec<&str> = words(name).collect();
    matches!(own[..], ["PE"] | ["EARTH"] | ["EARTH", "PROTECTIVE"] | ["PROTECTIVE", "EARTH"] | ["CHASSIS"] | ["GNDPE"] | ["PEN"] | ["FG"])
}

/// What a pin of a power module is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pin {
    Mains,
    In,
    Out,
    Other,
}

fn pin(name: &str) -> Pin {
    let plain: String = name.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric() || "+-".contains(*c)).collect();
    match plain.as_str() {
        "ACL" | "ACN" | "AC" | "L" | "N" | "AC1" | "AC2" | "VACL" | "VACN" | "ACINL" | "ACINN" | "LINE" | "NEUTRAL" | "ACIN" => Pin::Mains,
        "+VIN" | "VIN+" | "+IN" | "IN+" | "+VI" | "VI+" | "-VIN" | "VIN-" | "-IN" | "IN-" | "-VI" | "VI-" | "VIN" => Pin::In,
        "+VOUT" | "VOUT+" | "+OUT" | "OUT+" | "+VO" | "VO+" | "DC+" | "+DC" | "+VDC" | "-VOUT" | "VOUT-" | "-OUT" | "OUT-" | "-VO"
        | "VO-" | "DC-" | "-DC" | "-VDC" | "COM" | "COMMON" | "0V" | "VOUT" | "VOUT1" | "VOUT2" | "+V" | "-V" | "+V1" | "+V2" | "-V1" | "-V2" => Pin::Out,
        _ => Pin::Other,
    }
}

const OPTO: [&str; 26] = [
    "PC817", "PC81", "PC82", "PC84", "PC12", "LTV-", "LTV8", "EL81", "EL817", "4N2", "4N3", "6N13", "TLP", "HCPL", "ACPL", "ACNW", "FOD",
    "MOC3", "MOC2", "CNY17", "SFH6", "VO6", "IL30", "H11", "TIL11", "ASSR",
];
const ISOLATORS: [&str; 17] = [
    "ADUM", "ISO1", "ISO3", "ISO5", "ISO6", "ISO7", "ISOW", "SI86", "SI84", "SI80", "SI82", "SI83", "MAX1493", "MAX1494", "IL71", "NSI8", "CA-IS",
];

/// The two sides of a part that isolates, with what it is.
fn sides(board: &Board, roles: &Roles, intent: &Intent, i: usize) -> Option<(&'static str, [Vec<u32>; 2])> {
    let (f, p) = (&board.footprints[i], &roles.parts[i]);
    let about = names(f);
    let pads = || (0..).zip(&p.pads).filter(|(_, p)| !p.number.is_empty());
    if pads().map(|p| &p.1.number).collect::<BTreeSet<_>>().len() < 4 {
        return None;
    }
    if let Some(own) = ecad_bench::sides(board, roles, intent, i as u32) {
        let mut pads = own.pads.iter().map(|s| s.iter().map(|r| r.pad).collect::<Vec<u32>>());
        let (what, sides) = match (own.mains, p.kind) {
            (Some(_), _) => ("power supply", [pads.next()?, pads.next()?]),
            (_, PartKind::Relay) => ("relay", [pads.next()?, pads.next()?]),
            _ => ("isolated converter", [pads.next()?, pads.next()?]),
        };
        return Some((what, sides));
    }
    let by_pin = |first: Pin| {
        let is_first = |p: &ecad_roles::Pad| pin(&p.function) == first;
        let of = |want: bool| pads().filter(|(_, p)| is_first(p) == want && !is_foot(&p.function)).map(|p| p.0).collect::<Vec<u32>>();
        [of(true), of(false)]
    };
    let count = |kind: Pin| pads().filter(|(_, p)| pin(&p.function) == kind).count();
    if count(Pin::Mains) >= 2 && count(Pin::Out) >= 2 {
        return Some(("power supply", by_pin(Pin::Mains)));
    }
    if matches!(p.kind, PartKind::Connector | PartKind::Switch | PartKind::Shield) {
        return None;
    }
    if count(Pin::In) >= 2 && count(Pin::Out) >= 2 && has(&about, &["ISOLAT", "CONVERTER_DCDC"]) {
        return Some(("isolated converter", by_pin(Pin::In)));
    }
    let what = if has(&about, &["OPTOCOUPL", "OPTO-COUPL", "OPTOISOLAT", "PHOTOCOUPL", "PHOTOTRIAC", "OPTOTRIAC", "SOLID STATE RELAY"]) || begins(&about, &OPTO) {
        "optocoupler"
    } else if has(&about, &["DIGITAL ISOLATOR", "GALVANIC", "ISOLATED GATE", "ISOLATED CAN", "ISOLATED RS", "ISOLATED AMPL", "ISOLATION AMPL"]) || begins(&about, &ISOLATORS) {
        "isolator"
    } else if p.kind == PartKind::Transformer && !has(&about, &["CHOKE", "COMMON MODE", "COMMON-MODE", "COMMON_MODE", "BALUN"]) {
        "transformer"
    } else {
        return None;
    };
    let sides = rows(p)?;
    (what != "transformer" || apart(f, &sides) >= SIGNAL).then_some((what, sides))
}

/// The copper of a pad.
pub(crate) fn pad_shapes(f: &Footprint, i: u32) -> Vec<Shape> {
    let p = &f.pads[i as usize];
    ecad_shape::item::pad_copper(p, p.stack.on(Layer::F_CU), 5_000)
}

/// How far the copper of the pads of two sides is apart.
pub(crate) fn apart(f: &Footprint, [a, b]: &[Vec<u32>; 2]) -> Nm {
    let shapes = |side: &[u32]| -> Vec<Shape> { side.iter().flat_map(|&i| pad_shapes(f, i)).collect() };
    let (a, b) = (shapes(a), shapes(b));
    let is_near = |by: Nm| a.iter().any(|a| b.iter().any(|b| a.touches(b, by)));
    // Shapes only tell whether they are nearer than something.
    let (mut low, mut high) = (0, 50 * MM);
    if !is_near(high) {
        return high;
    }
    while high - low > 1_000 {
        let middle = low + (high - low) / 2;
        if is_near(middle) { high = middle } else { low = middle }
    }
    low
}

/// Pins for protective earth on a part.
fn is_foot(function: &str) -> bool {
    is_earth(&function.to_uppercase())
}

/// The two rows of pads that are furthest apart.
fn rows(p: &Part) -> Option<[Vec<u32>; 2]> {
    let split = |of: &dyn Fn(Pt) -> i32| {
        let mut at: Vec<(i32, u32)> = (0..).zip(&p.pads).filter(|(_, p)| !p.number.is_empty()).map(|(i, p)| (of(p.at), i)).collect();
        at.sort_unstable();
        let widest = (1..at.len()).max_by_key(|&k| at[k].0 - at[k - 1].0)?;
        let gap = at[widest].0 - at[widest - 1].0;
        let side = |s: &[(i32, u32)]| s.iter().map(|a| a.1).collect::<Vec<u32>>();
        Some((gap, [side(&at[..widest]), side(&at[widest..])]))
    };
    let (x, y) = (split(&|p| p.x)?, split(&|p| p.y)?);
    let (_, best) = if x.0 >= y.0 { x } else { y };
    // Pin 1 is on the first side.
    let has_first = |s: &[u32]| s.iter().any(|&i| p.pads[i as usize].number == "1");
    let [a, b] = best;
    Some(if has_first(&b) { [b, a] } else { [a, b] })
}

/// Sets of nets that current flows between.
struct Joined(Vec<u32>);

impl Joined {
    fn root(&mut self, mut i: u32) -> u32 {
        while self.0[i as usize] != i {
            self.0[i as usize] = self.0[self.0[i as usize] as usize];
            i = self.0[i as usize];
        }
        i
    }

    fn join(&mut self, nets: impl IntoIterator<Item = NetId>) {
        let mut first = None;
        for net in nets.into_iter().filter(|n| *n != NetId::NONE) {
            let root = self.root(net.0);
            match first {
                Some(first) => self.0[root as usize] = first,
                None => first = Some(root),
            }
        }
    }
}

/// Finds the circuits of a board. It may still have no copper.
pub fn circuits(board: &Board, roles: &Roles) -> Circuits {
    let intent = Intent::of(board, roles, &Rules::load(board, &NoShapes));
    let own: Vec<Option<String>> = board.nets.iter().map(|n| own_name(n)).collect();
    let name = |n: NetId| -> &str { own.get(n.0 as usize).and_then(|n| n.as_deref()).unwrap_or("") };
    let earth: BTreeSet<NetId> = (0..board.nets.len() as u32).map(NetId).filter(|n| is_earth(name(*n))).collect();
    // The nets as they are on the board, also those that end at one part.
    let net = |i: usize, pad: u32| board.footprints[i].pads[pad as usize].net;
    let live = |n: &NetId| *n != NetId::NONE && !earth.contains(n);

    let count = board.footprints.len();
    let mut joined = Joined((0..board.nets.len().max(1) as u32).collect());
    let mut found = Vec::new();
    let mut late = Vec::new();
    for i in 0..count {
        let part = &roles.parts[i];
        if let Some((what, sides)) = sides(board, roles, &intent, i) {
            for side in &sides {
                joined.join(side.iter().map(|&p| net(i, p)).filter(live));
            }
            found.push(Barrier { part: i as u32, reference: part.reference.clone(), what, sides, nets: [NetId::NONE; 2] });
            continue;
        }
        use PartKind::{Capacitor, Connector, Fiducial, Graphic, MountingHole, Resistor, Shield, TestPoint};
        match part.kind {
            Connector | MountingHole | TestPoint | Shield | Fiducial | Graphic => {}
            Capacitor => late.push(i),
            Resistor if part.value.is_some_and(|v| v >= BLEEDER) => late.push(i),
            _ => joined.join((0..part.pads.len() as u32).map(|p| net(i, p)).filter(live)),
        }
    }
    // Capacitors pass what changes, so they join, unless they were put across an isolation on purpose.
    let ends = |joined: &mut Joined, b: &Barrier| {
        b.sides.each_ref().map(|s| s.iter().map(|&p| net(b.part as usize, p)).filter(|n| live(n)).map(|n| joined.root(n.0)).collect::<BTreeSet<u32>>())
    };
    let kept: Vec<[BTreeSet<u32>; 2]> = found.iter().map(|b| ends(&mut joined, b)).collect();
    for i in late {
        let nets: Vec<NetId> = (0..roles.parts[i].pads.len() as u32).map(|p| net(i, p)).filter(live).collect();
        let roots: Vec<u32> = nets.iter().map(|n| joined.root(n.0)).collect();
        // One as small as those in the way of a signal was not made for it.
        let count = roles.parts[i].pads.len() as u32;
        let is_made_for_it = count == 2 && apart(&board.footprints[i], &[vec![0], vec![1]]) >= SMALL;
        let is_across = |k: &[BTreeSet<u32>; 2]| roots.iter().any(|r| k[0].contains(r)) && roots.iter().any(|r| k[1].contains(r));
        if !(is_made_for_it && kept.iter().any(is_across)) {
            joined.join(nets);
        }
    }

    // Each net that something is on, in its circuit.
    let mut groups: BTreeMap<u32, BTreeSet<NetId>> = BTreeMap::new();
    for f in &board.footprints {
        for n in f.pads.iter().map(|p| p.net).filter(live) {
            groups.entry(joined.root(n.0)).or_default().insert(n);
        }
    }
    let seeds = seeds(board, roles, &found, &name);
    let told = |key: &str| told(board, key);
    let volts = told(MAINS_VOLTS).unwrap_or_else(|| volts(board, &own));
    let mut all: Vec<Circuit> = Vec::new();
    for nets in groups.into_values() {
        let is_mains = nets.iter().any(|n| seeds.contains(n));
        let carries = if is_mains {
            Carries::Mains { volts, is_sure: true }
        } else if volts > HARMLESS && is_switched(board, roles, &found, &nets, &name) {
            Carries::Mains { volts, is_sure: false }
        } else {
            Carries::Low
        };
        all.push(Circuit { nets, carries });
    }
    let has_mains = |all: &[Circuit]| all.iter().any(|c| matches!(c.carries, Carries::Mains { .. }));
    if has_mains(&all) {
        beside_mains(board, roles, &mut all, volts);
    }
    all.extend(earth.iter().map(|&n| Circuit { nets: [n].into(), carries: Carries::Earth }));

    let mut out = Circuits { of_net: vec![None; board.nets.len()], all, ..Circuits::default() };
    for (i, c) in (0..).zip(&out.all) {
        c.nets.iter().for_each(|n| out.of_net[n.0 as usize] = Some(i));
    }
    for mut b in found {
        let sides = ends(&mut joined, &b);
        b.nets = b.sides.each_ref().map(|s| s.iter().map(|&p| net(b.part as usize, p)).find(live).unwrap_or(NetId::NONE));
        let is_used = sides.iter().all(|s| !s.is_empty());
        if is_used && sides[0].is_disjoint(&sides[1]) {
            out.barriers.push(b);
        } else if is_used {
            out.bridged.push(b);
        }
    }
    let between = told(ISOLATION_VOLTS);
    out.is_told = between.is_some();
    out.between = Some(between.unwrap_or(USUAL)).filter(|v| *v > HARMLESS);
    out.wires = wires(board, roles, &out);
    out
}

/// A voltage that the project tells as a text variable, such as `230` or `230 V`.
fn told(board: &Board, key: &str) -> Option<f64> {
    let (_, text) = board.project.variables.iter().find(|v| v.0 == key)?;
    let number = text.trim().trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == ' ');
    number.replace(',', ".").parse().ok().filter(|v: &f64| v.is_finite() && *v >= 0.0)
}

/// Reads the name of a net.
type Name<'a> = &'a dyn Fn(NetId) -> &'a str;

/// Nets that surely carry the mains.
fn seeds<'a>(board: &'a Board, roles: &Roles, barriers: &[Barrier], name: Name<'a>) -> BTreeSet<NetId> {
    // `AC_N` beside `AC_P` is half of a fast pair with capacitors in it.
    let all: BTreeSet<&str> = board.nets.iter().map(|n| n.as_str()).collect();
    let is_paired = |n: NetId| board.nets[n.0 as usize].strip_suffix('N').is_some_and(|s| all.contains(format!("{s}P").as_str()));
    let mut out: BTreeSet<NetId> = (1..board.nets.len() as u32).map(NetId).filter(|n| is_mains_name(name(*n)) && !is_paired(*n)).collect();
    for b in barriers.iter().filter(|b| b.what == "power supply") {
        out.extend(b.sides[0].iter().map(|&p| board.footprints[b.part as usize].pads[p as usize].net));
    }
    for (f, p) in board.footprints.iter().zip(&roles.parts) {
        let nets = || f.pads.iter().map(|p| p.net).filter(|n| *n != NetId::NONE);
        // `L` and `N` alone could be anything, but not both on one part.
        if nets().any(|n| is_line(name(n))) && nets().any(|n| is_neutral(name(n))) {
            out.extend(nets().filter(|n| is_line(name(*n)) || is_neutral(name(*n))));
        }
        let about = names(f);
        let is_inlet = p.kind == PartKind::Connector
            && (has(&about, &["IEC_60320", "IEC60320", "MAINS", "WALL_PLUG", "POWER_INLET"]) || begins(&about, &["C14", "NEMA"]));
        // What a transformer takes is on its first side, if it says that it is for the mains.
        let is_primary = p.kind == PartKind::Transformer && mains_volts(&about).is_some();
        if is_inlet {
            out.extend(p.pads.iter().zip(&f.pads).filter(|(p, _)| !is_foot(&p.function) && p.number != "3").map(|(_, p)| p.net));
        } else if is_primary && let Some(b) = barriers.iter().find(|b| board.footprints[b.part as usize].node == f.node) {
            out.extend(b.sides[0].iter().map(|&p| f.pads[p as usize].net));
        }
    }
    out.remove(&NetId::NONE);
    out.retain(|n| !is_earth(name(*n)));
    out
}

/// The voltage of the mains, by what the nets are called.
fn volts(board: &Board, nets: &[Option<String>]) -> f64 {
    let told = nets.iter().flatten().filter_map(|n| mains_volts(n));
    let parts = board.footprints.iter().filter(|f| f.lib_id.to_uppercase().contains("TRANSFORMER")).filter_map(|f| mains_volts(&names(f)));
    let has = |line: &str| nets.iter().flatten().any(|n| n == line);
    let three = (has("L1") && has("L2") && has("L3")).then_some(400.0);
    match told.chain(parts).chain(three).reduce(f64::max) {
        // Those of one country are not those of another, so little is only taken if it is told.
        Some(volts) if volts <= 125.0 => 125.0,
        Some(volts) if volts > USUAL => volts,
        _ => USUAL,
    }
}

/// Whether a circuit is only something that the board switches for a device outside, while nothing tells
/// the voltage: the contacts of a relay or the far side of an optocoupler for triacs, with a plug.
fn is_switched<'a>(board: &'a Board, roles: &Roles, barriers: &[Barrier], nets: &BTreeSet<NetId>, name: Name<'a>) -> bool {
    let on = |i: usize| board.footprints[i].pads.iter().any(|p| nets.contains(&p.net));
    let by_switch = barriers.iter().any(|b| {
        let f = &board.footprints[b.part as usize];
        let is_one = b.what == "relay" || b.what == "optocoupler" && has(&names(f), &["TRIAC", "MOC30", "SOLID STATE"]);
        is_one && b.sides[1].iter().any(|&p| nets.contains(&f.pads[p as usize].net))
    });
    let is_told = nets.iter().any(|n| is_low_name(name(*n)));
    let kind = |k: PartKind| roles.parts.iter().enumerate().any(|(i, p)| p.kind == k && on(i));
    let is_barrier = |i: usize| barriers.iter().any(|b| b.part as usize == i);
    let has_chip = roles.parts.iter().enumerate().any(|(i, p)| p.kind.is_chip() && on(i) && !is_barrier(i));
    by_switch && !is_told && !has_chip && kind(PartKind::Connector)
}

/// Whether a name says that a net has few volts, such as `+24V` or `GND`.
fn is_low_name(name: &str) -> bool {
    use ecad_roles::NetKind;
    mains_volts(name).is_none() && NetKind::of_name(name).is_some_and(|k| matches!(k, NetKind::Ground | NetKind::Supply))
}

/// Wires that are on nothing but plugs that have the mains too carry them as well.
fn beside_mains(board: &Board, roles: &Roles, all: &mut [Circuit], volts: f64) {
    let is_mains = |c: &Circuit| matches!(c.carries, Carries::Mains { .. });
    let mains: BTreeSet<NetId> = all.iter().filter(|c| is_mains(c)).flat_map(|c| c.nets.iter().copied()).collect();
    let is_plug = |i: usize| roles.parts[i].kind == PartKind::Connector;
    for c in all.iter_mut().filter(|c| !is_mains(c)) {
        let mut on = (0..board.footprints.len()).filter(|&i| board.footprints[i].pads.iter().any(|p| c.nets.contains(&p.net)));
        let is_beside = |i: usize| is_plug(i) && board.footprints[i].pads.iter().any(|p| mains.contains(&p.net));
        if on.all(is_beside) {
            c.carries = Carries::Mains { volts, is_sure: false };
        }
    }
}

/// The wires of the mains themselves: from plugs on through fuses, chokes, switches and contacts, up to
/// what turns them into something else.
fn wires(board: &Board, roles: &Roles, circuits: &Circuits) -> Vec<BTreeSet<NetId>> {
    use PartKind::{Connector, Ferrite, Fuse, Inductor, Jumper, NetTie, Relay, Switch, Transformer};
    let mut out: BTreeSet<NetId> = BTreeSet::new();
    let nets = |i: usize| board.footprints[i].pads.iter().map(|p| p.net).filter(|n| circuits.is_mains(*n));
    for (i, p) in roles.parts.iter().enumerate() {
        let is_supply = circuits.barriers.iter().any(|b| b.part as usize == i && b.what == "power supply");
        if p.kind == Connector || is_supply {
            out.extend(nets(i));
        }
    }
    let hands_on = |i: usize| {
        let p = &roles.parts[i];
        matches!(p.kind, Ferrite | Fuse | Inductor | Jumper | NetTie | Relay | Switch)
                || p.kind == Transformer && !circuits.barriers.iter().any(|b| b.part as usize == i)
                || p.kind == PartKind::Resistor && p.value.is_some_and(|v| v < 100.0)
    };
    loop {
        let before = out.len();
        for i in 0..roles.parts.len() {
            if hands_on(i) && nets(i).any(|n| out.contains(&n)) {
                out.extend(nets(i));
            }
        }
        if out.len() == before {
            break;
        }
    }
    // What only opens a wire has the same one on both ends. The two halves of a choke are two wires.
    let mut joined = Joined((0..board.nets.len().max(1) as u32).collect());
    for (i, p) in roles.parts.iter().enumerate() {
        // With two poles, one part switches both wires. So does one that joins something to either of them.
        let own: BTreeSet<NetId> = nets(i).filter(|n| out.contains(n)).collect();
        let is_plug = |f: &Footprint| {
            let on: BTreeSet<NetId> = f.pads.iter().map(|p| p.net).filter(|n| circuits.is_mains(*n)).collect();
            on.len() == 2 && on.is_subset(&own)
        };
        let joins_both = roles.parts.iter().zip(&board.footprints).any(|(p, f)| p.kind == Connector && is_plug(f));
        let is_triac = has(&names(&board.footprints[i]), &["TRIAC", "THYRISTOR"]);
        let only_opens = matches!(p.kind, Fuse | Jumper | NetTie | Relay | Switch) && own.len() <= 3;
        let is_one = only_opens || is_triac || p.kind != Connector && own.len() == 2 && hands_on(i);
        if is_one && !joins_both {
            joined.join(own);
        }
    }
    let mut wires: BTreeMap<u32, BTreeSet<NetId>> = BTreeMap::new();
    for n in out {
        wires.entry(joined.root(n.0)).or_default().insert(n);
    }
    wires.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_tell_the_mains() {
        for yes in ["AC_L", "AC-N", "MAINS_L", "230VAC", "NEUTRAL", "L_AC", "230V", "AC230V"] {
            assert!(is_mains_name(yes), "{yes}");
        }
        for no in ["L", "N", "LINE_OUT", "AC_DET", "MAINS_OK", "+24V", "AC_COUPLED", "VAC_SENSE", "230", "DAC_L", "SCL", "+3V3", "12VAC"] {
            assert!(!is_mains_name(no), "{no}");
        }
        assert_eq!(mains_volts("RELAY_400V"), Some(400.0));
        assert_eq!(mains_volts("+48V"), None);
    }
}
