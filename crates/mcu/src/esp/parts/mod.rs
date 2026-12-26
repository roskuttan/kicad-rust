//! What is around the processor in an ESP32-C6. Registers that nothing special happens at only keep what
//! is written, from the values on that they have after a reset.

pub mod air;
pub mod beat;
mod bridge;
mod bus;
mod carrier;
mod ciphers;
mod clocks;
mod counts;
mod flash;
mod guard;
mod light;
mod lines;
mod missing;
mod pins;
mod pulses;
mod radio;
mod serial;
pub mod sleep;
mod ticks;
mod usb;
mod volts;
mod wires;

use super::memory::Memory;
use super::space::Space;
use crate::{Pin, Stop};
use bridge::Bridge;
use bus::Bus;
use carrier::Carrier;
use ciphers::Ciphers;
use counts::Counts;
use flash::Flash;
use guard::Guard;
use light::Light;
use lines::Lines;
use pins::Pins;
use pulses::Pulses;
use serial::Serial;
use std::collections::VecDeque;
use std::sync::Arc;
use ticks::{General, Ticks};
use usb::Usb;
use volts::Volts;
use wires::Wires;

/// Ticks in a second. Each clock of the chip that comes from its quartz is a whole part of it.
pub const HZ: u64 = 480_000_000;
/// Ticks of a cycle of the quartz.
pub const QUARTZ: u64 = 12;
/// The clocks that it makes without a quartz.
pub const FAST: f64 = 17.5e6;
pub const SLOW: f64 = 136e3;

/// Where the registers begin and end.
const FROM: u32 = 0x6000_0000;
const TO: u32 = 0x600D_0000;

/// The first address of each part.
mod base {
    pub const UART: u32 = 0x6000_0000;
    pub const FLASH_TABLE: u32 = 0x6000_2000;
    pub const FLASH: u32 = 0x6000_3000;
    pub const WIRES: u32 = 0x6000_4000;
    pub const PULSES: u32 = 0x6000_6000;
    pub const LIGHT: u32 = 0x6000_7000;
    pub const TIMERS: u32 = 0x6000_8000;
    pub const TICKS: u32 = 0x6000_A000;
    pub const VOLTS: u32 = 0x6000_E000;
    pub const USB: u32 = 0x6000_F000;
    pub const COUNTS: u32 = 0x6001_2000;
    pub const BRIDGE: u32 = 0x6001_4000;
    pub const CARRIER: u32 = 0x6008_0000;
    pub const BUS: u32 = 0x6008_1000;
    pub const CIPHER: u32 = 0x6008_8000;
    pub const DIGEST: u32 = 0x6008_9000;
    pub const LONG: u32 = 0x6008_A000;
    pub const CURVE: u32 = 0x6008_B000;
    pub const MATRIX: u32 = 0x6001_0000;
    pub const MUX: u32 = 0x6009_0000;
    pub const PINS: u32 = 0x6009_1000;
    pub const CLOCKS: u32 = 0x6009_6000;
    pub const ANALOG: u32 = 0x600A_F800;
    pub const POWER: u32 = 0x600B_0000;
    pub const LOW_CLOCKS: u32 = 0x600B_0400;
    pub const FUSES: u32 = 0x600B_0800;
    pub const LOW_TIMER: u32 = 0x600B_0C00;
    pub const ALWAYS: u32 = 0x600B_1000;
    pub const LOW_GUARD: u32 = 0x600B_1C00;
    pub const LOW_PINS: u32 = 0x600B_2000;
    pub const LOW_ANALOG: u32 = 0x600B_2400;
    pub const LOW_PARTS: u32 = 0x600B_2800;
    pub const PRIORITY: u32 = 0x600C_5000;
    pub const CACHE: u32 = 0x600C_8000;
}

