//! The board as it lies on a table: plugged in, with lights that shine, buttons to press, knobs to
//! turn, and every net open to a probe. Logic chips, timers, relays and amplifiers do their work.
//!
//! What happens is worked out step by step and can be changed at any time. Processors run their
//! real program if they get one that can be run here. Until then, their pins do what a person says.

mod air;
mod analog;
mod brain;
mod build;
mod find;
mod formula;
mod hands;
mod logic;
mod mark;
mod motor;
mod ports;
mod python;
mod web;
mod wired;
mod world;

pub use air::{Joins, Own, Visit, Wireless};
pub use ecad_air::Settings as Wifi;
pub use find::{is_program, programs_near};
pub use hands::Touch;
pub(crate) use wired::is_known as is_wired;
pub use mark::{Likeness, Mark};
pub use motor::{Sort, Turning};
pub use ecad_chips::{Edge, Feel, Screen};
pub use ports::Drive;
pub use python::{Lack, Program, Python, Script, changed as program_changed, is_python};

pub(crate) use analog::amplifier;

use crate::element::End;
use crate::known::{self, ChipKind};
use crate::module;
use crate::time::{Made, Waits};
use crate::triangle;
use crate::view::View;
use crate::{Bench, State, Story};
use brain::Brain;
use build::{Free, Handle, Lamp, Moves, Plan};
use ecad_board::NetId;
use ecad_mcu::Firmware;
use ecad_roles::{Kind, NetKind, PadRef};
use ecad_schematic::PinKind;
use ecad_sim::{Method, Simulation};
use ecad_spice::{Dialect, Netlist};
use motor::Spin;
use ports::{Input, Place, Scale, Sense};
use web::{Far, Link, Web};
use world::{Device, Host, Traced, World};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};

/// The longest step, in seconds: that of a screen.
const LONGEST: f64 = 1.0 / 60.0;
/// When contacts of a button open and close until they stay, in seconds after they first touch. Most
/// take one to two milliseconds (Ganssle, A Guide to Debouncing).
const BOUNCES: [f64; 6] = [1.1e-4, 2.9e-4, 3.8e-4, 7.2e-4, 8.0e-4, 1.4e-3];
const SETTLED: f64 = 1.5e-3;
/// Cables ring with the capacitors behind them at every edge. As long as nobody looks at a supply, so
/// many times the error of others is good enough there. That makes boards with quick pins five times
/// as fast.
const UNSEEN: f64 = 30.0;
/// What a colour of a lamp with a chip in it takes at most, in amperes.
const CHIP_LIGHT: f64 = 0.012;
/// How near a knob gets to its ends.
const END: f64 = 0.002;

/// Something to press, switch, turn or plug in.
#[derive(Clone, PartialEq, Debug)]
pub struct Hand {
    /// By its place in [`ecad_roles::Roles::parts`].
    pub part: Option<u32>,
    pub touch: Touch,
    /// Which one it is, from 1 on, if a part has several.
    pub place: Option<u32>,
    /// The supply that comes in there.
    pub net: Option<NetId>,
    /// From 0 to 1.
    pub value: f64,
}

/// A light, and what went through it lately.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Light {
    pub part: u32,
    pub colour: [u8; 3],
    /// On average since the last time, and the most.
    pub amps: f64,
    pub peak: f64,
}

/// What a pin is told to do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Told {
    Is(Drive),
    /// On and off, so often a second, and high for this part of the time.
    Blinks {
        hertz: f64,
        high: f64,
    },
}

/// A pin that only a program moves.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Loose {
    pub pad: PadRef,
    pub told: Told,
    /// Its program runs, so nobody else can tell it anything.
    pub is_run: bool,
}

/// A processor whose program can be run.
#[derive(Clone, PartialEq, Debug)]
pub struct Processor {
    pub part: u32,
    pub name: &'static str,
    /// Its clock, from its quartz.
    pub hertz: f64,
    pub does: Doing,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Doing {
    /// It has no program yet.
    Nothing,
    /// It has too little supply, is held in reset, or just came out of it.
    Held,
    Runs,
    /// Files in Python are put onto it now, and so much of them is there, in percent.
    Learns(u8),
    Sleeps,
    /// Its pin `BOOT0` was high at the start, so it runs what its maker put in and not the program.
    Other,
    /// Its pin `GPIO9` was low at the start, so it waits for a new program over a cable.
    Waits,
    /// The program went wrong, with why and where.
    Lost(String),
}

/// What a probe saw since the last time.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Trace {
    pub times: Vec<f64>,
    /// For each net that is watched.
    pub volts: Vec<Vec<f64>>,
}

