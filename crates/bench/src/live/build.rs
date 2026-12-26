//! Writes the circuit of a board that runs, and finds out what its chips, buttons and lights do.

use super::brain::{Brain, Joint};
use super::hands::{Touch, contacts, joins};
use super::logic::{self, Family, Memory, Out, Pin as Place};
use super::ports::{Acts, Chip, Drive, Input, OFF, Output, Scale, Sense};
use crate::Bench;
use crate::element::{Curve, Does, End};
use crate::known::{self, ChipKind};
use crate::view::{View, is_called, is_supply_pin};
use ecad_board::NetId;
use ecad_mcu::{Model, Place as Leg};
use ecad_roles::{Kind, NetKind, PadRef};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

/// What a contact resists that is closed, in ohms.
const CONTACT: f64 = 0.02;
/// What an open input still takes, and what holds the free pins of a processor low, in ohms.
const LEAK: f64 = 1e9;
const HOLDS_LOW: f64 = 1e8;
/// What a pin of a processor resists, in ohms.
const PIN: f64 = 40.0;
/// The same for an AVR at 5 V (its data sheet: 0.45 to 0.5 V at 20 mA), and its weak resistor to the
/// supply: 138 µA at 5 V.
const AVR_PIN: f64 = 24.0;
const PULL_UP: f64 = 36e3;
/// Where an AVR sees high and low, as parts of its supply, and below which voltage it is switched off.
const AVR_SEES: (f64, f64) = (0.52, 0.43);
const AVR_LEAST: (f64, f64) = (2.7, 2.65);
/// Its clock without a quartz.
const AVR_CLOCK: f64 = 8e6;
/// A relay pulls at this part of the voltage of its coil, and lets go at that one.
const PULLS: f64 = 0.7;
const LETS_GO: f64 = 0.2;
/// How long it takes, in seconds.
const RELAY: f64 = 5e-3;
/// Comparators of the usual kind take this long.
const COMPARATOR: f64 = 3e-7;
/// Pins that no program moves.
const FIXED: [&str; 20] = [
    "GND", "VSS", "AVSS", "DVSS", "VEE", "EN", "CHIP_EN", "RST", "NRST", "RSTN", "#RSTN", "RESET",
    "RESETN", "MCLR", "OSCI", "OSCO", "XTAL", "XIN", "XOUT", "VREF",
];
/// A diode in the output of a bipolar chip.
const DIODES: &str = ".model mout D(Is=1e-14 N=2)\n";

/// Names that get numbers.
#[derive(Default)]
pub(crate) struct Names {
    pub all: Vec<String>,
    places: HashMap<String, usize>,
}

impl Names {
    fn at(&mut self, name: &str) -> usize {
        if let Some(&at) = self.places.get(name) {
            return at;
        }
        self.all.push(name.to_owned());
        self.places.insert(name.to_owned(), self.all.len() - 1);
        self.all.len() - 1
    }
}

/// How something is moved by hand.
#[derive(Clone, Debug)]
pub(crate) enum Moves {
    /// By their places among the outputs.
    Contacts(Vec<usize>),
    /// Two resistors, and what both resist together.
    Halves([usize; 2], f64),
}

#[derive(Clone, Debug)]
pub(crate) struct Handle {
    pub part: Option<u32>,
    pub touch: Touch,
    /// Which one it is, if a part has several.
    pub place: Option<u32>,
    pub net: Option<NetId>,
    pub value: f64,
    pub moves: Moves,
}

/// A light, by its place among the elements of the circuit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lamp {
    pub part: u32,
    pub element: usize,
    pub colour: [u8; 3],
}

/// A pin that a program would move.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Free {
    pub pad: PadRef,
    pub output: usize,
}

