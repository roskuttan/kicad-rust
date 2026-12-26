//! Four counters of pulses at pins (PCNT), as for the wheels of encoders.

use super::{Parts, base, source};

#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    values: [i32; 4],
}

/// The first of their signals: for each counter two that it counts and two that turn the direction.
pub const FIRST: u8 = 101;

fn unit(u: usize) -> u32 {
    base::COUNTS + u as u32 * 12
}

impl Parts {
    pub(super) fn counts_hear(&mut self, signal: u8, level: bool) {
        let k = usize::from(signal - FIRST);
        let (u, way) = (k / 4, k % 4);
        // Only the first two are counted.
        if way > 1 || self.has(base::COUNTS + 0x60, u as u32 * 2 + 1) {
            return;
        }
        if self.has(base::COUNTS + 0x60, u as u32 * 2) {
            return;
        }
        let conf = self.get(unit(u)) >> (16 + way * 8);
        let mode = if level { conf >> 2 & 3 } else { conf & 3 };
        let other = self.input(signal + 2);
        let turns = if other { conf >> 4 & 3 } else { conf >> 6 & 3 };
        let by = match (mode, turns) {
            (1, 0) | (2, 1) => 1,
            (2, 0) | (1, 1) => -1,
            _ => return,
        };
        self.count(u, by);
    }

    fn count(&mut self, u: usize, by: i32) {
        let half = |at: u32, from: u32| (self.get(at) >> from) as i16;
        let (low, high) = (half(unit(u) + 8, 16), half(unit(u) + 8, 0));
        let marks = [half(unit(u) + 4, 16), half(unit(u) + 4, 0)];
        let old = self.counts.values[u];
        let mut new = old + by;
        let mut told = 0;
        let is_on = |bit: u32| self.has(unit(u), bit);
        if new == high.into() && high != 0 {
            told |= u32::from(is_on(12)) << 5;
            new = 0;
        } else if new == low.into() && low != 0 {
            told |= u32::from(is_on(13)) << 4;
            new = 0;
        }
        for (k, bit) in [(0, 15), (1, 14)] {
            if new == marks[k].into() && is_on(bit) {
                told |= 1 << (2 + k);
            }
        }
        let zero = match (old, new) {
            (1.., 0) => 0,
            (..=-1, 0) => 1,
            (_, ..=-1) => 2,
            _ => 3,
        };
        if new == 0 && is_on(11) {
            told |= 1 << 6;
        }
        self.counts.values[u] = new;
        if told != 0 {
            self.set(base::COUNTS + 0x50 + u as u32 * 4, told | zero);
            self.set(base::COUNTS + 0x40, self.get(base::COUNTS + 0x40) | 1 << u);
            self.tell_counts();
        }
    }

    fn tell_counts(&mut self) {
        let told = self.get(base::COUNTS + 0x40) & self.get(base::COUNTS + 0x48);
        self.raise(source::COUNTS, told != 0);
    }

    pub(super) fn read_counts(&self, k: u32) -> u32 {
        match k {
            0x30..=0x3C => u32::from(self.counts.values[((k - 0x30) / 4) as usize] as u16),
            0x44 => self.get(base::COUNTS + 0x40) & self.get(base::COUNTS + 0x48),
            _ => self.get(base::COUNTS + k),
        }
    }

    pub(super) fn write_counts(&mut self, k: u32, value: u32) {
        match k {
            0x30..=0x44 => {}
            0x4C => self.set(base::COUNTS + 0x40, self.get(base::COUNTS + 0x40) & !value),
            0x50..=0x5C => {}
            0x60 => {
                self.set(base::COUNTS + k, value);
                for u in 0..4 {
                    if value >> (u * 2) & 1 != 0 {
                        self.counts.values[u] = 0;
                    }
                }
            }
            _ => self.set(base::COUNTS + k, value),
        }
        self.tell_counts();
    }
}
