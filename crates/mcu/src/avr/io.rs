//! What an AVR has around its processor: the registers, pins, converter, memory that stays, watchdog
//! and sleep.

use super::{Avr, C, Pin, Reference, Source, Stop, reason};
use std::sync::Arc;

/// Never.
pub(super) const NEVER: u64 = u64::MAX;

// Registers, by their places in the memory.
const PORTS: usize = 0x23;
const TIFR: usize = 0x35;
const PCIFR: usize = 0x3B;
const EIFR: usize = 0x3C;
const EIMSK: usize = 0x3D;
const EECR: usize = 0x3F;
const EEDR: usize = 0x40;
const EEARL: usize = 0x41;
const EEARH: usize = 0x42;
const SMCR: usize = 0x53;
const MCUSR: usize = 0x54;
const WDTCSR: usize = 0x60;
const CLKPR: usize = 0x61;
const PCICR: usize = 0x68;
const EICRA: usize = 0x69;
const PCMSK: usize = 0x6B;
const TIMSK: usize = 0x6E;
const ADCL: usize = 0x78;
const ADCH: usize = 0x79;
const ADCSRA: usize = 0x7A;
const ADCSRB: usize = 0x7B;
const ADMUX: usize = 0x7C;

/// The pins that the timers move, for each timer two.
const WAVES: [[usize; 2]; 3] = [[22, 21], [1, 2], [3, 19]];
/// Where the interrupts of each timer begin: at compare A, compare B, and when it is over.
const TIMERS: [u8; 3] = [reason::TIMER0, reason::TIMER1, reason::TIMER2];

/// The converter from volts to numbers.
#[derive(Clone, Debug)]
pub(super) struct Sampler {
    /// Since when its clock runs. None if it is off.
    since: Option<u64>,
    is_first: bool,
    is_busy: bool,
    /// When it takes the voltage, and when it has the number.
    takes: u64,
    ends: u64,
    source: u8,
    value: u16,
    result: u16,
    /// The lower half was read, so the upper one stays until it is read too.
    is_locked: bool,
}

impl Default for Sampler {
    fn default() -> Sampler {
        Sampler {
            since: None,
            is_first: true,
            is_busy: false,
            takes: NEVER,
            ends: NEVER,
            source: 0,
            value: 0,
            result: 0,
            is_locked: false,
        }
    }
}

/// The memory that stays without a supply.
#[derive(Clone, Debug)]
pub(super) struct Eeprom {
    pub bytes: Arc<Vec<u8>>,
    /// Until then it may be told to write.
    armed: u64,
    ends: u64,
}

impl Default for Eeprom {
    fn default() -> Eeprom {
        Eeprom { bytes: Arc::new(vec![0xFF; 1024]), armed: 0, ends: NEVER }
    }
}

