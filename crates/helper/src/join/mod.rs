//! Joins two chips over a whole interface in one move: finds which pins belong together, such as TX
//! to RX, picks free ones where a controller offers several, and draws the connection.

mod draw;
mod mux;
mod names;
mod slips;

pub use draw::connect;
pub use names::{Bus, Line};
pub use slips::{Slip, slips};

use crate::view::{Chip, View};
use ecad_geom::{Nm, Pt};
use ecad_roles::NetKind;
use ecad_schematic::{Design, Item, Nets, PinKind};
use names::{Role, roles};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A pin of a chip on the page.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct End {
    /// Places in `Design::parts` and in the pins of its symbol.
    pub part: usize,
    pub index: usize,
    pub reference: String,
    pub number: String,
    pub name: String,
}

/// Two pins that belong together.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Wire {
    /// What a new net can be called, such as `SDA` or `TX`, as the controller sees it.
    pub signal: String,
    pub from: End,
    pub to: End,
    /// They are connected already.
    pub is_there: bool,
}

/// A whole interface between two chips.
#[derive(Clone, PartialEq, Debug)]
pub struct Link {
    pub bus: Bus,
    /// Which one of the first chip, such as `I2C1`, or just `I2C`.
    pub name: String,
    pub wires: Vec<Wire>,
    /// What the engineer should know or do.
    pub notes: Vec<String>,
    /// The lower the better.
    pub cost: i64,
}

impl Link {
    pub fn is_there(&self) -> bool {
        self.wires.iter().all(|w| w.is_there)
    }
}

/// What a pin is used for already.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Use {
    Open,
    /// On a net with other chips.
    Taken,
    /// On a supply, on ground or crossed out.
    Never,
}

struct Port {
    end: End,
    at: Pt,
    sheet: usize,
    kind: PinKind,
    net: Option<usize>,
    state: Use,
    roles: Vec<Role>,
    /// The name on the page says what it is, not just a list of what it could be.
    is_named: bool,
    any: bool,
    free: bool,
}

/// A chip with everything its pins can be.
struct Side<'a> {
    chip: &'a Chip,
    ports: Vec<Port>,
    /// `TXD` is an input here, as it takes what the controller sends.
    listens: bool,
    /// It is selected by another chip.
    is_led: bool,
    /// How much it looks like the one in charge.
    rank: (bool, usize),
}

/// The lines of one interface with the pins that they can be on.
type Lines = BTreeMap<Line, Vec<usize>>;

const MM: i64 = ecad_geom::MM as i64;