impl Trace {
    /// Puts the curves of nets between digital pins into the piece from `begun` on.
    fn join(&mut self, begun: usize, own: &[bool], curves: &Traced) {
        let old: Vec<f64> = self.times.drain(begun..).collect();
        let mut times: Vec<f64> = old.clone();
        times.extend(curves.iter().flatten().map(|c| c.0));
        times.sort_by(f64::total_cmp);
        times.dedup();
        let mut curves = curves.iter();
        for (volts, is_own) in self.volts.iter_mut().zip(own) {
            let known: Vec<(f64, f64)> = match is_own {
                true => {
                    volts.truncate(begun);
                    curves.next().cloned().unwrap_or_default()
                }
                false => {
                    // The last one before belongs to the first piece as well.
                    let before = begun.checked_sub(1).map(|b| (self.times[b], volts[b]));
                    before.into_iter().chain(old.iter().copied().zip(volts.drain(begun..))).collect()
                }
            };
            let mut k = 0;
            for &t in &times {
                while k + 1 < known.len() && known[k + 1].0 < t {
                    k += 1;
                }
                volts.push(match known.get(k..) {
                    Some([(a, v), (b, w), ..]) if t > *a && b > a => {
                        v + (w - v) * ((t - a) / (b - a)).min(1.0)
                    }
                    Some([(_, v), ..]) => *v,
                    _ => 0.0,
                });
            }
        }
        self.times.extend(times);
    }
}

/// Puts nets between digital pins that hang together into webs. Gives for each its web and its place
/// in it.
fn webs(
    plan: &Plan,
    first: usize,
    node: &dyn Fn(&str) -> Option<usize>,
) -> Result<(Vec<Web>, Vec<(usize, usize)>), String> {
    let count = plan.quiet.len();
    let mut group: Vec<usize> = (0..count).collect();
    let mut links = Vec::new();
    for (a, b, ohms) in &plan.links {
        let find = |n: &str| node(n).ok_or_else(|| format!("{n} got lost"));
        let (a, b) = (find(a)?, find(b)?);
        // The first one is always at such a net.
        let (a, b) = if a >= first { (a, b) } else { (b, a) };
        links.push((a - first, b, *ohms));
        if let Some(b) = b.checked_sub(first) {
            let (old, new) = (group[b], group[a - first]);
            group.iter_mut().filter(|g| **g == old).for_each(|g| *g = new);
        }
    }
    let mut spots = vec![(0, 0); count];
    let mut webs = Vec::new();
    for g in 0..count {
        let own: Vec<usize> = (0..count).filter(|i| group[*i] == g).collect();
        if own.is_empty() {
            continue;
        }
        own.iter().enumerate().for_each(|(k, i)| spots[*i] = (webs.len(), k));
        let farads = own.iter().map(|i| plan.quiet[*i].1).collect();
        let fixed = links.iter().filter(|l| group[l.0] == g).map(|&(a, b, ohms)| {
            let to = match b.checked_sub(first) {
                Some(b) => Far::Own(spots[b].1),
                None => Far::Node(b, 0.0),
            };
            Link { from: spots[a].1, to, ohms }
        });
        webs.push(Web::new(farads, fixed.collect()));
    }
    Ok((webs, spots))
}

/// A board that runs.
pub struct Live {
    host: Host,
    handles: Vec<Handle>,
    lamps: Vec<Lamp>,
    free: Vec<Free>,
    told: Vec<Told>,
    lights: Vec<Light>,
    /// The place of the voltage of each net.
    nets: Vec<Option<usize>>,
    watched: Vec<Option<usize>>,
    /// Whether a net is a supply, and the coils of the cables and the capacitors at supplies.
    supplies: Vec<bool>,
    calm: Vec<usize>,
    trace: Trace,
    /// How near to the real ones its parts are, without the processors.
    marks: Vec<Mark>,
    /// What parts feel that aren't devices with a program of their own, and the resistor for it.
    feels: Vec<(u32, Feel, usize)>,
    spins: Vec<Spin>,
    air: air::Air,
    /// Those that put files onto processors now, and what processors said that nobody has read yet.
    teachers: Vec<python::Teacher>,
    left: Vec<(u32, Vec<u8>)>,
}

