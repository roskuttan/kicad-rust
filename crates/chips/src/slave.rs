//! What all chips on an I²C bus have in common.

use crate::{Act, Change, Drive, Feel, Screen, Talks, Wire};
use std::fmt::Debug;

/// The places of the two lines among the pins of each such chip.
pub const SDA: usize = 0;
pub const SCL: usize = 1;

/// A chip on such a bus. Its pins begin with SDA and SCL.
pub trait Slave: Talks + Debug + Clone + Send + Sync + 'static {
    fn power(&mut self, now: f64, is_on: bool);

    /// One of its other pins has changed, or something in it that its pins show.
    fn edge(&mut self, _now: f64, _pin: usize, _is_high: bool, _out: &mut Vec<Change>) {}

    /// It heard a clock. What its pins show may have changed by what was said.
    fn shows(&mut self, _now: f64, _out: &mut Vec<Change>) {}

    /// The clock has moved. For those that have an address pin on one of the lines.
    fn heard_clock(&mut self, _now: f64) {}

    /// An address that all of its kind answer to on purpose.
    fn shared(&self) -> Option<u8> {
        None
    }

    /// Which of its pins lead anywhere.
    fn wires(&mut self, _used: &[bool]) {}

    fn due(&self) -> f64 {
        f64::INFINITY
    }

    fn wake(&mut self, _now: f64, _out: &mut Vec<Change>) {}

    fn feels(&self) -> Vec<Feel> {
        Vec::new()
    }

    fn feel(&mut self, _which: usize, _value: f64) {}

    fn screen(&self, _now: f64) -> Option<Screen> {
        None
    }

    fn misses(&self) -> Option<&'static str> {
        None
    }

    fn warns(&self) -> Option<&'static str> {
        None
    }

    fn seat(&mut self, _place: u32) {}

    fn asks(&self) -> bool {
        false
    }

    fn hears(&mut self, _now: f64, _volts: &[f64]) {}

    fn amps(&self, _now: f64) -> f64 {
        0.0
    }
}

/// Such a chip with its place in the talk.
#[derive(Clone, Debug)]
pub struct On<T> {
    wire: Wire,
    pub chip: T,
}

pub fn on<T: Slave>(chip: T) -> Box<dyn Act> {
    Box::new(On { wire: Wire::default(), chip })
}

impl<T: Slave> Act for On<T> {
    fn copy(&self) -> Box<dyn Act> {
        Box::new(self.clone())
    }

    fn power(&mut self, now: f64, is_on: bool, out: &mut Vec<Change>) {
        out.push(Change { pin: SDA, to: Drive::Off, after: 0.0 });
        self.wire.reset();
        self.chip.power(now, is_on);
        self.chip.shows(now, out);
    }

    fn edge(&mut self, now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>) {
        match pin {
            SDA => self.wire.data(now, is_high, SDA, &mut self.chip, out),
            SCL => {
                self.chip.heard_clock(now);
                self.wire.clock(now, is_high, SDA, &mut self.chip, out);
            }
            _ => self.chip.edge(now, pin, is_high, out),
        }
        self.chip.shows(now, out);
    }

    fn due(&self) -> f64 {
        self.chip.due()
    }

    fn wake(&mut self, now: f64, out: &mut Vec<Change>) {
        self.chip.wake(now, out);
    }

    fn wires(&mut self, used: &[bool]) {
        self.chip.wires(used);
    }

    fn feels(&self) -> Vec<Feel> {
        self.chip.feels()
    }

    fn feel(&mut self, which: usize, value: f64) {
        self.chip.feel(which, value);
    }

    fn screen(&self, now: f64) -> Option<Screen> {
        self.chip.screen(now)
    }

    fn addresses(&self) -> Vec<u8> {
        let mut all = all_addresses(&self.chip);
        all.retain(|a| Some(*a) != self.chip.shared());
        all
    }

    fn misses(&self) -> Option<&'static str> {
        self.chip.misses()
    }

    fn warns(&self) -> Option<&'static str> {
        self.chip.warns()
    }

    fn seat(&mut self, place: u32) {
        self.chip.seat(place);
    }

    fn asks(&self) -> bool {
        self.chip.asks()
    }

    fn hears(&mut self, now: f64, volts: &[f64]) {
        self.chip.hears(now, volts);
    }

    fn amps(&self, now: f64) -> f64 {
        self.chip.amps(now)
    }
}

/// All that a chip answers to while it isn't busy. The highest and lowest ones have other meanings.
pub fn all_addresses(chip: &impl Talks) -> Vec<u8> {
    (0x08..0x78).filter(|a| chip.answers(f64::MAX, *a)).collect()
}

/// Something in a chip that is reached by its number, a byte at a time.
pub trait Registers {
    fn read(&mut self, now: f64, at: u8) -> u8;
    fn write(&mut self, now: f64, at: u8, value: u8);

    /// The one after it, for talks of several bytes.
    fn after(&self, at: u8) -> u8 {
        at.wrapping_add(1)
    }
}

/// The first byte says which register, the others go into it and into those behind it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pointer {
    at: u8,
    is_told: bool,
}

impl Pointer {
    pub fn begins(&mut self, reads: bool) {
        self.is_told = reads;
    }

