//! The converter that measures voltages at GPIO0 to GPIO6, and the sensor for the temperature of the chip.
//! It is a typical one, whose errors are those that Espressif gives for all of them, so that a program that
//! corrects them finds the real voltage.

use super::{Parts, base, carrier, due, source};
use crate::esp::space::Space;
use crate::{Reference, Source, Stop};

/// For each range the voltage in millivolts that gives a number. Those stand in every chip.
const MARKS: [(f64, f64); 4] =
    [(750.0, 2850.0), (1000.0, 2850.0), (1500.0, 2900.0), (2800.0, 2850.0)];
/// How far off the straight line is in the two large ranges, by powers of the voltage. The figures are
/// from Espressif's ESP-IDF (Apache-2.0).
const ERRORS: [[f64; 3]; 4] = [
    [0.0; 3],
    [0.0; 3],
    [-1.221_786_476_438_877_5, -1.954_123_107_752e-4, 6.409_679_727e-7],
    [-0.391_591_043_704_244_5, -3.153_647_085_756_4e-3, 1.249_387_301_4e-6],
];
/// The voltage that the answers are given as parts of.
pub const FULL: f64 = 1.1;

const INTS: u32 = base::VOLTS + 0x40;
const DONE: u32 = 1 << 31;

#[derive(Clone, Copy, Debug, Default)]
pub struct Volts {
    /// The channel and the range that are measured now, and whether it is one of a row.
    asks: Option<(u8, u8, bool)>,
    found: u32,
    /// The place in the pattern, and how many have been measured since the last message ended.
    step: u32,
    count: u32,
    next: f64,
    smooth: [Option<f64>; 2],
}

/// The number that a typical chip gives.
fn number(millivolts: f64, range: u8) -> u32 {
    let r = usize::from(range & 3);
    let (mark, digits) = MARKS[r];
    let e = ERRORS[r];
    let mut line = millivolts;
    for _ in 0..8 {
        line = millivolts + e[0] + line * (e[1] + line * e[2]);
    }
    (line * digits / mark).round().clamp(0.0, 4095.0) as u32
}

impl Parts {
    /// Ticks of a cycle of its clock.
    fn volts_clock(&self) -> f64 {
        self.clock(0x84, [40e6, 80e6, super::FAST, 40e6], true)
    }

    pub(super) fn write_volts(&mut self, k: u32, value: u32, now: u64) {
        let at = base::VOLTS + k;
        let old = self.get(at);
        match k {
            0x40 => self.set(at, value),
            0x44 => self.set(INTS + 4, self.get(INTS + 4) & !value),
            0x4C => self.set(INTS + 4, self.get(INTS + 4) & !value),
            0x48 | 0x2C | 0x30 => {}
            _ => self.set(at, value),
        }
        match k {
            0x00 if value >> 23 & 1 != 0 => self.volts.step = 0,
            0x04 => {
                let is_on = value >> 24 & 1 != 0;
                if is_on && old >> 24 & 1 == 0 {
                    self.volts.next = now as f64 + self.row_step();
                    self.set_due(due::VOLTS, self.volts.next as u64);
                } else if !is_on && self.volts.asks.is_none_or(|a| a.2) {
                    self.volts.asks = None;
                    self.set_due(due::VOLTS, u64::MAX);
                }
            }
            0x20 => {
                if value >> 29 & 1 != 0 && old >> 29 & 1 == 0 && value >> 31 != 0 {
                    let (range, channel) = (value >> 23 & 3, value >> 25 & 15);
                    self.ask(channel as u8, range as u8, false);
                    // Waking takes most of it, then a cycle for each bit.
                    let wait = self.bits(base::VOLTS + 0x0C, 0, 8) + 2 + 13;
                    let ends = now + (f64::from(wait) * self.volts_clock()) as u64;
                    self.set_due(due::VOLTS, ends);
                }
            }
            0x28 if value >> 31 != 0 => self.volts.smooth = [None; 2],
            0x50 if value >> 30 & 1 != 0 => (self.volts.count, self.volts.step) = (0, 0),
            _ => {}
        }
        self.tell_volts();
    }

    /// Ticks from one of a row to the next.
    fn row_step(&self) -> f64 {
        let target = self.bits(base::VOLTS + 0x04, 12, 12).max(1);
        f64::from(target) * 2.0 * self.volts_clock()
    }

    fn ask(&mut self, channel: u8, range: u8, is_row: bool) {
        self.volts.asks = Some((channel, range, is_row));
        self.stop = Some(Stop::Sample(Source::Pin(channel.min(7)), Reference::Band));
        self.is_urgent = true;
    }

