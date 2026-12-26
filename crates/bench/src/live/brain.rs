//! Processors on a running board that run their real program.
//!
//! A processor runs ahead of the circuit until one of its pins changes or it wants to know a voltage.
//! The circuit follows up to there. If an input changes before that, the processor goes back to where
//! both were together, and comes again with the new input.

use super::ports::{Drive, Sense};
use ecad_mcu::{Avr, Firmware, Model, Pin, Reference, Source, Stop};

/// How long it waits after a reset, as an Arduino is set: 65 ms and 16 Ki cycles of its quartz.
const WAITS: f64 = 65e-3;
const SWINGS: f64 = 16_384.0;
/// The voltage that it makes inside, and that of its sensor for the temperature at 25 °C.
const BAND: f64 = 1.1;
const WARMTH: f64 = 0.314;
/// How an ELF file names this kind, where it has other memories, and the one that stays.
const AVR: u16 = 83;
const OTHERS: u32 = 0x80_0000;
const KEPT: u32 = 0x81_0000;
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
}

/// A processor, with its program or without.
pub(crate) struct Brain {
    pub part: u32,
    pub model: Model,
    pub hz: f64,
    pub power: Sense,
    pub reset: Option<Sense>,
    pub joints: Vec<Joint>,
    /// The nodes of the pins of its converter, and of its reference.
    pub analog: [Option<usize>; 8],
    pub reference: Option<usize>,
    pub supply: usize,
    pub run: Option<Run>,
}

/// A program that runs.
pub(crate) struct Run {
    /// It may be ahead of the circuit.
    core: Avr,
    /// As it was when both were together.
    kept: Avr,
    /// The moment of its first cycle.
    begun: f64,
    /// When it has to meet the circuit, and why.
    next: Option<(f64, Stop)>,
    /// When it begins, once it has power and isn't held in reset. None if it runs.
    waits: Option<f64>,
}

impl Run {
    fn moment(&self, cycle: u64, hz: f64) -> f64 {
        self.begun + cycle as f64 / hz
    }

