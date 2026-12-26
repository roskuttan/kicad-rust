//! The radio of an ESP32-C6, as far as its programs look at it.
//!
//! Espressif doesn't tell what its registers do. When the radio starts, the program tunes the parts that
//! aren't digital, and asks again and again whether a measurement is done. Here it is done after a few
//! questions, whichever bit says so, and what it measures is nothing.

use super::{HZ, Parts};

/// A clock that counts microseconds, for the programs of the radio.
const TIME: u32 = 0x600A_D000;
/// So often somebody asks the same before the answer changes.
const PATIENCE: u32 = 6;

/// A place that is asked again and again while nothing is written.
#[derive(Clone, Copy, Debug, Default)]
pub struct Asked {
    at: u32,
    count: u32,
}

impl Asked {
    /// The answer for a place, turned around if somebody waits for it to change.
    pub fn answer(&mut self, at: u32, value: u32) -> u32 {
        self.count = if self.at == at { self.count + 1 } else { 0 };
        self.at = at;
        if self.count > PATIENCE {
            self.count = 0;
            return !value;
        }
        value
    }

    pub fn forget(&mut self) {
        self.count = 0;
    }
}

impl Parts {
    pub(super) fn read_radio(&mut self, at: u32, now: u64) -> u32 {
        match at {
            // A measurement is done at once. Newer programs look at how strong it is in between.
            0x600A_04A0 => self.get(at) | 1 << 16,
            TIME => (now / (HZ / 1_000_000)) as u32,
            0x600A_0000..=0x600A_3FFF | 0x600A_7000..=0x600A_8FFF => {
                let value = self.get(at);
                self.asked.answer(at, value)
            }
            // The part that sends and hears frames is awake as soon as it shall be.
            0x600A_4DDC => {
                let value = self.get(at);
                value & !1 | value >> 1 & 1
            }
            _ => self.get(at),
        }
    }

    pub(super) fn write_radio(&mut self, at: u32, value: u32) {
        self.asked.forget();
        self.set(at, value);
    }
}
