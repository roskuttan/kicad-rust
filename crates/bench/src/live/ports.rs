//! Between voltages and what chips make of them. Inputs are seen as high or low with thresholds of
//! their own, and outputs are resistors to the supply and to ground that are switched.

use super::logic::{Memory, Unit};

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
    fn behind(&self, volts: &dyn Fn(usize) -> f64) -> f64 {
        let ground = volts(self.ground);
        let unit = match self.scale {
            Scale::Volts => 1.0,
            Scale::Of(node) => volts(node) - ground,
        };
        let v = volts(self.node) - ground;
        if self.is_high { self.down * unit - v } else { v - self.up * unit }
    }

    /// Sees how it is now. True if that has changed.
    pub fn look(&mut self, volts: &[f64]) -> bool {
        self.look_at(&|n| volts[n])
    }

    pub fn look_at(&mut self, volts: &dyn Fn(usize) -> f64) -> bool {
        let has_changed = self.behind(volts) > 0.0;
        self.is_high ^= has_changed;
        has_changed
    }

    pub fn crosses(&self, before: &[f64], now: &[f64]) -> Option<f64> {
        let end = self.behind(&|n| now[n]);
        if end <= 0.0 {
            return None;
        }
        let start = self.behind(&|n| before[n]);
        Some(if start < 0.0 { start / (start - end) } else { 1.0 })
    }
}

/// Where an output is.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Place {
    /// In the circuit. The place of each resistor among its elements, and what it resists.
    Circuit { high: Option<(usize, f64)>, low: Option<(usize, f64)> },
    /// At a net between digital pins. The nodes that it is joined to, what it resists, and the volts
    /// that are lost on the way.
    Web { spot: usize, high: Option<(usize, f64, f64)>, low: Option<(usize, f64, f64)> },
}

/// An output, by its resistors to the supply and to ground, or one that opens and closes a way.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Output {
    pub place: Place,
    pub now: Drive,
    /// How long it stays high and low, if it switches by itself.
    pub clock: Option<[f64; 2]>,
}

/// The bits of inputs and outputs that are turned around, and whether outputs pull up and down.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Turns {
    pub inputs: u32,
    pub outputs: u32,
    pub pulls: [bool; 2],
}

/// What a chip does.
#[derive(Clone, Debug)]
pub(crate) enum Acts {
    Logic(&'static Unit, Memory),
    /// The same with inputs and outputs that are turned around, and which way it pulls.
    Wired(&'static Unit, Memory, Turns),
    /// Threshold, trigger, reset. Gives the output and the way that discharges.
    Timer(bool),
    /// Whether the minus is above the plus. The output of most only pulls down.
    Compare,
    /// The coil of a relay. Its contacts are joined to the upper side while it is off.
    Relay,
    /// A relay that stays: what brings it over, and what back.
    Latch(bool),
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
    /// The delay before an output is true, if that differs.
    pub wait: Option<f64>,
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
    pub fn senses(&self) -> impl Iterator<Item = &Sense> {
        let inputs = self.inputs.iter().filter_map(|i| match i {
            Input::Senses(s) => Some(s),
            Input::Always(_) => None,
        });
        inputs.chain(&self.power)
    }

    /// How long the output `k` takes to become this.
    pub fn delay_to(&self, k: usize, drive: Drive) -> f64 {
        let (Some(wait), Acts::Wired(_, _, turns)) = (self.wait, &self.acts) else { return self.delay };
        let is_high = if turns.pulls[1] { drive != Drive::Low } else { drive == Drive::High };
        let is_true = is_high != (turns.outputs >> k & 1 == 1);
        if is_true { wait } else { self.delay }
    }

    pub fn react(&mut self) -> Vec<Drive> {
        if self.power.is_some_and(|p| !p.is_high) {
            // It forgets everything.
            match &mut self.acts {
                Acts::Logic(_, memory) | Acts::Wired(_, memory, _) => *memory = Memory::default(),
                Acts::Timer(is_set) => *is_set = false,
                Acts::Relay | Acts::Latch(_) | Acts::Compare => {}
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
            Acts::Wired(unit, memory, turns) => {
                let is = |bits: u32, k: usize| bits >> k & 1 == 1;
                let now: Vec<bool> = now.iter().enumerate().map(|(k, b)| b ^ is(turns.inputs, k)).collect();
                let mut out = unit.react(&now, memory);
                for (k, d) in out.iter_mut().enumerate() {
                    *d = match (*d, is(turns.outputs, k)) {
                        (Drive::High, false) | (Drive::Low, true) if turns.pulls[0] => Drive::High,
                        (Drive::Low, false) | (Drive::High, true) if turns.pulls[1] => Drive::Low,
                        _ => Drive::Off,
                    };
                }
                out
            }
            Acts::Timer(is_set) => {
                // The trigger wins over the threshold, and the reset over both.
                *is_set = now[2] && (!now[1] || *is_set && !now[0]);
                vec![Drive::of(*is_set), if *is_set { Drive::Off } else { Drive::Low }]
            }
            Acts::Compare => vec![if now[0] { Drive::Low } else { Drive::High }],
            Acts::Relay => vec![Drive::of(!now[0]); self.outputs.len()],
            Acts::Latch(is_over) => {
                *is_over = now[0] || *is_over && !now[1];
                vec![Drive::of(!*is_over); self.outputs.len()]
            }
        }
    }
}