impl<'a> Side<'a> {
    fn new(design: &Design, nets: &Nets, view: &View, on: &Pins, chip: &'a Chip) -> Side<'a> {
        let mut ports = Vec::new();
        for &part in &chip.units {
            let p = &design.parts[part];
            for placed in design.pins(p) {
                let number = placed.pin.number.clone();
                let known = chip.pins.iter().find(|q| q.number == number);
                let net = on.get(&(part, placed.index)).copied();
                let state = match net {
                    _ if known.is_some_and(|k| k.crossed) => Use::Never,
                    _ if matches!(
                        placed.kind,
                        PinKind::PowerIn | PinKind::PowerOut | PinKind::NoConnect
                    ) =>
                    {
                        Use::Never
                    }
                    Some(n) if view.kinds[n] != NetKind::Signal => Use::Never,
                    Some(n) => {
                        let others = nets.all[n].nodes.iter().filter(|q| {
                            q.reference != chip.reference
                                && view.chips.iter().any(|c| c.reference == q.reference)
                        });
                        if others.count() > 0 { Use::Taken } else { Use::Open }
                    }
                    None => Use::Open,
                };
                let name = placed.name.to_owned();
                let mut port = Port {
                    end: End {
                        part,
                        index: placed.index,
                        reference: chip.reference.clone(),
                        number,
                        name: name.clone(),
                    },
                    at: placed.at,
                    sheet: p.sheet,
                    kind: placed.kind,
                    net,
                    state,
                    roles: roles(&name),
                    is_named: false,
                    any: false,
                    free: false,
                };
                // A function that was chosen for the pin is the only one.
                if name == placed.pin.name {
                    for (other, ..) in &placed.pin.alternates {
                        port.roles.extend(roles(other));
                    }
                    let can = mux::can(&chip.name, &name.to_uppercase());
                    port.roles.extend(can.roles);
                    port.any = can.any;
                    port.free = can.free;
                }
                port.is_named = !roles(&name).is_empty();
                port.roles.sort();
                port.roles.dedup();
                ports.push(port);
            }
        }
        // The `IO0` to `IO3` of a memory are not for a program to switch.
        if ports.len() <= 16 {
            for p in &mut ports {
                p.free &= !p.roles.iter().any(|r| (r.bus, r.which.as_str()) == (Bus::Qspi, ""));
            }
        }
        let in_charge = ports.iter().filter(|p| p.any || p.free).count() >= 4;
        let rank = (in_charge, ports.len());
        let mut side = Side { chip, ports, listens: false, is_led: false, rank };
        side.settle();
        side
    }

    fn is_plug(&self) -> bool {
        ["J", "P", "CN", "X", "CON"].contains(&crate::view::letters(&self.chip.reference))
    }

    fn has(&self, bus: Bus, line: Line) -> bool {
        self.ports.iter().any(|p| p.roles.iter().any(|r| (r.bus, r.line) == (bus, line)))
    }

    /// Names mean different things on different chips: what a clock is for shows in its company.
    fn settle(&mut self) {
        let names: Vec<String> =
            self.ports.iter().map(|p| crate::rules::short(&p.end.name)).collect();
        let is_named = |n: &str| names.iter().any(|o| o == n);
        let role = |bus, line| Role { bus, which: String::new(), line };
        let drives_can = self.has(Bus::Can, Line::Plus);
        let is_485 = is_named("RO") && is_named("DI") && (is_named("DE") || is_named("RE"));
        let is_sound = self.has(Bus::I2s, Line::Word);
        let is_selected = self.has(Bus::Spi, Line::Select);
        let is_card = self.has(Bus::Sd, Line::Command);
        let is_bosch = ["BME", "BMP", "BMI", "BMA"].iter().any(|b| self.chip.name.starts_with(b))
            && !self.has(Bus::I2c, Line::Data);
        for (p, name) in self.ports.iter_mut().zip(&names) {
            let mut new = Vec::new();
            for mut r in std::mem::take(&mut p.roles) {
                let is_bare = !r.which.contains(|c: char| c.is_ascii_alphabetic());
                match r.bus {
                    Bus::Uart if drives_can && is_bare => r.bus = Bus::CanLogic,
                    Bus::Spi if is_485 => continue,
                    Bus::Spi if is_bare && is_sound && !is_selected => continue,
                    Bus::Spi if is_bare && is_card => continue,
                    Bus::I2s if is_bare && !is_sound => continue,
                    Bus::Sd if is_bare && !is_card => continue,
                    _ => {}
                }
                new.push(r);
            }
            if is_485 {
                match name.as_str() {
                    "DI" => new.push(role(Bus::Uart, Line::Tx)),
                    "RO" => new.push(role(Bus::Uart, Line::Rx)),
                    "A" => new.push(role(Bus::Rs485, Line::Plus)),
                    "B" => new.push(role(Bus::Rs485, Line::Minus)),
                    _ => {}
                }
            }
            if drives_can {
                match name.as_str() {
                    "D" => new.push(role(Bus::CanLogic, Line::Tx)),
                    "R" => new.push(role(Bus::CanLogic, Line::Rx)),
                    _ => {}
                }
            }
            if is_bosch {
                match name.as_str() {
                    "SDI" | "SDX" => new.push(role(Bus::I2c, Line::Data)),
                    "SCK" | "SCX" => new.push(role(Bus::I2c, Line::Clock)),
                    _ => {}
                }
            }
            // `T1IN` and `R1OUT` of drivers for RS232.
            for (head, tail, line) in [("T", "IN", Line::Tx), ("R", "OUT", Line::Rx)] {
                let which = name.strip_prefix(head).and_then(|n| n.strip_suffix(tail));
                if let Some(which) =
                    which.filter(|w| w.len() == 1 && w.chars().all(|c| c.is_ascii_digit()))
                {
                    new.push(Role { bus: Bus::Uart, which: which.to_owned(), line });
                    self.listens = true;
                }
            }
            p.roles = new;
        }
        self.is_led = !self.rank.0
            && self.ports.iter().any(|p| {
                p.kind == PinKind::Input
                    && p.roles
                        .iter()
                        .any(|r| r.line == Line::Select && matches!(r.bus, Bus::Spi | Bus::Qspi))
            });
        self.listens |= drives_can
            || is_485
            || is_named("LIN")
            || self.ports.iter().any(|p| {
                p.kind == PinKind::Input
                    && p.roles.iter().any(|r| (r.bus, r.line) == (Bus::Uart, Line::Tx))
            });
    }

    /// All interfaces of a kind, each with the pins for its lines.
    fn all(&self, bus: Bus) -> BTreeMap<String, Lines> {
        let mut out: BTreeMap<String, Lines> = BTreeMap::new();
        for (i, p) in self.ports.iter().enumerate() {
            for r in p.roles.iter().filter(|r| r.bus == bus) {
                out.entry(r.which.clone()).or_default().entry(r.line).or_default().push(i);
            }
        }
        // `SDA/SDI` next to `SCL1`: what has no number belongs to all.
        if let Some(plain) = out.get("").cloned().filter(|_| out.len() == 2) {
            for lines in out.values_mut() {
                for (line, ports) in &plain {
                    lines.entry(*line).or_insert_with(|| ports.clone());
                }
            }
        }
        let any: Vec<usize> = (0..self.ports.len()).filter(|&i| self.ports[i].any).collect();
        let slow = [Bus::I2c, Bus::Spi, Bus::Uart, Bus::CanLogic, Bus::I2s];
        if !any.is_empty() && slow.contains(&bus) {
            use Line::*;
            let lines: &[Line] = match bus {
                Bus::I2c => &[Data, Clock],
                Bus::Spi => &[Clock, Mosi, Miso, Select],
                Bus::I2s => &[Clock, Word, In, Out],
                _ => &[Tx, Rx],
            };
            // Under a name that sorts last, as pins that are made for it are better.
            out.insert("~".to_owned(), lines.iter().map(|l| (*l, any.clone())).collect());
        }
        out
    }
}

/// The line of the other chip that belongs to this one, as this one would call it.
fn opposite(bus: Bus, line: Line, crossed: bool) -> Line {
    use Line::*;
    match (bus, line) {
        (Bus::Uart, _) if !crossed => line,
        (Bus::Uart, Tx) => Rx,
        (Bus::Uart, Rx) => Tx,
        (Bus::Uart, Rts) => Cts,
        (Bus::Uart, Cts) => Rts,
        (Bus::I2s, In) => Out,
        (Bus::I2s, Out) => In,
        _ => line,
    }
}

/// Data in and out of a chip, by who is in charge.
fn settled_line(bus: Bus, line: Line, in_charge: bool) -> Line {
    match (bus, line, in_charge) {
        (Bus::Spi, Line::In, true) | (Bus::Spi, Line::Out, false) => Line::Miso,
        (Bus::Spi, Line::Out, true) | (Bus::Spi, Line::In, false) => Line::Mosi,
        _ => line,
    }
}

fn settled(bus: Bus, lines: &Lines, in_charge: bool) -> Lines {
    let mut out = Lines::new();
    for (line, ports) in lines {
        let line = settled_line(bus, *line, in_charge);
        out.entry(line).or_default().extend(ports);
    }
    out
}

/// What has to be there for the interface to work.
fn is_whole(bus: Bus, has: &BTreeSet<Line>) -> bool {
    use Line::*;
    let all = |lines: &[Line]| lines.iter().all(|l| has.contains(l));
    let any = |lines: &[Line]| lines.iter().any(|l| has.contains(l));
    match bus {
        Bus::Usb | Bus::Can | Bus::Rs485 => all(&[Plus, Minus]),
        Bus::I2c | Bus::Swd => all(&[Data, Clock]),
        Bus::Spi => all(&[Clock]) && any(&[Mosi, Miso]),
        Bus::Qspi => all(&[Clock, Bit(0), Bit(1), Bit(2), Bit(3)]),
        Bus::Uart => any(&[Tx, Rx]),
        Bus::CanLogic => all(&[Tx, Rx]),
        Bus::I2s => all(&[Clock, Word]) && any(&[In, Out, Data]),
        Bus::Sd => all(&[Clock, Command, Bit(0)]),
        Bus::Jtag => all(&[Clock, Mode, In, Out]),
    }
}

fn word(bus: Bus, line: Line) -> String {
    use Line::*;
    let word = match (bus, line) {
        (Bus::I2c, Data) => "SDA",
        (Bus::I2c, Clock) => "SCL",
        (Bus::Swd, Data) => "SWDIO",
        (Bus::Swd, Clock) => "SWCLK",
        (Bus::Swd, _) => "SWO",
        (Bus::Jtag, Clock) => "TCK",
        (Bus::Jtag, Mode) => "TMS",
        (Bus::Jtag, In) => "TDI",
        (Bus::Jtag, _) => "TDO",
        (Bus::I2s, Clock) => "BCLK",
        (Bus::Sd, Clock) => "CLK",
        (Bus::Sd | Bus::Qspi, Bit(n)) => return format!("D{n}"),
        (Bus::Usb, Plus) => "D+",
        (Bus::Usb, _) => "D-",
        (Bus::Can, Plus) => "H",
        (Bus::Can, _) => "L",
        (Bus::Rs485, Plus) => "A",
        (Bus::Rs485, _) => "B",
        (_, Clock) => "SCK",
        (_, Mosi) => "MOSI",
        (_, Miso) => "MISO",
        (_, Select) => "CS",
        (_, Tx) => "TX",
        (_, Rx) => "RX",
        (_, Rts) => "RTS",
        (_, Cts) => "CTS",
        (_, Word) => "WS",
        (_, Master) => "MCLK",
        (_, Command) => "CMD",
        (_, In) => "DIN",
        (_, Out) => "DOUT",
        (_, Data) => "DATA",
        (_, Mode | Trace | Plus | Minus | Bit(_)) => "SIG",
    };
    word.to_owned()
}

type Pins = HashMap<(usize, usize), usize>;

/// The net of each pin, by its part and its place in the symbol.
fn pins(nets: &Nets) -> Pins {
    let mut on = Pins::new();
    for (n, net) in nets.all.iter().enumerate() {
        for (_, item) in &net.items {
            if let Item::Pin { part, pin } = *item {
                on.insert((part as usize, pin as usize), n);
            }
        }
    }
    on
}

/// Every interface that can join two chips, given by a part of each, with the best first. Pins that
/// are in use for something else are left alone.
pub fn links(design: &Design, nets: &Nets, a: usize, b: usize) -> Vec<Link> {
    let view = View::of(design, nets);
    let on = pins(nets);
    let chip = |p: usize| view.chips.iter().find(|c| c.units.contains(&p));
    let (Some(a), Some(b)) = (chip(a), chip(b)) else { return Vec::new() };
    if a.part == b.part {
        return Vec::new();
    }
    let mut a = Side::new(design, nets, &view, &on, a);
    let mut b = Side::new(design, nets, &view, &on, b);
    if b.rank > a.rank {
        std::mem::swap(&mut a, &mut b);
    }
    let volts = [&a, &b].map(|s| volts(nets, s));
    let mut out = Vec::new();
    for bus in [
        Bus::Usb,
        Bus::I2c,
        Bus::Spi,
        Bus::Qspi,
        Bus::Uart,
        Bus::CanLogic,
        Bus::Can,
        Bus::Rs485,
        Bus::I2s,
        Bus::Sd,
        Bus::Swd,
        Bus::Jtag,
    ] {
        for (own, first) in &a.all(bus) {
            for (other, second) in &b.all(bus) {
                if own == "~" && other == "~" {
                    continue;
                }
                // Two chips that a third one leads share the wires, but not what selects them.
                let both_led = a.is_led && b.is_led && matches!(bus, Bus::Spi | Bus::Qspi);
                let mut first = settled(bus, first, !both_led);
                let mut second = settled(bus, second, false);
                if both_led {
                    first.remove(&Line::Select);
                    second.remove(&Line::Select);
                }
                let found = link(&a, &b, bus, &first, &second, nets, &view);
                let Some(mut link) = found else { continue };
                let has_name = own.contains(|c: char| c.is_ascii_alphabetic());
                link.name = match own.as_str() {
                    w if has_name => w.to_owned(),
                    "~" => bus.word().to_owned(),
                    w => format!("{}{w}", bus.word()),
                };
                if both_led {
                    link.notes
                        .push("each of the two needs a pin of its own that selects it".to_owned());
                }
                if own == "~" || other == "~" {
                    link.cost += 5;
                }
                if let [Some(v), Some(w)] = volts
                    && (v - w).abs() > 0.2 * v.max(w)
                    && !matches!(bus, Bus::Usb | Bus::Can | Bus::Rs485)
                {
                    link.notes.push(format!(
                        "{} runs on {v} V and {} on {w} V: check that both can take the other's level, or shift it",
                        a.chip.reference, b.chip.reference
                    ));
                }
                out.push(link);
            }
        }
    }
    out.sort_by_key(|l: &Link| l.cost);
    out
}

/// The supply of a chip, if all its supplies with a known voltage have the same.
fn volts(nets: &Nets, side: &Side) -> Option<f64> {
    let supplies = side.chip.pins.iter().filter(|p| p.kind == PinKind::PowerIn);
    let known =
        supplies.filter_map(|p| nets.all.get(p.net?)).filter_map(|n| ecad_intent::volts(&n.name));
    let mut known: Vec<f64> = known.filter(|v| *v > 0.0).collect();
    known.dedup();
    if let [one] = known[..] { Some(one) } else { None }
}

fn link(
    a: &Side,
    b: &Side,
    bus: Bus,
    first: &Lines,
    second: &Lines,
    nets: &Nets,
    view: &View,
) -> Option<Link> {
    let crossed = a.listens == b.listens;
    // Whether a net already carries this interface, for chips that share one.
    let carries = |n: usize, line: Line| {
        nets.all[n].nodes.iter().any(|q| {
            let chip = view.chips.iter().find(|c| c.reference == q.reference);
            chip.is_some_and(|c| ![a.chip.part, b.chip.part].contains(&c.part))
                && roles(&q.name).iter().any(|r| r.bus == bus)
        }) && line != Line::Select
    };
    let mut wires: Vec<(Line, usize, usize, bool)> = Vec::new();
    let mut cost = 0;
    let (mut used_a, mut used_b) = (BTreeSet::new(), BTreeSet::new());
    let mut notes = Vec::new();
    // The lines with the least choice first.
    let mut order: Vec<(Line, Line)> = Vec::new();
    for l in second.keys() {
        let line = opposite(bus, *l, crossed);
        let mate = |m: &Line| {
            *m == line
                || (bus == Bus::I2s
                    && matches!(
                        (*m, *l),
                        (Line::Data, Line::In | Line::Out) | (Line::In | Line::Out, Line::Data)
                    ))
        };
        if let Some(m) = first.keys().find(|m| mate(m)) {
            order.push((*m, *l));
        }
    }
    order.sort_by_key(|(m, l)| (first[m].len() * second[l].len(), *m));
    // Pins that one controller offers for one interface are best close together.
    let mut last: Option<Pt> = None;
    for (m, l) in order {
        let mut best: Option<(i64, usize, usize, bool)> = None;
        for &i in first[&m].iter().filter(|i| !used_a.contains(*i)) {
            for &j in second[&l].iter().filter(|j| !used_b.contains(*j)) {
                let (p, q) = (&a.ports[i], &b.ports[j]);
                let is_there = p.net.is_some() && p.net == q.net;
                let shared = |p: &Port| {
                    p.state == Use::Taken && bus.is_shared() && p.net.is_some_and(|n| carries(n, m))
                };
                let price = match (p.state, q.state) {
                    _ if is_there => -200,
                    (Use::Never, _) | (_, Use::Never) => continue,
                    (Use::Open, Use::Open) => 0,
                    (Use::Taken, Use::Open) if shared(p) => -100,
                    (Use::Open, Use::Taken) if shared(q) => -100,
                    _ => continue,
                };
                let far =
                    |a: Pt, b: Pt| (i64::from(a.x - b.x).abs() + i64::from(a.y - b.y).abs()) / MM;
                let mut price = price + if p.sheet == q.sheet { far(p.at, q.at) / 20 } else { 10 };
                if let Some(o) = last {
                    price += far(o, p.at) / 5;
                }
                // Without these a chip can no longer be programmed.
                let is_debug = |p: &Port| {
                    p.roles.iter().any(|r| matches!(r.bus, Bus::Swd | Bus::Jtag))
                        && p.roles.len() > 1
                };
                if !matches!(bus, Bus::Swd | Bus::Jtag) && is_debug(p) {
                    price += 60;
                }
                // Pins that are for nothing else, such as those for the memory of an RP2040.
                if !p.free && p.roles.len() == 1 {
                    price -= 10;
                }
                if best.is_none_or(|b| price < b.0) {
                    best = Some((price, i, j, is_there));
                }
            }
        }
        let Some((price, i, j, is_there)) = best else { continue };
        cost += price;
        used_a.insert(i);
        used_b.insert(j);
        last = Some(a.ports[i].at);
        wires.push((m, i, j, is_there));
        // A socket for USB-C has each line twice, so that the plug fits both ways.
        if bus == Bus::Usb {
            for (own, side, ports) in [(false, b, &second[&l]), (true, a, &first[&m])] {
                let used = if own { i } else { j };
                for &k in ports.iter().filter(|k| **k != used) {
                    if side.ports[k].end.name == side.ports[used].end.name
                        && side.ports[k].state == Use::Open
                    {
                        let there = side.ports[k].net.is_some()
                            && side.ports[k].net == side.ports[used].net;
                        let pair = if own { (k, j) } else { (i, k) };
                        wires.push((m, pair.0, pair.1, there));
                    }
                }
            }
        }
    }
    let has: BTreeSet<Line> = wires.iter().map(|w| w.0).collect();
    if !is_whole(bus, &has) {
        return None;
    }
    // Any pin will do to select a chip.
    if bus == Bus::Spi && !has.contains(&Line::Select) && second.contains_key(&Line::Select) {
        let open = second[&Line::Select].iter().find(|j| b.ports[**j].state == Use::Open);
        let near = last.unwrap_or_default();
        let mut free: Vec<usize> = (0..a.ports.len())
            .filter(|i| {
                let p = &a.ports[*i];
                p.free
                    && p.state == Use::Open
                    && p.net.is_none_or(|n| nets.all[n].items.len() == 1)
                    && !used_a.contains(i)
                    && !p.roles.iter().any(|r| matches!(r.bus, Bus::Swd | Bus::Jtag))
            })
            .collect();
        free.sort_by_key(|&i| {
            let at = a.ports[i].at;
            i64::from(at.x - near.x).abs() + i64::from(at.y - near.y).abs()
        });
        match (open, free.first()) {
            (Some(&j), Some(&i)) => {
                wires.push((Line::Select, i, j, false));
                notes.push(format!(
                    "{} was picked to select {} because it is free and near; any other free pin works too",
                    a.ports[i].end.name, b.chip.reference
                ));
            }
            (Some(_), None) => {
                notes.push(format!("{} still needs a pin that selects it", b.chip.reference));
            }
            _ => {}
        }
    }
    for l in second.keys() {
        let line = opposite(bus, *l, crossed);
        if !wires.iter().any(|w| w.0 == line || (bus == Bus::I2s && w.0 == Line::Data))
            && *l != Line::Select
        {
            cost += 30;
            if !matches!(line, Line::Rts | Line::Cts | Line::Trace | Line::Master) {
                notes.push(format!("no free pin for {}", word(bus, line)));
            }
        }
    }
    if bus == Bus::Uart {
        for s in [a, b].into_iter().filter(|s| s.is_plug()) {
            notes.push(format!(
                "TX goes to RX. If {} names its pins from this board's side, they must not cross",
                s.chip.reference
            ));
        }
    }
    wires.sort_by_key(|w| (w.0, w.1, w.2));
    let end = |s: &Side, i: usize| s.ports[i].end.clone();
    let wires = wires.into_iter().map(|(line, i, j, is_there)| Wire {
        signal: word(bus, line),
        from: end(a, i),
        to: end(b, j),
        is_there,
    });
    Some(Link { bus, name: String::new(), wires: wires.collect(), notes, cost })
}

/// The distance under which wires read better than names.
const NEAR: Nm = 60 * crate::room::STEP;
