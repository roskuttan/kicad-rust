//! Processors on a running board that run their real program.
//!
//! A processor runs ahead of the circuit until one of its pins changes or it wants to know a voltage.
//! The circuit follows up to there. If an input changes before that, the processor goes back to where
//! both were together, and comes again with the new input.

use super::ports::{Drive, Sense};
use ecad_mcu::{Chip, Core, Firmware, Pin, Reference, Source, Stop};

/// How far it runs at once if nothing happens, in seconds.
const AHEAD: f64 = 1.0 / 60.0;

/// A pin where something is simulated.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Joint {
    pub pin: usize,
    pub sense: Sense,
    /// Places among the outputs: the pin itself, and its weak resistor to the supply.
    pub output: usize,
    pub pull: usize,
    /// That to ground, if it has one.
    pub pull_down: Option<usize>,
}

impl Joint {
    /// What its outputs do for something that a pin does.
    fn does(&self, pin: Pin) -> impl Iterator<Item = (usize, Drive)> + use<> {
        let drive = match pin {
            Pin::High => Drive::High,
            Pin::Low => Drive::Low,
            _ => Drive::Off,
        };
        let up = if pin == Pin::Up { Drive::High } else { Drive::Off };
        let down = if pin == Pin::Down { Drive::Low } else { Drive::Off };
        [(self.output, drive), (self.pull, up)].into_iter().chain(self.pull_down.map(|p| (p, down)))
    }
}

/// A processor, with its program or without.
pub(crate) struct Brain {
    pub part: u32,
    pub chip: Chip,
    /// The clock at its pins, if there is one.
    pub quartz: Option<f64>,
    pub power: Sense,
    pub reset: Option<Sense>,
    /// A pin that makes it run something else than the program while it is high at the start.
    pub boot: Option<Sense>,
    pub joints: Vec<Joint>,
    /// The nodes of the pins of its converter, and of its reference.
    pub analog: [Option<usize>; 16],
    pub reference: Option<usize>,
    pub supply: usize,
    pub run: Option<Run>,
}

/// A program that runs.
pub(crate) struct Run {
    /// It may be ahead of the circuit.
    core: Core,
    /// As it was when both were together.
    kept: Core,
    /// The moment at which its own time began.
    begun: f64,
    /// When it has to meet the circuit, and why.
    next: Option<(f64, Stop)>,
    /// When it begins, once it has power and isn't held in reset. None if it runs.
    waits: Option<f64>,
    lost_power: bool,
    /// It runs what its maker put in, and not the program.
    is_other: bool,
}

impl Run {
    /// Brings the processor to where the circuit is.
    fn go_back(&mut self, now: f64) {
        if self.waits.is_some() {
            return;
        }
        if self.next.take().is_some() {
            self.core.clone_from(&self.kept);
            let stop = self.core.run(now - self.begun);
            // The instruction in which the input changes may have changed a pin as well.
            if stop != Stop::Time {
                self.next = Some((now, stop));
            }
        }
    }
}

impl Brain {
    fn is_awake(&self) -> bool {
        self.power.is_high && self.reset.is_none_or(|r| r.is_high)
    }

    /// Puts a program in, and lets it begin.
    pub fn load(&mut self, firmware: &Firmware, now: f64) -> Result<(), String> {
        let watched = self.joints.iter().fold(0, |all, j| all | 1u128 << j.pin);
        let mut core = self.chip.start(firmware, self.quartz)?;
        for j in &self.joints {
            core.set_level(j.pin, j.sense.is_high);
        }
        core.watch(watched);
        let waits = if self.is_awake() { now + self.wait(true) } else { f64::INFINITY };
        let kept = core.clone();
        let waits = Some(waits);
        self.run = Some(Run {
            core,
            kept,
            begun: 0.0,
            next: None,
            waits,
            lost_power: true,
            is_other: false,
        });
        Ok(())
    }

    fn wait(&self, is_power: bool) -> f64 {
        self.chip.wait(self.quartz.unwrap_or(self.chip.facts().inner), is_power)
    }

    /// Whether the circuit sets a level that the program can see now. That of a pin that it drives
    /// itself is known.
    fn is_open(&self, joint: &Joint) -> bool {
        let Some(run) = &self.run else { return false };
        run.waits.is_none() && !matches!(run.kept.pin(joint.pin), Pin::High | Pin::Low)
    }

    pub fn senses(&self) -> impl Iterator<Item = &Sense> {
        let open = self.joints.iter().filter(|j| self.is_open(j)).map(|j| &j.sense);
        let is_run = self.run.is_some();
        open.chain(is_run.then_some(&self.power)).chain(self.reset.iter().filter(move |_| is_run))
    }

    /// Lets it run ahead, and gives the moment at which it has to meet the circuit.
    pub fn next(&mut self, now: f64) -> f64 {
        let Some(run) = &mut self.run else { return f64::INFINITY };
        if let Some(at) = run.waits {
            return at;
        }
        if run.next.is_none() {
            run.kept.clone_from(&run.core);
            let stop = run.core.run(now + AHEAD - run.begun);
            let own = if stop == Stop::Pins { run.core.changed() } else { run.core.now() };
            run.next = Some(((run.begun + own).max(now), stop));
        }
        run.next.map_or(f64::INFINITY, |n| n.0)
    }