impl Bench<'_> {
    /// Puts the board on the table. It is plugged in at once. `story` tells what its regulators wait
    /// for, if it is there.
    pub fn live(&self, rest: &State, most: &State, story: Option<&Story>) -> Result<Live, String> {
        let plan = Plan::new(self, rest, &self.wakers(rest));
        let text = self.live_text(&plan, rest, most, story);
        Live::new(self, plan, &text)
    }

    /// The circuit of the running board, as text for the simulator. All contacts are as at the start.
    pub fn live_as_spice(&self, rest: &State, most: &State, story: Option<&Story>) -> String {
        self.live_text(&Plan::new(self, rest, &self.wakers(rest)), rest, most, story)
    }

    fn live_text(&self, plan: &Plan, rest: &State, most: &State, story: Option<&Story>) -> String {
        let waits = story.map_or(Waits::Nothing, |s| s.waits);
        let made = Made::Live { text: &plan.text, without: &plan.without, moved: &plan.moved };
        self.over_time(rest, most, waits, made)
    }
}

impl Live {
    fn new(bench: &Bench, mut plan: Plan, text: &str) -> Result<Live, String> {
        let netlist = Netlist::parse(text, Dialect::LTSPICE_PSPICE).map_err(|e| e.to_string())?;
        let mut simulation = Simulation::new(&netlist).map_err(|e| e.to_string())?;
        simulation.options_mut().method = Method::Gear;
        let circuit = simulation.live(LONGEST).map_err(|e| e.to_string())?;
        // From names to places.
        let find = |names: &[String], place: &dyn Fn(&str) -> Option<usize>| {
            let found = names.iter().map(|n| place(n).ok_or_else(|| format!("{n} got lost")));
            found.collect::<Result<Vec<usize>, String>>()
        };
        let own = circuit.all_volts().len();
        let quiet: HashMap<&str, usize> =
            (own..).zip(&plan.quiet).map(|(i, q)| (q.0.as_str(), i)).collect();
        let node_of = |n: &str| match quiet.get(n) {
            Some(own) => Some(*own),
            None if n == "0" => Some(0),
            None => circuit.node(n),
        };
        let nodes = find(&plan.nodes.all, &node_of)?;
        let (webs, spots) = webs(&plan, own, &node_of)?;
        let elements = find(&plan.elements.all, &|n| circuit.element(n))?;
        let place = |s: &mut Sense| {
            s.node = nodes[s.node];
            s.ground = nodes[s.ground];
            if let Scale::Of(node) = &mut s.scale {
                *node = nodes[*node];
            }
        };
        for chip in &mut plan.chips {
            chip.power.iter_mut().for_each(place);
            for input in &mut chip.inputs {
                if let Input::Senses(s) = input {
                    place(s);
                }
            }
        }
        for output in &mut plan.outputs {
            match &mut output.place {
                Place::Circuit { high, low } => {
                    [high, low].into_iter().flatten().for_each(|s| s.0 = elements[s.0]);
                }
                Place::Web { spot, high, low } => {
                    *spot = nodes[*spot];
                    [high, low].into_iter().flatten().for_each(|s| s.0 = nodes[s.0]);
                }
            }
        }
        for feel in &mut plan.feels {
            feel.2 = elements[feel.2];
        }
        for lamp in &mut plan.lamps {
            lamp.element = elements[lamp.element];
        }
        for handle in &mut plan.handles {
            if let Moves::Halves(halves, _) = &mut handle.moves {
                *halves = halves.map(|h| elements[h]);
            }
        }
        let view = bench.view();
        // A pad that is alone on its net has a node of its own.
        let mut alone: HashMap<NetId, PadRef> = HashMap::new();
        for (part, f) in (0..).zip(&bench.board.footprints) {
            for (pad, p) in (0..).zip(&f.pads) {
                alone.entry(p.net).or_insert(PadRef { part, pad });
            }
        }
        let node = |i: usize| {
            let net = NetId(i as u32);
            let end = match alone.get(&net) {
                Some(&r) if view.net(r) != net => End::Pad(r),
                _ => End::Net(net),
            };
            let name = end.node(&view, &HashMap::new());
            node_of(&name)
        };
        for brain in &mut plan.brains {
            let senses = brain.joints.iter_mut().map(|j| &mut j.sense);
            senses.chain([&mut brain.power]).chain(&mut brain.reset).chain(&mut brain.boot).for_each(place);
            brain.supply = nodes[brain.supply];
            for node in brain.analog.iter_mut().chain([&mut brain.reference]).flatten() {
                *node = nodes[*node];
            }
        }
        let nets: Vec<Option<usize>> = (0..bench.board.nets.len()).map(node).collect();
        let light = |l: &Lamp| Light { part: l.part, colour: l.colour, amps: 0.0, peak: 0.0 };
        let inputs = bench.inputs.iter();
        let coils = inputs.filter_map(|i| circuit.element(&format!("l{}", i.element)));
        let supplies: Vec<bool> =
            bench.roles.nets.iter().map(|n| n.kind == NetKind::Supply).collect();
        let rails: Vec<usize> =
            nets.iter().zip(&supplies).filter(|n| *n.1).filter_map(|n| *n.0).chain([0]).collect();
        let is_rail = |node: usize| rails.contains(&node);
        let banks = (0..).map_while(|i| {
            Some([circuit.element(&format!("cb{i}"))?, circuit.element(&format!("rb{i}"))?])
        });
        let banks = banks
            .filter(|[c, r]| is_rail(circuit.ends(*c)[0]) && is_rail(circuit.ends(*r)[1]));
        let calm: Vec<usize> = Iterator::chain(coils, banks.map(|b| b[0])).collect();
        let told = plan.pins.iter().map(|p| Told::Is(plan.outputs[p.output].now)).collect();
        for device in &mut plan.devices {
            device.pins.iter_mut().flatten().chain(&mut device.power).for_each(place);
            for node in [&mut device.supply, &mut device.ground].into_iter().flatten() {
                *node = nodes[*node];
            }
            for giver in device.sets.iter_mut().flatten() {
                (giver.supply, giver.ground) = (nodes[giver.supply], nodes[giver.ground]);
                (giver.source, giver.resistor) = (elements[giver.source], elements[giver.resistor]);
            }
            if let Some(load) = &mut device.load {
                (load.supply, load.ground) = (nodes[load.supply], nodes[load.ground]);
                load.element = elements[load.element];
            }
        }
        let world =
            World::new(own, plan.chips, plan.outputs, plan.brains, plan.devices, webs, spots);
        let mut lights: Vec<Light> = plan.lamps.iter().map(light).collect();
        let shining = world.devices.iter().filter(|d| d.act.light().is_some());
        let dark = |d: &Device| Light { part: d.part, colour: [255; 3], amps: 0.0, peak: 0.0 };
        lights.extend(shining.map(dark));
        let spins = plan.motors.into_iter().map(|m| Spin::new(m, &circuit).ok_or("a motor got lost"));
        let spins: Vec<Spin> = spins.collect::<Result<_, _>>()?;
        let mut circuit = circuit;
        spins.iter().for_each(|s: &Spin| s.calm(&mut circuit));
        for s in &plan.steppers {
            let own = ["e0", "e1", "g"].map(|k| circuit.element(&format!("cst{}{k}", s.part)));
            own.into_iter().flatten().for_each(|e| circuit.bear(e, UNSEEN));
        }
        let mut live = Live {
            lights,
            told,
            host: Host::new(circuit, world),
            handles: plan.handles,
            lamps: plan.lamps,
            feels: plan.feels,
            free: plan.pins,
            nets,
            watched: Vec::new(),
            supplies,
            calm,
            trace: Trace::default(),
            marks: plan.marks,
            spins,
            air: air::Air::default(),
            teachers: Vec::new(),
            left: Vec::new(),
        };
        live.watch(&[]);
        for k in 0..live.handles.len() {
            if matches!(live.handles[k].moves, Moves::Halves(..)) {
                live.set(k, live.handles[k].value);
            }
        }
        Ok(live)
    }