impl Eeprom {
    pub fn reset(&mut self) {
        (self.armed, self.ends) = (0, NEVER);
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Watchdog {
    due: u64,
    /// Until then its settings may be changed.
    armed: u64,
    fed: u64,
}

impl Default for Watchdog {
    fn default() -> Watchdog {
        Watchdog { due: NEVER, armed: 0, fed: 0 }
    }
}

impl Watchdog {
    pub fn fed(&mut self, now: u64) {
        if self.due != NEVER {
            self.due = self.due - self.fed + now;
        }
        self.fed = now;
    }
}

fn has(value: u8, bit: u8) -> bool {
    value >> bit & 1 != 0
}

impl Avr {
    pub(super) fn raise(&mut self, reason: u8) {
        let bit = 1 << reason;
        let is_new = self.raised & bit == 0;
        self.raised |= bit;
        if is_new && self.sample_trigger() == Some(reason) {
            self.begin_sample(self.now);
        }
    }

    pub(super) fn drop_flag(&mut self, reason: u8) {
        self.raised &= !(1 << reason);
    }

    /// An interrupt begins. Most take their flag back by that.
    pub(super) fn answered(&mut self, reason: u8) {
        let stays = matches!(reason, reason::HEARD | reason::EMPTY | reason::EEPROM | reason::WIRE);
        let is_low = matches!(reason, 1 | 2)
            && self.data[EICRA] >> (2 * (reason - 1)) & 3 == 0
            && !has(self.levels[2], 1 + reason);
        if !stays && !is_low {
            self.drop_flag(reason);
        }
        // With both kinds chosen, the watchdog resets the next time.
        if reason == reason::WATCHDOG && has(self.data[WDTCSR], 3) {
            self.data[WDTCSR] &= !0x40;
            self.heed();
        }
    }

    /// Reads again which interrupts are listened to.
    pub(super) fn heed(&mut self) {
        let d = &self.data;
        let mut out = u32::from(d[EIMSK] & 3) << 1 | u32::from(d[PCICR] & 7) << 3;
        for (k, first) in TIMERS.into_iter().enumerate() {
            let mask = u32::from(d[TIMSK + k]);
            out |= (mask >> 1 & 3 | (mask & 1) << 2) << first;
        }
        let one = |at: usize, bit: u8, reason: u8| u32::from(has(d[at], bit)) << reason;
        out |= one(TIMSK + 1, 5, reason::CAPTURE)
            | one(WDTCSR, 6, reason::WATCHDOG)
            | one(0x4C, 7, reason::BUS)
            | one(0xC1, 7, reason::HEARD)
            | one(0xC1, 5, reason::EMPTY)
            | one(0xC1, 6, reason::SENT)
            | one(ADCSRA, 3, reason::SAMPLE)
            | one(EECR, 3, reason::EEPROM)
            | one(0xBC, 0, reason::WIRE);
        self.heeded = out;
    }

    // Pins.

    /// A level that others make at a pin.
    pub fn set_level(&mut self, pin: usize, is_high: bool) {
        let bit = 1 << (pin % 8);
        let port = &mut self.around[pin / 8];
        *port = if is_high { *port | bit } else { *port & !bit };
        self.see_levels(self.now);
        self.look_ahead();
    }

    pub(super) fn level(&self, pin: usize) -> bool {
        has(self.levels[pin / 8], (pin % 8) as u8)
    }

    /// The level that it sees at a pin.
    pub fn sees(&self, pin: usize) -> bool {
        self.level(pin)
    }

    pub(super) fn is_watched(&self, pin: usize) -> bool {
        self.watched >> pin & 1 != 0
    }

    fn is_output(&self, pin: usize) -> bool {
        has(self.data[PORTS + 1 + pin / 8 * 3], (pin % 8) as u8)
    }

    /// Works out what each pin does, at a cycle.
    pub(super) fn see_pins(&mut self, at: u64) {
        let mut pins = [Pin::Free; 24];
        for (k, pin) in pins.iter_mut().enumerate() {
            let is_on = has(self.data[PORTS + 2 + k / 8 * 3], (k % 8) as u8);
            *pin = match (self.is_output(k), is_on) {
                (true, true) => Pin::High,
                (true, false) => Pin::Low,
                (false, true) => Pin::Up,
                (false, false) => Pin::Free,
            };
        }
        let level = |is_high: bool| if is_high { Pin::High } else { Pin::Low };
        for (timer, both) in self.timers.iter().zip(WAVES) {
            for (which, pin) in both.into_iter().enumerate() {
                if timer.output(which) != 0 && self.is_output(pin) {
                    pins[pin] = level(timer.levels[which]);
                }
            }
        }
        // The serial port.
        if has(self.data[0xC1], 3) {
            pins[17] = level(self.usart.line);
        }
        if has(self.data[0xC1], 4) && matches!(pins[16], Pin::High | Pin::Low) {
            pins[16] = Pin::Free;
        }
        if has(self.data[0x4C], 6) && has(self.data[0x4C], 4) {
            for (pin, is_high) in [(3, self.bus.data), (5, self.bus.clock)] {
                if self.is_output(pin) {
                    pins[pin] = level(is_high);
                }
            }
            if self.is_output(4) {
                pins[4] = Pin::Free;
            }
        }
        if has(self.data[0xBC], 2) {
            for (pin, is_low) in [(12, self.wire.data_low), (13, self.wire.clock_low)] {
                let is_up = has(self.data[PORTS + 5], (pin % 8) as u8);
                pins[pin] = if is_low {
                    Pin::Low
                } else if is_up {
                    Pin::Up
                } else {
                    Pin::Free
                };
            }
        }
        if pins == self.pins {
            return;
        }
        if (0..24).any(|k| pins[k] != self.pins[k] && self.is_watched(k)) {
            self.stop = Some(Stop::Pins);
            self.changed = at;
        }
        self.pins = pins;
        self.see_levels(at);
    }

    /// Looks at the levels of all pins again, and does what follows from their changes.
    pub(super) fn see_levels(&mut self, at: u64) {
        let mut levels = [0; 3];
        for (k, pin) in self.pins.iter().enumerate() {
            let is_high = match pin {
                Pin::High => true,
                Pin::Low | Pin::Down => false,
                _ if self.is_watched(k) => has(self.around[k / 8], (k % 8) as u8),
                Pin::Up => true,
                Pin::Free => false,
            };
            levels[k / 8] |= u8::from(is_high) << (k % 8);
        }
        let before = std::mem::replace(&mut self.levels, levels);
        if before == levels {
            return;
        }
        for k in 0..3 {
            if (before[k] ^ levels[k]) & self.data[PCMSK + k] != 0 {
                self.raise(reason::CHANGE + k as u8);
            }
        }
        // The new level of a pin that changed.
        let edge = |pin: usize| {
            let bit = (pin % 8) as u8;
            let is_high = has(levels[pin / 8], bit);
            (is_high != has(before[pin / 8], bit)).then_some(is_high)
        };
        for k in 0..2 {
            let is_meant = match (self.data[EICRA] >> (2 * k) & 3, edge(18 + k)) {
                (_, None) => false,
                (0 | 2, Some(is_high)) => !is_high,
                (1, _) => true,
                (_, Some(is_high)) => is_high,
            };
            if is_meant {
                self.raise(reason::EDGE + k as u8);
            } else if self.data[EICRA] >> (2 * k) & 3 == 0 && self.level(18 + k) {
                self.drop_flag(reason::EDGE + k as u8);
            }
        }
        for (k, pin) in [(0, 20), (1, 21)] {
            if edge(pin).is_some() && edge(pin) == self.timers[k].counts_edge() {
                let mut out = Default::default();
                self.timers[k].tick(1, &mut out);
                self.tell_timer(k, out);
                self.see_pins(at);
            }
        }
        // The moment at which a pin changed.
        if edge(8 - 8).is_some_and(|e| e == has(self.timers[1].control[1], 6)) {
            self.settle_timers(at);
            self.timers[1].capture = self.timers[1].count;
            self.raise(reason::CAPTURE);
        }
        if edge(16) == Some(false) {
            self.hear_start(at);
        }
    }

    // Timers.

    fn tell_timer(&mut self, k: usize, out: super::timer::Happened) {
        for (is_on, add) in [(out.compare[0], 0), (out.compare[1], 1), (out.over, 2)] {
            if is_on {
                self.raise(TIMERS[k] + add);
            }
        }
        if out.capture {
            self.raise(reason::CAPTURE);
        }
    }

    /// Lets the timers count up to a cycle.
    pub(super) fn settle_timers(&mut self, at: u64) {
        for k in 0..3 {
            if self.is_frozen {
                self.timers[k].skip(at);
            } else {
                let out = self.timers[k].advance(at);
                self.tell_timer(k, out);
            }
        }
    }

    /// Whether anyone wants to know what a timer does.
    fn is_followed(&self, k: usize) -> bool {
        let mut reasons = 7 << TIMERS[k];
        if k == 1 {
            reasons |= 1 << reason::CAPTURE;
        }
        self.heeded & reasons != 0
            || self.sample_trigger().is_some_and(|r| reasons >> r & 1 != 0)
            || WAVES[k].iter().enumerate().any(|(which, &pin)| {
                self.timers[k].output(which) != 0 && self.is_output(pin) && self.is_watched(pin)
            })
    }

    /// Finds when something happens next.
    pub(super) fn look_ahead(&mut self) {
        let mut next = self.sampler.takes.min(self.sampler.ends);
        next = next.min(self.eeprom.ends).min(self.watchdog.due);
        next = next.min(self.usart_next()).min(self.bus.next).min(self.wire.next);
        if !self.is_frozen {
            for k in 0..3 {
                if self.is_followed(k) {
                    next = next.min(self.timers[k].next());
                }
            }
        }
        self.next = next;
    }

    /// Does what was due.
    pub(super) fn look_inside(&mut self) {
        let at = self.next;
        self.settle_timers(at);
        if self.usart_next() <= at {
            self.usart_step(at);
        }
        if self.bus.next <= at {
            self.bus_step(at);
        }
        if self.wire.next <= at {
            self.wire_step(at);
        }
        if self.sampler.takes <= at {
            self.sampler.takes = NEVER;
            self.stop = Some(self.wanted());
        }
        if self.sampler.ends <= at {
            self.end_sample(at);
        }
        if self.eeprom.ends <= at {
            self.eeprom.ends = NEVER;
            self.data[EECR] &= !2;
            self.raise(reason::EEPROM);
        }
        if self.watchdog.due <= at && self.bark(at) {
            return;
        }
        self.see_pins(at);
        self.look_ahead();
    }

    // The converter.

    /// The interrupt whose flag begins a conversion.
    fn sample_trigger(&self) -> Option<u8> {
        if self.data[ADCSRA] & 0xA0 != 0xA0 {
            return None;
        }
        Some(match self.data[ADCSRB] & 7 {
            2 => reason::EDGE,
            3 => reason::TIMER0,
            4 => reason::TIMER0 + 2,
            5 => reason::TIMER1 + 1,
            6 => reason::TIMER1 + 2,
            7 => reason::CAPTURE,
            _ => return None,
        })
    }

    fn sample_clock(&self) -> u64 {
        (1 << (self.data[ADCSRA] & 7).max(1)) * u64::from(self.slow)
    }

    fn begin_sample(&mut self, at: u64) {
        let clock = self.sample_clock();
        let s = &mut self.sampler;
        let Some(since) = s.since else { return };
        if s.is_busy {
            return;
        }
        let begins = since + (at - since).div_ceil(clock) * clock;
        // It takes 13 cycles of its clock, and the first time 25.
        let (takes, ends) = if s.is_first { (27, 25) } else { (3, 13) };
        (s.is_busy, s.is_first) = (true, false);
        (s.takes, s.ends) = (begins + clock * takes / 2, begins + clock * ends);
        s.source = self.data[ADMUX];
        self.data[ADCSRA] |= 0x40;
    }

    fn wanted(&self) -> Stop {
        let source = match self.sampler.source & 15 {
            k @ 0..=7 => Source::Pin(k),
            8 => Source::Warmth,
            14 => Source::Band,
            _ => Source::Ground,
        };
        let reference = match self.sampler.source >> 6 {
            0 => Reference::Outside,
            1 => Reference::Supply,
            _ => Reference::Band,
        };
        Stop::Sample(source, reference)
    }

    /// Answers [`Stop::Sample`] with the voltage as a part of what it is compared with.
    pub fn give(&mut self, part: f64) {
        self.sampler.value = (part * 1024.0).clamp(0.0, 1023.0) as u16;
    }

    fn end_sample(&mut self, at: u64) {
        let s = &mut self.sampler;
        (s.ends, s.is_busy) = (NEVER, false);
        if !s.is_locked {
            s.result = s.value;
        }
        self.data[ADCSRA] &= !0x40;
        self.raise(reason::SAMPLE);
        // Freely running, the next one follows.
        if self.data[ADCSRA] & 0x20 != 0 && self.data[ADCSRB] & 7 == 0 {
            self.begin_sample(at);
        }
    }

    fn set_sampler(&mut self, value: u8) {
        let is_begun = self.data[ADCSRA] & 0x40;
        if value & 0x10 != 0 {
            self.drop_flag(reason::SAMPLE);
        }
        self.data[ADCSRA] = value & !0x50 | is_begun;
        if !has(value, 7) {
            self.sampler = Sampler { result: self.sampler.result, ..Sampler::default() };
            self.data[ADCSRA] &= !0x40;
            return;
        }
        self.sampler.since.get_or_insert(self.now);
        if has(value, 6) {
            self.begin_sample(self.now);
        }
    }

    // The watchdog and sleep.

    fn watchdog_time(&self) -> u64 {
        let set = self.data[WDTCSR];
        let by = (set & 7 | set >> 2 & 8).min(9);
        (f64::from(2048 << by) / 128e3 * self.hz) as u64
    }

    /// Its time is over. True if it began again.
    fn bark(&mut self, at: u64) -> bool {
        self.watchdog.fed = at;
        self.watchdog.due = at + self.watchdog_time();
        if has(self.data[WDTCSR], 6) {
            self.raise(reason::WATCHDOG);
            return false;
        }
        self.now = self.now.max(at);
        self.reset(self.data[MCUSR] | 8);
        self.data[WDTCSR] = 8;
        self.watchdog.fed = self.now;
        self.watchdog.due = self.now + self.watchdog_time();
        self.look_ahead();
        true
    }

    fn set_watchdog(&mut self, value: u8) {
        let old = self.data[WDTCSR];
        if value & 0x80 != 0 {
            self.drop_flag(reason::WATCHDOG);
        }
        let mut new = old & 0x2F | value & 0x40;
        if value & 0x18 == 0x18 {
            self.watchdog.armed = self.now + 6 * u64::from(self.slow);
        } else if self.now <= self.watchdog.armed {
            new = value & 0x6F;
        } else {
            // It may be switched on at any time, but not off.
            new |= value & 8;
        }
        if has(self.data[MCUSR], 3) {
            new |= 8;
        }
        self.data[WDTCSR] = new;
        if new & 0x48 == 0 {
            self.watchdog.due = NEVER;
        } else if new & 0x2F != old & 0x2F || self.watchdog.due == NEVER {
            self.watchdog.due = self.watchdog.fed.max(self.now) + self.watchdog_time();
            self.watchdog.fed = self.now;
        }
    }

    pub(super) fn fall_asleep(&mut self) {
        if !has(self.data[SMCR], 0) {
            return;
        }
        self.sleeps = true;
        if self.sleep_kind() >= 2 {
            self.settle_timers(self.now);
            self.is_frozen = true;
        }
        self.look_ahead();
    }

    fn sleep_kind(&self) -> u8 {
        self.data[SMCR] >> 1 & 7
    }

    /// Not every interrupt can wake it from a deep sleep.
    pub(super) fn may_wake(&self, waits: u32) -> bool {
        let deep = 0b111_1110 | 1 << reason::WIRE;
        let quiet = deep | 7 << reason::TIMER2 | 1 << reason::SAMPLE | 1 << reason::EEPROM;
        let able = match self.sleep_kind() {
            0 => u32::MAX,
            1 => quiet,
            _ => deep,
        };
        waits & able != 0
    }

    pub(super) fn wake(&mut self) {
        self.sleeps = false;
        self.now += 4 * u64::from(self.slow);
        if self.is_frozen {
            // The quartz has to swing again first, unless it was only on standby.
            if self.sleep_kind() < 6 {
                self.now += 16_384;
            }
            for t in &mut self.timers {
                t.skip(self.now);
            }
            self.is_frozen = false;
            self.look_ahead();
        }
    }

    // The memory that stays.

    /// What is in the memory that stays without a supply.
    pub fn kept(&self) -> &[u8] {
        &self.eeprom.bytes
    }

    /// Fills the memory that stays without a supply, from its start on.
    pub fn keep(&mut self, bytes: &[u8]) {
        let kept = Arc::make_mut(&mut self.eeprom.bytes);
        let count = bytes.len().min(kept.len());
        kept[..count].copy_from_slice(&bytes[..count]);
    }

    fn set_eeprom(&mut self, value: u8) {
        let slow = u64::from(self.slow);
        let is_writing = self.eeprom.ends != NEVER;
        let at = usize::from(self.data[EEARH] & 3) << 8 | usize::from(self.data[EEARL]);
        self.data[EECR] = value & 0x38 | self.data[EECR] & 2;
        if value & 2 != 0 && self.now <= self.eeprom.armed && !is_writing {
            let byte = self.data[EEDR];
            let place = &mut Arc::make_mut(&mut self.eeprom.bytes)[at];
            // Erase and write, only erase, only write.
            let (after, seconds) = match value >> 4 & 3 {
                1 => (0xFF, 1.8e-3),
                2 => (*place & byte, 1.8e-3),
                _ => (byte, 3.4e-3),
            };
            *place = after;
            self.eeprom.ends = self.now + (seconds * self.hz) as u64;
            self.eeprom.armed = 0;
            self.data[EECR] |= 2;
            self.now += 2 * slow;
        } else if value & 4 != 0 && value & 2 == 0 {
            self.eeprom.armed = self.now + 6 * slow;
        }
        if value & 1 != 0 && !is_writing {
            self.data[EEDR] = self.eeprom.bytes[at];
            self.now += 4 * slow;
        }
        if self.eeprom.ends == NEVER {
            self.raise(reason::EEPROM);
        } else {
            self.drop_flag(reason::EEPROM);
        }
    }

    // The registers.

    pub(super) fn read(&mut self, at: usize) -> u8 {
        let flag = |reason: u8, bit: u8| ((self.raised >> reason & 1) as u8) << bit;
        match at {
            0x23 | 0x26 | 0x29 => self.levels[(at - PORTS) / 3],
            0x35..=0x37 => {
                self.settle_timers(self.now);
                let k = at - TIFR;
                let bits = (self.raised >> TIMERS[k]) as u8;
                let capture = if k == 1 { (self.raised >> reason::CAPTURE & 1) as u8 } else { 0 };
                bits << 1 & 6 | bits >> 2 & 1 | capture << 5
            }
            PCIFR => (self.raised >> 3) as u8 & 7,
            EIFR => (self.raised >> 1) as u8 & 3,
            0x46 | 0xB2 => {
                self.settle_timers(self.now);
                self.timers[if at == 0x46 { 0 } else { 2 }].count as u8
            }
            0x84 | 0x86 | 0x88 | 0x8A => {
                self.settle_timers(self.now);
                let t = &self.timers[1];
                let value = match at {
                    0x84 => t.count,
                    0x86 => t.capture,
                    0x88 => t.compare[0],
                    _ => t.compare[1],
                };
                self.half = (value >> 8) as u8;
                value as u8
            }
            0x85 | 0x87 => self.half,
            0x89 => (self.timers[1].compare[0] >> 8) as u8,
            0x8B => (self.timers[1].compare[1] >> 8) as u8,
            super::SREG => self.status,
            WDTCSR => self.data[at] | flag(reason::WATCHDOG, 7),
            ADCSRA => self.data[at] | flag(reason::SAMPLE, 4),
            ADCL | ADCH => {
                let shift = if has(self.data[ADMUX], 5) { 6 } else { 0 };
                let [low, high] = (self.sampler.result << shift).to_le_bytes();
                self.sampler.is_locked = at == ADCL;
                if at == ADCL { low } else { high }
            }
            0x4D | 0x4E | 0xB8..=0xBD | 0xC0..=0xC6 => self.read_serial(at),
            _ => self.data[at],
        }
    }

    pub(super) fn write(&mut self, at: usize, value: u8) {
        match at {
            0x23 | 0x26 | 0x29 => {
                self.data[at + 2] ^= value;
                self.see_pins(self.now);
                return;
            }
            0x24 | 0x25 | 0x27 | 0x28 | 0x2A | 0x2B => {
                if self.data[at] == value {
                    return;
                }
                self.data[at] = value;
                self.see_pins(self.now);
                // Now it may matter what a timer does.
                if at % 3 == 0 {
                    self.settle_timers(self.now);
                    self.look_ahead();
                }
                return;
            }
            // Without a side of their own.
            0x3E | 0x4A | 0x4B | 0x5D | 0x5E => {
                self.data[at] = value;
                return;
            }
            super::SREG => {
                self.is_held |= value & !self.status & super::I != 0;
                self.status = value;
                return;
            }
            0x85 | 0x87 | 0x89 | 0x8B => {
                self.half = value;
                return;
            }
            _ => self.settle_timers(self.now),
        }
        match at {
            0x35..=0x37 => {
                let k = at - TIFR;
                let bits = u32::from(value);
                self.raised &= !((bits >> 1 & 3 | (bits & 1) << 2) << TIMERS[k]);
                if k == 1 && has(value, 5) {
                    self.drop_flag(reason::CAPTURE);
                }
            }
            PCIFR => self.raised &= !(u32::from(value & 7) << 3),
            EIFR => self.raised &= !(u32::from(value & 3) << 1),
            0x44 | 0x45 => self.set_timer(0, at - 0x44, value),
            0x80 | 0x81 => self.set_timer(1, at - 0x80, value),
            0xB0 | 0xB1 => self.set_timer(2, at - 0xB0, value),
            0x82 => {
                for which in 0..2 {
                    if has(value, 7 - which as u8) {
                        self.timers[1].force(which);
                    }
                }
            }
            0x46 => self.timers[0].count = value.into(),
            0xB2 => self.timers[2].count = value.into(),
            0x47 | 0x48 => self.set_compare(0, at - 0x47, value.into()),
            0xB3 | 0xB4 => self.set_compare(2, at - 0xB3, value.into()),
            0x84 | 0x86 | 0x88 | 0x8A => {
                let value = u16::from_le_bytes([value, self.half]);
                match at {
                    0x84 => self.timers[1].count = value,
                    0x86 => {
                        self.timers[1].capture = value;
                        self.timers[1].set_up();
                    }
                    _ => self.set_compare(1, (at - 0x88) / 2, value),
                }
            }
            EECR => self.set_eeprom(value),
            WDTCSR => self.set_watchdog(value),
            // It has to be told twice, so that nothing changes by mistake.
            CLKPR => {
                if value & 0x80 == 0 && self.data[at] & 0x80 != 0 {
                    self.slow = 1 << (value & 15).min(8);
                    for t in &mut self.timers {
                        t.slow = self.slow.into();
                    }
                }
                self.data[at] = value;
            }
            ADCSRA => self.set_sampler(value),
            ADCL | ADCH => {}
            0x4C..=0x4E | 0xB8..=0xBD | 0xC0..=0xC6 => self.write_serial(at, value),
            _ => self.data[at] = value,
        }
        if at == EICRA || at == EIMSK {
            for k in 0..2 {
                let is_low = self.data[EICRA] >> (2 * k) & 3 == 0 && !self.level(18 + k);
                if is_low && has(self.data[EIMSK], k as u8) {
                    self.raise(reason::EDGE + k as u8);
                }
            }
        }
        self.heed();
        self.see_pins(self.now);
        self.look_ahead();
    }

    fn set_timer(&mut self, k: usize, which: usize, value: u8) {
        let t = &mut self.timers[k];
        t.control[which] = value;
        t.set_up();
        if k != 1 && which == 1 {
            // Bits that act as if a compare had come, and read as zero.
            t.control[1] = value & 0x0F;
            for (which, bit) in [(0, 7), (1, 6)] {
                if has(value, bit) {
                    t.force(which);
                }
            }
        }
        let at = [0x44, 0x80, 0xB0][k] + which;
        self.data[at] = self.timers[k].control[which];
    }

    fn set_compare(&mut self, k: usize, which: usize, value: u16) {
        self.timers[k].compare[which] = value;
        self.timers[k].set_up();
        if k != 1 {
            self.data[[0x47, 0, 0xB3][k] + which] = value as u8;
        }
    }

    /// Whether its last sum went over. For tests.
    #[doc(hidden)]
    pub fn carry(&self) -> bool {
        self.status & C != 0
    }
}