/// The numbers of the sources of interrupts.
mod source {
    pub const AIR: u8 = 0;
    pub const BEAT: u8 = 2;
    pub const POWER: u8 = 13;
    pub const LOW_TIMER: u8 = 15;
    pub const LOW_GUARD: u8 = 18;
    pub const PROCESSOR: u8 = 22;
    pub const PINS: u8 = 30;
    pub const PINS_URGENT: u8 = 31;
    pub const UART: u8 = 43;
    pub const LIGHT: u8 = 45;
    pub const USB: u8 = 48;
    pub const PULSES: u8 = 49;
    pub const WIRES: u8 = 50;
    pub const TIMERS: u8 = 51;
    pub const TICKS: u8 = 57;
    pub const VOLTS: u8 = 60;
    pub const BRIDGE: u8 = 61;
    pub const COUNTS: u8 = 62;
    pub const CARRIER_IN: u8 = 66;
    pub const CARRIER_OUT: u8 = 69;
    pub const BUS: u8 = 72;
    pub const CIPHER: u8 = 73;
    pub const DIGEST: u8 = 74;
    pub const LONG: u8 = 75;
    pub const CURVE: u8 = 76;
}

/// Things that happen by themselves at a moment.
mod due {
    pub const TICKS: usize = 0;
    pub const TIMERS: usize = 3;
    pub const GUARDS: usize = 5;
    pub const LOW_GUARD: usize = 7;
    pub const LOW_TIMER: usize = 8;
    pub const SERIAL: usize = 9;
    pub const USB: usize = 11;
    pub const LIGHT: usize = 12;
    pub const PULSES: usize = 13;
    pub const WIRES: usize = 14;
    pub const BUS: usize = 15;
    pub const VOLTS: usize = 16;
    pub const BRIDGE: usize = 17;
    pub const AIR: usize = 18;
    pub const BEAT: usize = 19;
    pub const COUNT: usize = 20;
}

/// Why it begins again, as the program can read it.
pub mod reset {
    pub const POWER: u32 = 0x01;
    pub const PROGRAM: u32 = 0x03;
    pub const GUARD0: u32 = 0x07;
    pub const GUARD1: u32 = 0x08;
    pub const LOW_GUARD: u32 = 0x09;
    pub const DEEP_SLEEP: u32 = 0x05;
    pub const PROCESSOR_GUARD0: u32 = 0x0B;
    pub const PROCESSOR: u32 = 0x0C;
    pub const PROCESSOR_LOW_GUARD: u32 = 0x0D;
    pub const LOW_GUARD_ALL: u32 = 0x10;
    pub const PROCESSOR_GUARD1: u32 = 0x11;
}

#[derive(Clone, Debug)]
pub struct Parts {
    /// What the registers hold, and what they hold after a reset.
    raw: Memory,
    resets: Arc<[(u32, u32)]>,
    due: [u64; due::COUNT],
    /// The first of those moments.
    pub next: u64,
    lines: Lines,
    pins: Pins,
    ticks: Ticks,
    timers: [General; 2],
    guards: [Guard; 2],
    low_guard: Guard,
    serials: [Serial; 2],
    usb: Usb,
    flash: Flash,
    carrier: Carrier,
    ciphers: Ciphers,
    light: Light,
    pulses: Pulses,
    wires: Wires,
    bus: Bus,
    volts: Volts,
    counts: Counts,
    bridge: Bridge,
    air: air::Air,
    beats: [beat::Clock; 4],
    /// Degrees of the chip.
    pub warmth: f64,
    /// Registers of the parts that aren't digital, by block and number.
    analog: Vec<(u8, u8, u8)>,
    /// Ticks of a cycle of the processor.
    pub step: u32,
    /// Something is different now, so the processor has to look up.
    pub is_urgent: bool,
    pub stop: Option<Stop>,
    pub changed: u64,
    pub wants_reset: Option<u32>,
    pub rest: sleep::Rest,
    /// What the program says, in the order in which it says it.
    pub said: Vec<u8>,
    /// Lines that it said over one way and may say again over the other.
    twice: VecDeque<u64>,
    line: Vec<u8>,
    /// When a measurement of a slow clock ends, and what it finds.
    measured: [(u64, u32); 2],
    /// What the clock that runs on in sleep had, and when.
    low_begun: (u64, u64),
    low_rang: u32,
    /// Why it began the last time.
    why: u32,
    chance: u64,
    asked: radio::Asked,
    asked_analog: radio::Asked,
    /// What it has turned on that isn't simulated, bit by bit.
    missing: u32,
    /// Which one of several chips it is.
    number: u32,
    is_strapped: bool,
}

