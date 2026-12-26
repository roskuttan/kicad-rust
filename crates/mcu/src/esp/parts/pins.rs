//! The pins, and what leads which signal to which of them.

use super::{Parts, base, pulses, source};
use crate::{Pin, Stop};

/// GPIO0 to GPIO30.
pub const COUNT: usize = 31;
/// The signal of a pin that the program drives itself.
const OWN: u32 = 128;
/// Places in the table of the inputs that aren't pins.
const HIGH: u32 = 0x38;
const LOW: u32 = 0x3C;

/// Where the registers are.
const OUT: u32 = 0x04;
const DRIVES: u32 = 0x20;
const TOLD: u32 = 0x44;
const EACH: u32 = 0x74;
const FROM: u32 = 0x154;
const TO: u32 = 0x554;

/// Signals of the ports of the bus that have pins of their own: the pin, and the signal.
const FAST: [(usize, u8); 12] = [
    (2, 64),
    (4, 66),
    (5, 67),
    (6, 63),
    (7, 65),
    (16, 68),
    (17, 101),
    (18, 102),
    (19, 103),
    (20, 104),
    (21, 105),
    (22, 106),
];
/// Pins whose own weak resistor to the supply is on from the start: 9, 13, and the serial port.
const HELD: [u32; 3] = [9, 16, 17];

#[derive(Clone, Copy, Debug)]
pub struct Pins {
    /// Those where something of the board is simulated.
    pub watched: u32,
    around: u32,
    levels: u32,
    does: [Pin; COUNT],
    /// The levels of the signals, and whether each one drives.
    signals: u128,
    drives: u128,
    /// The signal that each pin takes, if it takes one.
    takes: [u8; COUNT],
    /// Edges that came while the program listened.
    told: u32,
    /// The signals that each pin leads into the chip.
    into: [u128; COUNT],
    /// Those that lead somewhere because the program wants it.
    heard: u32,
}

const NOTHING: u8 = 0xFF;

impl Default for Pins {
    fn default() -> Pins {
        Pins {
            watched: 0,
            around: 0,
            levels: 0,
            does: [Pin::Free; COUNT],
            signals: 0,
            drives: !0,
            takes: [NOTHING; COUNT],
            told: 0,
            into: [0; COUNT],
            heard: 0,
        }
    }
}

impl Pins {
    pub fn does(&self, pin: usize) -> Pin {
        self.does.get(pin).copied().unwrap_or_default()
    }
}

impl Parts {
    /// Keeps what is around the chip when it begins again.
    pub(super) fn start_pins(&mut self, now: u64) {
        let old = self.pins;
        self.pins =
            Pins { watched: old.watched, around: old.around, does: old.does, ..Pins::default() };
        for pin in HELD {
            let at = base::MUX + 4 + pin * 4;
            self.set(at, self.get(at) | 1 << 8 | 1 << 9);
        }
        (0..128).for_each(|signal| self.see_input(signal));
        self.see_pins(now);
        (0..COUNT).for_each(|p| self.see_level(p, now));
    }

    fn work_out(&mut self, p: usize) -> Pin {
        let k = p as u32;
        let mux = self.get(base::MUX + 4 + k * 4);
        let bit = |parts: &Parts, at: u32| parts.get(at) >> k & 1 != 0;
        // The small part that stays on in sleep can take over the first eight.
        if k < 8 && bit(self, base::ALWAYS + 0x28) {
            let pull = self.get(base::LOW_PINS + 0x48 + k * 4);
            let is_open = self.has(base::LOW_PINS + 0x28 + k * 4, 2);
            let level = bit(self, base::LOW_PINS);
            self.pins.takes[p] = NOTHING;
            return shape(bit(self, base::LOW_PINS + 0x0C), level, is_open, pull);
        }
        let conf = self.get(base::PINS + TO + k * 4);
        let is_open = self.has(base::PINS + EACH + k * 4, 2);
        let (takes, is_on, level) = match mux >> 12 & 7 {
            f if f == 1 || f == 0 && matches!(p, 0..=3 | 8..=15) => {
                let signal = conf & 0xFF;
                let own = bit(self, base::PINS + DRIVES);
                let (takes, is_on, level) = if signal >= OWN {
                    (NOTHING, own, bit(self, base::PINS + OUT))
                } else {
                    let is_on = if conf >> 9 & 1 != 0 { own } else { self.drives(signal as u8) };
                    (signal as u8, is_on, self.signal(signal as u8))
                };
                (takes, is_on != (conf >> 10 & 1 != 0), level != (conf >> 8 & 1 != 0))
            }
            0 if p == 16 => (6, true, self.signal(6)),
            2 => match FAST.iter().find(|f| f.0 == p) {
                Some((_, s)) => (*s, self.drives(*s), self.signal(*s)),
                None => (NOTHING, false, false),
            },
            _ => (NOTHING, false, false),
        };
        self.pins.takes[p] = takes;
        shape(is_on, level, is_open, mux)
    }

