//! Pins by what they are called, and nets that are at one voltage.

use crate::element::{Does, Element, End};
use crate::known::{self, ChipKind};
use crate::triangle;
use ecad_board::{Board, Footprint, NetId};
use ecad_intent::Intent;
use ecad_roles::{Kind, NetKind, Pad, PadRef, Part, Roles};
use ecad_schematic::PinKind;

/// The board with what other crates found out about it.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub board: &'a Board,
    pub roles: &'a Roles,
    pub intent: &'a Intent,
}

/// What a pin is called, in capitals, without marks and without the number that KiCad may add.
pub fn pin_name(pad: &Pad) -> String {
    let name = pad.function.replace("_{", "").replace("{slash}", "/");
    let name = name.replace(['{', '}', '~', '$'], "").to_uppercase();
    match name.strip_suffix(&*pad.number).and_then(|n| n.strip_suffix('_')) {
        Some(bare) => bare.to_owned(),
        None => name,
    }
}

/// Whether one of the words of a pin's name is one of these, with or without a number behind it.
pub fn is_called(name: &str, words: &[&str]) -> bool {
    let is_sign = |c: char| matches!(c, '+' | '-' | '.');
    let mut own = name.split(|c: char| !c.is_ascii_alphanumeric() && !is_sign(c));
    let bare = |w: &str| w.trim_end_matches(|c: char| c.is_ascii_digit()).to_owned();
    own.any(|w| words.contains(&w) || words.contains(&&*bare(w)))
}

const DIODES: [&str; 10] =
    ["ZENER", "SCHOTTKY", "DIODE", "MMSZ", "BZT", "BZX", "1N4", "1N5", "SOD-123", "SOD-323"];

fn has_any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

/// Whether a name can only be that of a pin that brings power.
pub fn is_supply_pin(name: &str) -> bool {
    const STARTS: [&str; 14] = [
        "VCC", "VDD", "AVCC", "AVDD", "DVCC", "DVDD", "IOVDD", "PVCC", "PVDD", "VAA", "MGTAV",
        "V+", "VS+", "VBUS",
    ];
    const ABOUT: [&str; 14] = [
        "EN", "SENSE", "SNS", "OUT", "VOUT", "OUTPUT", "OK", "PG", "SEL", "DET", "REF", "CTRL",
        "MON", "FB",
    ];
    STARTS.iter().any(|s| name.starts_with(s)) && !is_called(name, &ABOUT)
}

/// What the two pins of the lamp behind a display are called. They are no supply, though some symbols
/// say so.
pub const LAMP_PLUS: [&str; 10] =
    ["A", "LED+", "BLA", "BL+", "LEDA", "LED-A", "ANODE", "LED(+)", "A/VEE", "BKL+"];
pub const LAMP_MINUS: [&str; 8] = ["K", "LED-", "BLK", "BL-", "LEDK", "LED-K", "LED(-)", "BKL-"];

/// Other names that bring power, if nothing speaks against it.
pub const SUPPLY_PINS: [&str; 8] = ["VIN", "VBAT", "VS", "VM", "3V", "5V", "VREG", "VSUP"];