impl Parts {
    pub fn new(resets: Arc<[(u32, u32)]>) -> Parts {
        let mut raw = Memory::new((TO - FROM) as usize, 0);
        for (at, value) in resets.iter() {
            raw.set_word((at - FROM) as usize, *value);
        }
        let mut parts = Parts {
            raw,
            resets,
            due: [u64::MAX; due::COUNT],
            next: u64::MAX,
            lines: Lines::default(),
            pins: Pins::default(),
            ticks: Ticks::default(),
            timers: Default::default(),
            guards: Default::default(),
            low_guard: Guard::default(),
            serials: Default::default(),
            usb: Usb::default(),
            flash: Flash::default(),
            carrier: Carrier::default(),
            ciphers: Ciphers::default(),
            light: Light::default(),
            pulses: Pulses::default(),
            wires: Wires::default(),
            bus: Bus::default(),
            volts: Volts::default(),
            counts: Counts::default(),
            bridge: Bridge::default(),
            air: Default::default(),
            beats: Default::default(),
            warmth: 25.0,
            analog: Vec::new(),
            step: QUARTZ as u32,
            is_urgent: false,
            stop: None,
            changed: 0,
            wants_reset: None,
            rest: Default::default(),
            said: Vec::new(),
            twice: VecDeque::new(),
            line: Vec::new(),
            measured: [(0, 0); 2],
            low_begun: (0, 0),
            low_rang: 0,
            why: reset::POWER,
            chance: 0x1234_5678_9ABC_DEF1,
            asked: Default::default(),
            asked_analog: Default::default(),
            missing: 0,
            number: 0,
            is_strapped: false,
        };
        parts.burn_fuses();
        parts
    }

    pub fn memory(&mut self) -> &mut Memory {
        &mut self.raw
    }

    /// Takes all but the registers from a copy that has none.
    pub fn go_back(&mut self, light: &Parts) {
        let raw = std::mem::replace(&mut self.raw, Memory::new(0, 0));
        self.clone_from(light);
        self.raw = raw;
    }

    /// A copy without the registers, which go back by themselves.
    pub fn light(&mut self) -> Parts {
        let raw = std::mem::replace(&mut self.raw, Memory::new(0, 0));
        let copy = self.clone();
        self.raw = raw;
        copy
    }

    #[inline]
    fn get(&self, at: u32) -> u32 {
        self.raw.word((at - FROM) as usize)
    }

    #[inline]
    fn set(&mut self, at: u32, value: u32) {
        self.raw.set_word((at - FROM) as usize, value);
    }

    /// Some bits of a register.
    fn bits(&self, at: u32, from: u32, count: u32) -> u32 {
        self.get(at) >> from & ((1 << count) - 1)
    }

    fn has(&self, at: u32, bit: u32) -> bool {
        self.get(at) >> bit & 1 != 0
    }

    fn set_due(&mut self, what: usize, at: u64) {
        if self.due[what] != at {
            self.due[what] = at;
            let next = self.due.iter().copied().min().unwrap_or(u64::MAX);
            self.is_urgent |= next < self.next;
            self.next = next;
        }
    }