    /// Seconds since it was put on the table.
    pub fn time(&self) -> f64 {
        self.host.circuit.time()
    }

    /// How often the equations were solved so far.
    pub fn rounds(&self) -> usize {
        self.host.circuit.rounds()
    }

    /// The voltage of a net now. None if nothing is known at it.
    pub fn volts(&self, net: NetId) -> Option<f64> {
        let of = |n: usize| match n {
            0 => 0.0,
            n if self.host.world.is_own(n) => self.host.world.volts(n),
            n => self.host.circuit.volts(n),
        };
        self.nets[net.0 as usize].map(of)
    }

    pub fn hands(&self) -> Vec<Hand> {
        let of = |h: &Handle| Hand {
            part: h.part,
            touch: h.touch,
            place: h.place,
            net: h.net,
            value: h.value,
        };
        self.handles.iter().map(of).collect()
    }

    /// Moves something, by its place in [`Live::hands`].
    pub fn set(&mut self, hand: usize, value: f64) {
        let now = self.time();
        let handle = &mut self.handles[hand];
        let value = value.clamp(0.0, 1.0);
        match &handle.moves {
            Moves::Halves([a, b], ohms) => {
                let part = value.clamp(END, 1.0 - END);
                self.host.circuit.set(*a, ohms * part);
                self.host.circuit.set(*b, ohms * (1.0 - part));
                handle.value = value;
            }
            Moves::Motor(k) => {
                handle.value = f64::from(u8::from(value >= 0.5));
                self.spins[*k].is_in = value >= 0.5;
                self.spins[*k].tell(&mut self.host.circuit);
            }
            Moves::Contacts(outputs) => {
                let is_on = value >= 0.5;
                if is_on == (handle.value >= 0.5) {
                    return;
                }
                handle.value = f64::from(u8::from(is_on));
                let new = match (handle.touch, is_on) {
                    (Touch::Choice, true) => Drive::Low,
                    (Touch::Choice, false) => Drive::High,
                    (_, on) => {
                        if on {
                            Drive::High
                        } else {
                            Drive::Off
                        }
                    }
                };
                for &output in outputs {
                    self.host.world.forget(output);
                    if handle.touch == Touch::Plug {
                        self.host.world.drive(output, new);
                        continue;
                    }
                    // Between the first touch and the end it is closed at times and open at others.
                    let closed = if new == Drive::Off { Drive::High } else { new };
                    self.host.world.drive(output, new);
                    for (i, after) in BOUNCES.iter().enumerate() {
                        let drive = if i % 2 == 1 { closed } else { Drive::Off };
                        self.host.world.plan(now + after, output, drive);
                    }
                    self.host.world.plan(now + SETTLED, output, new);
                }
            }
        }
    }