impl<'a> View<'a> {
    pub fn part(&self, part: u32) -> &'a Part {
        &self.roles.parts[part as usize]
    }

    /// What kind of part it is. Names of regulators tell more than the letters of a reference.
    pub fn part_kind(&self, part: u32) -> Kind {
        let kind = self.part(part).kind;
        let names = self.names(part);
        let count = self.by_number(part).len();
        if kind == Kind::Led && count > 2 && known::chip(&names).is_some() {
            // Lights with a chip inside, which hang on their supply.
            return Kind::Chip;
        }
        if kind == Kind::Chip && count == 2 && has_any(&names, &DIODES) {
            return Kind::Diode;
        }
        if kind == Kind::Inductor && known::bead(&names).is_some() {
            return Kind::Ferrite;
        }
        let is_unsure =
            matches!(kind, Kind::Chip | Kind::Resistor | Kind::Transistor | Kind::Connector);
        let is_regulator = || self.regulator(part).is_some();
        let kind = if is_unsure && count >= 3 && is_regulator() { Kind::Regulator } else { kind };
        if is_unsure && known::shunt(&names).is_some() {
            return Kind::Chip;
        }
        // Drivers of motors and coils give power as well, but not a voltage of their own, and the pins
        // of an optocoupler look like those of a connector.
        let is_driver = matches!(kind, Kind::Regulator | Kind::Connector | Kind::Relay)
            && crate::live::is_wired(&names);
        if is_driver { Kind::Chip } else { kind }
    }

    /// What is known of a chip, by its name or else by its pins.
    pub fn known(&self, part: u32) -> Option<known::Chip> {
        known::chip(&self.names(part)).or_else(|| {
            let own = triangle::of(self, part)?;
            let count = own.places.len() as u8;
            let kind = match own.is_comparator {
                true => ChipKind::Comparators(count),
                false => ChipKind::Amplifiers(count),
            };
            // About what one of them takes.
            let amps = f64::from(count) * 1e-3;
            Some(known::Chip { kind, amps: (amps, 3.0 * amps) })
        })
    }

    pub fn footprint(&self, part: u32) -> &'a Footprint {
        &self.board.footprints[part as usize]
    }

    pub fn pads(&self, part: u32) -> impl Iterator<Item = PadRef> + use<> {
        (0..self.part(part).pads.len() as u32).map(move |pad| PadRef { part, pad })
    }

    pub fn net(&self, r: PadRef) -> NetId {
        self.roles.pad(r).net
    }

    pub fn kind(&self, r: PadRef) -> NetKind {
        self.roles.kind(self.net(r))
    }

    pub fn pin(&self, r: PadRef) -> String {
        pin_name(self.roles.pad(r))
    }

    pub fn is_out(&self, r: PadRef) -> bool {
        self.roles.pad(r).pin == Some(PinKind::PowerOut)
    }

    pub fn on(&self, net: NetId) -> &'a [PadRef] {
        self.roles.nets.get(net.0 as usize).map_or(&[], |n| &n.pads)
    }

    pub fn net_name(&self, net: NetId) -> &'a str {
        self.board.nets.get(net.0 as usize).map_or("", |name| name)
    }

    /// The pads of a part that `fit`, put together by their nets.
    pub fn by_net(&self, part: u32, fits: impl Fn(PadRef) -> bool) -> Vec<Vec<PadRef>> {
        let mut out: Vec<Vec<PadRef>> = Vec::new();
        for r in self.pads(part).filter(|&r| self.net(r) != NetId::NONE && fits(r)) {
            match out.iter_mut().find(|pads| self.net(pads[0]) == self.net(r)) {
                Some(pads) => pads.push(r),
                None => out.push(vec![r]),
            }
        }
        out
    }

    /// One pad for each number.
    pub fn by_number(&self, part: u32) -> Vec<PadRef> {
        let mut out: Vec<PadRef> = Vec::new();
        let number = |r: PadRef| self.roles.pad(r).number.as_str();
        for r in self.pads(part).filter(|&r| !number(r).is_empty()) {
            match out.iter_mut().find(|o| number(**o) == number(r)) {
                // Prefer the one that is connected.
                Some(o) if self.net(*o) == NetId::NONE => *o = r,
                Some(_) => {}
                None => out.push(r),
            }
        }
        out
    }

    /// The pad where a part is joined to ground, or to the lower side of a battery.
    pub fn ground(&self, part: u32) -> End {
        let find = |fits: &dyn Fn(PadRef) -> bool| self.pads(part).find(|&r| fits(r));
        let pad = find(&|r| self.kind(r) == NetKind::Ground)
            .or_else(|| find(&|r| self.is_low(self.net(r))));
        pad.map_or(End::Ground, End::Pad)
    }

    /// Whether a net is called like the lower side of a battery that something can cut off from
    /// ground, `BAT-`, `BATT_N` or `B-`, or is where the current of a module goes back.
    pub fn is_low(&self, net: NetId) -> bool {
        let name = self.net_name(net).rsplit('/').next().unwrap_or("").to_uppercase();
        let ends = ["_NEG", "NEG", "_N", "_MINUS", "MINUS", "-"];
        let bare = ends.iter().find_map(|end| name.strip_suffix(end));
        let batteries = ["B", "BAT", "BATT", "BATTERY", "VBAT", "CELL", "PACK", "LIPO"];
        bare.is_some_and(|b| batteries.contains(&b.trim_end_matches(['_', ' '])))
            || self.is_return(net)
    }

    /// Whether only one part and capacitors are at a net, as where a chip makes a supply for itself.
    pub fn is_own(&self, net: NetId, part: u32) -> bool {
        self.on(net).iter().all(|r| {
            r.part == part || matches!(self.part(r.part).kind, Kind::Capacitor | Kind::TestPoint)
        })
    }

    /// What a part is called, in capitals: its value, the number of its maker, and its footprint.
    pub fn names(&self, part: u32) -> String {
        let f = self.footprint(part);
        let mut out = f.value().to_uppercase();
        for field in ["MPN", "Mpn", "Manufacturer Part Number", "Manufacturer Part", "Part Number"]
        {
            if let Some(text) = f.field(field) {
                out.push(' ');
                out.push_str(&text.to_uppercase());
            }
        }
        out.push(' ');
        out.push_str(&f.lib_id.rsplit(':').next().unwrap_or("").to_uppercase());
        out
    }

    /// Everything that is written about what a part is, in capitals.
    pub fn about(&self, part: u32) -> String {
        let mut out = self.names(part);
        for t in &self.footprint(part).texts {
            let name = t.field.as_deref().unwrap_or("").to_ascii_lowercase();
            if name.ends_with("description") {
                out.push(' ');
                out.push_str(&t.text.to_uppercase());
            }
        }
        out
    }

    /// Whether the part is on the drawing only, and the board is made without it.
    pub fn is_absent(&self, part: u32) -> bool {
        let f = self.footprint(part);
        let value = f.value().to_uppercase();
        let is_word = |w: &str| matches!(w, "DNP" | "DNF" | "DNI" | "NP");
        f.attributes.iter().any(|a| a == "dnp")
            || value.split(|c: char| !c.is_ascii_alphanumeric()).any(is_word)
            || value.starts_with("NOT ")
    }

    pub fn name(&self, part: u32) -> String {
        let value = self.footprint(part).value();
        let reference = &self.part(part).reference;
        if value.is_empty() { reference.clone() } else { format!("{reference} ({value})") }
    }

    /// A connector or battery, where power can come in.
    pub fn is_entry(&self, part: u32) -> bool {
        let p = self.part(part);
        let is_one =
            matches!(self.part_kind(part), Kind::Connector | Kind::Battery) || self.is_plug(part);
        is_one && !p.reference.to_uppercase().contains("SW")
    }

    /// Whether something that looks like a chip is only a connector.
    pub fn is_plug(&self, part: u32) -> bool {
        self.part(part).kind == Kind::Chip
            && (self.by_number(part).len() <= 2
                || has_any(
                    &self.about(part),
                    &["CONNECTOR", "HEADER", "BUS_PC", "SOCKET_", "HDR-"],
                ))
    }

    /// The parts with the same reference, itself among them.
    pub fn twins(&self, part: u32) -> impl Iterator<Item = u32> + use<'a> {
        let reference = &self.part(part).reference;
        let is_twin = move |p: &(usize, &'a Part)| {
            p.0 as u32 == part || !reference.is_empty() && p.1.reference == *reference
        };
        self.roles.parts.iter().enumerate().filter(is_twin).map(|p| p.0 as u32)
    }
}

