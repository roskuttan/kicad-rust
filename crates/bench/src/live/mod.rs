//! The board as it lies on a table: plugged in, with lights that shine, buttons to press, knobs to
//! turn, and every net open to a probe. Logic chips, timers, relays and amplifiers do their work.
//!
//! What happens is worked out step by step and can be changed at any time. Processors run their
//! real program if they get one that can be run here. Until then, their pins do what a person says.

mod analog;
mod brain;
mod build;
mod find;
mod hands;
mod logic;
mod mark;
mod ports;

pub use find::{is_program, programs_near};
pub use hands::Touch;
pub use mark::{Likeness, Mark};
pub use ports::Drive;

pub(crate) use analog::amplifier;

use crate::element::End;
use crate::time::{Made, Waits};
use crate::{Bench, State, Story};
use brain::Brain;
use build::{Free, Handle, Lamp, Moves, Plan};
use ecad_board::NetId;
use ecad_mcu::Firmware;
use ecad_roles::{NetKind, PadRef};
use ecad_sim::{Method, Simulation};
use ecad_spice::{Dialect, Netlist};
use ports::{Host, Input, Scale, Sense};
use std::collections::HashMap;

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
    Sleeps,
    /// Its pin `BOOT0` was high at the start, so it runs what its maker put in and not the program.
    Other,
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
    /// Whether a net is a supply, and the coils of the cables.
    supplies: Vec<bool>,
    coils: Vec<usize>,
    trace: Trace,
    /// How near to the real ones its parts are, without the processors.
    marks: Vec<Mark>,
}