    /// The voltage at the pin that was asked for, as a part of [`FULL`].
    pub fn give(&mut self, part: f64, now: u64, space: &mut Space) {
        let Some((channel, range, is_row)) = self.volts.asks else { return };
        self.volts.found = number(part * FULL * 1000.0, range);
        if is_row {
            self.volts.asks = None;
            self.row_goes_on(channel, now, space);
        }
    }

    pub(super) fn volts_move(&mut self, now: u64) {
        if let Some((_, _, false)) = self.volts.asks {
            self.volts.asks = None;
            self.set(base::VOLTS + 0x2C, self.volts.found);
            self.set(INTS + 4, self.get(INTS + 4) | DONE);
            self.tell_volts();
        }
        if !self.has(base::VOLTS + 0x04, 24) {
            return;
        }
        // The next of the row: 6 bits in the table, four to a register, from the top down.
        let k = self.volts.step;
        let row = self.get(base::VOLTS + 0x18 + k / 4 * 4) >> (18 - k % 4 * 6) & 63;
        self.volts.step = if k >= self.bits(base::VOLTS, 15, 3) { 0 } else { k + 1 };
        self.ask((row >> 2 & 7) as u8, (row & 3) as u8, true);
        self.volts.next += self.row_step();
        if self.volts.next < now as f64 {
            self.volts.next = now as f64 + self.row_step();
        }
        self.set_due(due::VOLTS, self.volts.next as u64);
    }

    fn row_goes_on(&mut self, channel: u8, now: u64, space: &mut Space) {
        let mut found = self.volts.found;
        let name = 8 | u32::from(channel);
        for (k, (which, by)) in [(22, 29), (18, 26)].into_iter().enumerate() {
            let power = self.bits(base::VOLTS + 0x08, by, 3);
            if self.bits(base::VOLTS + 0x28, which, 4) == name && power > 0 {
                let new = f64::from(found);
                let old = self.volts.smooth[k].unwrap_or(new);
                let smooth = old + (new - old) / f64::from(1 << power.min(6));
                self.volts.smooth[k] = Some(smooth);
                found = smooth as u32;
            }
        }
        for (k, is_on, low, high) in [(0, 31, 27, 29), (1, 30, 26, 28)] {
            let limits = self.get(base::VOLTS + 0x34 + k * 4);
            if self.has(base::VOLTS + 0x3C, is_on) && limits & 15 == u32::from(channel) {
                let bits = u32::from(found > limits >> 5 & 0x1FFF) << high
                    | u32::from(found < limits >> 18 & 0x1FFF) << low;
                self.set(INTS + 4, self.get(INTS + 4) | bits);
            }
        }
        self.tell_volts();
        if self.has(base::VOLTS + 0x50, 31) {
            self.volts.count += 1;
            let is_end = self.volts.count >= self.bits(base::VOLTS + 0x50, 0, 16);
            if is_end {
                self.volts.count = 0;
            }
            let word = found | u32::from(channel) << 13;
            self.deliver(carrier::VOLTS, &word.to_le_bytes(), is_end, space);
        }
        let _ = now;
    }

    fn tell_volts(&mut self) {
        let told = self.get(INTS) & self.get(INTS + 4);
        self.raise(source::VOLTS, told != 0);
    }

    pub(super) fn read_volts(&self, k: u32) -> u32 {
        match k {
            0x48 => self.get(INTS) & self.get(INTS + 4),
            0x58 => {
                // 0.4386 °C for each step, and the range moves it.
                let ranges = [(5, -2.0), (7, -1.0), (15, 0.0), (11, 1.0), (10, 2.0)];
                let chosen = self.analog.iter().find(|a| a.0 == 0x69 && a.1 == 0x6);
                let chosen = chosen.map_or(15, |a| a.2 & 15);
                let by = ranges.iter().find(|r| r.0 == chosen).map_or(0.0, |r| r.1);
                let out = (self.warmth + 20.52 + 27.88 * by) / 0.4386;
                self.get(base::VOLTS + k) & !0xFF | out.round().clamp(0.0, 255.0) as u32
            }
            _ => self.get(base::VOLTS + k),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::number;

    /// What Espressif's own correction makes of a number.
    fn corrected(raw: u32, range: usize) -> f64 {
        let (mark, digits) = super::MARKS[range];
        let line = f64::from(raw) * mark / digits;
        let e = super::ERRORS[range];
        line - (e[0] + line * (e[1] + line * e[2]))
    }

    #[test]
    fn a_program_that_corrects_finds_the_voltage() {
        for range in 0..4u8 {
            for part in 1..10 {
                let millivolts = f64::from(part) * [90.0, 120.0, 180.0, 310.0][usize::from(range)];
                let found = corrected(number(millivolts, range), range.into());
                assert!((found - millivolts).abs() < 1.0, "{millivolts} mV became {found}");
            }
        }
    }
}