    fn signal(&self, signal: u8) -> bool {
        self.pins.signals >> signal & 1 != 0
    }

    fn drives(&self, signal: u8) -> bool {
        self.pins.drives >> signal & 1 != 0
    }

    fn see_pin(&mut self, p: usize, now: u64) {
        if self.get(base::ALWAYS + 0x2C) >> p & 1 != 0 {
            // It is held as it is.
            return;
        }
        let new = self.work_out(p);
        if new == self.pins.does[p] {
            return;
        }
        self.pins.does[p] = new;
        if self.pins.watched >> p & 1 != 0 {
            self.stop = Some(Stop::Pins);
            self.changed = now;
            self.is_urgent = true;
        }
        self.see_level(p, now);
    }

    pub(super) fn see_pins(&mut self, now: u64) {
        for p in 0..COUNT {
            self.see_pin(p, now);
        }
    }

    fn level(&self, p: usize) -> bool {
        match self.pins.does[p] {
            Pin::High => true,
            Pin::Low => false,
            _ if self.pins.watched >> p & 1 != 0 => self.pins.around >> p & 1 != 0,
            does => does == Pin::Up,
        }
    }

    pub(super) fn levels(&self) -> u32 {
        self.pins.levels
    }

    /// Finds out if the level of a pin is another now, and tells whoever listens.
    fn see_level(&mut self, p: usize, now: u64) {
        let level = self.level(p);
        if (self.pins.levels >> p & 1 != 0) == level {
            return;
        }
        self.pins.levels ^= 1 << p;
        let kind = self.bits(base::PINS + EACH + p as u32 * 4, 7, 3);
        if matches!((kind, level), (1, true) | (2, false) | (3, _)) {
            self.pins.told |= 1 << p;
        }
        self.tell_pins();
        self.signal_comes(p, now);
    }

    /// Leads a change of a pin to the parts that take it in.
    fn signal_comes(&mut self, p: usize, now: u64) {
        let mut left = self.pins.into[p];
        while left != 0 {
            let signal = left.trailing_zeros() as u8;
            left &= left - 1;
            let level = self.input(signal);
            self.hears(signal, level, now);
        }
    }

    fn hears(&mut self, signal: u8, level: bool, now: u64) {
        match signal {
            6 => self.serial_hears(0, level, now),
            9 => self.serial_hears(1, level, now),
            71 | 72 => self.pulses_hear(usize::from(signal - pulses::FIRST), level, now),
            87..=95 => self.bridge_hears(signal, level, now),
            101..=116 => self.counts_hear(signal, level),
            _ => {}
        }
    }

    /// Remembers where a signal comes from.
    fn see_input(&mut self, signal: u8) {
        for p in 0..COUNT {
            let leads = self.leads(p, signal);
            let into = &mut self.pins.into[p];
            *into = *into & !(1 << signal) | u128::from(leads) << signal;
        }
        self.pins.heard = (0..128)
            .map(|s| self.get(base::PINS + FROM + s * 4))
            .filter(|conf| conf >> 7 & 1 != 0 && (conf & 63) < COUNT as u32)
            .fold(0, |all, conf| all | 1 << (conf & 63));
    }

    pub(super) fn set_drives(&mut self, signal: u8, is_on: bool, now: u64) {
        if self.drives(signal) != is_on {
            self.pins.drives ^= 1 << signal;
            self.see_signal(signal, now);
        }
    }

    /// The pin that a part takes a signal from, if it is one.
    fn leads(&self, p: usize, signal: u8) -> bool {
        let conf = self.get(base::PINS + FROM + u32::from(signal) * 4);
        if conf >> 7 & 1 != 0 {
            conf & 63 == p as u32
        } else {
            match signal {
                6 => p == 17,
                _ => FAST.iter().any(|f| *f == (p, signal)),
            }
        }
    }

    pub(super) fn input(&self, signal: u8) -> bool {
        let conf = self.get(base::PINS + FROM + u32::from(signal) * 4);
        let turns = conf >> 6 & 1 != 0;
        let level = if conf >> 7 & 1 != 0 {
            match conf & 63 {
                HIGH => true,
                LOW => false,
                p => self.pins.levels >> (p & 31) & 1 != 0,
            }
        } else {
            match signal {
                6 => self.pins.levels >> 17 & 1 != 0,
                _ => match FAST.iter().find(|f| f.1 == signal) {
                    Some((p, _)) => self.pins.levels >> p & 1 != 0,
                    None => true,
                },
            }
        };
        level != (turns && conf >> 7 & 1 != 0)
    }

    pub fn own_inputs(&self) -> u32 {
        (0..8).map(|k| u32::from(self.input(28 + k)) << k).sum()
    }

    pub fn drive_own(&mut self, own: [u32; 2], now: u64) {
        for k in 0..8u8 {
            self.put_signal(28 + k, own[1] >> k & 1 != 0, now);
        }
    }

    /// Whether anything of the board or of the chip sees a signal.
    pub(super) fn is_listened(&self, signal: u8) -> bool {
        let seen = self.pins.watched | self.pins.heard;
        (0..COUNT).any(|p| self.pins.takes[p] == signal && seen >> p & 1 != 0)
    }