    /// Does what is due at a moment.
    pub fn look(&mut self, now: u64, space: &mut Space) {
        for k in 0..due::COUNT {
            if self.due[k] > now {
                continue;
            }
            self.due[k] = u64::MAX;
            match k {
                due::TICKS..due::TIMERS => self.tick(k - due::TICKS, now),
                due::TIMERS..due::GUARDS => self.timer_rings(k - due::TIMERS, now),
                due::GUARDS..due::LOW_GUARD => self.guard_bites(k - due::GUARDS, now),
                due::LOW_GUARD => self.low_guard_bites(now),
                due::LOW_TIMER => self.low_timer_rings(now),
                due::SERIAL..due::USB => self.serial_moves(k - due::SERIAL, now),
                due::USB => self.usb_moves(now),
                due::LIGHT => self.light_moves(now),
                due::PULSES => self.pulses_move(now),
                due::WIRES => self.wires_move(now),
                due::BUS => self.bus_moves(now, space),
                due::VOLTS => self.volts_move(now),
                due::AIR => self.air_moves(now, space),
                due::BEAT => self.beat(now),
                _ => self.bridge_moves(now),
            }
        }
        self.next = self.due.iter().copied().min().unwrap_or(u64::MAX);
    }

    /// None if nothing is at this address.
    pub fn load(&mut self, at: u32, size: u32, now: u64, space: &mut Space) -> Option<u32> {
        let word = self.read(at & !3, now, space)? >> (at & 3) * 8;
        Some(match size {
            1 => word & 0xFF,
            2 => word & 0xFFFF,
            _ => word,
        })
    }

    pub fn store(
        &mut self,
        at: u32,
        size: u32,
        value: u32,
        now: u64,
        space: &mut Space,
    ) -> Option<()> {
        let whole = at & !3;
        let value = if size == 4 {
            value
        } else {
            let mask = ((1 << (size * 8)) - 1) << ((at & 3) * 8);
            let old = if whole >= FROM && whole < TO { self.get(whole) } else { 0 };
            old & !mask | value << ((at & 3) * 8) & mask
        };
        self.write(whole, value, now, space)
    }

    fn read(&mut self, at: u32, now: u64, space: &mut Space) -> Option<u32> {
        if at & 0xFFFF_E000 == 0x2000_0000 {
            return Some(self.lines.read(at));
        }
        if !(FROM..TO).contains(&at) {
            return None;
        }
        let k = at & 0xFFF;
        Some(match at & 0xFFFF_F000 {
            t @ (base::UART | 0x6000_1000) => {
                self.read_serial(usize::from(t != base::UART), k, now)
            }
            base::FLASH_TABLE => self.read_table(k, space),
            base::FLASH => self.read_flash(k, now),
            t @ (base::TIMERS | 0x6000_9000) => {
                self.read_timer(usize::from(t != base::TIMERS), k, now)
            }
            base::TICKS => self.read_ticks(k, now),
            base::USB => self.read_usb(k, now),
            base::WIRES => self.read_wires(k),
            base::PULSES => self.read_pulses(k),
            base::LIGHT => self.read_light(k, now),
            base::VOLTS => self.read_volts(k),
            base::COUNTS => self.read_counts(k),
            base::BRIDGE => self.read_bridge(k, now),
            base::BUS => self.read_bus(k),
            base::CARRIER => self.read_carrier(k),
            // It is ready at once.
            base::LONG if k == 0x818 || k == 0x808 => 1,
            base::PINS => self.read_pins(k),
            0x600A_F000 if at >= base::ANALOG => self.read_analog(at - base::ANALOG),
            0x600B_0000..=0x600B_3000 => self.read_low(at, now),
            base::PRIORITY => match k {
                0x08 => self.lines.pending(),
                _ => self.get(at),
            },
            0x600A_D000 if at > 0x600A_D000 => self.read_beat(at),
            0x600A_0000..=0x600A_E000 => self.read_radio(at, now),
            base::CACHE => self.read_cache(k),
            _ => self.get(at),
        })
    }