impl Bench<'_> {
    /// Puts the board on the table. It is plugged in at once. `story` tells what its regulators wait
    /// for, if it is there.
    pub fn live(&self, rest: &State, most: &State, story: Option<&Story>) -> Result<Live, String> {
        let plan = Plan::new(self, &self.wakers(rest));
        let text = self.live_text(&plan, rest, most, story);
        Live::new(self, plan, &text)
    }

    /// The circuit of the running board, as text for the simulator. All contacts are as at the start.
    pub fn live_as_spice(&self, rest: &State, most: &State, story: Option<&Story>) -> String {
        self.live_text(&Plan::new(self, &self.wakers(rest)), rest, most, story)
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
        let nodes = find(&plan.nodes.all, &|n| if n == "0" { Some(0) } else { circuit.node(n) })?;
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
        for side in plan.outputs.iter_mut().flat_map(|o| [&mut o.high, &mut o.low]).flatten() {
            side.0 = elements[side.0];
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
            if name == "0" { Some(0) } else { circuit.node(&name) }
        };
        for brain in &mut plan.brains {
            let senses = brain.joints.iter_mut().map(|j| &mut j.sense);
            senses.chain([&mut brain.power]).chain(&mut brain.reset).chain(&mut brain.boot).for_each(place);
            brain.supply = nodes[brain.supply];
            for node in brain.analog.iter_mut().chain([&mut brain.reference]).flatten() {
                *node = nodes[*node];
            }
        }
        let nets = (0..bench.board.nets.len()).map(node).collect();
        let light = |l: &Lamp| Light { part: l.part, colour: l.colour, amps: 0.0, peak: 0.0 };
        let inputs = bench.inputs.iter();
        let coils = inputs.filter_map(|i| circuit.element(&format!("l{}", i.element))).collect();
        let mut live = Live {
            lights: plan.lamps.iter().map(light).collect(),
            told: plan.pins.iter().map(|p| Told::Is(plan.outputs[p.output].now)).collect(),
            host: Host::new(circuit, plan.chips, plan.outputs, plan.brains),
            handles: plan.handles,
            lamps: plan.lamps,
            free: plan.pins,
            nets,
            watched: Vec::new(),
            supplies: bench.roles.nets.iter().map(|n| n.kind == NetKind::Supply).collect(),
            coils,
            trace: Trace::default(),
            marks: plan.marks,
        };
        live.watch(&[]);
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
        self.nets[net.0 as usize].map(|n| if n == 0 { 0.0 } else { self.host.circuit.volts(n) })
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
                    self.host.forget(output);
                    if handle.touch == Touch::Plug {
                        self.host.drive(output, new);
                        continue;
                    }
                    // Between the first touch and the end it is closed at times and open at others.
                    let closed = if new == Drive::Off { Drive::High } else { new };
                    self.host.drive(output, new);
                    for (i, after) in BOUNCES.iter().enumerate() {
                        let drive = if i % 2 == 1 { closed } else { Drive::Off };
                        self.host.plan(now + after, output, drive);
                    }
                    self.host.plan(now + SETTLED, output, new);
                }
            }
        }
    }

    /// The pins that a program would move, and what they are told.
    pub fn pins(&self) -> Vec<Loose> {
        let of = |(f, &told): (&Free, &Told)| {
            let is_run = self.is_run(f.pad.part);
            let told = if is_run { Told::Is(self.host.outputs[f.output].now) } else { told };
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
        self.host.forget(output);
        let now = self.time();
        match told {
            Told::Is(drive) => {
                self.host.outputs[output].clock = None;
                self.host.drive(output, drive);
            }
            Told::Blinks { hertz, high } => {
                let period = 1.0 / hertz.max(1e-3);
                let high = high.clamp(0.0, 1.0) * period;
                self.host.outputs[output].clock = Some([high, period - high]);
                self.host.plan(now, output, Drive::High);
            }
        }
    }

    fn is_run(&self, part: u32) -> bool {
        self.host.brains.iter().any(|b| b.part == part && b.run.is_some())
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
                None if b.sleeps() => Doing::Sleeps,
                None => Doing::Runs,
            },
        };
        self.host.brains.iter().map(of).collect()
    }

    /// How near to the real ones the chips and all that moves are, by their places on the board.
    /// Those of processors change once they have a program.
    pub fn marks(&self) -> Vec<Mark> {
        let own = self.processors();
        let own = self.host.brains.iter().zip(&own).map(|(b, p)| mark::mark(b, &p.does));
        let mut all: Vec<Mark> = self.marks.iter().cloned().chain(own).collect();
        all.sort_by_key(|m| m.part);
        all
    }

    /// Gives a processor its program, and starts it.
    pub fn load(&mut self, part: u32, firmware: &Firmware) -> Result<(), String> {
        let now = self.time();
        let brain = self.host.brains.iter_mut().find(|b| b.part == part);
        let brain = brain.ok_or("The program of this part can't be run here.")?;
        brain.load(firmware, now)?;
        for (free, told) in self.free.iter().zip(&mut self.told) {
            if free.pad.part == part {
                *told = Told::Is(Drive::Off);
                self.host.outputs[free.output].clock = None;
                self.host.forget(free.output);
                self.host.drive(free.output, Drive::Off);
            }
        }
        Ok(())
    }

    /// What a processor said over its serial port since the last time.
    pub fn said(&mut self, part: u32) -> Vec<u8> {
        let now = self.time();
        let brain = self.host.brains.iter_mut().find(|b| b.part == part);
        brain.map_or(Vec::new(), |b| b.said(now))
    }

    /// Types something to the serial port of a processor.
    pub fn say(&mut self, part: u32, bytes: &[u8]) {
        let now = self.time();
        if let Some(brain) = self.host.brains.iter_mut().find(|b| b.part == part) {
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
        let is_seen = nets.iter().any(|n| self.supplies.get(n.0 as usize) == Some(&true));
        for &coil in &self.coils {
            self.host.circuit.bear(coil, if is_seen { 1.0 } else { UNSEEN });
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
        let Live { host, lamps, lights, watched, trace, .. } = self;
        let each = |circuit: &ecad_sim::Live| {
            let now = circuit.time();
            for (lamp, light) in lamps.iter().zip(lights.iter_mut()) {
                let amps = circuit.amps(lamp.element, 0).max(0.0);
                light.amps += amps * (now - last);
                light.peak = light.peak.max(amps);
            }
            last = now;
            if !watched.is_empty() {
                trace.times.push(now);
                for (node, volts) in watched.iter().zip(&mut trace.volts) {
                    volts.push(node.filter(|n| *n > 0).map_or(0.0, |n| circuit.volts(n)));
                }
            }
        };
        let result = host.run(start + seconds, each).map_err(|e| e.to_string());
        let taken = self.time() - start;
        if taken > 0.0 {
            self.lights.iter_mut().for_each(|l| l.amps /= taken);
        }
        result
    }
}
