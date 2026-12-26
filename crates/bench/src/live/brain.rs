//! Processors on a running board that run their real program.
//!
//! A processor runs until one of its pins changes or it wants to know a voltage, but never past the next
//! thing that is known to happen. With several of them on a board, one may change a pin that another
//! one sees. Then that one goes back to where both were together, and comes again with the new input.

use super::ports::{Drive, Sense};
use ecad_mcu::{Chip, Core, Firmware, Frame, Kept, Pin, Reference, Source, Stop};
use std::sync::Arc;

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
#[derive(Clone, Debug)]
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
    /// Pins that sit on the supply or on ground, and whether they are high.
    pub tied: Vec<(usize, bool)>,
    /// The nodes of the pins of its converter, and of its reference.
    pub analog: [Option<usize>; 16],
    pub reference: Option<usize>,
    pub supply: usize,
    pub run: Option<Run>,
    /// The processor itself, with its program. A copy that is only there to go back to has none.
    pub core: Option<Core>,
    /// No other processor is on the board, so nothing comes as a surprise.
    pub is_alone: bool,
    /// Which one it is on the board.
    pub number: u32,
}

/// A program that runs.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    /// As the processor was when all were together, if there are others.
    kept: Option<Kept>,
    /// The moment at which its own time began.
    begun: f64,
    /// When it has to meet the others, and why.
    next: Option<(f64, Stop)>,
    /// When it begins, once it has power and isn't held in reset. None if it runs.
    waits: Option<f64>,
    lost_power: bool,
    /// It runs what its maker put in, and not the program.
    is_other: bool,
    /// What its pins did when it was asked last, by the joints.
    did: Vec<Option<Pin>>,
}

impl Run {
    /// Brings the processor to where the others are.
    fn go_back(&mut self, core: &mut Core, now: f64) {
        let Some(kept) = &self.kept else { return };
        if self.waits.is_none() && self.next.take().is_some() {
            core.go_back(kept);
            let stop = core.run(now - self.begun);
            // The instruction in which the input changes may have changed a pin as well.
            if stop != Stop::Time {
                self.next = Some((now, stop));
            }
        }
    }
}

impl Brain {
    /// The processor as it is now, to go back to it together with a copy of this.
    pub fn keep(&mut self) -> Option<Kept> {
        let core = self.core.as_mut()?;
        let kept = core.keep();
        // It may still go back to where all were together, if it is ahead of them.
        let first = self.run.as_ref().filter(|r| r.next.is_some()).and_then(|r| r.kept.as_ref());
        core.forget(first.unwrap_or(&kept));
        Some(kept)
    }

    fn is_awake(&self) -> bool {
        self.power.is_high && self.reset.is_none_or(|r| r.is_high)
    }

    /// Puts a program in, and lets it begin.
    pub fn load(&mut self, firmware: &Firmware, now: f64) -> Result<(), String> {
        let joints = self.joints.iter().map(|j| j.pin);
        let all = joints.chain(self.tied.iter().map(|t| t.0));
        let watched = all.fold(0, |all, pin| all | 1u128 << pin);
        let mut core = self.chip.start(firmware, self.quartz)?;
        core.be_one_of(self.number);
        for j in &self.joints {
            core.set_level(j.pin, j.sense.is_high);
        }
        for (pin, is_high) in &self.tied {
            core.set_level(*pin, *is_high);
        }
        core.watch(watched);
        let waits = if self.is_awake() { now + self.wait(true) } else { f64::INFINITY };
        let waits = Some(waits);
        self.run = Some(Run {
            kept: None,
            begun: 0.0,
            next: None,
            waits,
            lost_power: true,
            is_other: false,
            did: vec![None; self.joints.len()],
        });
        self.core = Some(core);
        Ok(())
    }

    fn wait(&self, is_power: bool) -> f64 {
        self.chip.wait(self.quartz.unwrap_or(self.chip.facts().inner), is_power)
    }

    /// Whether the circuit sets a level that the program can see now. That of a pin that it drives
    /// itself is known.
    fn is_open(&self, joint: usize) -> bool {
        let Some(run) = &self.run else { return false };
        let is_driven = |core: &Core| matches!(core.pin(self.joints[joint].pin), Pin::High | Pin::Low);
        // A copy without a processor knows what the pin did last.
        let is_driven = self.core.as_ref().map_or_else(
            || matches!(run.did[joint], Some(Pin::High | Pin::Low)),
            is_driven,
        );
        run.waits.is_none() && !is_driven
    }