    fn write(&mut self, at: u32, value: u32, now: u64, space: &mut Space) -> Option<()> {
        if at & 0xFFFF_E000 == 0x2000_0000 {
            self.lines.write(at, value);
            self.is_urgent = true;
            return Some(());
        }
        if !(FROM..TO).contains(&at) {
            return None;
        }
        self.see_missing(at, value);
        let k = at & 0xFFF;
        match at & 0xFFFF_F000 {
            t @ (base::UART | 0x6000_1000) => {
                self.write_serial(usize::from(t != base::UART), k, value, now);
            }
            base::FLASH_TABLE => self.write_table(k, value, space),
            base::FLASH => self.write_flash(k, value, now, space),
            t @ (base::TIMERS | 0x6000_9000) => {
                self.write_timer(usize::from(t != base::TIMERS), k, value, now);
            }
            base::TICKS => self.write_ticks(k, value, now),
            base::USB => self.write_usb(k, value, now),
            base::MATRIX => {
                self.set(at, value);
                self.lines.set_way((k / 4) as usize, value as u8 & 31);
                self.is_urgent = true;
            }
            base::MUX => {
                self.set(at, value);
                self.see_pins(now);
            }
            base::WIRES => self.write_wires(k, value, now),
            base::PULSES => self.write_pulses(k, value, now),
            base::LIGHT => self.write_light(k, value, now),
            base::VOLTS => self.write_volts(k, value, now),
            base::COUNTS => self.write_counts(k, value),
            base::BRIDGE => self.write_bridge(k, value, now),
            base::BUS => self.write_bus(k, value, now, space),
            base::CARRIER => self.write_carrier(k, value, space),
            base::CIPHER => self.write_cipher(k, value, space),
            base::DIGEST => self.write_digest(k, value, space),
            base::LONG => self.write_long(k, value),
            base::CURVE => self.write_curve(k, value),
            base::PINS => self.write_pins(k, value, now),
            base::CLOCKS => self.write_clocks(k, value, now),
            0x600A_F000 if at >= base::ANALOG => self.write_analog(at, value),
            0x600B_0000..=0x600B_3000 => self.write_low(at, value, now),
            base::PRIORITY => {
                self.set(at, value);
                match k {
                    0x90..=0x9C => {
                        self.raise(source::PROCESSOR + ((k - 0x90) / 4) as u8, value & 1 != 0);
                    }
                    0x00..=0x8C | 0xA8 => {
                        self.lines
                            .write(0x2000_1000 | if k == 0xA8 { 8 } else { priority(k) }, value);
                    }
                    _ => {}
                }
                self.is_urgent = true;
            }
            0x600A_4000..=0x600A_5000 => self.write_air(at, value, now, space),
            0x600A_D000 => self.write_beat(at, value, now),
            0x600A_0000..=0x600A_E000 => self.write_radio(at, value),
            _ => self.set(at, value),
        }
        Some(())
    }

    /// A source wants an interrupt, or doesn't any more.
    fn raise(&mut self, source: u8, is_on: bool) {
        if self.lines.raise(source, is_on) {
            self.is_urgent = true;
        }
    }

    /// The interrupt that is to be taken now, if there is one.
    pub fn line(&self) -> Option<u32> {
        self.lines.first()
    }

    pub fn lines(&self) -> u32 {
        self.lines.pending()
    }

    pub fn wakes(&self) -> bool {
        self.lines.pending() != 0
    }

    pub fn pin(&self, pin: usize) -> Pin {
        self.pins.does(pin)
    }

    pub fn watch(&mut self, pins: u128) {
        self.pins.watched = pins as u32;
    }

    /// Takes a line of the other port, if this one didn't have it.
    fn says(&mut self, line: &[u8]) {
        match self.twice.iter().position(|t| *t == number_of(line)) {
            Some(k) => drop(self.twice.drain(..=k)),
            None => self.said.extend(line),
        }
    }
}

/// A number for a line, so that many of them are light to remember.
fn number_of(line: &[u8]) -> u64 {
    line.iter()
        .fold(0xCBF2_9CE4_8422_2325, |sum, b| (sum ^ u64::from(*b)).wrapping_mul(0x100_0000_01B3))
}

/// Where the controller has what the other place of the same registers calls by another number.
fn priority(k: u32) -> u32 {
    match k {
        0x08 => 0x0C,
        0x0C..=0x88 => k + 4,
        0x8C => 0x90,
        _ => k,
    }
}

