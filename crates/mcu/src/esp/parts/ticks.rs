//! The clocks that programs count with: the system timer at 16 MHz, and one general timer in each group.

use super::{HZ, Parts, QUARTZ, base, due, source};

/// Ticks of the system timer, which counts at 16 MHz.
const STEP: u64 = HZ / 16_000_000;
/// It has 52 bits.
const WHOLE: u64 = (1 << 52) - 1;

/// One of the two counters of the system timer.
#[derive(Clone, Copy, Default, Debug)]
struct Counter {
    value: u64,
    since: u64,
    runs: bool,
    read: u64,
}

impl Counter {
    fn at(&self, now: u64) -> u64 {
        let more = if self.runs { now.saturating_sub(self.since) / STEP } else { 0 };
        (self.value + more) & WHOLE
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Ticks {
    counters: [Counter; 2],
    /// The value that each alarm waits for.
    targets: [u64; 3],
    rang: u32,
}

impl Parts {
    /// After a reset both counters are as they are switched on in their register.
    pub(super) fn start_ticks(&mut self, now: u64) {
        self.ticks = Ticks::default();
        self.see_ticks(now);
    }

    fn see_ticks(&mut self, now: u64) {
        let conf = self.get(base::TICKS);
        for (k, bit) in [(0, 30), (1, 29)] {
            let c = &mut self.ticks.counters[k];
            let runs = conf >> bit & 1 != 0;
            if runs != c.runs {
                (c.value, c.since, c.runs) = (c.at(now), now, runs);
            }
        }
        for k in 0..3 {
            self.look_at_alarm(k, now);
        }
    }

    fn look_at_alarm(&mut self, k: usize, now: u64) {
        let conf = self.get(base::TICKS + 0x34 + k as u32 * 4);
        let is_on = self.has(base::TICKS, 24 - k as u32);
        let c = self.ticks.counters[(conf >> 31) as usize];
        let at = if !is_on || !c.runs {
            u64::MAX
        } else {
            let left = self.ticks.targets[k].saturating_sub(c.at(now));
            // Counting is in step with when it began, not with now.
            let into = now.saturating_sub(c.since) % STEP;
            if left == 0 { now + 1 } else { now - into + left * STEP }
        };
        self.set_due(due::TICKS + k, at);
    }

    pub(super) fn tick(&mut self, k: usize, now: u64) {
        let conf = self.get(base::TICKS + 0x34 + k as u32 * 4);
        self.ticks.rang |= 1 << k;
        if conf >> 30 & 1 != 0 && conf & 0x3FF_FFFF != 0 {
            let period = u64::from(conf & 0x3FF_FFFF);
            let value = self.ticks.counters[(conf >> 31) as usize].at(now);
            let target = &mut self.ticks.targets[k];
            *target += period * ((value.saturating_sub(*target)) / period + 1);
            self.look_at_alarm(k, now);
        }
        self.tell_ticks();
    }

    fn tell_ticks(&mut self) {
        let listens = self.get(base::TICKS + 0x64);
        for k in 0..3 {
            let is_on = self.ticks.rang & listens & 1 << k != 0;
            self.raise(source::TICKS + k, is_on);
        }
    }

    pub(super) fn read_ticks(&mut self, k: u32, now: u64) -> u32 {
        let t = &self.ticks;
        match k {
            0x04 | 0x08 => 1 << 29,
            0x40 => (t.counters[0].read >> 32) as u32,
            0x44 => t.counters[0].read as u32,
            0x48 => (t.counters[1].read >> 32) as u32,
            0x4C => t.counters[1].read as u32,
            0x68 => t.rang,
            0x70 => t.rang & self.get(base::TICKS + 0x64),
            0x74..=0x88 => {
                let which = ((k - 0x74) / 8) as usize;
                (t.targets[which] >> if k & 4 == 0 { 32 } else { 0 }) as u32
            }
            _ => {
                let _ = now;
                self.get(base::TICKS + k)
            }
        }
    }

    pub(super) fn write_ticks(&mut self, k: u32, value: u32, now: u64) {
        let word = |p: &Parts, at: u32| u64::from(p.get(base::TICKS + at));
        self.set(base::TICKS + k, value);
        match k {
            0x00 => self.see_ticks(now),
            0x04 | 0x08 if value >> 30 & 1 != 0 => {
                let c = &mut self.ticks.counters[usize::from(k == 0x08)];
                c.read = c.at(now);
            }
            0x34 | 0x38 | 0x3C => {
                let which = ((k - 0x34) / 4) as usize;
                self.look_at_alarm(which, now);
            }
            // What the alarm waits for only counts from this moment on.
            0x50 | 0x54 | 0x58 => {
                let which = (k - 0x50) / 4;
                let conf = self.get(base::TICKS + 0x34 + which * 4);
                let target = if conf >> 30 & 1 != 0 {
                    let c = self.ticks.counters[(conf >> 31) as usize];
                    c.at(now) + u64::from(conf & 0x3FF_FFFF)
                } else {
                    let at = 0x1C + which * 8;
                    (word(self, at) & 0xF_FFFF) << 32 | word(self, at + 4)
                };
                self.ticks.targets[which as usize] = target;
                self.look_at_alarm(which as usize, now);
            }
            0x5C | 0x60 => {
                let which = (k - 0x5C) / 4;
                let at = 0x0C + which * 8;
                let value = (word(self, at) & 0xF_FFFF) << 32 | word(self, at + 4);
                let c = &mut self.ticks.counters[which as usize];
                (c.value, c.since) = (value, now);
                for a in 0..3 {
                    self.look_at_alarm(a, now);
                }
            }
            0x64 => self.tell_ticks(),
            0x6C => {
                self.ticks.rang &= !value;
                self.tell_ticks();
            }
            _ => {}
        }
    }
}

/// The general timer of a group.
#[derive(Clone, Copy, Default, Debug)]
pub struct General {
    value: u64,
    since: u64,
    read: u64,
    pub(super) rang: u32,
}

/// It has 54 bits.
const ALL: u64 = (1 << 54) - 1;

impl Parts {
    fn at(&self, group: usize) -> u32 {
        base::TIMERS + group as u32 * 0x1000
    }

    /// Ticks of a step of the general timer.
    fn general_step(&self, group: usize) -> u64 {
        let clock = base::CLOCKS + 0x40 + group as u32 * 0x0C;
        let one = match self.bits(clock, 20, 2) {
            1 => HZ / 80_000_000,
            2 => (HZ as f64 / super::FAST) as u64,
            _ => QUARTZ,
        };
        let by = match self.bits(self.at(group), 13, 16) {
            0 => 65536,
            1 => 2,
            n => n.into(),
        };
        one * by
    }

    fn general(&self, group: usize, now: u64) -> u64 {
        let t = &self.timers[group];
        let conf = self.get(self.at(group));
        if conf >> 31 == 0 {
            return t.value;
        }
        let more = now.saturating_sub(t.since) / self.general_step(group);
        let up = conf >> 30 & 1 != 0;
        (if up { t.value.wrapping_add(more) } else { t.value.wrapping_sub(more) }) & ALL
    }

    /// Counts from now on, with what is in the registers now.
    fn hold_general(&mut self, group: usize, now: u64) {
        let value = self.general(group, now);
        let t = &mut self.timers[group];
        (t.value, t.since) = (value, now);
    }

    fn look_at_general(&mut self, group: usize, now: u64) {
        let at = self.at(group);
        let conf = self.get(at);
        let alarm =
            u64::from(self.get(at + 0x14) & 0x3F_FFFF) << 32 | u64::from(self.get(at + 0x10));
        let value = self.general(group, now);
        let moment = if conf >> 31 == 0 || conf >> 10 & 1 == 0 {
            u64::MAX
        } else {
            let left = if conf >> 30 & 1 != 0 {
                alarm.saturating_sub(value)
            } else {
                value.saturating_sub(alarm)
            };
            let step = self.general_step(group);
            let since = self.timers[group].since;
            let into = now.saturating_sub(since) % step;
            if left == 0 { now + 1 } else { now - into + left * step }
        };
        self.set_due(due::TIMERS + group, moment);
    }

    pub(super) fn timer_rings(&mut self, group: usize, now: u64) {
        let at = self.at(group);
        self.timers[group].rang |= 1;
        // The alarm switches itself off, and can begin anew with the value that is laid ready.
        let conf = self.get(at);
        if conf >> 29 & 1 != 0 {
            let value =
                u64::from(self.get(at + 0x1C) & 0x3F_FFFF) << 32 | u64::from(self.get(at + 0x18));
            (self.timers[group].value, self.timers[group].since) = (value, now);
        }
        self.set(at, conf & !(1 << 10));
        self.tell_timers(group);
    }

    pub(super) fn tell_timers(&mut self, group: usize) {
        let on = self.timers[group].rang & self.get(self.at(group) + 0x70);
        self.raise(source::TIMERS + group as u8 * 3, on & 1 != 0);
        self.raise(source::TIMERS + group as u8 * 3 + 2, on & 2 != 0);
    }

    pub(super) fn read_timer(&mut self, group: usize, k: u32, now: u64) -> u32 {
        let t = &self.timers[group];
        match k {
            0x04 => t.read as u32,
            0x08 => (t.read >> 32) as u32,
            0x0C => 0,
            0x68 | 0x6C => self.read_measure(group, k, now),
            0x74 => t.rang,
            0x78 => t.rang & self.get(self.at(group) + 0x70),
            _ => self.get(self.at(group) + k),
        }
    }

    pub(super) fn write_timer(&mut self, group: usize, k: u32, value: u32, now: u64) {
        let at = self.at(group);
        match k {
            0x00 => {
                self.hold_general(group, now);
                self.set(at, value & !(1 << 12));
                self.look_at_general(group, now);
            }
            0x0C => self.timers[group].read = self.general(group, now),
            0x10 | 0x14 => {
                self.set(at + k, value);
                self.look_at_general(group, now);
            }
            0x20 => {
                let value = u64::from(self.get(at + 0x1C) & 0x3F_FFFF) << 32
                    | u64::from(self.get(at + 0x18));
                (self.timers[group].value, self.timers[group].since) = (value, now);
                self.look_at_general(group, now);
            }
            0x48..=0x64 => self.write_guard(group, k, value, now),
            0x68 => {
                self.set(at + k, value);
                self.begin_measure(group, value, now);
            }
            0x70 => {
                self.set(at + k, value);
                self.tell_timers(group);
            }
            0x7C => {
                self.timers[group].rang &= !value;
                self.tell_timers(group);
            }
            _ => self.set(at + k, value),
        }
    }
}