    /// The pins that a program would move, and what they are told.
    pub fn pins(&self) -> Vec<Loose> {
        let of = |(f, &told): (&Free, &Told)| {
            let is_run = self.is_run(f.pad.part);
            let told = if is_run { Told::Is(self.host.world.outputs[f.output].now) } else { told };
            Loose { pad: f.pad, told, is_run }
        };
        self.free.iter().zip(&self.told).map(of).collect()
    }

    /// Tells a pin what to do, by its place in [`Live::pins`].
    pub fn tell(&mut self, pin: usize, told: Told) {
        let Free { pad, output } = self.free[pin];
        if self.is_run(pad.part) {
            return;
        }
        self.told[pin] = told;
        self.host.world.forget(output);
        let now = self.time();
        match told {
            Told::Is(drive) => {
                self.host.world.outputs[output].clock = None;
                self.host.world.drive(output, drive);
            }
            Told::Blinks { hertz, high } => {
                let period = 1.0 / hertz.max(1e-3);
                let high = high.clamp(0.0, 1.0) * period;
                self.host.world.outputs[output].clock = Some([high, period - high]);
                self.host.world.plan(now, output, Drive::High);
            }
        }
    }

    fn is_run(&self, part: u32) -> bool {
        self.host.world.brains.iter().any(|b| b.part == part && b.run.is_some())
    }

    /// The processors whose program can be run here.
    pub fn processors(&self) -> Vec<Processor> {
        let of = |b: &Brain| Processor {
            part: b.part,
            name: b.chip.name(),
            hertz: b.hz(),
            does: match b.trouble() {
                _ if b.run.is_none() => Doing::Nothing,
                Some(why) => Doing::Lost(why),
                None if b.is_other() => Doing::Other,
                None if b.is_held() => Doing::Held,
                None if b.waits() => Doing::Waits,
                None if self.learnt(b.part).is_some() => Doing::Learns(self.learnt(b.part).unwrap_or(0)),
                None if b.sleeps() => Doing::Sleeps,
                None => Doing::Runs,
            },
        };
        self.host.world.brains.iter().map(of).collect()
    }