/// The circuit as text, and what belongs to it. Nodes and elements are places among the names.
pub(crate) struct Plan<'a> {
    bench: &'a Bench<'a>,
    view: View<'a>,
    pub text: String,
    /// Elements of the bench that are written here instead.
    pub without: HashSet<usize>,
    pub nodes: Names,
    pub elements: Names,
    pub chips: Vec<Chip>,
    pub outputs: Vec<Output>,
    pub handles: Vec<Handle>,
    pub lamps: Vec<Lamp>,
    pub pins: Vec<Free>,
    pub brains: Vec<Brain>,
    /// The nets of pins that turn regulators on.
    pub moved: HashSet<NetId>,
    /// The parts whose work is simulated here.
    pub works: Vec<u32>,
    /// Chips that only take their current.
    pub idle: Vec<u32>,
}

/// What an output is joined to: a node, what it resists, and how many diodes are in between.
type Side<'a> = Option<(&'a str, f64, u8)>;

/// The supply and the ground of a chip.
struct Power {
    high: String,
    low: String,
}

impl<'a> Plan<'a> {
    /// `wakers` are the pins that turn regulators on.
    pub fn new(bench: &'a Bench<'a>, wakers: &[PadRef]) -> Plan<'a> {
        let mut plan = Plan {
            bench,
            view: bench.view(),
            text: DIODES.to_owned(),
            without: HashSet::new(),
            nodes: Names::default(),
            elements: Names::default(),
            chips: Vec::new(),
            outputs: Vec::new(),
            handles: Vec::new(),
            lamps: Vec::new(),
            pins: Vec::new(),
            brains: Vec::new(),
            moved: HashSet::new(),
            works: Vec::new(),
            idle: Vec::new(),
        };
        let present = |part: &u32| !plan.view.is_absent(*part);
        let parts: Vec<u32> = (0..bench.parts.len() as u32).filter(present).collect();
        for &part in &parts {
            match plan.view.part_kind(part) {
                Kind::Switch | Kind::Jumper => plan.switch(part),
                Kind::Connector if plan.view.part(part).reference.starts_with("SW") => {
                    plan.switch(part);
                }
                Kind::Resistor => plan.knob(part),
                Kind::Relay => plan.relay(part),
                Kind::Led => plan.lamps(part),
                Kind::Chip if plan.logic(part) || plan.timer(part) => plan.works.push(part),
                _ => {}
            }
        }
        plan.comparators();
        plan.plugs();
        for &part in &parts {
            if plan.view.part_kind(part) == Kind::Chip && !plan.works.contains(&part) {
                match Model::of(&plan.view.names(part)) {
                    Some(model) => plan.brain(part, model, wakers),
                    None => plan.free_pins(part, wakers),
                }
            }
        }
        plan.idle = parts.into_iter().filter(|p| plan.is_idle(*p)).collect();
        // What people reach for comes first, and what they solder last.
        let view = plan.view;
        plan.handles.sort_by_key(|h| match h.touch {
            _ if h.part.is_some_and(|p| view.part_kind(p) == Kind::Jumper) => 4,
            Touch::Button => 0,
            Touch::Switch | Touch::Choice => 1,
            Touch::Knob => 2,
            Touch::Plug => 3,
        });
        plan
    }

    /// Whether a chip takes current and does nothing else.
    fn is_idle(&self, part: u32) -> bool {
        let v = self.view;
        let known = known::chip(&v.names(part)).map(|k| k.kind);
        v.part_kind(part) == Kind::Chip
            && !self.works.contains(&part)
            && !self.pins.iter().any(|p| p.pad.part == part)
            && !self.brains.iter().any(|b| b.part == part)
            && !matches!(known, Some(ChipKind::Amplifiers(_) | ChipKind::Protector))
            && self.power(part).is_some()
    }

    fn node(&self, end: End) -> String {
        end.node(&self.view, &HashMap::new())
    }

    fn at(&mut self, pad: PadRef) -> String {
        self.node(End::Pad(pad))
    }

    /// Writes an output that can be joined to two sides.
    fn output(&mut self, node: &str, high: Side, low: Side, now: Drive) -> usize {
        let k = self.outputs.len();
        let mut side = |letter: char, side: Side, is_on: bool| {
            let (to, ohms, diodes) = side?;
            let start = if is_on { ohms } else { OFF };
            let _ = match diodes {
                0 => writeln!(self.text, "Ro{k}{letter} {to} {node} {start:e}"),
                _ => writeln!(
                    self.text,
                    "Ro{k}{letter} {to} o{k}{letter} {start:e}\nDo{k}{letter} o{k}{letter} {node} mout"
                ),
            };
            Some((self.elements.at(&format!("ro{k}{letter}")), ohms))
        };
        let high = side('h', high, now == Drive::High);
        let low = side('l', low, now == Drive::Low);
        self.outputs.push(Output { high, low, now, clock: None });
        k
    }

    /// The supply that a chip runs from: the one that it takes the most of.
    fn power(&self, part: u32) -> Option<Power> {
        let own = self.bench.elements.iter().filter(|e| e.part == part);
        let loads = own.filter_map(|e| match e.does {
            Does::Load { normal, .. } => Some((normal, &e.ends)),
            _ => None,
        });
        let (_, ends) = loads.max_by(|a, b| a.0.total_cmp(&b.0))?;
        Some(Power { high: self.node(ends[0]), low: self.node(ends[1]) })
    }

    fn wakes(&mut self, power: &Power, least: f64) -> Option<Sense> {
        let (node, ground) = (self.nodes.at(&power.high), self.nodes.at(&power.low));
        let down = 0.9 * least;
        Some(Sense { node, ground, scale: Scale::Volts, up: least, down, is_high: false })
    }

    /// The pad with a number.
    fn pad(&self, part: u32, number: u32) -> Option<PadRef> {
        let number = number.to_string();
        let mut pads = self.view.by_number(part).into_iter();
        pads.find(|&r| self.view.roles.pad(r).number == number)
    }

    fn logic(&mut self, part: u32) -> bool {
        let Some((units, family)) = logic::chip(&self.view.names(part)) else { return false };
        let Some(power) = self.power(part) else { return false };
        // In another package the pins would have other numbers.
        let numbers = units.iter().flat_map(|u| {
            let outputs = u.outputs.iter().flat_map(|o| match *o {
                Out::Pin(p) => [p, p],
                Out::Way(a, b) => [a, b],
            });
            u.inputs.iter().copied().chain(outputs).filter_map(|p| match p {
                Place::Number(n) => Some(n),
                Place::Always(_) => None,
            })
        });
        let fits = |n: u32| {
            let pad = self.pad(part, n)?;
            let name = self.view.pin(pad);
            (!matches!(&*name, "VCC" | "VDD" | "GND" | "VSS" | "VEE")).then_some(())
        };
        if numbers.map(fits).any(|f| f.is_none()) {
            return false;
        }
        let Family { plain, steady, in_volts, ohms, way, diodes, delay, least, pull } = family;
        let supply = self.nodes.at(&power.high);
        let ground = self.nodes.at(&power.low);
        let scale = if in_volts { Scale::Volts } else { Scale::Of(supply) };
        for unit in units {
            let (up, down) = if unit.is_steady { steady } else { plain };
            let mut inputs = Vec::new();
            for &place in &unit.inputs {
                let pad = match place {
                    Place::Always(is_high) => {
                        inputs.push(Input::Always(is_high));
                        continue;
                    }
                    Place::Number(n) => self.pad(part, n),
                };
                let node = pad.map(|p| self.at(p)).unwrap_or_default();
                let name = format!("Ri{part}x{}", self.chips.len() * 32 + inputs.len());
                let _ = match pull {
                    Some(ohms) => writeln!(self.text, "{name} {node} {} {ohms:e}", power.high),
                    None => writeln!(self.text, "{name} {node} {} {LEAK:e}", power.low),
                };
                let node = self.nodes.at(&node);
                inputs.push(Input::Senses(Sense { node, ground, scale, up, down, is_high: false }));
            }
            let mut outputs = Vec::new();
            for out in &unit.outputs {
                outputs.push(match *out {
                    Out::Pin(Place::Number(n)) => {
                        let node = self.pad(part, n).map(|p| self.at(p)).unwrap_or_default();
                        let high = (&*power.high, ohms.0, diodes);
                        let high = (!unit.is_open).then_some(high);
                        let low = Some((&*power.low, ohms.1, 0));
                        Some(self.output(&node, high, low, Drive::Off))
                    }
                    Out::Way(Place::Number(a), Place::Number(b)) => {
                        let [a, b] = [a, b]
                            .map(|n| self.pad(part, n).map(|p| self.at(p)).unwrap_or_default());
                        Some(self.output(&a, Some((&b, way, 0)), None, Drive::Off))
                    }
                    _ => None,
                });
            }
            let power = self.wakes(&power, least);
            let acts = Acts::Logic(unit, Memory::default());
            self.chips.push(Chip { power, inputs, outputs, acts, delay });
        }
        true
    }

    /// The 555 and the two of them in a 556.
    fn timer(&mut self, part: u32) -> bool {
        let names = self.view.names(part);
        let count = self.view.by_number(part).len();
        // Trigger, output, reset, control, threshold, discharge.
        let places: &[[u32; 6]] = match count {
            8 | 9 if names.contains("555") => &[[2, 3, 4, 5, 6, 7]],
            14 if names.contains("556") => &[[6, 5, 4, 3, 2, 1], [8, 9, 10, 11, 12, 13]],
            _ => return false,
        };
        let is_timer = ["NE55", "LM55", "SE55", "NA55", "SA55", "TLC55", "LMC55", "ICM755", "TS55"];
        let is_field = ["TLC55", "LMC55", "ICM755", "TS55"].iter().any(|n| names.contains(n));
        if !is_timer.iter().any(|n| names.contains(n)) {
            return false;
        }
        let Some(power) = self.power(part) else { return false };
        let ground = self.nodes.at(&power.low);
        for place in places {
            let pads = place.map(|n| self.pad(part, n));
            if pads.contains(&None) {
                return false;
            }
            let [trigger, output, reset, control, threshold, discharge] =
                pads.map(|p| p.map(|p| self.at(p)).unwrap_or_default());
            let k = self.chips.len();
            // Three resistors of 5 kΩ gave it its name. Those with field transistors have 100 kΩ.
            let ohms = if is_field { 1e5 } else { 5e3 };
            let (high, low) = (&power.high, &power.low);
            let _ = writeln!(
                self.text,
                "Rt{k}a {high} {control} {ohms:e}\nRt{k}b {control} {low} {:e}\n\
                 Rt{k}c {high} {reset} 1meg\nRt{k}d {trigger} {low} {LEAK:e}\n\
                 Rt{k}e {threshold} {low} {LEAK:e}",
                2.0 * ohms
            );
            let above = if is_field { (high.as_str(), 150.0, 0) } else { (high.as_str(), 5.0, 1) };
            let below = (low.as_str(), if is_field { 25.0 } else { 15.0 }, 0);
            let out = self.output(&output, Some(above), Some(below), Drive::Off);
            let empties = self.output(&discharge, None, Some((low, 15.0, 0)), Drive::Off);
            let scale = Scale::Of(self.nodes.at(&control));
            let mut sense = |node: &str, scale, up, down| {
                let node = self.nodes.at(node);
                Input::Senses(Sense { node, ground, scale, up, down, is_high: false })
            };
            let inputs = vec![
                sense(&threshold, scale, 1.0, 0.98),
                sense(&trigger, scale, 0.51, 0.5),
                sense(&reset, Scale::Volts, 0.8, 0.6),
            ];
            let least = if is_field { 1.8 } else { 4.0 };
            let power = self.wakes(&power, least);
            let outputs = vec![Some(out), Some(empties)];
            self.chips.push(Chip { power, inputs, outputs, acts: Acts::Timer(false), delay: 1e-7 });
        }
        true
    }

    fn comparators(&mut self) {
        for (i, e) in self.bench.elements.iter().enumerate() {
            if e.does != Does::Comparator {
                continue;
            }
            self.without.insert(i);
            let [plus, minus, output, high, low] = [0, 1, 2, 3, 4].map(|k| self.node(e.ends[k]));
            let k = self.chips.len();
            let _ = writeln!(self.text, "Rc{k}a {plus} 0 {LEAK:e}\nRc{k}b {minus} 0 {LEAK:e}");
            let out = self.output(&output, None, Some((&low, 30.0, 0)), Drive::Off);
            let (node, unit) = (self.nodes.at(&minus), self.nodes.at(&plus));
            let ground = self.nodes.at(&low);
            let scale = Scale::Of(unit);
            let sense = Sense { node, ground, scale, up: 1.0, down: 1.0, is_high: false };
            let power = self.wakes(&Power { high, low }, 1.8);
            let (inputs, outputs) = (vec![Input::Senses(sense)], vec![Some(out)]);
            let acts = Acts::Compare;
            self.chips.push(Chip { power, inputs, outputs, acts, delay: COMPARATOR });
        }
    }

    fn switch(&mut self, part: u32) {
        let v = self.view;
        let all = contacts(&v, part);
        if all.is_empty() {
            return;
        }
        // It starts as it was taken at rest.
        let own = self.bench.elements.iter().enumerate().filter(|e| e.1.part == part);
        let own: Vec<_> = own.map(|e| (e.0, &e.1.ends)).collect();
        self.without.extend(own.iter().map(|e| e.0));
        let is_joined = |pads: [Option<PadRef>; 2]| {
            own.iter().any(|(_, ends)| match (ends[0].net(&v), ends[1].net(&v)) {
                (Some(a), Some(b)) => joins(&v, pads, [a, b]),
                _ => false,
            })
        };
        let several = all.len() > 1;
        for (i, c) in all.iter().enumerate() {
            let mut outputs = Vec::new();
            let is_choice = c.touch == Touch::Choice;
            let is_second = c.poles.iter().any(|p| is_joined([p[0], p[2]]));
            let is_first = c.poles.iter().any(|p| is_joined([p[0], p[1]]));
            let is_on = if is_choice { is_second } else { is_first };
            for pole in &c.poles {
                let [middle, first, second] = pole.map(|p| p.map(|p| self.at(p)));
                let Some(middle) = middle else { continue };
                let [first, second] =
                    [&first, &second].map(|s| s.as_deref().map(|s| (s, CONTACT, 0)));
                let now = match (is_choice, is_on) {
                    (true, true) => Drive::Low,
                    (true, false) | (false, true) => Drive::High,
                    (false, false) => Drive::Off,
                };
                outputs.push(self.output(&middle, first, second, now));
            }
            self.handles.push(Handle {
                part: Some(part),
                touch: c.touch,
                place: several.then_some(i as u32 + 1),
                net: None,
                value: f64::from(u8::from(is_on)),
                moves: Moves::Contacts(outputs),
            });
        }
    }

    /// A resistor to turn is two of half its value.
    fn knob(&mut self, part: u32) {
        let own = self.bench.elements.iter().enumerate().filter(|e| e.1.part == part);
        let own: Vec<_> = own.collect();
        let &[(a, first), (b, second)] = &own[..] else { return };
        let (Does::Resistor { ohms: x }, Does::Resistor { ohms: y }) = (first.does, second.does)
        else {
            return;
        };
        if first.ends[1] != second.ends[0] {
            return;
        }
        let halves = [a, b].map(|i| self.elements.at(&format!("r{i}")));
        self.handles.push(Handle {
            part: Some(part),
            touch: Touch::Knob,
            place: None,
            net: None,
            value: 0.5,
            moves: Moves::Halves(halves, x + y),
        });
    }

    fn relay(&mut self, part: u32) {
        let v = self.view;
        let pad =
            |name: &str| v.pads(part).find(|&r| v.pin(r) == name || v.roles.pad(r).number == name);
        let (Some(a), Some(b)) = (pad("A1"), pad("A2")) else { return };
        let coil = self.bench.elements.iter().find(|e| e.part == part);
        let Some(Does::Resistor { ohms }) = coil.map(|e| e.does) else { return };
        // Its value was made from its voltage and 0.36 W.
        let volts = (0.36 * ohms).sqrt();
        let mut outputs = Vec::new();
        for n in 1..=4 {
            let [middle, closed, open] = [1, 2, 4].map(|k| pad(&format!("{n}{k}")));
            let open = open.or_else(|| pad(&format!("{n}3")));
            let sides = [middle, closed, open].map(|p| p.map(|p| self.at(p)));
            let [Some(middle), closed, open] = &sides else { continue };
            let [closed, open] = [closed, open].map(|s| s.as_deref().map(|s| (s, CONTACT, 0)));
            outputs.push(Some(self.output(middle, closed, open, Drive::High)));
        }
        if outputs.is_empty() {
            return;
        }
        let k = self.chips.len();
        let (a, b) = (self.at(a), self.at(b));
        // Which way around does not matter.
        let _ = writeln!(self.text, "Bc{k} c{k} 0 V=abs(v({a},{b}))");
        let (node, ground) = (self.nodes.at(&format!("c{k}")), self.nodes.at("0"));
        let (up, down) = (PULLS * volts, LETS_GO * volts);
        let sense = Sense { node, ground, scale: Scale::Volts, up, down, is_high: false };
        let inputs = vec![Input::Senses(sense)];
        self.chips.push(Chip { power: None, inputs, outputs, acts: Acts::Relay, delay: RELAY });
        self.works.push(part);
    }

    fn lamps(&mut self, part: u32) {
        let own = self.bench.elements.iter().enumerate();
        let own =
            own.filter(|(_, e)| e.part == part && matches!(e.does, Does::Diode(Curve::Light(_))));
        let own: Vec<usize> = own.map(|e| e.0).collect();
        let about = self.view.about(part);
        for (i, &element) in own.iter().enumerate() {
            let colour = match own.len() {
                3 => [[255, 60, 40], [60, 255, 90], [60, 110, 255]][i],
                _ => colour(&about),
            };
            let element = self.elements.at(&format!("d{element}"));
            self.lamps.push(Lamp { part, element, colour });
        }
    }

    /// What brings power can be pulled out.
    fn plugs(&mut self) {
        for input in &self.bench.inputs {
            let Does::Source { ohms, .. } = self.bench.elements[input.element].does else {
                continue;
            };
            let (ohms, _) = self.bench.cable_of(input.element, ohms);
            let element = self.elements.at(&format!("r{}", input.element));
            let output =
                Output { high: Some((element, ohms)), low: None, now: Drive::High, clock: None };
            self.outputs.push(output);
            let new = self.outputs.len() - 1;
            // A plug takes all that comes through it along.
            let is_same = |h: &&mut Handle| {
                h.touch == Touch::Plug && h.part.is_some() && h.part == input.part
            };
            if let Some(plug) = self.handles.iter_mut().find(is_same)
                && let Moves::Contacts(all) = &mut plug.moves
            {
                all.push(new);
                continue;
            }
            self.handles.push(Handle {
                part: input.part,
                touch: Touch::Plug,
                place: None,
                net: Some(input.net),
                value: 1.0,
                moves: Moves::Contacts(vec![new]),
            });
        }
    }

    /// Pins that move only as a program says, or as a chip does that isn't known. Only those count
    /// at which something is simulated.
    fn free_pins(&mut self, part: u32, wakers: &[PadRef]) {
        let v = self.view;
        let known = known::chip(&v.names(part)).map(|k| k.kind);
        if matches!(
            known,
            Some(ChipKind::Amplifiers(_) | ChipKind::Comparators(_) | ChipKind::Protector)
        ) {
            return;
        }
        let Some(power) = self.power(part) else { return };
        let is_free = |r: &PadRef| {
            use ecad_schematic::PinKind::{Input, NoConnect, PowerIn, PowerOut};
            let pin = v.roles.pad(*r).pin;
            let name = v.pin(*r);
            let is_fixed = is_supply_pin(&name) || is_called(&name, &FIXED);
            v.kind(*r) == NetKind::Signal
                && !matches!(pin, Some(PowerIn | PowerOut | NoConnect))
                && !(pin == Some(Input) && known != Some(ChipKind::Program))
                && !is_fixed
                && (self.is_moved(part, v.net(*r)) || wakers.contains(r))
        };
        let pads: Vec<PadRef> = v.by_number(part).into_iter().filter(is_free).collect();
        for pad in pads {
            self.free_pin(pad, &power, wakers, PIN);
        }
    }

    /// Whether something is simulated at a net besides this part.
    fn is_moved(&self, part: u32, net: NetId) -> bool {
        let v = self.view;
        let at = |e: &crate::Element| e.ends.iter().any(|end| end.net(&v) == Some(net));
        let counts = |e: &crate::Element| {
            e.part != part && !matches!(e.does, Does::Capacitor { .. } | Does::Load { .. })
        };
        let is_working = |r: &PadRef| {
            let kind = v.part_kind(r.part);
            r.part != part
                && (self.works.contains(&r.part) || matches!(kind, Kind::Switch | Kind::Jumper))
        };
        self.bench.elements.iter().any(|e| counts(e) && at(e)) || v.on(net).iter().any(is_working)
    }

    /// Makes an output of a pin that a program moves.
    fn free_pin(&mut self, pad: PadRef, power: &Power, wakers: &[PadRef], ohms: f64) -> usize {
        // Those that were taken as turning a supply on do so.
        let own = self.bench.elements.iter().enumerate();
        let mut own = own.filter(|(_, e)| {
            e.part == pad.part
                && matches!(e.does, Does::Resistor { .. })
                && e.ends[0] == End::Pad(pad)
        });
        let held = own.next().map(|(i, e)| {
            self.without.insert(i);
            match self.node(e.ends[1]) == power.low {
                true => Drive::Low,
                false => Drive::High,
            }
        });
        // So do those that turn a regulator on.
        let is_waker = wakers.contains(&pad);
        if is_waker {
            self.moved.insert(self.view.net(pad));
        }
        let start = held.or(is_waker.then_some(Drive::High)).unwrap_or_default();
        let node = self.at(pad);
        let k = self.outputs.len();
        let _ = writeln!(self.text, "Ro{k}f {node} {} {HOLDS_LOW:e}", power.low);
        let (high, low) = ((&*power.high, ohms, 0), (&*power.low, ohms, 0));
        let output = self.output(&node, Some(high), Some(low), start);
        self.pins.push(Free { pad, output });
        output
    }

    /// A processor whose program can be run here.
    fn brain(&mut self, part: u32, model: Model, wakers: &[PadRef]) {
        let v = self.view;
        let Some(power) = self.power(part) else { return };
        let pads = v.by_number(part);
        let has_names = pads.iter().any(|r| matches!(Leg::of(&v.pin(*r)), Some(Leg::Pin(_))));
        let leg = |r: PadRef| match has_names {
            true => Leg::of(&v.pin(r)),
            false => Leg::numbered(v.roles.pad(r).number.parse().ok()?, pads.len()),
        };
        // A quartz at its pins gives the clock.
        let quartz = |r: &PadRef| {
            let others = v.on(v.net(*r)).iter().map(|o| o.part);
            others.into_iter().find(|p| v.part_kind(*p) == Kind::Crystal)
        };
        let clocks = |r: &PadRef| matches!(leg(*r), Some(Leg::Pin(6 | 7))) && quartz(r).is_some();
        let hz = pads.iter().filter(|r| clocks(r)).find_map(quartz).map(|p| {
            let rate = ecad_roles::value::number(v.footprint(p).value());
            // Written as 16 it means MHz, and so does 16mhz.
            let rate = rate.map(|r| match r {
                ..1.0 => r * 1e9,
                1.0..100.0 => r * 1e6,
                _ => r,
            });
            rate.filter(|r| (3e4..=2.1e7).contains(r)).unwrap_or(16e6)
        });
        let supply = self.nodes.at(&power.high);
        let ground = self.nodes.at(&power.low);
        let (up, down) = AVR_SEES;
        let sense =
            |node| Sense { node, ground, scale: Scale::Of(supply), up, down, is_high: false };
        let mut brain = Brain {
            part,
            model,
            hz: hz.unwrap_or(AVR_CLOCK),
            power: Sense {
                node: supply,
                scale: Scale::Volts,
                up: AVR_LEAST.0,
                down: AVR_LEAST.1,
                ..sense(supply)
            },
            reset: None,
            joints: Vec::new(),
            analog: [None; 8],
            reference: None,
            supply,
            run: None,
        };
        for &pad in &pads {
            let Some(leg) = leg(pad) else { continue };
            let is_used = self.is_moved(part, v.net(pad)) || wakers.contains(&pad);
            if !is_used || clocks(&pad) {
                continue;
            }
            let node = self.at(pad);
            match leg {
                Leg::Pin(14) => {
                    let k = self.outputs.len() + self.brains.len();
                    let _ = writeln!(self.text, "Rr{part}x{k} {} {node} 40k", power.high);
                    brain.reset = Some(sense(self.nodes.at(&node)));
                }
                Leg::Pin(pin) if v.kind(pad) == NetKind::Signal => {
                    let output = self.free_pin(pad, &power, wakers, AVR_PIN);
                    let up = (&*power.high, PULL_UP, 0);
                    let pull = self.output(&node, Some(up), None, Drive::Off);
                    let node = self.nodes.at(&node);
                    let pin = usize::from(pin);
                    brain.joints.push(Joint { pin, sense: sense(node), output, pull });
                    if let k @ 8..=13 = pin {
                        brain.analog[k - 8] = Some(node);
                    }
                }
                // Its other pins sit on a supply or on ground.
                Leg::Pin(pin) => {
                    if let k @ 8..=13 = usize::from(pin) {
                        brain.analog[k - 8] = Some(self.nodes.at(&node));
                    }
                }
                Leg::Analog(k) => {
                    let _ = writeln!(self.text, "Ra{part}x{k} {node} {} {HOLDS_LOW:e}", power.low);
                    brain.analog[usize::from(k)] = Some(self.nodes.at(&node));
                }
                Leg::Reference => {
                    let _ = writeln!(self.text, "Ra{part}r {node} {} 32k", power.low);
                    brain.reference = Some(self.nodes.at(&node));
                }
            }
        }
        self.brains.push(brain);
    }

}

/// The colour of a light from what is written about it. Most are red.
fn colour(about: &str) -> [u8; 3] {
    let by = |words: &[&str]| {
        about.split(|c: char| !c.is_ascii_alphabetic()).any(|w| words.contains(&w))
            || words.iter().any(|w| w.len() > 3 && about.contains(w))
    };
    if by(&["BLUE", "BLU"]) {
        [60, 110, 255]
    } else if by(&["GREEN", "GRN"]) {
        [60, 255, 90]
    } else if by(&["YELLOW", "YEL"]) {
        [255, 215, 50]
    } else if by(&["ORANGE", "AMBER"]) {
        [255, 150, 40]
    } else if by(&["INFRARED", "IR"]) {
        [120, 20, 40]
    } else if crate::stand::light(about).0 >= 3.0 {
        [255, 245, 225]
    } else {
        [255, 50, 40]
    }
}