    pub fn senses(&self) -> impl Iterator<Item = &Sense> {
        let open = (0..self.joints.len()).filter(|j| self.is_open(*j)).map(|j| &self.joints[j].sense);
        let is_run = self.run.is_some();
        open.chain(is_run.then_some(&self.power)).chain(self.reset.iter().filter(move |_| is_run))
    }

    /// Lets it run up to a moment at most, and gives the one at which it has to meet the others.
    pub fn next(&mut self, now: f64, until: f64) -> f64 {
        let is_alone = self.is_alone;
        let (Some(run), Some(core)) = (&mut self.run, &mut self.core) else { return f64::INFINITY };
        if let Some(at) = run.waits {
            return at;
        }
        if run.next.is_none() {
            if !is_alone {
                run.kept = Some(core.keep());
            }
            let stop = core.run(until - run.begun);
            let own = if stop == Stop::Pins { core.changed() } else { core.now() };
            let at = if stop == Stop::Time { until } else { (run.begun + own).max(now) };
            run.next = Some((at, stop));
        }
        run.next.map_or(f64::INFINITY, |n| n.0)
    }

    /// Whether it waits for a voltage at this moment.
    pub fn wants_volts(&self, now: f64) -> bool {
        self.run.as_ref().is_some_and(|r| {
            r.waits.is_none() && matches!(r.next, Some((at, Stop::Sample(..))) if at <= now)
                || r.waits.is_some_and(|at| at <= now) && self.boot.is_some()
        })
    }

    /// The level at one of its pins is another from now on.
    pub fn see(&mut self, now: f64, joint: usize, is_high: bool) {
        let j = &mut self.joints[joint];
        j.sense.is_high = is_high;
        let (Some(run), Some(core)) = (&mut self.run, &mut self.core) else { return };
        let is_driven = matches!(core.pin(j.pin), Pin::High | Pin::Low);
        if !is_driven {
            run.go_back(core, now);
        } else if let Some(kept) = &mut run.kept {
            kept.set_level(j.pin, is_high);
        }
        core.set_level(j.pin, is_high);
    }

    /// Looks at its inputs that are among the first so many nodes. Gives what its pins do
    /// now if that has changed.
    pub fn look(&mut self, now: f64, volts: &[f64], nodes: usize) -> Vec<(usize, Drive)> {
        let was_awake = self.is_awake();
        let had_power = self.power.is_high;
        for s in [Some(&mut self.power), self.reset.as_mut()].into_iter().flatten() {
            s.look(volts);
        }
        let is_awake = self.is_awake();
        let wait = self.wait(!had_power);
        let (Some(run), Some(core)) = (&mut self.run, &mut self.core) else { return Vec::new() };
        if was_awake != is_awake {
            run.go_back(core, now);
            run.next = None;
            run.waits = Some(if is_awake { now + wait } else { f64::INFINITY });
            run.lost_power |= !self.power.is_high;
            run.is_other = false;
            run.did.fill(None);
            let off = |j: &Joint| j.does(Pin::Free);
            return self.joints.iter().flat_map(off).collect();
        }
        for k in 0..self.joints.len() {
            let sense = &mut self.joints[k].sense;
            if sense.node < nodes && sense.look(volts) {
                let is_high = sense.is_high;
                self.see(now, k, is_high);
            }
        }
        Vec::new()
    }