    /// How near to the real ones the chips and all that moves are, by their places on the board.
    /// Those of processors change once they have a program.
    pub fn marks(&self) -> Vec<Mark> {
        let own = self.processors();
        let own = self.host.world.brains.iter().zip(&own).map(|(b, p)| mark::mark(b, &p.does));
        let mut all: Vec<Mark> = self.marks.iter().cloned().chain(own).collect();
        for device in &self.host.world.devices {
            if let Some(misses) = device.act.misses()
                && let Some(mark) = all.iter_mut().find(|m| m.part == device.part)
            {
                (mark.like, mark.says) = (Likeness::Near, format!("the program uses what is missing: {misses}"));
            }
        }
        let is_missing = |m: &Mark| {
            let mut own = self.host.world.devices.iter().filter(|d| d.part == m.part);
            own.any(|d| !d.act.is_there())
        };
        all.retain(|m| !is_missing(m));
        all.sort_by_key(|m| m.part);
        all
    }

    /// What the sensors on the board feel, by the parts. All of it can be changed.
    pub fn feels(&self) -> Vec<(u32, Feel)> {
        let devices = self.host.world.devices.iter();
        let own = devices.flat_map(|d| d.act.feels().into_iter().map(|f| (d.part, f)));
        let own = own.chain(self.feels.iter().map(|f| (f.0, f.1)));
        own.chain(self.spins.iter().flat_map(|s| s.motor.feels().map(|f| (s.motor.part, f)))).collect()
    }

    /// Changes what a sensor feels, by its place in [`Live::feels`].
    pub fn feel(&mut self, which: usize, value: f64) {
        let mut left = which;
        for device in &mut self.host.world.devices {
            let own = device.act.feels();
            match own.get(left) {
                Some(f) => {
                    device.act.feel(left, value.clamp(f.least, f.most));
                    device.due = device.act.due();
                    return;
                }
                None => left -= own.len(),
            }
        }
        if let Some((_, feel, element)) = self.feels.get_mut(left) {
            feel.value = value.clamp(feel.least, feel.most);
            self.host.circuit.set(*element, feel.value - feel.least + 1.0);
            return;
        }
        left -= self.feels.len();
        if let Some(spin) = self.spins.get_mut(left / 4) {
            spin.motor.feel(left % 4, value);
            spin.tell(&mut self.host.circuit);
        }
    }

    /// The motors on the board and at its plugs, as they turned since [`Live::run`] was last called.
    pub fn motors(&self) -> Vec<Turning> {
        let now = self.time();
        let of = |d: &Device| {
            let turns = d.act.turned(now)? / 360.0;
            let amps = d.act.amps(now);
            let (part, sort) = (d.part, Sort::Servo);
            Some(Turning { part, sort, speed: 0.0, turns, amps, lost: 0, is_stuck: false })
        };
        let servos = self.host.world.devices.iter().filter_map(of);
        self.spins.iter().map(|s| s.turning(now)).chain(servos).collect()
    }

    /// Chips on the same bus that answer to the same address, and that address. A program can't
    /// speak to one of them alone, and hears both at once.
    pub fn clashes(&self) -> Vec<(Vec<u32>, u8)> {
        let mut all: BTreeMap<(usize, u8), Vec<u32>> = BTreeMap::new();
        for device in &self.host.world.devices {
            let Some(Some(line)) = device.pins.first() else { continue };
            for address in device.act.addresses() {
                all.entry((line.node, address)).or_default().push(device.part);
            }
        }
        let several = all.into_iter().filter(|(_, parts)| parts.len() > 1);
        several.map(|((_, address), parts)| (parts, address)).collect()
    }

    /// What programs do wrong with chips, as the ends of sentences that begin with their names.
    pub fn warnings(&self) -> Vec<(u32, String)> {
        let devices = self.host.world.devices.iter();
        let devices = devices.filter_map(|d| Some((d.part, d.act.warns()?.to_owned())));
        // Its transistors would have to take what the coils still hold.
        let open = |s: &Spin| s.motor.open.clone();
        let mut open: Vec<u32> = self.spins.iter().flat_map(open).collect();
        open.sort_unstable();
        open.dedup();
        let says = "has no diodes in it against the kick of a motor, and there are none at its outputs. \
                    Without two at each it breaks sooner or later";
        devices.chain(open.into_iter().map(|p| (p, says.to_owned()))).collect()
    }

    /// What the displays on the board show, by their parts.
    pub fn screens(&self) -> Vec<(u32, Screen)> {
        let now = self.time();
        let devices = self.host.world.devices.iter();
        devices.filter_map(|d| Some((d.part, d.act.screen(now)?))).collect()
    }