    /// Brings the processor to where the circuit is.
    fn go_back(&mut self, now: f64, hz: f64) {
        if self.waits.is_some() {
            return;
        }
        if self.next.take().is_some() {
            self.core.clone_from(&self.kept);
            let stop = self.core.run(((now - self.begun) * hz).max(0.0) as u64);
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
        let (name, size) = (self.model.name, self.model.flash);
        let flash = firmware.image(0, size);
        if firmware.machine.is_some_and(|m| m != AVR) || flash.is_empty() {
            return Err(format!("This program is for another kind of processor than {name}."));
        }
        // An ELF file has what belongs in other memories far behind the program.
        let others = firmware.outside(0, OTHERS as usize);
        let length = firmware.outside(0, 0) - others;
        if length > flash.len() {
            return Err(format!("The program has {length} bytes, and {name} only holds {size}."));
        }
        // Every program begins with a jump over the table of its interrupts.
        let first = u16::from_le_bytes([flash[0], flash.get(1).copied().unwrap_or(0)]);
        if firmware.is_plain && first != 0x940C && first & 0xF000 != 0xC000 {
            return Err("This file is no program.".to_owned());
        }
        let watched = self.joints.iter().fold(0, |all, j| all | 1 << j.pin);
        let mut core = Avr::new(&flash, self.hz, self.model);
        for j in &self.joints {
            core.set_level(j.pin, j.sense.is_high);
        }
        core.watch(watched);
        core.keep(&firmware.image(KEPT, 1024));
        let waits = if self.is_awake() { now + self.wait() } else { f64::INFINITY };
        self.run =
            Some(Run { kept: core.clone(), core, begun: 0.0, next: None, waits: Some(waits) });
        Ok(())
    }

    fn wait(&self) -> f64 {
        WAITS + SWINGS / self.hz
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
        let hz = self.hz;
        let Some(run) = &mut self.run else { return f64::INFINITY };
        if let Some(at) = run.waits {
            return at;
        }
        if run.next.is_none() {
            run.kept.clone_from(&run.core);
            let stop = run.core.run(((now + AHEAD - run.begun) * hz) as u64);
            let cycle = if stop == Stop::Pins { run.core.changed() } else { run.core.now() };
            run.next = Some((run.moment(cycle, hz).max(now), stop));
        }
        run.next.map_or(f64::INFINITY, |n| n.0)
    }

    /// Looks at its inputs. Gives what its pins do now if that has changed.
    pub fn look(&mut self, now: f64, volts: &[f64]) -> Vec<(usize, Drive)> {
        let was_awake = self.is_awake();
        for s in [Some(&mut self.power), self.reset.as_mut()].into_iter().flatten() {
            s.look(volts);
        }
        let is_awake = self.is_awake();
        let (hz, wait) = (self.hz, self.wait());
        let Some(run) = &mut self.run else { return Vec::new() };
        if was_awake != is_awake {
            run.go_back(now, hz);
            run.next = None;
            run.waits = Some(if is_awake { now + wait } else { f64::INFINITY });
            let off = |j: &Joint| [(j.output, Drive::Off), (j.pull, Drive::Off)];
            return self.joints.iter().flat_map(off).collect();
        }
        for j in &mut self.joints {
            if !j.sense.look(volts) {
                continue;
            }
            let is_driven = matches!(run.kept.pin(j.pin), Pin::High | Pin::Low);
            if run.waits.is_none() && !is_driven {
                run.go_back(now, hz);
            } else {
                run.kept.set_level(j.pin, j.sense.is_high);
            }
            run.core.set_level(j.pin, j.sense.is_high);
        }
        Vec::new()
    }

    /// Does what was due when it meets the circuit. Gives what its pins do now.
    pub fn meet(&mut self, now: f64, near: f64, volts: &[f64]) -> Vec<(usize, Drive)> {
        let hz = self.hz;
        let Some(run) = &mut self.run else { return Vec::new() };
        if run.waits.is_some_and(|at| at <= now + near) {
            run.waits = None;
            run.core.reset(if run.core.now() == 0 { 1 } else { 2 });
            run.begun = now - run.core.now() as f64 / hz;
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
                let ground = volts[self.power.ground];
                let at = |node: Option<usize>| node.map_or(0.0, |n| volts[n] - ground);
                let full = match reference {
                    Reference::Outside => at(self.reference),
                    Reference::Supply => volts[self.supply] - ground,
                    Reference::Band => BAND,
                };
                let volts = match source {
                    Source::Pin(k) => at(self.analog[usize::from(k)]),
                    Source::Warmth => WARMTH,
                    Source::Band => BAND,
                    Source::Ground => 0.0,
                };
                run.core.give(volts.max(0.0) / full.max(1e-6));
                Vec::new()
            }
            Stop::Pins => {
                let does = |j: &Joint| {
                    let (drive, pull) = match run.core.pin(j.pin) {
                        Pin::High => (Drive::High, Drive::Off),
                        Pin::Low => (Drive::Low, Drive::Off),
                        Pin::Up => (Drive::Off, Drive::High),
                        Pin::Free => (Drive::Off, Drive::Off),
                    };
                    [(j.output, drive), (j.pull, pull)]
                };
                self.joints.iter().flat_map(does).collect()
            }
        }
    }

    /// Takes what it said over its serial port.
    pub fn said(&mut self, now: f64) -> Vec<u8> {
        let Some(run) = &mut self.run else { return Vec::new() };
        // What it says ahead of the circuit it may not say in the end.
        run.go_back(now, self.hz);
        if run.next.is_none() { run.core.said() } else { Vec::new() }
    }

    /// Types something to its serial port.
    pub fn hear(&mut self, now: f64, bytes: &[u8]) {
        if let Some(run) = &mut self.run {
            run.go_back(now, self.hz);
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

    /// The place of something in its program that is no instruction.
    pub fn trouble(&self) -> Option<u32> {
        self.run.as_ref().and_then(|r| r.core.trouble)
    }
}
