//! Between voltages and what chips make of them. Inputs are seen as high or low with thresholds of
//! their own, and outputs are resistors to the supply and to ground that are switched.

use super::brain::Brain;
use super::logic::{Memory, Unit};
use ecad_sim::{Failure, Live as Circuit};
use std::cmp::Ordering;

/// What an output does.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Drive {
    High,
    Low,
    #[default]
    Off,
}

impl Drive {
    pub fn of(is_high: bool) -> Drive {
        if is_high { Drive::High } else { Drive::Low }
    }
}

/// What an output resists that is off, in ohms.
pub(crate) const OFF: f64 = 1e9;

/// Where the thresholds of an input come from. All nodes are places among the voltages.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Scale {
    /// Volts above ground.
    Volts,
    /// Parts of what a node has above ground.
    Of(usize),
}

/// An input that is high or low.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sense {
    pub node: usize,
    pub ground: usize,
    pub scale: Scale,
    /// From where on it is high, and from where on it is low again.
    pub up: f64,
    pub down: f64,
    pub is_high: bool,
}

impl Sense {
    /// How far it is behind the threshold at which it changes. Below zero it stays.
    fn behind(&self, volts: &[f64]) -> f64 {
        let ground = volts[self.ground];
        let unit = match self.scale {
            Scale::Volts => 1.0,
            Scale::Of(node) => volts[node] - ground,
        };
        let v = volts[self.node] - ground;
        if self.is_high { self.down * unit - v } else { v - self.up * unit }
    }

    /// Sees how it is now. True if that has changed.
    pub fn look(&mut self, volts: &[f64]) -> bool {
        let has_changed = self.behind(volts) > 0.0;
        self.is_high ^= has_changed;
        has_changed
    }

    fn crosses(&self, before: &[f64], now: &[f64]) -> Option<f64> {
        let end = self.behind(now);
        if end <= 0.0 {
            return None;
        }
        let start = self.behind(before);
        Some(if start < 0.0 { start / (start - end) } else { 1.0 })
    }
}

/// An output, by its resistors to the supply and to ground, or one that opens and closes a way.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Output {
    /// The place of each among the elements of the circuit, and what it resists.
    pub high: Option<(usize, f64)>,
    pub low: Option<(usize, f64)>,
    pub now: Drive,
    /// How long it stays high and low, if it switches by itself.
    pub clock: Option<[f64; 2]>,
}

/// What a chip does.
#[derive(Clone, Debug)]
pub(crate) enum Acts {
    Logic(&'static Unit, Memory),
    /// Threshold, trigger, reset. Gives the output and the way that discharges.
    Timer(bool),
    /// Whether the minus is above the plus. The output only pulls down.
    Compare,
    /// The coil of a relay. Its contacts are joined to the upper side while it is off.
    Relay,
}

/// A chip, or a part of one that works by itself.
#[derive(Clone, Debug)]
pub(crate) struct Chip {
    /// Whether it has enough of a supply, if it needs one.
    pub power: Option<Sense>,
    /// Places among the inputs. Fixed ones are always the same.
    pub inputs: Vec<Input>,
    /// Places among the outputs. Those that aren't led out are None.
    pub outputs: Vec<Option<usize>>,
    pub acts: Acts,
    pub delay: f64,
}

#[derive(Clone, Debug)]
pub(crate) enum Input {
    Always(bool),
    Senses(Sense),
}

impl Input {
    fn is_high(&self) -> bool {
        match self {
            Input::Always(b) => *b,
            Input::Senses(s) => s.is_high,
        }
    }
}

impl Chip {
    fn senses(&self) -> impl Iterator<Item = &Sense> {
        let inputs = self.inputs.iter().filter_map(|i| match i {
            Input::Senses(s) => Some(s),
            Input::Always(_) => None,
        });
        inputs.chain(&self.power)
    }