    /// Gives a processor its program, and starts it.
    pub fn load(&mut self, part: u32, firmware: &Firmware) -> Result<(), String> {
        let now = self.time();
        let brain = self.host.world.brains.iter_mut().find(|b| b.part == part);
        let brain = brain.ok_or("The program of this part can't be run here.")?;
        brain.load(firmware, now)?;
        for (free, told) in self.free.iter().zip(&mut self.told) {
            if free.pad.part == part {
                *told = Told::Is(Drive::Off);
                self.host.world.outputs[free.output].clock = None;
                self.host.world.forget(free.output);
                self.host.world.drive(free.output, Drive::Off);
            }
        }
        Ok(())
    }

    /// What a processor said over its serial port since the last time.
    pub fn said(&mut self, part: u32) -> Vec<u8> {
        let now = self.time();
        if self.teachers.iter().any(|t| t.part == part) {
            return Vec::new();
        }
        let mut out = Vec::new();
        self.left.retain_mut(|(p, text)| {
            let is_it = *p == part;
            if is_it {
                out.append(text);
            }
            !is_it
        });
        if let Some(brain) = self.host.world.brains.iter_mut().find(|b| b.part == part) {
            out.extend(brain.said(now));
        }
        out
    }

    /// Types something to the serial port of a processor.
    pub fn say(&mut self, part: u32, bytes: &[u8]) {
        let now = self.time();
        if let Some(brain) = self.host.world.brains.iter_mut().find(|b| b.part == part) {
            brain.hear(now, bytes);
        }
    }

    pub fn lights(&self) -> &[Light] {
        &self.lights
    }

    /// Remembers the voltages of these nets from now on.
    pub fn watch(&mut self, nets: &[NetId]) {
        self.watched = nets.iter().map(|n| self.nets[n.0 as usize]).collect();
        self.trace = Trace { times: Vec::new(), volts: vec![Vec::new(); nets.len()] };
        let own = self.watched.iter().flatten().copied();
        let own = own.filter(|n| self.host.world.is_own(*n)).collect();
        self.host.world.probe(own);
        let is_seen = nets.iter().any(|n| self.supplies.get(n.0 as usize) == Some(&true));
        for &element in &self.calm {
            self.host.circuit.bear(element, if is_seen { 1.0 } else { UNSEEN });
        }
    }

    /// Gives what was seen since the last time.
    pub fn seen(&mut self) -> Trace {
        let empty = Trace { times: Vec::new(), volts: vec![Vec::new(); self.watched.len()] };
        std::mem::replace(&mut self.trace, empty)
    }

    /// Goes on for so many seconds.
    pub fn run(&mut self, seconds: f64) -> Result<(), String> {
        let start = self.time();
        let mut last = start;
        for light in &mut self.lights {
            (light.amps, light.peak) = (0.0, 0.0);
        }
        self.spins.iter_mut().for_each(|s| s.begin(start));
        let end = start + seconds;
        let mut result = Ok(());
        while result.is_ok() {
            let mut until = self.until_air(end);
            if !self.teachers.is_empty() {
                until = until.min(self.time() + python::LOOKS);
            }
            result = self.stretch(until, &mut last);
            self.carry();
            self.teach();
            if until >= end {
                break;
            }
        }
        let taken = self.time() - start;
        if taken > 0.0 {
            self.lights.iter_mut().for_each(|l| l.amps /= taken);
        }
        let devices = self.host.world.devices.iter().filter_map(|d| d.act.light());
        for (light, colour) in self.lights.iter_mut().skip(self.lamps.len()).zip(devices) {
            let most = colour.into_iter().max().unwrap_or(0);
            light.amps = f64::from(most) / 255.0 * CHIP_LIGHT;
            light.peak = light.amps;
            if most > 0 {
                // Its colour alone, as eyes see it.
                light.colour = colour.map(|c| (255.0 * (f64::from(c) / f64::from(most)).powf(0.45)) as u8);
            }
        }
        result
    }

