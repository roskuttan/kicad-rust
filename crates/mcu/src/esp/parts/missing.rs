//! What a program has turned on that isn't simulated, so that nobody takes its silence for the real thing.

use super::Parts;

const NAMES: [&str; 13] = [
    "sound over I2S",
    "the CAN bus",
    "sleep that keeps the radio in step",
    "the small processor that runs on in sleep",
    "the wide port (PARLIO)",
    "events that go from part to part without the processor",
    "SPI as the one that is asked",
    "I2C as the one that is asked",
    "outputs with sigma-delta",
    "filters for glitches",
    "signatures with a hidden key",
    "I2C and the serial port of the small processor",
    "Bluetooth",
];

impl Parts {
    /// Looks at what is written, if nothing else happens there.
    pub(super) fn see_missing(&mut self, at: u32, value: u32) {
        let has = |bit: u32| value >> bit & 1 != 0;
        let what = match at {
            0x6000_C020 | 0x6000_C024 if has(2) => 0,
            0x6000_B000 | 0x6000_D000 if !has(0) => 1,
            0x600B_0128 if value & 1 << 3 != 0 => 2,
            0x600B_0180 if value & 0xFFFF != 0 => 3,
            0x6001_5000 if has(1) => 4,
            0x6001_5008 if has(19) => 4,
            0x6001_3004 | 0x6001_3010 if value != 0 => 5,
            0x6008_10E0 if has(26) => 6,
            0x6000_4010 if value & 0x7FFF != 0 => 7,
            0x6009_1F00..=0x6009_1F0C if value & 0xFF != 0 => 8,
            0x6009_1F30..=0x6009_1F4C if has(0) => 9,
            0x6008_C000..=0x6008_DFFF if value != 0 => 10,
            0x600B_1804 if has(5) => 11,
            0x600A_1000..=0x600A_27FF if value != 0 => 12,
            _ => return,
        };
        self.missing |= 1 << what;
    }

    pub fn misses(&self) -> Vec<&'static str> {
        let is_there = |k: &usize| self.missing >> k & 1 != 0;
        (0..NAMES.len()).filter(is_there).map(|k| NAMES[k]).collect()
    }
}