    pub fn takes(&mut self, now: f64, byte: u8, own: &mut impl Registers) {
        if std::mem::replace(&mut self.is_told, true) {
            own.write(now, self.at, byte);
            self.at = own.after(self.at);
        } else {
            self.at = byte;
        }
    }

    pub fn gives(&mut self, now: f64, own: &mut impl Registers) -> u8 {
        let byte = own.read(now, self.at);
        self.at = own.after(self.at);
        byte
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Half a period of a clock of 100 kHz.
    const HALF: f64 = 5e-6;

    /// A chip on a bus with somebody who speaks to it.
    pub struct Line {
        pub chip: Box<dyn Act>,
        pub now: f64,
        /// What is at its pins, for those that measure.
        pub volts: Vec<f64>,
        drives: Vec<Drive>,
        coming: Vec<(f64, usize, Drive)>,
        own_data: bool,
        seen_data: bool,
    }

    impl Line {
        /// The chip of that name, with power for a second.
        pub fn new(name: &str) -> Line {
            let model = crate::find(name).unwrap();
            let mut line = Line {
                chip: (model.make)(name),
                now: 0.0,
                volts: vec![0.0; model.pins.len() + 1],
                drives: vec![Drive::Off; model.pins.len()],
                coming: Vec::new(),
                own_data: true,
                seen_data: true,
            };
            line.edge(SDA, true);
            if model.pins.len() > SCL {
                line.edge(SCL, true);
            }
            line.power(true);
            line.rests(1.0);
            line
        }

        fn note(&mut self, out: Vec<Change>) {
            self.coming.extend(out.iter().map(|c| (self.now + c.after, c.pin, c.to)));
        }

        pub fn power(&mut self, is_on: bool) {
            let mut out = Vec::new();
            self.chip.power(self.now, is_on, &mut out);
            self.note(out);
        }

        pub fn edge(&mut self, pin: usize, is_high: bool) {
            let mut out = Vec::new();
            self.chip.edge(self.now, pin, is_high, &mut out);
            self.note(out);
        }

        pub fn drive(&self, pin: usize) -> Drive {
            self.drives[pin]
        }

        /// Lets time pass, and what the chip does by itself.
        pub fn rests(&mut self, seconds: f64) {
            self.count(usize::MAX, seconds);
        }

        /// How often a pin changes in that time.
        pub fn count(&mut self, pin: usize, seconds: f64) -> usize {
            let (until, mut changes) = (self.now + seconds, 0);
            loop {
                let due = self.chip.due().max(self.now);
                let next = self.coming.iter().map(|c| c.0).fold(due, f64::min);
                if next > until {
                    self.now = until;
                    return changes;
                }
                self.now = next;
                if let Some(k) = self.coming.iter().position(|c| c.0 <= next) {
                    let (_, which, to) = self.coming.remove(k);
                    changes += usize::from(which == pin && self.drives[which] != to);
                    self.drives[which] = to;
                    self.look();
                } else {
                    let mut out = Vec::new();
                    if self.chip.asks() {
                        self.chip.hears(next, &self.volts);
                    }
                    self.chip.wake(next, &mut out);
                    self.note(out);
                }
            }
        }

        /// Pulls the first line, or lets go of it.
        pub fn pull(&mut self, is_low: bool) {
            self.own_data = !is_low;
            self.look();
        }

        fn look(&mut self) {
            let is_high = self.own_data && self.drives[SDA] != Drive::Low;
            if self.seen_data != is_high {
                self.seen_data = is_high;
                self.edge(SDA, is_high);
            }
        }

        fn data(&mut self, is_high: bool) {
            self.own_data = is_high;
            self.look();
            self.rests(HALF);
        }

        fn clock(&mut self, is_high: bool) {
            self.edge(SCL, is_high);
            self.rests(HALF);
        }

        fn start(&mut self) {
            self.data(true);
            self.clock(true);
            self.data(false);
            self.clock(false);
        }

        fn stop(&mut self) {
            self.data(false);
            self.clock(true);
            self.data(true);
        }

        fn bit(&mut self, is_high: bool) -> bool {
            self.data(is_high);
            self.clock(true);
            let seen = self.seen_data;
            self.clock(false);
            seen
        }

        /// Whether the chip took the byte.
        fn byte(&mut self, byte: u8) -> bool {
            (0..8).rev().for_each(|k| _ = self.bit(byte >> k & 1 != 0));
            !self.bit(true)
        }

        /// How many of the bytes the chip took, that of its address too.
        pub fn write(&mut self, address: u8, bytes: &[u8]) -> usize {
            self.start();
            let all = std::iter::once(address << 1).chain(bytes.iter().copied());
            let taken = all.take_while(|b| self.byte(*b)).count();
            self.stop();
            taken
        }

        /// Writes and then reads without an end between.
        pub fn read(&mut self, address: u8, bytes: &[u8], count: usize) -> Vec<u8> {
            if !bytes.is_empty() {
                self.start();
                assert!(self.byte(address << 1));
                bytes.iter().for_each(|b| assert!(self.byte(*b)));
            }
            self.start();
            assert!(self.byte(address << 1 | 1), "no answer to {address:#x}");
            let mut out = Vec::new();
            for k in 0..count {
                out.push((0..8).fold(0, |byte, _| byte << 1 | u8::from(self.bit(true))));
                self.bit(k + 1 == count);
            }
            self.stop();
            out
        }
    }
}