    fn react(&mut self) -> Vec<Drive> {
        if self.power.is_some_and(|p| !p.is_high) {
            // It forgets everything.
            match &mut self.acts {
                Acts::Logic(_, memory) => *memory = Memory::default(),
                Acts::Timer(is_set) => *is_set = false,
                Acts::Relay | Acts::Compare => {}
            }
            return vec![Drive::Off; self.outputs.len()];
        }
        let now: Vec<bool> = self.inputs.iter().map(Input::is_high).collect();
        match &mut self.acts {
            Acts::Logic(unit, memory) => {
                let mut out = unit.react(&now, memory);
                if unit.is_open {
                    let high = out.iter_mut().filter(|d| **d == Drive::High);
                    high.for_each(|d| *d = Drive::Off);
                }
                out
            }
            Acts::Timer(is_set) => {
                // The trigger wins over the threshold, and the reset over both.
                *is_set = now[2] && (!now[1] || *is_set && !now[0]);
                vec![Drive::of(*is_set), if *is_set { Drive::Off } else { Drive::Low }]
            }
            Acts::Compare => vec![if now[0] { Drive::Low } else { Drive::Off }],
            Acts::Relay => vec![Drive::of(!now[0]); self.outputs.len()],
        }
    }
}

/// An output that will change.
#[derive(Clone, Copy, Debug)]
struct Event {
    at: f64,
    output: usize,
    drive: Drive,
}

/// The circuit with its chips.
pub(crate) struct Host {
    pub circuit: Circuit,
    pub chips: Vec<Chip>,
    pub outputs: Vec<Output>,
    pub brains: Vec<Brain>,
    /// The next one is the last.
    events: Vec<Event>,
    volts: Vec<f64>,
}

impl Host {
    pub fn new(
        circuit: Circuit,
        chips: Vec<Chip>,
        outputs: Vec<Output>,
        brains: Vec<Brain>,
    ) -> Host {
        Host { circuit, chips, outputs, brains, events: Vec::new(), volts: Vec::new() }
    }

    /// Switches an output, now.
    pub fn drive(&mut self, output: usize, drive: Drive) {
        let own = &mut self.outputs[output];
        if own.now == drive {
            return;
        }
        for (side, is_on) in [(own.high, drive == Drive::High), (own.low, drive == Drive::Low)] {
            if let Some((element, ohms)) = side {
                self.circuit.set(element, if is_on { ohms } else { OFF });
            }
        }
        own.now = drive;
    }

    /// Switches an output later on.
    pub fn plan(&mut self, at: f64, output: usize, drive: Drive) {
        let event = Event { at, output, drive };
        let place = self.events.partition_point(|e| e.at.total_cmp(&at) != Ordering::Less);
        self.events.insert(place, event);
    }

    /// What was on its way to an output comes no more.
    pub fn forget(&mut self, output: usize) {
        self.events.retain(|e| e.output != output);
    }

    /// Goes on until a moment. `each` is called after each step.
    pub fn run(&mut self, until: f64, mut each: impl FnMut(&Circuit)) -> Result<(), Failure> {
        // Moments that are this near are the same.
        let near = 1e-15_f64.max(until.abs() * 4.0 * f64::EPSILON);
        while until - self.circuit.time() > near {
            let now = self.circuit.time();
            let next = self.events.last().map_or(until, |e| e.at.min(until));
            let next = self.brains.iter_mut().map(|b| b.next(now)).fold(next, f64::min);
            if next - now > near {
                let (chips, brains) = (&self.chips, &self.brains);
                let crosses = |before: &[f64], now: &[f64]| {
                    let senses = chips.iter().flat_map(Chip::senses);
                    let senses = senses.chain(brains.iter().flat_map(Brain::senses));
                    senses.filter_map(|s| s.crosses(before, now)).min_by(f64::total_cmp)
                };
                self.circuit.step(next, crosses)?;
                each(&self.circuit);
                self.look();
            }
            self.meet(near);
            while let Some(e) = self.events.pop_if(|e| e.at <= self.circuit.time() + near) {
                self.drive(e.output, e.drive);
                if let Some([high, low]) = self.outputs[e.output].clock {
                    let (after, next) = match e.drive {
                        Drive::High => (high, Drive::Low),
                        _ => (low, Drive::High),
                    };
                    self.plan(e.at + after, e.output, next);
                }
            }
        }
        Ok(())
    }

    /// Lets the chips see how their inputs are, and act on it.
    fn look(&mut self) {
        let now = self.circuit.time();
        self.volts.clear();
        self.volts.extend_from_slice(self.circuit.all_volts());
        let mut changed = Vec::new();
        for chip in &mut self.chips {
            let mut has_changed = false;
            let inputs = chip.inputs.iter_mut().filter_map(|i| match i {
                Input::Senses(s) => Some(s),
                Input::Always(_) => None,
            });
            for s in inputs.chain(&mut chip.power) {
                has_changed |= s.look(&self.volts);
            }
            if !has_changed {
                continue;
            }
            for (output, drive) in chip.outputs.clone().into_iter().zip(chip.react()) {
                let Some(output) = output else { continue };
                changed.push((now + chip.delay, output, drive));
            }
        }
        for (at, output, drive) in changed {
            self.forget(output);
            if self.outputs[output].now != drive {
                self.plan(at, output, drive);
            }
        }
        for i in 0..self.brains.len() {
            for (output, drive) in self.brains[i].look(now, &self.volts) {
                self.drive(output, drive);
            }
        }
    }

    /// Brings processors and the circuit together where they have to meet.
    fn meet(&mut self, near: f64) {
        let now = self.circuit.time();
        for i in 0..self.brains.len() {
            for (output, drive) in self.brains[i].meet(now, near, self.circuit.all_volts()) {
                self.drive(output, drive);
            }
        }
    }
}