    /// Goes on until a moment. `last` is the one up to which the lights are counted.
    fn stretch(&mut self, until: f64, last: &mut f64) -> Result<(), String> {
        let Live { host, lamps, lights, watched, trace, spins, .. } = self;
        let trace = RefCell::new(trace);
        let begun = Cell::new(trace.borrow().times.len());
        let own: Vec<bool> =
            watched.iter().map(|n| n.is_some_and(|n| host.world.is_own(n))).collect();
        let each = |circuit: &ecad_sim::Live| {
            let now = circuit.time();
            for (lamp, light) in lamps.iter().zip(lights.iter_mut()) {
                let amps = circuit.amps(lamp.element, 0).max(0.0);
                light.amps += amps * (now - *last);
                light.peak = light.peak.max(amps);
            }
            *last = now;
            spins.iter_mut().for_each(|s| s.follow(circuit));
            if !watched.is_empty() {
                let trace = &mut **trace.borrow_mut();
                trace.times.push(now);
                for ((node, own), volts) in watched.iter().zip(&own).zip(&mut trace.volts) {
                    volts.push(match node {
                        Some(n) if *n > 0 && !own => circuit.volts(*n),
                        _ => 0.0,
                    });
                }
            }
        };
        // Curves of nets between digital pins have moments of their own.
        let curves = |curves: Traced| {
            let trace = &mut **trace.borrow_mut();
            trace.join(begun.get(), &own, &curves);
            begun.set(trace.times.len());
        };
        host.run(until, each, curves).map_err(|e| e.to_string())
    }
}

/// What a chip on a board does by the names of its pins, if it is of a kind that is known so. Its
/// pins are counted as by `View::by_number`.
pub(crate) fn fit(view: &View, part: u32) -> Option<wired::Fit> {
    let names = view.names(part);
    let is_other = view.part_kind(part) != Kind::Chip
        || ecad_chips::find(&names).is_some()
        || logic::chip(&names).is_some()
        || ecad_mcu::Chip::of(&names).is_some();
    if is_other {
        return None;
    }
    let pads = view.by_number(part);
    let leg = |r: &PadRef| {
        let pad = view.roles.pad(*r);
        let net = view.net(*r);
        let mut own = wired::Leg::new(&pad.function, &pad.number, pads.len());
        own.is_used = net != NetId::NONE && view.on(net).iter().any(|o| o.part != part);
        own.is_input = pad.pin == Some(PinKind::Input);
        own.is_output = matches!(pad.pin, Some(PinKind::Output | PinKind::TriState));
        own
    };
    let legs: Vec<_> = pads.iter().map(leg).collect();
    wired::find(&names, &legs)
}

/// How a chip of a library would do its work on a running board, by its names and the numbers and
/// names of its pins. None if it would only take its current.
pub fn work_of(names: &str, about: &str, pins: &[(&str, &str, PinKind)]) -> Option<&'static str> {
    let names = names.to_uppercase();
    let legs = || -> Vec<wired::Leg> {
        let leg = |(number, name, kind): &(&str, &str, PinKind)| {
            let mut own = wired::Leg::new(name, number, pins.len());
            own.is_input = *kind == PinKind::Input;
            own.is_output = matches!(kind, PinKind::Output | PinKind::TriState);
            own
        };
        pins.iter().map(leg).collect()
    };
    if let Some(way) = ecad_library::facts(&names).and_then(|f| f.way.as_deref()) {
        let is_regulator =
            ["linear", "buck", "boost", "buckboost", "invert", "switch", "charger"].contains(&way);
        if is_regulator {
            return Some("regulator");
        }
    }
    if module::is_module(&names, about, pins) {
        return Some("module");
    }
    let known = known::chip(&names).map(|k| k.kind);
    Some(match known {
        _ if ecad_mcu::Chip::of(&names).is_some() => "program",
        _ if ecad_chips::find(&names).is_some() => "bus",
        _ if logic::chip(&names).is_some() => "logic",
        _ if wired::find(&names, &legs()).is_some() => "wired",
        Some(ChipKind::Amplifiers(_)) => "amplifier",
        Some(ChipKind::Comparators(_)) => "comparator",
        Some(ChipKind::Protector) => "protector",
        _ if known::regulator(&names).is_some() => "regulator",
        _ if known::shunt(&names).is_some() => "reference",
        _ if names.contains("555") => "timer",
        _ => {
            let pin = |&(number, name, kind): &(&str, &str, PinKind)| triangle::Pin {
                number: number.to_owned(),
                name: name.trim_matches(['~', '{', '}']).to_uppercase(),
                kind: Some(kind),
                is_used: true,
            };
            let own = triangle::find(&names, &pins.iter().map(pin).collect::<Vec<_>>())?;
            if own.is_comparator { "comparator" } else { "amplifier" }
        }
    })
}
