//! Watchdogs: one in each group of timers, and the one that also works while the chip sleeps.

use super::{HZ, Parts, QUARTZ, SLOW, base, due, reset, source, ticks_of};

/// Without this number in its register a watchdog takes nothing.
const OPEN: u32 = 0x50D8_3AA1;

#[derive(Clone, Copy, Default, Debug)]
pub struct Guard {
    /// The stage that runs now.
    stage: u32,
    rang: bool,
}

impl Parts {
    fn group(k: usize) -> u32 {
        base::TIMERS + k as u32 * 0x1000
    }

    /// When the stage ends that begins now.
    fn guard_ends(&self, k: usize, now: u64) -> u64 {
        let at = Self::group(k);
        let stage = self.guards[k].stage;
        let conf = self.get(at + 0x48);
        // In the first moments of a start it runs too, whether the program wants it or not.
        if conf >> 31 & 1 == 0 && conf >> 14 & 1 == 0 || stage > 3 {
            return u64::MAX;
        }
        let one = match self.bits(base::CLOCKS + 0x44 + k as u32 * 0x0C, 20, 2) {
            1 => HZ / 80_000_000,
            2 => (HZ as f64 / super::FAST) as u64,
            _ => QUARTZ,
        };
        let by = self.bits(at + 0x4C, 16, 16).max(1);
        now + u64::from(self.get(at + 0x50 + stage * 4)) * u64::from(by) * one
    }

    /// Its first stage begins again.
    pub(super) fn feed(&mut self, k: usize, now: u64) {
        self.guards[k].stage = 0;
        let ends = self.guard_ends(k, now);
        self.set_due(due::GUARDS + k, ends);
    }

    pub(super) fn write_guard(&mut self, k: usize, at: u32, value: u32, now: u64) {
        let from = Self::group(k);
        if at != 0x64 && self.get(from + 0x64) != OPEN {
            return;
        }
        if at != 0x60 {
            self.set(from + at, value);
        }
        if at != 0x64 {
            self.feed(k, now);
        }
    }

    pub(super) fn guard_bites(&mut self, k: usize, now: u64) {
        let stage = self.guards[k].stage;
        let does = self.bits(Self::group(k) + 0x48, 29 - stage * 2, 2);
        self.guards[k].stage += 1;
        match does {
            1 => {
                self.timers[k].rang |= 2;
                self.tell_timers(k);
            }
            2 => {
                let why = [reset::PROCESSOR_GUARD0, reset::PROCESSOR_GUARD1][k];
                self.wants_reset = Some(why);
            }
            3 => self.wants_reset = Some([reset::GUARD0, reset::GUARD1][k]),
            _ => {}
        }
        let ends = self.guard_ends(k, now);
        self.set_due(due::GUARDS + k, ends);
    }

    fn low_guard_ends(&self, now: u64) -> u64 {
        let stage = self.low_guard.stage;
        let conf = self.get(base::LOW_GUARD);
        if conf >> 31 == 0 && conf >> 12 & 1 == 0 || stage > 3 {
            return u64::MAX;
        }
        let mut cycles = u64::from(self.get(base::LOW_GUARD + 4 + stage * 4));
        if stage == 0 {
            // The first one is longer, by what is burnt in.
            cycles <<= 1 + self.bits(base::FUSES + 0x34, 16, 2);
        }
        now + ticks_of(cycles as f64, SLOW)
    }

    pub(super) fn feed_low(&mut self, now: u64) {
        self.low_guard.stage = 0;
        let ends = self.low_guard_ends(now);
        self.set_due(due::LOW_GUARD, ends);
    }

    pub(super) fn write_low_guard(&mut self, k: u32, value: u32, now: u64) {
        let is_open = self.get(base::LOW_GUARD + 0x18) == OPEN;
        match k {
            0x00..=0x14 if !is_open => {}
            0x14 => self.feed_low(now),
            0x00..=0x10 => {
                self.set(base::LOW_GUARD + k, value);
                self.feed_low(now);
            }
            0x24 | 0x28 => {}
            0x30 => {
                self.low_guard.rang &= value >> 31 == 0;
                self.tell_low_guard();
            }
            _ => {
                self.set(base::LOW_GUARD + k, value);
                self.tell_low_guard();
            }
        }
    }

    pub(super) fn read_low_guard(&self, k: u32) -> u32 {
        let rang = u32::from(self.low_guard.rang) << 31;
        match k {
            0x24 => rang,
            0x28 => rang & self.get(base::LOW_GUARD + 0x2C),
            _ => self.get(base::LOW_GUARD + k),
        }
    }

    fn tell_low_guard(&mut self) {
        let is_on = self.low_guard.rang && self.has(base::LOW_GUARD + 0x2C, 31);
        self.raise(source::LOW_GUARD, is_on);
    }

    pub(super) fn low_guard_bites(&mut self, now: u64) {
        let does = self.bits(base::LOW_GUARD, 28 - self.low_guard.stage * 3, 3);
        self.low_guard.stage += 1;
        match does {
            1 => {
                self.low_guard.rang = true;
                self.tell_low_guard();
            }
            2 => self.wants_reset = Some(reset::PROCESSOR_LOW_GUARD),
            3 => self.wants_reset = Some(reset::LOW_GUARD),
            4 => self.wants_reset = Some(reset::LOW_GUARD_ALL),
            _ => {}
        }
        let ends = self.low_guard_ends(now);
        self.set_due(due::LOW_GUARD, ends);
    }
}
