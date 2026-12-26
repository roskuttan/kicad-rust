//! Writes the circuit of a board that runs, and finds out what its chips, buttons and lights do.

use super::{Feel, fit};
use super::formula::Bit;
use super::brain::{Brain, Joint};
use super::hands::{Touch, contacts, joins};
use super::logic::{self, Family, Memory, Out, Pin as Place};
use super::mark::{Mark, marks};
use super::motor::{self, Arm, Motor, Stepper};
use super::ports::{self, Acts, Chip, Drive, Input, OFF, Output, Scale, Sense, Turns};
use super::web;
use super::wired::{self, Fit};
use super::world::{Device, Giver, Load};
use crate::{Bench, State};
use crate::element::{Curve, Does, End};
use crate::known::{self, ChipKind};
use crate::relay::{self, Rest};
use crate::stand::RESISTORS;
use crate::triangle;
use crate::view::{LAMP_MINUS, LAMP_PLUS, View, is_called, is_supply_pin};
use ecad_board::NetId;
use ecad_chips::Model;
use ecad_geom::Pt;
use ecad_mcu::{Chip as Processor, Leg};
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
/// A relay pulls at this part of the voltage of its coil, and lets go at that one.
const PULLS: f64 = 0.7;
const LETS_GO: f64 = 0.2;
/// How long it takes, in seconds.
const RELAY: f64 = 5e-3;
/// Comparators of the usual kind take this long.
const COMPARATOR: f64 = 3e-7;
/// Small boards bring the two resistors that their bus needs. Most have 4.7 or 10 kΩ.
const BOARD: f64 = 1e4;
/// Pins that no program moves.
const FIXED: [&str; 20] = [
    "GND", "VSS", "AVSS", "DVSS", "VEE", "EN", "CHIP_EN", "RST", "NRST", "RSTN", "#RSTN", "RESET",
    "RESETN", "MCLR", "OSCI", "OSCO", "XTAL", "XIN", "XOUT", "VREF",
];
/// What such a diode loses at a net between digital pins, in volts.
const DROP: f64 = 0.7;
/// A diode in the output of a bipolar chip, and the lamp behind a display: about 3 V, and the 100 Ω
/// that most have on their board.
const DIODES: &str = ".model mout D(Is=1e-14 N=2)\n.model mhalf D(Is=1e-14 N=1)\n\
    .model mback D(Is=1e-18 N=3 Rs=100)\n.model mlamp D(Is=2e-17 N=1.4 Rs=3)\n\
    .model mphoto NPN(Is=1e-14 Bf=300 Vaf=80 Rc=3)\n";
