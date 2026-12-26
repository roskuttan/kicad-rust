//! What the parts and nets of a board are for, and which parts belong together: a decoupling
//! capacitor with the pin it serves, a crystal with its chip, a surge diode with its connector.
//!
//! All of it is worked out from what KiCad keeps on the board: names, libraries, values, and the
//! names and kinds of pins. Where the parts are drawn on the schematic is a further hint.

mod bond;
mod net;
mod part;
mod pins;
pub mod value;

pub use bond::{Bond, BondKind};
pub use net::NetKind;
pub use part::Kind;
pub use pins::Pins;

use ecad_board::{Board, Footprint, NetId, PadKind};
use ecad_geom::Pt;
use ecad_schematic::{Design, PinKind};
use ecad_sexpr::NodeId;
use ecad_sexpr::markup::level;
use std::collections::{HashMap, HashSet};

/// A pad of a part, as places in [`Roles::parts`] and [`Part::pads`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct PadRef {
    pub part: u32,
    pub pad: u32,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub node: NodeId,
    pub kind: Kind,
    pub reference: String,
    /// In ohms, farads or henries.
    pub value: Option<f64>,
    /// The sheet it is drawn on. Equal numbers mean equal sheets.
    pub sheet: u32,
    /// In the footprint's order, so also those without a number.
    pub pads: Vec<Pad>,
}

#[derive(Clone, Debug)]
pub struct Pad {
    pub node: NodeId,
    pub number: String,
    /// [`NetId::NONE`] also for a pad that is alone on its net.
    pub net: NetId,
    /// The name of the pin, such as `VDD` or `PA3`, without raised and lowered letters. Often empty.
    pub function: String,
    pub pin: Option<PinKind>,
    /// Relative to the footprint, before it is turned.
    pub at: Pt,
}

#[derive(Clone, Debug)]
pub struct Net {
    pub kind: NetKind,
    pub pads: Vec<PadRef>,
}

#[derive(Clone, Debug)]
pub struct Roles {
    /// In the order of [`Board::footprints`].
    pub parts: Vec<Part>,
    /// By [`NetId`].
    pub nets: Vec<Net>,
    pub bonds: Vec<Bond>,
}

/// Where parts are drawn, by their reference. A chip can be drawn as several units.
#[derive(Clone, Debug, Default)]
pub struct Drawn(HashMap<String, Vec<(usize, Pt)>>);

impl Drawn {
    pub fn of(design: &Design) -> Drawn {
        let mut out: HashMap<String, Vec<(usize, Pt)>> = HashMap::new();
        for p in &design.parts {
            out.entry(p.reference.clone()).or_default().push((p.sheet, design.symbol(p).at));
        }
        Drawn(out)
    }