/// Ticks for something that takes so many cycles of a clock.
fn ticks_of(cycles: f64, hz: f64) -> u64 {
    (cycles * HZ as f64 / hz).ceil() as u64
}

impl Parts {
    /// Begins again. What stays on in sleep keeps its values unless the power was gone.
    pub fn reset(&mut self, why: u32, now: u64) {
        self.why = why;
        self.rest.sleep = Default::default();
        let is_all = !matches!(
            why,
            reset::PROCESSOR
                | reset::PROCESSOR_GUARD0
                | reset::PROCESSOR_GUARD1
                | reset::PROCESSOR_LOW_GUARD
        );
        if !is_all {
            return self.write_clocks(0x110, self.get(base::CLOCKS + 0x110), now);
        }
        let had_power = why != reset::POWER;
        let stays = |at: u32| {
            had_power
                && (base::POWER..base::POWER + 0x4000).contains(&at)
                && at & !0x3FF != base::LOW_GUARD
        };
        for at in (FROM..TO).step_by(4).filter(|at| !stays(*at)) {
            if self.get(at) != 0 {
                self.set(at, 0);
            }
        }
        let resets = self.resets.clone();
        for (at, value) in resets.iter().filter(|r| !stays(r.0)) {
            self.set(*at, *value);
        }
        if !had_power {
            self.burn_fuses();
            self.analog.clear();
            self.low_begun = (0, now + self.rest.slept);
            self.low_rang = 0;
        }
        self.due = [u64::MAX; due::COUNT];
        self.next = u64::MAX;
        self.lines = Lines::default();
        self.timers = Default::default();
        self.guards = Default::default();
        self.low_guard = Guard::default();
        self.flash = Flash::default();
        self.carrier = Carrier::default();
        self.ciphers = Ciphers::default();
        self.light = Light::default();
        self.pulses = Pulses::default();
        self.volts = Volts::default();
        self.counts = Counts::default();
        self.bridge = Bridge::default();
        self.air = Default::default();
        self.beats = Default::default();
        self.measured = [(0, 0); 2];
        self.start_pins(now);
        self.is_strapped = false;
        self.start_serials(now);
        self.start_wires(now);
        self.start_bus(now);
        self.start_usb();
        self.start_ticks(now);
        self.feed(0, now);
        self.feed_low(now);
        self.look_at_low_timer(now);
        self.step = QUARTZ as u32;
    }

    /// The pins that say at the start where the program comes from: 8 and 9, the second one high for the
    /// flash. They are looked at when the program first asks, so that weak resistors have pulled by then.
    fn start_strap(&mut self) {
        let levels = self.levels();
        let is_seen = |p: u32| self.pins.watched >> p & 1 != 0;
        let is_high = |p: u32| !is_seen(p) || levels >> p & 1 != 0;
        self.is_strapped = true;
        let strap = u32::from(is_high(8)) << 2 | u32::from(is_high(9)) << 3;
        self.set(base::PINS + 0x38, strap);
    }

    pub fn is_for_download(&self) -> bool {
        self.is_strapped && !self.has(base::PINS + 0x38, 3)
    }

    pub fn take_said(&mut self) -> Vec<u8> {
        self.usb_says();
        std::mem::take(&mut self.said)
    }

    /// Types to the port over which the program talks.
    pub fn hear(&mut self, bytes: &[u8], now: u64) {
        if self.usb.is_console {
            self.type_to_usb(bytes, now);
        } else {
            self.type_to_serial(bytes, now);
        }
    }

    /// A byte of the first port, which is heard at once.
    fn says_byte(&mut self, byte: u8) {
        self.said.push(byte);
        self.line.push(byte);
        if byte == b'\n' {
            let line = number_of(&std::mem::take(&mut self.line));
            if self.twice.len() > 2000 {
                self.twice.pop_front();
            }
            self.twice.push_back(line);
        }
    }
}
