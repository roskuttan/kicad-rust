//! SPI, as a chip that is selected sees it, edge by edge.

use crate::{Change, Drive};

/// How long after the clock such a chip changes its data, in seconds.
const LATE: f64 = 8e-9;

/// What a chip does with the bytes that it gets.
pub trait Swaps {
    /// It was selected.
    fn begins(&mut self, _now: f64) {}

    /// Takes a byte, and gives the one that goes out with the next one. None if it leaves the line
    /// alone.
    fn swaps(&mut self, now: f64, byte: u8) -> Option<u8>;

    /// It isn't selected any longer. `bits`: those of a byte that was cut off.
    fn ends(&mut self, _now: f64, _bits: u8) {}
}

/// Where it is in a byte. It takes a bit when the clock rises and changes its own when the clock
/// falls, as most chips do. That fits the modes 0 and 3.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bus {
    clock: bool,
    data: bool,
    is_selected: bool,
    bits: u8,
    byte: u8,
    gives: Option<u8>,
}

impl Bus {
    pub fn is_selected(&self) -> bool {
        self.is_selected
    }

    pub fn data(&mut self, is_high: bool) {
        self.data = is_high;
    }

    /// Forgets the part of a byte that it had.
    pub fn restart(&mut self) {
        (self.bits, self.byte) = (0, 0);
    }

    /// `pin` is that of the data that it gives, if it has one.
    pub fn select(
        &mut self,
        now: f64,
        is_on: bool,
        pin: Option<usize>,
        chip: &mut impl Swaps,
        out: &mut Vec<Change>,
    ) {
        if self.is_selected == is_on {
            return;
        }
        self.is_selected = is_on;
        match is_on {
            true => chip.begins(now),
            false => chip.ends(now, self.bits),
        }
        if self.gives.take().is_some()
            && let Some(pin) = pin
        {
            out.push(Change { pin, to: Drive::Off, after: LATE });
        }
        (self.bits, self.byte) = (0, 0);
    }

    pub fn clock(
        &mut self,
        now: f64,
        is_high: bool,
        pin: Option<usize>,
        chip: &mut impl Swaps,
        out: &mut Vec<Change>,
    ) {
        if self.clock == is_high {
            return;
        }
        self.clock = is_high;
        if !self.is_selected {
            return;
        }
        if is_high {
            self.byte = self.byte << 1 | u8::from(self.data);
            self.bits += 1;
            if self.bits == 8 {
                let had = self.gives.is_some();
                self.gives = chip.swaps(now, self.byte);
                (self.bits, self.byte) = (0, 0);
                if had
                    && self.gives.is_none()
                    && let Some(pin) = pin
                {
                    out.push(Change { pin, to: Drive::Off, after: LATE });
                }
            }
        } else if let (Some(gives), Some(pin)) = (&mut self.gives, pin) {
            out.push(Change { pin, to: Drive::of(*gives & 0x80 != 0), after: LATE });
            *gives <<= 1;
        }
    }
}