    /// How far apart two parts are drawn, in millimetres, if they are on the same sheet.
    pub fn distance(&self, a: &str, b: &str) -> Option<f64> {
        let (a, b) = (self.0.get(a)?, self.0.get(b)?);
        let pairs = a.iter().flat_map(|a| b.iter().filter(|b| a.0 == b.0).map(|b| a.1.distance(b.1)));
        pairs.min_by(f64::total_cmp).map(|d| d / f64::from(ecad_geom::MM))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn read_part(board: &Board, i: usize, sheet: u32, pins: &Pins) -> Part {
    let f = &board.footprints[i];
    let doc = &board.doc;
    let text = |n: NodeId, name: &str| {
        let arg = doc.find(n, name).and_then(|n| doc.arg(n, 0));
        arg.map_or(String::new(), |a| doc.text(a).into_owned())
    };
    // Chips have pins with names, connectors only numbers.
    let known = |p: &ecad_board::Pad| pins.get(i, &p.number);
    let function = |p: &ecad_board::Pad| {
        let name = known(p).map_or_else(|| text(p.node, "pinfunction"), |known| known.0.clone());
        // KiCad's own symbols call a supply `V_{DD}`.
        level(&name).into_owned()
    };
    let named = |p: &ecad_board::Pad| {
        let name = function(p);
        let name = name.trim_start_matches("Pin_").trim_start_matches("P");
        !name.is_empty() && name != p.number && !name.starts_with(&format!("{}_", p.number))
    };
    let has_functions =
        pins.has(i) || f.pads.iter().any(|p| doc.find(p.node, "pinfunction").is_some());
    let has_names = !has_functions || f.pads.iter().any(named);
    let pads = f.pads.iter().map(|p| Pad {
        node: p.node,
        number: p.number.clone(),
        net: p.net,
        function: function(p),
        pin: known(p).map_or_else(
            || text(p.node, "pintype").split('+').next().and_then(PinKind::parse),
            |known| Some(known.1),
        ),
        at: f.transform.invert(p.position),
    });
    let kind = part::kind_of(f, has_names);
    Part {
        node: f.node,
        kind,
        reference: f.reference().to_owned(),
        value: value::of(kind, f.value()),
        sheet,
        pads: pads.collect(),
    }
}

impl Roles {
    pub fn of(board: &Board) -> Roles {
        Roles::with_hints(board, &Drawn::default())
    }

    pub fn with_hints(board: &Board, drawn: &Drawn) -> Roles {
        Roles::with_pins(board, drawn, &Pins::default())
    }

    /// `pins` fills in names of pins that the file of the board lacks.
    pub fn with_pins(board: &Board, drawn: &Drawn, pins: &Pins) -> Roles {
        let mut sheets: HashMap<String, u32> = HashMap::new();
        let mut sheet = |f: &Footprint| {
            let doc = &board.doc;
            let path = doc.find(f.node, "path").and_then(|n| doc.arg(n, 0));
            let path = path.map_or(String::new(), |a| doc.text(a).into_owned());
            let sheet = path.rsplit_once('/').map_or("", |p| p.0).to_owned();
            let next = sheets.len() as u32;
            *sheets.entry(sheet).or_insert(next)
        };
        let mut parts: Vec<Part> = Vec::with_capacity(board.footprints.len());
        for (i, f) in board.footprints.iter().enumerate() {
            let sheet = sheet(f);
            parts.push(read_part(board, i, sheet, pins));
        }
        let mut nets: Vec<Net> = vec![Net { kind: NetKind::Signal, pads: Vec::new() }; board.nets.len()];
        for (i, f) in board.footprints.iter().enumerate() {
            for (j, p) in f.pads.iter().enumerate() {
                if p.net != NetId::NONE && p.kind != PadKind::Mechanical {
                    nets[p.net.0 as usize].pads.push(PadRef { part: i as u32, pad: j as u32 });
                }
            }
        }
        let mut roles = Roles { parts, nets, bonds: Vec::new() };
        roles.drop_lonely();
        roles.name_nets(board);
        roles.find_regulators();
        roles.bonds = bond::find(&roles, drawn);
        roles
    }

    /// Nets that join nothing are no nets.
    fn drop_lonely(&mut self) {
        for net in &mut self.nets {
            let Some(first) = net.pads.first().copied() else {
                net.kind = NetKind::None;
                continue;
            };
            let number = |r: &PadRef| &self.parts[r.part as usize].pads[r.pad as usize].number;
            if net.pads.iter().all(|r| r.part == first.part && number(r) == number(&first)) {
                net.kind = NetKind::None;
                for r in net.pads.drain(..) {
                    self.parts[r.part as usize].pads[r.pad as usize].net = NetId::NONE;
                }
            }
        }
    }

    fn name_nets(&mut self, board: &Board) {
        for (i, name) in board.nets.iter().enumerate() {
            if self.nets[i].kind != NetKind::None && net::is_ground(name) {
                self.nets[i].kind = NetKind::Ground;
            }
        }
        for (i, name) in board.nets.iter().enumerate() {
            if self.nets[i].kind != NetKind::Signal || net::is_about_supply(name) {
                continue;
            }
            let net = NetId(i as u32);
            // `+5V` at a plug is one, even if only a lamp and its resistor hang on it.
            let is_plugged = || name.rsplit('/').next().is_some_and(|n| n.starts_with('+'))
                && self.nets[i].pads.iter().any(|r| matches!(self.part(*r).kind, Kind::Connector | Kind::Battery));
            let is_supply = match net::is_supply(name) {
                true => self.may_feed(net) || is_plugged(),
                false => self.feeds(net),
            };
            if is_supply {
                self.nets[i].kind = NetKind::Supply;
            }
        }
    }

    /// Whether what is on a net without a telling name shows that it is a supply.
    fn feeds(&self, net: NetId) -> bool {
        let pads = &self.nets[net.0 as usize].pads;
        let is = |r: &&PadRef, pin| self.pad(**r).pin == Some(pin);
        let chips = |pin| pads.iter().filter(|r| self.part(**r).kind.is_chip() && is(r, pin)).count();
        let (taken, given) = (chips(PinKind::PowerIn), chips(PinKind::PowerOut));
        let capacitors = pads.iter().filter(|r| self.is_to_ground(r.part)).count();
        (taken > 0 && capacitors > 0) || (given > 0 && (taken > 0 || capacitors > 0)) || capacitors >= 4
    }

    /// The same for a net whose name says so. `SCL_1V8` is a signal all the same.
    fn may_feed(&self, net: NetId) -> bool {
        let pads = &self.nets[net.0 as usize].pads;
        let power = [Some(PinKind::PowerIn), Some(PinKind::PowerOut)];
        pads.len() >= 10 || pads.iter().any(|&r| power.contains(&self.pad(r).pin) || self.is_to_ground(r.part))
    }

    /// Whether a part is a capacitor with one end on ground.
    pub(crate) fn is_to_ground(&self, part: u32) -> bool {
        let p = &self.parts[part as usize];
        p.kind == Kind::Capacitor && p.pads.iter().any(|p| self.kind(p.net) == NetKind::Ground)
    }

    /// Chips that take one supply and make another.
    fn find_regulators(&mut self) {
        for i in 0..self.parts.len() {
            let this = &*self;
            let part = &this.parts[i];
            if part.kind != Kind::Chip {
                continue;
            }
            // A thermal pad can be many pads with one number.
            let count = |kind| {
                let pads = part.pads.iter().filter(|p| this.kind(p.net) == kind);
                pads.map(|p| &p.number).collect::<HashSet<_>>().len()
            };
            let signals = count(NetKind::Signal);
            let on = |kind| part.pads.iter().filter(move |p| this.kind(p.net) == kind);
            let mut supplies: Vec<NetId> = on(NetKind::Supply).map(|p| p.net).collect();
            supplies.sort_unstable();
            supplies.dedup();
            let gives = on(NetKind::Supply).any(|p| p.pin == Some(PinKind::PowerOut));
            let named = |names: &[&str]| {
                let word = |f: &str| f.trim_matches(|c: char| !c.is_ascii_alphabetic()).to_uppercase();
                part.pads.iter().any(|p| names.contains(&&*word(&p.function)))
            };
            let switches = on(NetKind::Signal).any(|p| this.has_inductor(p.net, i as u32));
            let looks = named(&["VIN", "IN", "VI", "V_{IN}"]) && named(&["VOUT", "OUT", "VO", "SW", "LX", "FB", "V_{OUT}"]);
            if (switches && !supplies.is_empty() && signals <= 40)
                || (supplies.len() >= 2 && signals <= 8 && (gives || looks)) {
                self.parts[i].kind = Kind::Regulator;
            }
        }
    }

    /// Whether a power inductor hangs on this net beside the part. Filters at a radio's pins look the
    /// same, but have no supply behind the inductor.
    fn has_inductor(&self, net: NetId, beside: u32) -> bool {
        let pads = &self.nets[net.0 as usize].pads;
        pads.len() <= 12
            && pads.iter().any(|&r| {
                r.part != beside
                    && self.part(r).kind == Kind::Inductor
                    && self.other_side(r).is_some_and(|o| self.kind(self.pad(o).net) == NetKind::Supply)
            })
    }

    pub fn part(&self, r: PadRef) -> &Part {
        &self.parts[r.part as usize]
    }

    pub fn pad(&self, r: PadRef) -> &Pad {
        &self.parts[r.part as usize].pads[r.pad as usize]
    }

    pub fn kind(&self, net: NetId) -> NetKind {
        self.nets.get(net.0 as usize).map_or(NetKind::None, |n| n.kind)
    }

    /// The pad where a signal leaves a part that it only passes through, such as a series resistor,
    /// a ferrite, or one line of a common-mode choke or resistor array.
    pub fn other_side(&self, r: PadRef) -> Option<PadRef> {
        use Kind::*;
        let part = self.part(r);
        let through = [Resistor, Capacitor, Inductor, Ferrite, Fuse, Jumper, NetTie, Transformer];
        if !through.contains(&part.kind) {
            return None;
        }
        let mut numbers: Vec<&str> = part.pads.iter().map(|p| p.number.as_str()).filter(|n| !n.is_empty()).collect();
        numbers.sort_unstable();
        numbers.dedup();
        let own = self.pad(r);
        let others = part.pads.iter().enumerate().filter(|(_, p)| p.number != own.number && !p.number.is_empty());
        let other = match numbers.len() {
            2 => others.map(|(i, _)| i).next()?,
            4 | 8 | 16 if part.kind != Capacitor => {
                // The lines of these run straight across the part, its short way.
                let across = |p: &Pad| (p.at - own.at).vec().length();
                let pairs = others.filter(|(_, p)| self.is_across(part, own, p));
                pairs.min_by(|a, b| across(a.1).total_cmp(&across(b.1)))?.0
            }
            _ => return None,
        };
        Some(PadRef { part: r.part, pad: other as u32 })
    }

    /// Whether two pads of a part with two rows are opposite each other.
    fn is_across(&self, part: &Part, a: &Pad, b: &Pad) -> bool {
        let xs = part.pads.iter().map(|p| p.at.x);
        let ys = part.pads.iter().map(|p| p.at.y);
        let kinds = |values: &mut dyn Iterator<Item = i32>| {
            let mut v: Vec<i32> = values.collect();
            v.sort_unstable();
            v.dedup_by(|a, b| (*a - *b).abs() < 1000);
            v.len()
        };
        let (columns, rows) = (kinds(&mut xs.into_iter()), kinds(&mut ys.into_iter()));
        let near = |a: i32, b: i32| (a - b).abs() < 1000;
        let by_x = if columns == rows {
            // Four pads in a square. Chokes are longer along their lines' ends than across.
            true
        } else {
            columns == 2
        };
        if by_x { near(a.at.y, b.at.y) } else { near(a.at.x, b.at.x) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chip with two supply pins, its capacitors, a crystal, and a regulator that feeds it.
    fn board() -> Board {
        let part = |lib: &str, name: &str, value: &str, pads: &[(&str, i32, &str, &str, &str)]| {
            let pads: String = pads.iter().map(|(number, x, net, function, kind)| format!(
                r#"(pad "{number}" smd rect (at {x} 0) (size 0.5 0.5) (layers "F.Cu") (net "{net}") (pinfunction "{function}") (pintype "{kind}"))"#
            )).collect();
            format!(
                r#"(footprint "{lib}" (layer "F.Cu") (at 10 10) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
                (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {pads})"#
            )
        };
        let two = |lib: &str, name: &str, value: &str, a: &str, b: &str| {
            part(lib, name, value, &[("1", -1, a, "", "passive"), ("2", 1, b, "", "passive")])
        };
        let c = |name: &str, value: &str, net: &str| two("Capacitor_SMD:C_0402", name, value, net, "GND");
        let text = [
            part("Package_QFP:LQFP", "U1", "MCU", &[
                ("1", -4, "+3V3", "VDD", "power_in"), ("2", 0, "Net-(U1-X1)", "X1", "input"),
                ("3", 1, "Net-(U1-X2)", "X2", "output"), ("4", 4, "+3V3", "VDD", "power_in"),
                ("5", 5, "GND", "VSS", "power_in"), ("6", 6, "/LED", "PA1", "bidirectional"),
            ]),
            part("Package_TO_SOT_SMD:SOT-23", "U2", "LDO", &[
                ("1", -1, "+5V", "VIN", "power_in"), ("2", 0, "GND", "GND", "power_in"),
                ("3", 1, "+3V3", "VOUT", "power_out"),
            ]),
            part("Crystal:Crystal_SMD", "Y1", "12MHz", &[
                ("1", -1, "Net-(U1-X1)", "1", "passive"), ("2", 1, "Net-(U1-X2)", "2", "passive"),
            ]),
            c("C1", "100n", "+3V3"),
            c("C2", "100n", "+3V3"),
            c("C3", "10u", "+3V3"),
            c("C4", "10u", "+5V"),
            c("C5", "12p", "Net-(U1-X1)"),
            c("C6", "12p", "Net-(U1-X2)"),
            two("Resistor_SMD:R_0402", "R1", "1k", "/LED", "/LED_A"),
            two("LED_SMD:LED_0603", "D1", "red", "/LED_A", "GND"),
        ];
        Board::parse(format!(r#"(kicad_pcb (version 20260206) (generator "x") {})"#, text.concat())).unwrap()
    }

    #[test]
    fn finds_what_belongs_together() {
        let board = board();
        let roles = Roles::of(&board);
        let kind = |name: &str| roles.parts.iter().find(|p| p.reference == name).unwrap().kind;
        assert_eq!(["U1", "U2", "Y1", "R1", "D1"].map(kind), [
            Kind::Chip, Kind::Regulator, Kind::Crystal, Kind::Resistor, Kind::Led,
        ]);
        let mut bonds: Vec<String> = Vec::new();
        for b in &roles.bonds {
            let (part, to) = (roles.part(b.from), roles.part(b.to));
            bonds.push(format!("{} {:?} {}.{}", part.reference, b.kind, to.reference, roles.pad(b.to).number));
            assert_eq!(roles.pad(b.from).net, roles.pad(b.to).net);
        }
        bonds.sort();
        assert_eq!(bonds, [
            "C1 Decoupling U1.1", "C2 Decoupling U1.4", "C3 Bulk U2.3", "C4 Bulk U2.1", "C5 ClockLoad Y1.1",
            "C6 ClockLoad Y1.2", "Y1 Clock U1.2", "Y1 Clock U1.3",
        ]);
    }

    #[test]
    fn unknown_letters_with_rows_of_pins_are_connectors() {
        let kind = |lib: &str| {
            let pads = r#"(pad "1" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net "A")) (pad "2" thru_hole circle (at 2.54 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net "B"))"#;
            let board = Board::parse(format!(
                r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) (footprint "{lib}" (layer "F.Cu") (at 0 0) (property "Reference" "PG1" (at 0 0) (layer "F.SilkS")) {pads}))"#
            )).unwrap();
            Roles::of(&board).parts[0].kind
        };
        assert_eq!(kind("own:MillMax_8290-22-002_1x02_P2.54mm_Horizontal"), Kind::Connector);
        assert_eq!(kind("own:TDFN-14_3x3mm_P0.4mm"), Kind::Chip);
        assert_eq!(kind("own:TO-220_Horizontal"), Kind::Chip);
    }

    #[test]
    fn follows_a_signal_through_a_resistor() {
        let board = board();
        let roles = Roles::of(&board);
        let r = roles.parts.iter().position(|p| p.reference == "R1").unwrap() as u32;
        let other = roles.other_side(PadRef { part: r, pad: 0 }).unwrap();
        assert_eq!(board.nets[roles.pad(other).net.0 as usize], "/LED_A");
        assert_eq!(roles.other_side(PadRef { part: 0, pad: 0 }), None);
    }
}