/// Displays of letters are easy to read with this part of their supply at the pin for the contrast.
const CONTRAST: f64 = 0.12;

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
    /// A motor that is plugged in, by its place among them.
    Motor(usize),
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
    pub(super) bench: &'a Bench<'a>,
    pub(super) view: View<'a>,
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
    pub devices: Vec<Device>,
    /// Nets that only digital pins, resistors and capacitors are at, by their nodes, and what each
    /// has in farads. The resistors between them and to other nodes.
    pub quiet: Vec<(String, f64)>,
    pub links: Vec<(String, String, f64)>,
    /// The nets of pins that turn regulators on.
    pub moved: HashSet<NetId>,
    /// The parts whose work is simulated here.
    pub works: Vec<u32>,
    /// Those of them whose pins say what they are for.
    pub wired: HashMap<u32, Fit>,
    /// What parts feel that aren't [`Device`]s, and the resistor that stands for it.
    pub feels: Vec<(u32, Feel, usize)>,
    pub motors: Vec<Motor>,
    pub steppers: Vec<Stepper>,
    /// How near to the real ones its parts are, without those that run a program.
    pub marks: Vec<Mark>,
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
    pub fn new(bench: &'a Bench<'a>, rest: &State, wakers: &[PadRef]) -> Plan<'a> {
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
            devices: Vec::new(),
            quiet: Vec::new(),
            links: Vec::new(),
            moved: HashSet::new(),
            works: Vec::new(),
            wired: HashMap::new(),
            feels: Vec::new(),
            motors: Vec::new(),
            steppers: Vec::new(),
            marks: Vec::new(),
        };
        let present = |part: &u32| !plan.view.is_absent(*part);
        let parts: Vec<u32> = (0..bench.parts.len() as u32).filter(present).collect();
        plan.wired = parts.iter().filter_map(|&p| Some((p, fit(&plan.view, p)?))).collect();
        let arms;
        plan.steppers = parts.iter().filter_map(|p| Stepper::find(&plan.view, &bench.elements, *p)).collect();
        (plan.motors, arms) = motor::find(&plan.view, &bench.elements, &plan.wired, &plan.steppers, rest);
        plan.find_quiet(&parts, wakers);
        plan.turn();
        arms.iter().for_each(|a| plan.arm(a));
        plan.steps();
        for &part in &parts {
            let kind = plan.view.part_kind(part);
            if plan.works.contains(&part) {
                continue;
            }
            if matches!(kind, Kind::Chip | Kind::Connector | Kind::Led) && plan.device(part) {
                plan.works.push(part);
                continue;
            }
            match kind {
                Kind::Switch | Kind::Jumper => plan.switch(part),
                Kind::Connector if plan.view.part(part).reference.starts_with("SW") => {
                    plan.switch(part);
                }
                Kind::Resistor => plan.knob(part),
                Kind::Relay => plan.relay(part),
                Kind::Led => plan.lamps(part),
                Kind::Chip if plan.logic(part) || plan.timer(part) || plan.wire(part) => {
                    plan.works.push(part);
                }
                _ => {}
            }
        }
        plan.comparators();
        plan.plugs();
        for &part in &parts {
            if plan.view.part_kind(part) == Kind::Chip && !plan.works.contains(&part) {
                match Processor::of(&plan.view.names(part)) {
                    Some(chip) => plan.brain(part, chip, wakers),
                    None => plan.free_pins(part, wakers),
                }
            }
        }
        plan.marks = marks(&plan);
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

    fn node(&self, end: End) -> String {
        end.node(&self.view, &HashMap::new())
    }

    fn at(&mut self, pad: PadRef) -> String {
        self.node(End::Pad(pad))
    }

    fn is_quiet(&self, node: &str) -> bool {
        self.quiet.iter().any(|q| q.0 == node)
    }

    /// A resistor that is always there.
    fn resistor(&mut self, name: &str, a: &str, b: &str, ohms: f64) {
        if self.is_quiet(a) || self.is_quiet(b) {
            self.links.push((a.to_owned(), b.to_owned(), ohms));
        } else {
            let _ = writeln!(self.text, "{name} {a} {b} {ohms:e}");
        }
    }

    /// Whether all pins of a part that aren't a supply are only high or low, as far as is known.
    fn is_digital(&self, part: u32) -> bool {
        let names = self.view.names(part);
        let known = self.view.known(part).map(|k| k.kind);
        self.view.part_kind(part) == Kind::Chip
            && !matches!(
                known,
                Some(ChipKind::Amplifiers(_) | ChipKind::Comparators(_) | ChipKind::Protector)
            )
            && known::shunt(&names).is_none()
            && !names.contains("555")
            && !names.contains("556")
            && !RESISTORS.iter().any(|w| self.view.about(part).contains(w))
    }

    /// Finds the nets where nothing is but digital pins, resistors to other such nets or to supplies,
    /// and capacitors. Their voltages follow from a formula and need no circuit.
    fn find_quiet(&mut self, parts: &[u32], wakers: &[PadRef]) {
        let v = self.view;
        let count = self.bench.board.nets.len();
        let mut is_quiet: Vec<bool> = (0..count as u32)
            .map(|n| {
                let net = NetId(n);
                let pads = v.on(net);
                let is_plain = |r: &PadRef| match v.part_kind(r.part) {
                    _ if self.is_steady(*r) => false,
                    Kind::Chip => self.is_digital(r.part) && !self.is_reset(*r),
                    Kind::Led => ecad_chips::find(&v.names(r.part)).is_some(),
                    Kind::Resistor => v.by_number(r.part).len() == 2,
                    Kind::Capacitor | Kind::Protection | Kind::Connector | Kind::TestPoint => true,
                    _ => false,
                };
                let is_chip = |r: &PadRef| {
                    let kind = v.part_kind(r.part);
                    kind == Kind::Chip || kind == Kind::Led && ecad_chips::find(&v.names(r.part)).is_some()
                };
                net != NetId::NONE
                    && v.roles.kind(net) == NetKind::Signal
                    && pads.iter().any(is_chip)
                    && pads.iter().filter(|r| !v.is_absent(r.part)).all(is_plain)
                    && !pads.iter().any(|r| wakers.contains(r))
            })
            .collect();
        let quiet = |all: &[bool], end: End| end.net(&v).is_some_and(|n| all[n.0 as usize]);
        loop {
            let mut has_changed = false;
            for e in &self.bench.elements {
                let is_plain = match e.does {
                    Does::Resistor { .. } => {
                        let is_steady = |end: &End| {
                            let kind = end.net(&v).map(|n| v.roles.kind(n));
                            quiet(&is_quiet, *end) || kind != Some(NetKind::Signal)
                        };
                        // A chip that was taken as holding something is asked again later.
                        v.part_kind(e.part) != Kind::Resistor || e.ends.iter().all(is_steady)
                    }
                    Does::Capacitor { .. } => true,
                    _ => false,
                };
                for net in e.ends.iter().filter_map(|end| end.net(&v)) {
                    let own = &mut is_quiet[net.0 as usize];
                    if *own && !is_plain {
                        (*own, has_changed) = (false, true);
                    }
                }
            }
            if !has_changed {
                break;
            }
        }
        let pads = |n: &NetId| v.on(*n).iter().filter(|r| parts.contains(&r.part)).count() as f64;
        let mut long = vec![0.0; count];
        for t in &self.bench.board.tracks {
            if let Some(sum) = long.get_mut(t.net.0 as usize) {
                *sum += f64::from(t.end.x - t.start.x).hypot(f64::from(t.end.y - t.start.y)) * 1e-7;
            }
        }
        let all = (0..count as u32).map(NetId).filter(|n| is_quiet[n.0 as usize]);
        let all = all.map(|n| {
            let farads = web::PIN * pads(&n) + web::TRACK * long[n.0 as usize];
            (End::Net(n).node(&v, &HashMap::new()), farads)
        });
        self.quiet = all.collect();
        for (i, e) in self.bench.elements.iter().enumerate() {
            if !e.ends.iter().any(|end| quiet(&is_quiet, *end)) {
                continue;
            }
            self.without.insert(i);
            match (e.does, v.part_kind(e.part)) {
                (Does::Resistor { ohms }, Kind::Resistor) => {
                    let [a, b] = [0, 1].map(|k| self.node(e.ends[k]));
                    self.links.push((a, b, ohms));
                }
                (Does::Capacitor { farads }, _) => {
                    for end in &e.ends {
                        let node = self.node(*end);
                        if let Some(own) = self.quiet.iter_mut().find(|q| q.0 == node) {
                            own.1 += farads;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether a pin of a known chip gives a voltage of its own, or belongs to the lamp of a display.
    fn is_steady(&self, pad: PadRef) -> bool {
        let v = self.view;
        let is_of_motor = self.motors.iter().any(|m| m.part == pad.part && m.pads().any(|p| p == pad));
        if is_of_motor || self.steppers.iter().any(|s| s.is_steady(pad)) {
            return true;
        }
        if let Some(fit) = self.wired.get(&pad.part) {
            let place = v.by_number(pad.part).iter().position(|r| *r == pad);
            return place.is_some_and(|k| fit.is_steady(k));
        }
        let pin = v.pin(pad);
        let models = ecad_chips::all_of(&v.names(pad.part));
        !models.is_empty() && self.lamp_behind(pad.part).is_some_and(|l| l.contains(&pad))
            || models.iter().any(|m| {
                let number = || v.roles.pad(pad).number.parse().ok();
                let count = v.by_number(pad.part).len();
                m.sets.iter().any(|k| {
                    m.pin(&pin) == Some(*k) || pin.is_empty() && number().is_some() && m.number(*k, count) == number()
                })
            })
    }

    /// Whether a pin is that for the contrast of a display of letters.
    fn is_contrast(&self, pad: PadRef) -> bool {
        let v = self.view;
        let (name, number) = (v.pin(pad), v.roles.pad(pad).number.parse().ok());
        ecad_chips::all_of(&v.names(pad.part)).iter().any(|m| {
            let Some(k) = m.pins.iter().position(|p| p.starts_with("VO|")) else { return false };
            let own = m.number(k, v.by_number(pad.part).len());
            m.pin(&name) == Some(k) || name.is_empty() && own.is_some() && own == number
        })
    }

    /// The two pins of the lamp of a display.
    fn lamp_behind(&self, part: u32) -> Option<[PadRef; 2]> {
        let v = self.view;
        let pads = v.by_number(part);
        let named = |all: &[&str]| pads.iter().find(|r| all.contains(&&*v.pin(**r))).copied();
        Some([named(&LAMP_PLUS)?, named(&LAMP_MINUS)?])
    }

    /// Whether a pin holds a processor in reset or tells it how to start.
    fn is_reset(&self, pad: PadRef) -> bool {
        let Some(chip) = Processor::of(&self.view.names(pad.part)) else { return false };
        let pads = self.view.by_number(pad.part);
        let by_number = || {
            let number = self.view.roles.pad(pad).number.parse().ok()?;
            chip.numbered(number, pads.len())
        };
        let leg = chip.leg(&self.view.pin(pad)).or_else(by_number);
        matches!(leg, Some(Leg::Reset | Leg::Boot | Leg::Reference))
    }

    /// Writes an output that can be joined to two sides.
    fn output(&mut self, node: &str, high: Side, low: Side, now: Drive) -> usize {
        let k = self.outputs.len();
        if self.is_quiet(node) {
            let spot = self.nodes.at(node);
            let mut side = |side: Side, drop: f64| {
                let (to, ohms, diodes) = side?;
                Some((self.nodes.at(to), ohms, drop * f64::from(diodes)))
            };
            let place = ports::Place::Web { spot, high: side(high, DROP), low: side(low, -DROP) };
            self.outputs.push(Output { place, now, clock: None });
            return k;
        }
        let mut side = |letter: char, side: Side, is_on: bool| {
            let (to, ohms, diodes) = side?;
            let start = if is_on { ohms } else { OFF };
            let _ = match diodes {
                0 => writeln!(self.text, "Ro{k}{letter} {to} {node} {start:e}"),
                _ => writeln!(
                    self.text,
                    "Ro{k}{letter} {to} o{k}{letter} {start:e}\nDo{k}{letter} {} {}",
                    match letter {
                        'h' => format!("o{k}h {node}"),
                        _ => format!("{node} o{k}l"),
                    },
                    if diodes == 1 { "mhalf" } else { "mout" }
                ),
            };
            Some((self.elements.at(&format!("ro{k}{letter}")), ohms))
        };
        let high = side('h', high, now == Drive::High);
        let low = side('l', low, now == Drive::Low);
        let place = ports::Place::Circuit { high, low };
        self.outputs.push(Output { place, now, clock: None });
        k
    }

    /// The supply that a chip runs from: the one that it takes the most of.
    /// Voltages and currents of a chip that follow from others.
    fn formulas(&mut self, part: u32, fit: &Fit, nodes: &[String], ground: &str) {
        if let Some(feel) = fit.feel {
            // An ampere through as many ohms as it feels, from one ohm on.
            let _ = writeln!(self.text, "Iw{part}f 0 f{part} 1\nRw{part}f f{part} 0 {}", feel.value - feel.least + 1.0);
            self.feels.push((part, feel, self.elements.at(&format!("rw{part}f"))));
        }
        let write = |all: &[Bit], span: wired::Span| -> String {
            let low = span.low.map_or(ground, |k| &nodes[k]);
            let one = |b: &Bit| match b {
                Bit::Text(t) => t.clone(),
                Bit::Pin(p) => format!("v({},{low})", nodes[*p]),
                Bit::High => span.high.map_or("0".to_owned(), |k| format!("v({},{low})", nodes[k])),
                Bit::Amps(p) => format!("i(Vw{part}g{p})"),
                // The resistor itself is there, as it carries power.
                Bit::Meter(k) => {
                    let ([a, b], ohms) = fit.meters[*k];
                    format!("(v({},{})/{ohms:e})", nodes[a], nodes[b])
                }
                Bit::Feel => format!("(v(f{part})+{})", fit.feel.map_or(0.0, |f| f.least - 1.0)),
            };
            all.iter().map(one).collect()
        };
        for give in &fit.gives {
            let wired::Stage { above, below, most, ohms, late } = give.stage;
            let low = give.span.low.map_or(ground, |k| &nodes[k]);
            let Some(high) = give.span.high.map(|k| &nodes[k]) else { continue };
            let (g, node) = (format!("{part}g{}", give.pin), &nodes[give.pin]);
            let formula = write(&give.formula, give.span);
            let _ = writeln!(
                self.text,
                "Bw{g} 0 w{g} I=1e-3*({formula})\nRw{g} w{g} 0 1000\nCw{g} w{g} 0 {:e}\n\
                 Bw{g}o 0 y{g} I={most:e}*tanh((max(v({low}),min(v({high})-{above},v({low})+max({below},v(w{g}))))-v({node}))/{:e})\n\
                 Vw{g} y{g} {node} 0\nBw{g}h {high} 0 I=max(0,i(Vw{g}))\nBw{g}l 0 {low} I=max(0,-i(Vw{g}))",
                late * 1e-3,
                most * ohms
            );
        }
        for (k, ([from, to], formula)) in fit.flows.iter().enumerate() {
            let formula = write(formula, fit.on.map_or(wired::Span { high: None, low: None }, |on| on.0));
            let (from, to) = (&nodes[*from], &nodes[*to]);
            // No more than there is room for.
            let _ = writeln!(self.text, "Bw{part}c{k} {from} {to} I=min(max(0,{formula}),max(0,v({from},{to}))/20)");
        }
    }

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
                match pull {
                    Some(ohms) => self.resistor(&name, &node, &power.high, ohms),
                    None => self.resistor(&name, &node, &power.low, LEAK),
                }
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
            self.chips.push(Chip { power, inputs, outputs, acts, delay, wait: None });
        }
        true
    }

    /// A chip whose pins say what they are for.
    fn wire(&mut self, part: u32) -> bool {
        let Some(fit) = self.wired.remove(&part) else { return false };
        let v = self.view;
        let pads = v.by_number(part);
        let nodes: Vec<String> = pads.iter().map(|r| self.at(*r)).collect();
        let ground = self.node(v.ground(part));
        let low = |span: &wired::Span| span.low.map_or(&*ground, |k| &nodes[k]).to_owned();
        let on = fit.on.map(|(span, least)| (Power { high: nodes[span.high.unwrap_or(0)].clone(), low: low(&span) }, least));
        for (k, (from, to, ohms)) in fit.ties.iter().enumerate() {
            let to = to.map_or(&*ground, |k| &nodes[k]).to_owned();
            self.resistor(&format!("Rw{part}t{k}"), &nodes[*from], &to, *ohms);
        }
        for (k, (pin, [times, most, ohms])) in fit.makes.iter().enumerate() {
            let Some((own, _)) = &on else { continue };
            let (high, low, node) = (&own.high, &own.low, &nodes[*pin]);
            let way = times.signum();
            let _ = writeln!(
                self.text,
                "Bw{part}m{k} w{part}m{k} {low} V={way}*min({}*max(v({high},{low}),0),{most:e})\n\
                 Rw{part}m{k} w{part}m{k} {node} {ohms:e}",
                times.abs()
            );
        }
        for (k, [plus, minus]) in fit.lamps.iter().enumerate() {
            let (plus, minus) = (&nodes[*plus], &nodes[*minus]);
            let _ = writeln!(
                self.text,
                "Dw{part}l{k} {plus} x{part}l{k} mlamp\nVw{part}l{k} x{part}l{k} {minus} 0\n\
                 Hw{part}l{k} l{part}l{k} 0 Vw{part}l{k} 1000\nRw{part}l{k} l{part}l{k} 0 1000"
            );
        }
        for (k, photo) in fit.photos.iter().enumerate() {
            let [c, e] = [photo.collector, photo.emitter].map(|p| &nodes[p]);
            let base = photo.base.map_or_else(|| format!("b{part}p{k}"), |p| nodes[p].clone());
            // Its base is where the light makes a current. Two transistors in a row lose more.
            let is_double = photo.ratio >= 4.0 && photo.base.is_none();
            let foot = if is_double { format!("e{part}p{k}") } else { e.clone() };
            if is_double {
                let _ = writeln!(self.text, "Dw{part}p{k} {foot} {e} mhalf");
            }
            let _ = writeln!(
                self.text,
                "Qw{part}p{k} {c} {base} {foot} mphoto\nCw{part}p{k} {c} {base} 10p\n\
                 Rw{part}p{k} {base} {e} 1e7\nFw{part}p{k} {c} {base} Vw{part}l{} {:e}",
                photo.lamp,
                photo.ratio / 300.0
            );
        }
        self.formulas(part, &fit, &nodes, &ground);
        for piece in &fit.pieces {
            let f = piece.figures;
            let mut turns = Turns { inputs: 0, outputs: 0, pulls: f.pulls };
            let mut inputs = Vec::new();
            for (k, input) in piece.inputs.iter().enumerate() {
                let sense = match input {
                    wired::Input::Always(is_high) => {
                        inputs.push(Input::Always(*is_high));
                        continue;
                    }
                    wired::Input::Rail(span) => {
                        let (Some(high), low) = (span.high, low(span)) else { return false };
                        let (node, ground) = (self.nodes.at(&nodes[high]), self.nodes.at(&low));
                        Sense { node, ground, scale: Scale::Volts, up: 2.0, down: 1.8, is_high: false }
                    }
                    wired::Input::Feel { up: [up, down], is_turned } => {
                        turns.inputs |= u32::from(*is_turned) << k;
                        let (node, ground) = (self.nodes.at(&format!("f{part}")), self.nodes.at("0"));
                        let least = fit.feel.map_or(0.0, |f| f.least - 1.0);
                        Sense { node, ground, scale: Scale::Volts, up: up - least, down: down - least, is_high: false }
                    }
                    wired::Input::Lamp { lamp, up, is_turned } => {
                        turns.inputs |= u32::from(*is_turned) << k;
                        let (node, ground) = (self.nodes.at(&format!("l{part}l{lamp}")), self.nodes.at("0"));
                        let [up, down] = up.unwrap_or([f.up, f.down]);
                        Sense { node, ground, scale: Scale::Volts, up, down, is_high: false }
                    }
                    wired::Input::Pin { pin, against, span, is_turned, up, is_volts } => {
                        turns.inputs |= u32::from(*is_turned) << k;
                        let foot = against.map_or_else(|| low(span), |a| nodes[a].clone());
                        let name = format!("Rw{part}i{}x{k}", self.chips.len());
                        self.resistor(&name, &nodes[*pin], &low(span), LEAK);
                        let scale = match span.high {
                            Some(high) if f.in_parts && !is_volts => Scale::Of(self.nodes.at(&nodes[high])),
                            _ => Scale::Volts,
                        };
                        let (node, ground) = (self.nodes.at(&nodes[*pin]), self.nodes.at(&foot));
                        let [up, down] = up.unwrap_or([f.up, f.down]);
                        Sense { node, ground, scale, up, down, is_high: false }
                    }
                };
                inputs.push(Input::Senses(sense));
            }
            let mut outputs = Vec::new();
            for (k, output) in piece.outputs.iter().enumerate() {
                outputs.push(match output {
                    wired::Output::None => None,
                    wired::Output::Pin { pin, span, is_turned } => {
                        turns.outputs |= u32::from(*is_turned) << k;
                        let foot = low(span);
                        let head = span.high.map(|h| (&*nodes[h], f.ohms[0], f.diodes[0]));
                        let high = head.filter(|_| f.pulls[0]);
                        let low = f.pulls[1].then_some((&*foot, f.ohms[1], f.diodes[1]));
                        Some(self.output(&nodes[*pin], high, low, Drive::Off))
                    }
                    wired::Output::Way(a, b) => {
                        let way = Some((&*nodes[*b], f.ohms[0], 0));
                        Some(self.output(&nodes[*a], way, None, Drive::Off))
                    }
                });
            }
            let power = on.as_ref().and_then(|(own, least)| self.wakes(own, *least));
            let acts = Acts::Wired(piece.unit, Memory::default(), turns);
            self.chips.push(Chip { power, inputs, outputs, acts, delay: f.delay, wait: f.wait });
        }
        self.wired.insert(part, fit);
        true
    }

    /// Puts the motors in.
    fn turn(&mut self) {
        let motors = std::mem::take(&mut self.motors);
        for (k, motor) in motors.iter().enumerate() {
            let mut text = String::new();
            motor.write(&|end| self.node(end), &mut text);
            self.text += &text;
            self.without_loads(motor.part);
            self.works.push(motor.part);
            self.handles.push(Handle {
                part: Some(motor.part),
                touch: Touch::Plug,
                place: None,
                net: None,
                value: 1.0,
                moves: Moves::Motor(k),
            });
        }
        self.motors = motors;
    }

    /// Drivers that hold the current in the coils of a stepper, and go on with each pulse.
    fn steps(&mut self) {
        use ecad_chips::steps::{BRIDGES, COILS, COUNT, LIMIT};
        let steppers = std::mem::take(&mut self.steppers);
        for s in &steppers {
            let part = s.part;
            let ground = self.node(self.view.ground(part));
            let mut text = String::new();
            let behind = s.write(&|end| self.node(end), &ground, &mut text);
            self.text += &text;
            let supply = self.at(s.supply);
            let low = self.nodes.at(&ground);
            let sees = |node, up, down| Sense { node, ground: low, scale: Scale::Volts, up, down, is_high: false };
            let mut pins: Vec<Option<Sense>> = Vec::new();
            for (k, pad) in s.inputs.iter().enumerate() {
                pins.push(pad.map(|pad| {
                    let node = self.at(pad);
                    self.resistor(&format!("Rst{part}x{k}"), &node, &ground, LEAK);
                    sees(self.nodes.at(&node), 2.0, 0.8)
                }));
            }
            pins.resize(COUNT, None);
            let one = Power { high: format!("st{part}o"), low: "0".to_owned() };
            let mut sets: Vec<Option<Giver>> = vec![None; COUNT];
            let own_limit = (!s.is_set()).then_some(LIMIT);
            for k in COILS.into_iter().chain(own_limit) {
                let node = format!("st{part}x{k}");
                sets[k] = Some(Giver { is_smooth: true, ..self.giver(&node, &node, &one, 1.0) });
                let _ = writeln!(self.text, "Rst{part}y{k} {node} 0 1e6");
            }
            let mut outputs = vec![None; COUNT];
            for ((k, pad), behind) in BRIDGES.into_iter().zip(&s.outputs).zip(&behind) {
                let node = self.at(*pad);
                outputs[k] = Some(self.output(&node, Some((behind, s.is.ohms, 0)), None, Drive::Off));
            }
            let used = std::array::from_fn(|k| s.inputs[k].is_some());
            self.works.push(part);
            self.devices.push(Device {
                part,
                act: s.is.act(used, s.is_set(), s.is_joined),
                power: Some(sees(self.nodes.at(&supply), s.is.least, 0.9 * s.is.least)),
                supply: Some(self.nodes.at(&supply)),
                ground: Some(low),
                pins,
                outputs,
                pulls: vec![None; COUNT],
                lacks: "the ripple of its current is missing, and so is what can be set over its bus",
                is_board: false,
                due: f64::INFINITY,
                sets,
                load: None,
            });
        }
        self.steppers = steppers;
    }

    /// Leaves out the usual current of a part.
    fn without_loads(&mut self, part: u32) {
        let own = self.bench.elements.iter().enumerate();
        let own = own.filter(|(_, e)| e.part == part && matches!(e.does, Does::Load { .. }));
        self.without.extend(own.map(|e| e.0));
    }

    /// A servo, or a plug where one may be.
    fn arm(&mut self, arm: &Arm) {
        let part = arm.part;
        let [signal, high, low] = [arm.signal, arm.supply, arm.ground].map(|p| self.at(p));
        self.resistor(&format!("Rd{part}x0"), &signal, &low, 1e6);
        // Its own capacitor takes the first of the current, which else comes at once.
        let _ = writeln!(
            self.text,
            "Rd{part}l {high} {low} {OFF:e}\nRd{part}c {high} d{part}c 0.3\nCd{part}c d{part}c {low} 22u"
        );
        let element = self.elements.at(&format!("rd{part}l"));
        let [node, supply, ground] = [&signal, &high, &low].map(|n| self.nodes.at(n));
        let sees = |node, up, down| Sense { node, ground, scale: Scale::Volts, up, down, is_high: false };
        self.without_loads(part);
        self.works.push(part);
        self.devices.push(Device {
            part,
            act: ecad_chips::servo(arm.is_told),
            power: Some(sees(supply, 3.0, 2.7)),
            supply: Some(supply),
            ground: Some(ground),
            // They hear those that run at 3.3 V as well.
            pins: vec![Some(sees(node, 2.0, 1.0))],
            outputs: vec![None],
            pulls: vec![None],
            lacks: "as quick as usual small ones, 0.1 s for 60°, from 0.544 ms for 0° to 2.4 ms for 180°",
            is_board: false,
            due: f64::INFINITY,
            sets: vec![None],
            load: Some(Load { supply, ground, element, amps: 0.0, ohms: OFF, told: 0.0 }),
        });
    }

    /// A chip or a small board that talks over a few wires, from what its data sheet says.
    fn device(&mut self, part: u32) -> bool {
        // The same name may stand for several, which are told apart by their pins.
        ecad_chips::all_of(&self.view.names(part)).into_iter().any(|m| self.device_as(part, m))
    }

    fn device_as(&mut self, part: u32, model: &'static Model) -> bool {
        let v = self.view;
        let names = v.names(part);
        let pads = v.by_number(part);
        // By name if they have names, else by what their nets are called, else by number.
        let has_names = pads.iter().any(|r| model.pin(&v.pin(*r)).is_some());
        let count = model.pins.len();
        let of_net = |r: &PadRef| model.pin(v.net_name(v.net(*r)).rsplit('/').next().unwrap_or_default());
        let has_lines = (0..model.needs).all(|k| pads.iter().any(|r| of_net(r) == Some(k)));
        let mut places: Vec<Option<PadRef>> = vec![None; count];
        for &pad in &pads {
            let number = v.roles.pad(pad).number.parse().ok();
            let by_number = || (0..count).find(|k| number.is_some() && model.number(*k, pads.len()) == number);
            let by_net = || of_net(&pad).filter(|k| *k < model.needs && has_lines);
            let pin = match has_names {
                true => model.pin(&v.pin(pad)),
                false => by_net().or_else(by_number),
            };
            if let Some(place) = pin.map(|k| &mut places[k])
                && place.is_none_or(|old| v.on(v.net(old)).len() < 2)
            {
                *place = Some(pad);
            }
        }
        // Only pins that lead somewhere count, and without the first ones it can't be spoken to.
        let is_used = |r: &PadRef| {
            v.net(*r) != NetId::NONE && v.on(v.net(*r)).iter().any(|o| o.part != part)
        };
        let places: Vec<Option<PadRef>> = places.into_iter().map(|p| p.filter(is_used)).collect();
        if places[..model.needs].contains(&None) {
            return false;
        }
        let named = |all: &[&str]| pads.iter().find(|r| all.contains(&&*v.pin(**r)) && is_used(r)).copied();
        let entry = named(&["VCCP", "VDDP"])
            .or_else(|| named(&["VCC", "VDD", "VIN", "3V3", "5V", "3.3V"]))
            .or_else(|| pads.iter().find(|r| v.kind(**r) == NetKind::Supply).copied());
        let own = match (named(&["VCCP", "VDDP"]), self.power(part), entry) {
            (None, Some(power), _) => power,
            (_, _, Some(pad)) => Power { high: self.at(pad), low: self.node(v.ground(part)) },
            _ => return false,
        };
        // Some have a supply of their own for the pins that they are spoken to at.
        let other = named(&["VDDIO", "VCCI", "VDDI", "VLOGIC", "VIO"]).map(|p| self.at(p));
        let speaks = other.unwrap_or_else(|| own.high.clone());
        let ground = self.nodes.at(&own.low);
        let mut act = (model.make)(&names);
        act.seat(part);
        act.wires(&places.iter().map(Option::is_some).collect::<Vec<_>>());
        // With SPI there are no such resistors.
        let is_board = self.is_board(part) && !act.addresses().is_empty();
        let (mut pins, mut outputs, mut pulls) = (Vec::new(), Vec::new(), Vec::new());
        let mut sets = Vec::new();
        for (k, place) in places.iter().enumerate() {
            let Some(pad) = place else {
                sets.push(None);
                pins.push(None);
                outputs.push(None);
                pulls.push(None);
                continue;
            };
            let node = self.at(*pad);
            let is_port = model.weak.contains(&k);
            let supply = if is_port { &own.high } else { &speaks };
            self.resistor(&format!("Rd{part}x{k}"), &node, &own.low, LEAK);
            let (up, down) = model.sees;
            let (scale, up, down) = match model.pins[k].starts_with("VBAT") {
                true => (Scale::Volts, 2.2, 2.0),
                false => (Scale::Of(self.nodes.at(supply)), up, down),
            };
            let place = self.nodes.at(&node);
            pins.push(Some(Sense { node: place, ground, scale, up, down, is_high: false }));
            let sides = (Some((&**supply, model.ohms, 0)), Some((&*own.low, model.ohms, 0)));
            let gives = model.sets.contains(&k);
            sets.push(gives.then(|| self.giver(&format!("{part}x{k}"), &node, &own, model.ohms)));
            let has_output = !model.listens.contains(&k) && !gives;
            outputs.push(has_output.then(|| self.output(&node, sides.0, sides.1, Drive::Off)));
            let pull = Some((&**supply, model.pull, 0));
            pulls.push(is_port.then(|| self.output(&node, pull, None, Drive::Off)));
            if is_board && k < 2 {
                self.resistor(&format!("Rd{part}p{k}"), &node, supply, BOARD);
            }
        }
        let power = self.wakes(&own, model.least);
        let load = model.loads.then(|| {
            let _ = writeln!(self.text, "Rd{part}l {} {} {OFF:e}", own.high, own.low);
            let element = self.elements.at(&format!("rd{part}l"));
            Load { supply: self.nodes.at(&own.high), ground, element, amps: 0.0, ohms: OFF, told: 0.0 }
        });
        if model.loads {
            // Instead of the usual current.
            self.without_loads(part);
        }
        if let Some([a, k]) = self.lamp_behind(part).filter(|l| l.iter().all(is_used)) {
            let (a, k) = (self.at(a), self.at(k));
            let _ = writeln!(self.text, "Dd{part}b {a} {k} mback");
        }
        self.devices.push(Device {
            part,
            act,
            power,
            supply: Some(self.nodes.at(&own.high)),
            ground: Some(ground),
            pins,
            outputs,
            pulls,
            lacks: model.lacks,
            is_board,
            due: f64::INFINITY,
            sets,
            load,
        });
        true
    }

    /// A pin that gives a part of its supply as a voltage.
    fn giver(&mut self, name: &str, node: &str, own: &Power, ohms: f64) -> Giver {
        let _ = writeln!(self.text, "Vs{name} s{name} {} 0\nRs{name} s{name} {node} {OFF:e}", own.low);
        Giver {
            supply: self.nodes.at(&own.high),
            ground: self.nodes.at(&own.low),
            source: self.elements.at(&format!("vs{name}")),
            resistor: self.elements.at(&format!("rs{name}")),
            ohms,
            share: None,
            is_smooth: false,
            told: (false, 0.0),
        }
    }

    /// Whether a part is a small board with a single row of pins, and not a bare chip.
    fn is_board(&self, part: u32) -> bool {
        let pads = &self.view.footprint(part).pads;
        let pads: Vec<_> = pads.iter().filter(|p| !p.number.is_empty()).collect();
        let [first, .., last] = pads[..] else { return false };
        let from_first = |p: Pt| [p.x - first.position.x, p.y - first.position.y].map(f64::from);
        let [x, y] = from_first(last.position);
        let is_in_row = |p: Pt| {
            let [a, b] = from_first(p);
            // Within a tenth of a millimetre.
            (a * y - b * x).abs() <= 1e5 * x.hypot(y)
        };
        pads.len() >= 4 && pads.iter().all(|p| p.drill.is_some() && is_in_row(p.position))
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
            let above = if is_field { (high.as_str(), 150.0, 0) } else { (high.as_str(), 5.0, 2) };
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
            self.chips.push(Chip { power, inputs, outputs, acts: Acts::Timer(false), delay: 1e-7, wait: None });
        }
        true
    }

    fn comparators(&mut self) {
        for (i, e) in self.bench.elements.iter().enumerate() {
            let Does::Comparator { is_open } = e.does else { continue };
            self.without.insert(i);
            let [plus, minus, output, high, low] = [0, 1, 2, 3, 4].map(|k| self.node(e.ends[k]));
            let k = self.chips.len();
            let _ = writeln!(self.text, "Rc{k}a {plus} 0 {LEAK:e}\nRc{k}b {minus} 0 {LEAK:e}");
            let above = (!is_open).then_some((&*high, 40.0, 0));
            let out = self.output(&output, above, Some((&low, 30.0, 0)), Drive::Off);
            let (node, unit) = (self.nodes.at(&minus), self.nodes.at(&plus));
            let ground = self.nodes.at(&low);
            let scale = Scale::Of(unit);
            let sense = Sense { node, ground, scale, up: 1.0, down: 1.0, is_high: false };
            let power = self.wakes(&Power { high, low }, 1.8);
            let (inputs, outputs) = (vec![Input::Senses(sense)], vec![Some(out)]);
            let delay = triangle::delay(&self.view.names(e.part)).unwrap_or(COMPARATOR);
            let acts = Acts::Compare;
            self.chips.push(Chip { power, inputs, outputs, acts, delay, wait: None });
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
        // That for the contrast of a display is set as people do it first of all.
        let v = self.view;
        let is_ground = |end: End| end.net(&v).is_some_and(|n| v.roles.kind(n) == NetKind::Ground);
        let value = match first.ends[1].net(&v).filter(|n| v.on(*n).iter().any(|r| self.is_contrast(*r))) {
            Some(_) if is_ground(second.ends[1]) => 1.0 - CONTRAST,
            Some(_) if is_ground(first.ends[0]) => CONTRAST,
            _ => 0.5,
        };
        let halves = [a, b].map(|i| self.elements.at(&format!("r{i}")));
        self.handles.push(Handle {
            part: Some(part),
            touch: Touch::Knob,
            place: None,
            net: None,
            value,
            moves: Moves::Halves(halves, x + y),
        });
    }

    fn relay(&mut self, part: u32) {
        let Some(own) = relay::of(&self.view, part) else { return };
        let mut outputs = Vec::new();
        for contact in &own.contacts {
            let sides = contact.map(|p| p.map(|p| self.at(p)));
            let [Some(middle), closed, open] = &sides else { continue };
            let [closed, open] = [closed, open].map(|s| s.as_deref().map(|s| (s, CONTACT, 0)));
            outputs.push(Some(self.output(middle, closed, open, Drive::High)));
        }
        if outputs.is_empty() {
            return;
        }
        let k = self.chips.len();
        let (up, down) = (PULLS * own.volts, LETS_GO * own.volts);
        let mut formulas = Vec::new();
        let mut across = |[a, b]: [PadRef; 2]| (self.at(a), self.at(b));
        let coils: Vec<_> = own.coils.iter().map(|c| across(*c)).collect();
        for (a, b) in &coils {
            formulas.push(match own.rest {
                Rest::Turns => format!("v({a},{b})"),
                // Which way around does not matter.
                _ => format!("abs(v({a},{b}))"),
            });
        }
        if own.rest == Rest::Turns {
            let (a, b) = &coils[0];
            formulas.push(format!("v({b},{a})"));
        }
        let mut inputs = Vec::new();
        for (i, formula) in formulas.iter().enumerate() {
            let _ = writeln!(self.text, "Bc{k}n{i} c{k}n{i} 0 V={formula}");
            let (node, ground) = (self.nodes.at(&format!("c{k}n{i}")), self.nodes.at("0"));
            let scale = Scale::Volts;
            inputs.push(Input::Senses(Sense { node, ground, scale, up, down, is_high: false }));
        }
        let acts = match own.rest {
            Rest::Falls => Acts::Relay,
            _ => Acts::Latch(false),
        };
        self.chips.push(Chip { power: None, inputs, outputs, acts, delay: RELAY, wait: None });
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
            let place = ports::Place::Circuit { high: Some((element, ohms)), low: None };
            let output =
                Output { place, now: Drive::High, clock: None };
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
        let known = v.known(part).map(|k| k.kind);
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
        self.resistor(&format!("Ro{k}f"), &node, &power.low, HOLDS_LOW);
        let (high, low) = ((&*power.high, ohms, 0), (&*power.low, ohms, 0));
        let output = self.output(&node, Some(high), Some(low), start);
        self.pins.push(Free { pad, output });
        output
    }

    /// A processor whose program can be run here.
    fn brain(&mut self, part: u32, chip: Processor, wakers: &[PadRef]) {
        let v = self.view;
        let Some(power) = self.power(part) else { return };
        let facts = chip.facts();
        let pads = v.by_number(part);
        let has_names = pads.iter().any(|r| matches!(chip.leg(&v.pin(*r)), Some(Leg::Pin(_))));
        let leg = |r: PadRef| match has_names {
            true => chip.leg(&v.pin(r)),
            false => chip.numbered(v.roles.pad(r).number.parse().ok()?, pads.len()),
        };
        // A quartz at its pins gives the clock.
        let quartz = |r: &PadRef| {
            let others = v.on(v.net(*r)).iter().map(|o| o.part);
            others.into_iter().find(|p| v.part_kind(*p) == Kind::Crystal)
        };
        let clocks = |r: &PadRef| leg(*r).is_some_and(|l| chip.is_for_quartz(l)) && quartz(r).is_some();
        let hz = pads.iter().filter(|r| clocks(r)).find_map(quartz).map(|p| {
            let rate = ecad_roles::value::number(v.footprint(p).value());
            // Written as 16 it means MHz, and so does 16mhz.
            let rate = rate.map(|r| match r {
                ..1.0 => r * 1e9,
                1.0..100.0 => r * 1e6,
                _ => r,
            });
            let (least, most) = facts.quartz;
            rate.filter(|r| (least..=most).contains(r)).unwrap_or(facts.usual)
        });
        let supply = self.nodes.at(&power.high);
        let ground = self.nodes.at(&power.low);
        let (up, down) = facts.sees;
        let sense =
            |node| Sense { node, ground, scale: Scale::Of(supply), up, down, is_high: false };
        let mut brain = Brain {
            part,
            chip,
            quartz: hz,
            power: Sense {
                node: supply,
                scale: Scale::Volts,
                up: facts.least.0,
                down: facts.least.1,
                ..sense(supply)
            },
            reset: None,
            boot: None,
            joints: Vec::new(),
            tied: Vec::new(),
            analog: [None; 16],
            reference: None,
            supply,
            run: None,
            core: None,
            is_alone: true,
            number: 0,
        };
        for &pad in &pads {
            let Some(leg) = leg(pad) else { continue };
            let is_used = self.is_moved(part, v.net(pad)) || wakers.contains(&pad);
            if !is_used || clocks(&pad) {
                continue;
            }
            let node = self.at(pad);
            match leg {
                Leg::Reset => {
                    let k = self.outputs.len() + self.brains.len();
                    let _ = writeln!(self.text, "Rr{part}x{k} {} {node} {:e}", power.high, facts.reset);
                    brain.reset = Some(sense(self.nodes.at(&node)));
                }
                Leg::Pin(pin) if v.kind(pad) == NetKind::Signal => {
                    let output = self.free_pin(pad, &power, wakers, facts.pin);
                    let up = (&*power.high, facts.pull, 0);
                    let pull = self.output(&node, Some(up), None, Drive::Off);
                    let has_down = !matches!(chip, Processor::Avr(_));
                    let down = (&*power.low, facts.pull, 0);
                    let pull_down = has_down.then(|| self.output(&node, None, Some(down), Drive::Off));
                    let node = self.nodes.at(&node);
                    brain.joints.push(Joint { pin, sense: sense(node), output, pull, pull_down });
                    if let Some(k) = chip.channel(leg) {
                        brain.analog[k] = Some(node);
                    }
                }
                // Its other pins sit on a supply or on ground.
                Leg::Pin(pin) => {
                    brain.tied.push((pin, v.kind(pad) != NetKind::Ground));
                    if let Some(k) = chip.channel(leg) {
                        brain.analog[k] = Some(self.nodes.at(&node));
                    }
                }
                Leg::Quartz => {}
                Leg::Analog(k) => {
                    self.resistor(&format!("Ra{part}x{k}"), &node, &power.low, HOLDS_LOW);
                    brain.analog[k] = Some(self.nodes.at(&node));
                }
                Leg::Boot => brain.boot = Some(sense(self.nodes.at(&node))),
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