/// Nets between which are only parts that hardly resist, so that they are at one voltage.
#[derive(Clone, Default, Debug)]
pub struct Rails {
    /// By net.
    of: Vec<u32>,
    pub nets: Vec<Vec<NetId>>,
    /// The voltage that each should have, as far as anything tells.
    pub volts: Vec<Option<f64>>,
}

/// Up to this many ohms count as hardly any.
const JOINS: f64 = 1.0;

impl Rails {
    /// `told` are the voltages that the person gave.
    pub fn new(view: &View, elements: &[Element], told: &[(NetId, f64)]) -> Rails {
        let count = view.board.nets.len();
        let mut root: Vec<u32> = (0..count as u32).collect();
        fn top(root: &mut [u32], mut i: u32) -> u32 {
            while root[i as usize] != i {
                root[i as usize] = root[root[i as usize] as usize];
                i = root[i as usize];
            }
            i
        }
        for e in elements {
            let joins = match e.does {
                Does::Resistor { ohms } | Does::Coil { ohms, .. } => ohms <= JOINS,
                _ => false,
            };
            let (Some(a), Some(b)) = (e.ends[0].net(view), e.ends.get(1).and_then(|e| e.net(view)))
            else {
                continue;
            };
            let is_ground = |n| view.roles.kind(n) == NetKind::Ground;
            if joins && !is_ground(a) && !is_ground(b) {
                let (a, b) = (top(&mut root, a.0), top(&mut root, b.0));
                root[a.max(b) as usize] = a.min(b);
            }
        }
        let mut place = vec![u32::MAX; count];
        let mut out = Rails { of: vec![0; count], ..Rails::default() };
        for i in 0..count as u32 {
            let t = top(&mut root, i) as usize;
            if place[t] == u32::MAX {
                place[t] = out.nets.len() as u32;
                out.nets.push(Vec::new());
            }
            out.of[i as usize] = place[t];
            out.nets[place[t] as usize].push(NetId(i));
        }
        let volts = |net: &NetId| {
            let told = told.iter().find(|t| t.0 == *net).map(|t| t.1);
            told.or(view.intent.net(*net).volts)
        };
        let is_told = |net: &NetId| told.iter().any(|t| t.0 == *net);
        out.volts = out
            .nets
            .iter()
            .map(|nets| {
                let named = nets.iter().filter(|n| volts(n).is_some());
                volts(named.max_by_key(|n| (is_told(n), view.on(**n).len()))?)
            })
            .collect();
        out
    }

    pub fn of(&self, net: NetId) -> u32 {
        self.of[net.0 as usize]
    }

    pub fn volts(&self, net: NetId) -> Option<f64> {
        self.volts[self.of(net) as usize]
    }

    /// Remembers a voltage, if nothing told one before.
    pub fn learn(&mut self, net: NetId, volts: f64) {
        let rail = self.of(net) as usize;
        self.volts[rail] = self.volts[rail].or(Some(volts));
    }

    /// The net of a rail that people know it by: a supply with a name, and with many pads.
    pub fn main(&self, view: &View, rail: u32) -> NetId {
        let rank = |n: &&NetId| (view.roles.kind(**n) == NetKind::Supply, view.on(**n).len());
        self.nets[rail as usize].iter().max_by_key(rank).copied().unwrap_or(NetId::NONE)
    }
}