    /// Looks at its inputs. Gives what its pins do now if that has changed.
    pub fn look(&mut self, now: f64, volts: &[f64]) -> Vec<(usize, Drive)> {
        let was_awake = self.is_awake();
        let had_power = self.power.is_high;
        for s in [Some(&mut self.power), self.reset.as_mut()].into_iter().flatten() {
            s.look(volts);
        }
        let is_awake = self.is_awake();
        let wait = self.wait(!had_power);
        let Some(run) = &mut self.run else { return Vec::new() };
        if was_awake != is_awake {
            run.go_back(now);
            run.next = None;
            run.waits = Some(if is_awake { now + wait } else { f64::INFINITY });
            run.lost_power |= !self.power.is_high;
            run.is_other = false;
            let off = |j: &Joint| j.does(Pin::Free);
            return self.joints.iter().flat_map(off).collect();
        }
        for j in &mut self.joints {
            if !j.sense.look(volts) {
                continue;
            }
            let is_driven = matches!(run.kept.pin(j.pin), Pin::High | Pin::Low);
            if run.waits.is_none() && !is_driven {
                run.go_back(now);
            } else {
                run.kept.set_level(j.pin, j.sense.is_high);
            }
            run.core.set_level(j.pin, j.sense.is_high);
        }
        Vec::new()
    }

    /// Does what was due when it meets the circuit. Gives what its pins do now.
    pub fn meet(&mut self, now: f64, near: f64, volts: &[f64]) -> Vec<(usize, Drive)> {
        if let Some(boot) = &mut self.boot {
            boot.look(volts);
        }
        let is_boot = self.boot.is_some_and(|b| b.is_high);
        let Some(run) = &mut self.run else { return Vec::new() };
        if run.waits.is_some_and(|at| at <= now + near) {
            run.is_other = is_boot;
            if is_boot {
                run.waits = Some(f64::INFINITY);
                return Vec::new();
            }
            run.waits = None;
            run.core.reset(run.lost_power);
            run.lost_power = false;
            run.begun = now - run.core.now();
            run.next = None;
            return Vec::new();
        }
        let Some((_, stop)) = run.next.filter(|n| run.waits.is_none() && n.0 <= now + near) else {
            return Vec::new();
        };
        run.next = None;
        match stop {
            Stop::Time => Vec::new(),
            Stop::Sample(source, reference) => {
                let (band, warmth) = (self.chip.facts().band, self.chip.facts().warmth);
                let ground = volts[self.power.ground];
                let at = |node: Option<usize>| node.map_or(0.0, |n| volts[n] - ground);
                let full = match reference {
                    Reference::Supply if self.reference.is_none() => volts[self.supply] - ground,
                    Reference::Outside | Reference::Supply => at(self.reference),
                    Reference::Band => band,
                };
                let volts = match source {
                    Source::Pin(k) => at(self.analog[usize::from(k)]),
                    Source::Warmth => warmth,
                    Source::Band => band,
                    Source::Ground => 0.0,
                };
                run.core.give(volts.max(0.0) / full.max(1e-6));
                Vec::new()
            }
            Stop::Pins => {
                self.joints.iter().flat_map(|j| j.does(run.core.pin(j.pin))).collect()
            }
        }
    }

    /// Takes what it said over its serial port.
    pub fn said(&mut self, now: f64) -> Vec<u8> {
        let Some(run) = &mut self.run else { return Vec::new() };
        // What it says ahead of the circuit it may not say in the end.
        run.go_back(now);
        if run.next.is_none() { run.core.said() } else { Vec::new() }
    }

    /// Types something to its serial port.
    pub fn hear(&mut self, now: f64, bytes: &[u8]) {
        if let Some(run) = &mut self.run {
            run.go_back(now);
            run.core.hear(bytes);
        }
    }

    /// Whether it does nothing but wait for something to wake it, and whether it is held in reset.
    pub fn sleeps(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.core.sleeps())
    }

    pub fn is_held(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.waits.is_some())
    }

    /// What went wrong in its program.
    pub fn trouble(&self) -> Option<String> {
        self.run.as_ref().and_then(|r| r.core.trouble())
    }

    /// What its program uses that isn't simulated.
    pub fn misses(&self) -> Vec<&'static str> {
        self.run.as_ref().map_or(Vec::new(), |r| r.core.misses())
    }

    /// Whether it runs what its maker put in, because a pin says so.
    pub fn is_other(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.is_other)
    }

    /// The cycles that it makes in a second.
    pub fn hz(&self) -> f64 {
        let clock = || self.quartz.unwrap_or(self.chip.facts().inner);
        self.run.as_ref().map_or_else(clock, |r| r.core.hz())
    }
}