    /// A part has another level at one of its outputs.
    pub(super) fn put_signal(&mut self, signal: u8, level: bool, now: u64) {
        if self.signal(signal) != level {
            self.pins.signals ^= 1 << signal;
            self.see_signal(signal, now);
        }
    }

    fn see_signal(&mut self, signal: u8, now: u64) {
        for p in 0..COUNT {
            if self.pins.takes[p] == signal {
                self.see_pin(p, now);
            }
        }
    }

    pub fn set_level(&mut self, p: usize, level: bool, now: u64) {
        if p < COUNT {
            let bit = 1 << p;
            self.pins.around = if level { self.pins.around | bit } else { self.pins.around & !bit };
            self.see_level(p, now);
        }
    }

    /// Whether a pin has the level that shall wake the chip.
    pub(super) fn pins_wake(&self) -> bool {
        (0..COUNT).any(|p| {
            let conf = self.get(base::PINS + EACH + p as u32 * 4);
            let level = self.pins.levels >> p & 1 != 0;
            conf >> 10 & 1 != 0 && matches!((conf >> 7 & 7, level), (4, false) | (5, true))
        })
    }

    /// The pins that the program listens to by their level rather than an edge.
    fn told_now(&self) -> u32 {
        let mut told = self.pins.told;
        for p in 0..COUNT {
            let kind = self.bits(base::PINS + EACH + p as u32 * 4, 7, 3);
            let level = self.pins.levels >> p & 1 != 0;
            if matches!((kind, level), (4, false) | (5, true)) {
                told |= 1 << p;
            }
        }
        told
    }

    fn tell_pins(&mut self) {
        let told = self.told_now();
        let (mut normal, mut urgent) = (0, 0);
        for p in 0..COUNT {
            let to = self.bits(base::PINS + EACH + p as u32 * 4, 13, 5);
            normal |= (to & 1) << p;
            urgent |= (to >> 1 & 1) << p;
        }
        self.raise(source::PINS, told & normal != 0);
        self.raise(source::PINS_URGENT, told & urgent != 0);
    }

    pub(super) fn read_pins(&mut self, k: u32) -> u32 {
        match k {
            0x3C => self.pins.levels,
            0x40 => 0,
            0x38 if !self.is_strapped => {
                self.start_strap();
                self.get(base::PINS + k)
            }
            TOLD => self.told_now(),
            0x5C | 0x60 => {
                let bit = if k == 0x5C { 13 } else { 14 };
                let listens = |p: &u32| self.has(base::PINS + EACH + p * 4, bit);
                let mask: u32 = (0..COUNT as u32).filter(listens).map(|p| 1 << p).sum();
                self.told_now() & mask
            }
            _ => self.get(base::PINS + k),
        }
    }

    pub(super) fn write_pins(&mut self, k: u32, value: u32, now: u64) {
        let at = base::PINS + k;
        match k {
            // Three registers for each: the value, bits to set, bits to clear.
            0x04 | 0x20 => self.set(at, value),
            0x08 | 0x24 => self.set(at - 4, self.get(at - 4) | value),
            0x0C | 0x28 => self.set(at - 8, self.get(at - 8) & !value),
            0x44 => self.pins.told = value,
            0x48 => self.pins.told |= value,
            0x4C => self.pins.told &= !value,
            0x38..=0x40 => {}
            _ => self.set(at, value),
        }
        match k {
            0x04..=0x28 => {
                let changed = if k == 0x04 || k == 0x20 { !0 } else { value };
                for p in (0..COUNT).filter(|p| changed >> p & 1 != 0) {
                    self.see_pin(p, now);
                }
            }
            0x44..=0x4C => self.tell_pins(),
            0x74..=0xEC => {
                self.see_pin(((k - EACH) / 4) as usize, now);
                self.tell_pins();
            }
            FROM..=0x350 => {
                let signal = ((k - FROM) / 4) as u8;
                let old = self.input(signal);
                self.see_input(signal);
                let _ = old;
            }
            TO..=0x5CC => self.see_pin(((k - TO) / 4) as usize, now),
            _ => {}
        }
    }

    pub(super) fn write_low_pins(&mut self, k: u32, value: u32, now: u64) {
        let at = base::LOW_PINS + k;
        match k {
            0x04 | 0x10 | 0x1C => self.set(at - 4, self.get(at - 4) | value),
            0x08 | 0x14 | 0x20 => self.set(at - 8, self.get(at - 8) & !value),
            _ => self.set(at, value),
        }
        self.see_pins(now);
    }
}

fn shape(is_on: bool, level: bool, is_open: bool, pull: u32) -> Pin {
    match (is_on, level) {
        (true, false) => Pin::Low,
        (true, true) if !is_open => Pin::High,
        _ if pull >> 8 & 1 != 0 => Pin::Up,
        _ if pull >> 7 & 1 != 0 => Pin::Down,
        _ => Pin::Free,
    }
}
