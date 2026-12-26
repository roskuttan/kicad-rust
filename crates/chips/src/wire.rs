//! I²C, as a chip that is spoken to sees it, edge by edge.

use crate::{Change, Drive};

/// How long after the clock falls such a chip changes its data, in seconds. Data sheets allow up to
/// 0.9 µs, and most take a bit more than the 0.3 µs in which the clock itself may fall.
const HOLD: f64 = 3e-7;

/// What a chip does with the bytes that it hears.
pub trait Talks {
    /// Whether it answers to this address, without the bit for the direction.
    fn answers(&self, now: f64, address: u8) -> bool;

    /// It was spoken to. `reads`: whether it is to give something.
    fn begins(&mut self, now: f64, address: u8, reads: bool);

    /// Takes a byte. False if it doesn't want it.
    fn takes(&mut self, now: f64, byte: u8) -> bool;

    /// The next byte that it gives.
    fn gives(&mut self, now: f64) -> u8;

    /// The talk is over, or starts again.
    fn ends(&mut self, _now: f64) {}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Phase {
    /// Until a start that is for it.
    #[default]
    Rests,
    /// Hears so many bits of a byte, the address first.
    Address,
    Hears,
    /// Says that it got the byte, and what comes then.
    Answers {
        is_address: bool,
        reads: bool,
    },
    Gives,
    /// Waits for whether more is wanted.
    Asks,
}

/// Where it is in a talk.
#[derive(Clone, Copy, Debug)]
pub struct Wire {
    clock: bool,
    data: bool,
    phase: Phase,
    bits: u8,
    byte: u8,
    is_low: bool,
    /// The other side took the last byte.
    was_taken: bool,
}

impl Default for Wire {
    fn default() -> Wire {
        Wire {
            clock: true,
            data: true,
            phase: Phase::Rests,
            bits: 0,
            byte: 0,
            is_low: false,
            was_taken: false,
        }
    }
}

impl Wire {
    fn pull(&mut self, is_low: bool, pin: usize, out: &mut Vec<Change>) {
        if self.is_low != is_low {
            self.is_low = is_low;
            let to = if is_low { Drive::Low } else { Drive::Off };
            out.push(Change { pin, to, after: HOLD });
        }
    }

    /// Power came. It knows nothing of what was before.
    pub fn reset(&mut self) {
        *self = Wire { clock: self.clock, data: self.data, ..Wire::default() };
    }

    /// The clock has changed. `pin` is that of the data.
    pub fn clock(
        &mut self,
        now: f64,
        is_high: bool,
        pin: usize,
        chip: &mut impl Talks,
        out: &mut Vec<Change>,
    ) {
        if self.clock == is_high {
            return;
        }
        self.clock = is_high;
        if is_high {
            match self.phase {
                Phase::Address | Phase::Hears => {
                    self.byte = self.byte << 1 | u8::from(self.data);
                    self.bits += 1;
                }
                Phase::Asks => self.was_taken = !self.data,
                _ => {}
            }
            return;
        }
        match self.phase {
            Phase::Address if self.bits == 8 => {
                let (address, reads) = (self.byte >> 1, self.byte & 1 != 0);
                if chip.answers(now, address) {
                    chip.begins(now, address, reads);
                    self.phase = Phase::Answers { is_address: true, reads };
                    self.pull(true, pin, out);
                } else {
                    self.phase = Phase::Rests;
                }
            }
            Phase::Hears if self.bits == 8 => {
                if chip.takes(now, self.byte) {
                    self.phase = Phase::Answers { is_address: false, reads: false };
                    self.pull(true, pin, out);
                } else {
                    self.phase = Phase::Rests;
                }
            }
            Phase::Answers { reads: true, .. } => self.give(now, pin, chip, out),
            Phase::Answers { .. } => {
                self.pull(false, pin, out);
                (self.phase, self.bits, self.byte) = (Phase::Hears, 0, 0);
            }
            Phase::Gives if self.bits == 8 => {
                self.pull(false, pin, out);
                self.phase = Phase::Asks;
            }
            Phase::Gives => self.show(pin, out),
            Phase::Asks if self.was_taken => self.give(now, pin, chip, out),
            Phase::Asks => self.phase = Phase::Rests,
            _ => {}
        }
    }

    fn give(&mut self, now: f64, pin: usize, chip: &mut impl Talks, out: &mut Vec<Change>) {
        (self.phase, self.bits, self.byte) = (Phase::Gives, 0, chip.gives(now));
        self.show(pin, out);
    }

    /// Puts the next bit on the line.
    fn show(&mut self, pin: usize, out: &mut Vec<Change>) {
        let is_low = self.byte & 0x80 == 0;
        self.byte <<= 1;
        self.bits += 1;
        self.pull(is_low, pin, out);
    }

    /// The data has changed. While the clock is high that is a start or the end.
    pub fn data(
        &mut self,
        now: f64,
        is_high: bool,
        pin: usize,
        chip: &mut impl Talks,
        out: &mut Vec<Change>,
    ) {
        if self.data == is_high {
            return;
        }
        self.data = is_high;
        if !self.clock {
            return;
        }
        if self.phase != Phase::Rests {
            chip.ends(now);
        }
        self.pull(false, pin, out);
        self.phase = if is_high { Phase::Rests } else { Phase::Address };
        (self.bits, self.byte) = (0, 0);
    }
}