    /// Does what was due when it meets the others. Gives what its pins do now.
    pub fn meet(&mut self, now: f64, volts: &dyn Fn(usize) -> f64) -> Vec<(usize, Drive)> {
        if let Some(boot) = &mut self.boot {
            boot.look_at(volts);
        }
        let is_boot = self.boot.is_some_and(|b| b.is_high);
        let (Some(run), Some(core)) = (&mut self.run, &mut self.core) else { return Vec::new() };
        if run.waits.is_some_and(|at| at <= now) {
            run.is_other = is_boot;
            if is_boot {
                run.waits = Some(f64::INFINITY);
                return Vec::new();
            }
            run.waits = None;
            core.reset(run.lost_power);
            run.lost_power = false;
            run.begun = now - core.now();
            run.next = None;
            return Vec::new();
        }
        let Some((_, stop)) = run.next.filter(|n| run.waits.is_none() && n.0 <= now) else {
            return Vec::new();
        };
        run.next = None;
        match stop {
            Stop::Time => Vec::new(),
            Stop::Sample(source, reference) => {
                let (band, warmth) = (self.chip.facts().band, self.chip.facts().warmth);
                let ground = volts(self.power.ground);
                let at = |node: Option<usize>| node.map_or(0.0, |n| volts(n) - ground);
                let full = match reference {
                    Reference::Supply if self.reference.is_none() => volts(self.supply) - ground,
                    Reference::Outside | Reference::Supply => at(self.reference),
                    Reference::Band => band,
                };
                let volts = match source {
                    Source::Pin(k) => at(self.analog[usize::from(k)]),
                    Source::Warmth => warmth,
                    Source::Band => band,
                    Source::Ground => 0.0,
                };
                core.give(volts.max(0.0) / full.max(1e-6));
                Vec::new()
            }
            Stop::Pins => {
                let mut out = Vec::new();
                for (j, did) in self.joints.iter().zip(&mut run.did) {
                    let new = Some(core.pin(j.pin));
                    if new != *did {
                        *did = new;
                        out.extend(j.does(core.pin(j.pin)));
                    }
                }
                out
            }
        }
    }

    /// Takes what it said over its serial port.
    pub fn said(&mut self, now: f64) -> Vec<u8> {
        let (Some(run), Some(core)) = (&mut self.run, &mut self.core) else { return Vec::new() };
        // What it says ahead of others it may not say in the end.
        run.go_back(core, now);
        if self.is_alone || run.next.is_none() { core.said() } else { Vec::new() }
    }

    /// Types something to its serial port.
    pub fn hear(&mut self, now: f64, bytes: &[u8]) {
        if let (Some(run), Some(core)) = (&mut self.run, &mut self.core) {
            run.go_back(core, now);
            core.hear(bytes);
        }
    }

    /// The frames that it sent over the air, by the time of the board.
    pub fn sent(&mut self, now: f64) -> Vec<Frame> {
        let (Some(run), Some(core)) = (&mut self.run, &mut self.core) else { return Vec::new() };
        run.go_back(core, now);
        if !self.is_alone && run.next.is_some() {
            return Vec::new();
        }
        let mut all = core.sent();
        all.iter_mut().for_each(|f| f.at += run.begun);
        all
    }

    /// A frame is on its way to it.
    pub fn catch(&mut self, now: f64, mut frame: Frame) {
        if let (Some(run), Some(core)) = (&mut self.run, &mut self.core) {
            run.go_back(core, now);
            frame.at -= run.begun;
            core.catch(frame);
        }
    }

    /// Says who is near on the air.
    pub fn near(&mut self, macs: &Arc<[[u8; 6]]>) {
        if let Some(core) = &mut self.core {
            core.meet(macs.clone());
        }
    }

    pub fn has_radio(&self) -> bool {
        self.core.as_ref().is_some_and(Core::has_radio)
    }

    /// Whether its program uses Wi-Fi now.
    pub fn is_on_air(&self) -> bool {
        let is_run = self.run.as_ref().is_some_and(|r| r.waits.is_none());
        is_run && self.core.as_ref().is_some_and(Core::is_on_air)
    }

    /// Words in its memory that may be the password of a network with this name.
    pub fn passwords(&self, name: &[u8]) -> Vec<String> {
        self.core.as_ref().map_or(Vec::new(), |c| c.passwords(name))
    }

    /// Whether it does nothing but wait for something to wake it, and whether it is held in reset.
    pub fn sleeps(&self) -> bool {
        self.core.as_ref().is_some_and(Core::sleeps)
    }

    pub fn waits(&self) -> bool {
        self.core.as_ref().is_some_and(Core::waits)
    }

    pub fn is_held(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.waits.is_some())
    }

    /// What went wrong in its program.
    pub fn trouble(&self) -> Option<String> {
        self.core.as_ref().and_then(Core::trouble)
    }

    /// What its program uses that isn't simulated.
    pub fn misses(&self) -> Vec<&'static str> {
        self.core.as_ref().map_or(Vec::new(), Core::misses)
    }

    /// Whether it runs what its maker put in, because a pin says so.
    pub fn is_other(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.is_other)
    }

    /// The cycles that it makes in a second.
    pub fn hz(&self) -> f64 {
        let clock = || self.quartz.unwrap_or(self.chip.facts().inner);
        self.core.as_ref().map_or_else(clock, Core::hz)
    }
}
