//! The serial ports of an STM32, bit by bit at their pins.

use std::collections::VecDeque;

const PARITY: u32 = 1;
const FRAMING: u32 = 1 << 1;
const OVERRUN: u32 = 1 << 3;
const IDLE: u32 = 1 << 4;
const HEARD: u32 = 1 << 5;
const SENT: u32 = 1 << 6;
const EMPTY: u32 = 1 << 7;

#[derive(Clone, Copy, Debug)]
struct Frame {
    /// The first bit is the lowest one.
    bits: u32,
    /// Twice the length in bits, because half of a stop bit is possible.
    halves: u32,
    begun: u64,
    value: u16,
}

#[derive(Clone, Debug)]
pub(super) struct Serial {
    status: u32,
    divider: u32,
    controls: [u32; 3],
    guard: u32,
    pub slow: u64,
    /// The status was read, so what is read or written next clears some of it.
    was_read: bool,
    waits: Option<u16>,
    sends: Option<Frame>,
    /// It sends nothing for a while after it was switched on.
    quiet: u64,
    data: u16,
    /// What comes in: when it began, how many bits there are, and which.
    hears: Option<(u64, u32, u32)>,
    level: bool,
    idle: Option<u64>,
    pub typed: VecDeque<u8>,
    typing: Option<(u64, u8)>,
    pub said: Vec<u8>,
    /// Somebody looks at the pin that it sends on.
    pub is_watched: bool,
    /// Bits of what it sends that are at the pin by now.
    passed: u64,
}

impl Default for Serial {
    fn default() -> Serial {
        Serial {
            status: SENT | EMPTY,
            divider: 0,
            controls: [0; 3],
            guard: 0,
            slow: 1,
            was_read: false,
            waits: None,
            sends: None,
            quiet: 0,
            data: 0,
            hears: None,
            level: true,
            idle: None,
            typed: VecDeque::new(),
            typing: None,
            said: Vec::new(),
            is_watched: false,
            passed: 0,
        }
    }
}

impl Serial {
    fn sends_on(&self) -> bool {
        self.controls[0] & 0x2008 == 0x2008
    }

    pub fn hears_on(&self) -> bool {
        self.controls[0] & 0x2004 == 0x2004
    }

    fn bit(&self) -> u64 {
        u64::from(self.divider.max(16)) * self.slow
    }

    /// Bits between the first and the stop.
    fn width(&self) -> u32 {
        if self.controls[0] & 1 << 12 != 0 { 9 } else { 8 }
    }

    fn has_parity(&self) -> bool {
        self.controls[0] & 1 << 10 != 0
    }

    fn halves(&self) -> u32 {
        let stop = [2, 1, 4, 3][(self.controls[1] >> 12 & 3) as usize];
        2 + self.width() * 2 + stop
    }

    fn length(&self) -> u64 {
        self.bit() * u64::from(self.halves()) / 2
    }

    fn parity(&self, value: u32) -> u32 {
        (value.count_ones() + (self.controls[0] >> 9 & 1)) & 1
    }

    fn begin(&mut self, value: u16, now: u64) {
        let width = self.width();
        let mut bits = u32::from(value) & ((1 << width) - 1);
        if self.has_parity() {
            bits &= (1 << (width - 1)) - 1;
            bits |= self.parity(bits) << (width - 1);
        }
        let begun = now.max(self.quiet);
        self.sends = Some(Frame {
            bits: bits << 1 | !0 << (width + 1),
            halves: self.halves(),
            begun,
            value,
        });
        self.status |= EMPTY;
    }

    /// The level that it gives to its pin.
    pub fn output(&self, now: u64) -> Option<bool> {
        if !self.sends_on() {
            return None;
        }
        let Some(f) = self.sends else { return Some(true) };
        let k = now.checked_sub(f.begun).map(|c| c / self.bit());
        Some(k.is_none_or(|k| k > 10 || f.bits >> k & 1 != 0))
    }

    pub fn next(&self) -> u64 {
        let mut next = u64::MAX;
        if let Some(f) = self.sends {
            let bit = self.bit();
            next = f.begun + bit * u64::from(f.halves) / 2;
            if self.is_watched {
                next = next.min(f.begun + self.passed * bit);
            }
        }
        if let Some((begun, count, _)) = self.hears {
            next = next.min(begun + self.bit() / 2 + self.bit() * u64::from(count));
        }
        next.min(self.typing.map_or(u64::MAX, |t| t.0)).min(self.idle.unwrap_or(u64::MAX))
    }

    /// Does what is due.
    pub fn look(&mut self, now: u64) {
        if let Some(f) = self.sends {
            let bit = self.bit();
            self.passed = now.checked_sub(f.begun).map_or(0, |c| c / bit + 1);
            if f.begun + bit * u64::from(f.halves) / 2 <= now {
                self.said.push(f.value as u8);
                self.sends = None;
                self.passed = 0;
                match self.waits.take() {
                    Some(value) => self.begin(value, now),
                    None => self.status |= SENT,
                }
            }
        }
        if let Some((begun, count, bits)) = self.hears
            && begun + self.bit() / 2 + self.bit() * u64::from(count) <= now
        {
            let bits = bits | u32::from(self.level) << count;
            if count == 0 && self.level {
                // Only a short disturbance.
                self.hears = None;
            } else if count > self.width() {
                self.hears = None;
                self.take((bits >> 1) as u16 & ((1 << self.width()) - 1), self.level, now);
            } else {
                self.hears = Some((begun, count + 1, bits));
            }
        }
        if let Some((_, byte)) = self.typing.filter(|t| t.0 <= now) {
            self.typing = None;
            let parity = if self.has_parity() { self.parity(byte.into()) << 8 } else { 0 };
            self.take(u16::from(byte) | parity as u16, true, now);
        }
        if self.idle.is_some_and(|at| at <= now) {
            self.idle = None;
            self.status |= IDLE;
        }
        self.listen(now);
    }

    /// Begins with what somebody typed.
    pub fn listen(&mut self, now: u64) {
        if self.typing.is_none()
            && self.hears_on()
            && let Some(byte) = self.typed.pop_front()
        {
            self.idle = None;
            self.typing = Some((now + self.length(), byte));
        }
    }

    fn take(&mut self, value: u16, stop: bool, now: u64) {
        self.idle = Some(now + self.length());
        if self.status & HEARD != 0 {
            self.status |= OVERRUN;
            return;
        }
        if self.has_parity() {
            let low = u32::from(value) & ((1 << (self.width() - 1)) - 1);
            if self.parity(low) != u32::from(value) >> (self.width() - 1) & 1 {
                self.status |= PARITY;
            }
        }
        self.data = value;
        self.status |= HEARD | if stop { 0 } else { FRAMING };
    }

    /// The level at the pin that it hears on.
    pub fn see(&mut self, level: bool, now: u64) {
        if self.level && !level && self.hears.is_none() && self.hears_on() {
            self.hears = Some((now, 0, 0));
            self.idle = None;
        }
        self.level = level;
    }

    pub fn read(&mut self, at: u32) -> u32 {
        match at {
            0x00 => {
                self.was_read = true;
                self.status
            }
            0x04 => {
                self.status &= !HEARD;
                if std::mem::take(&mut self.was_read) {
                    self.status &= !(OVERRUN | IDLE | FRAMING | PARITY | 1 << 2);
                }
                self.data.into()
            }
            0x08 => self.divider,
            0x0C..=0x14 => self.controls[(at as usize - 0x0C) / 4],
            0x18 => self.guard,
            _ => 0,
        }
    }

    pub fn write(&mut self, at: u32, value: u32, now: u64) {
        match at {
            0x00 => self.status &= value | !(SENT | HEARD | 0x300),
            0x04 if self.sends_on() => {
                if std::mem::take(&mut self.was_read) {
                    self.status &= !SENT;
                }
                let value = (value & 0x1FF) as u16;
                if self.sends.is_none() {
                    self.begin(value, now);
                } else {
                    self.waits = Some(value);
                    self.status &= !EMPTY;
                }
            }
            0x08 => self.divider = value & 0xFFFF,
            0x0C..=0x14 => {
                let was_on = self.sends_on();
                self.controls[(at as usize - 0x0C) / 4] = value & 0xFFFF;
                if self.sends_on() && !was_on {
                    self.quiet = now + self.length();
                }
                if !self.hears_on() {
                    self.hears = None;
                }
                self.listen(now);
            }
            0x18 => self.guard = value & 0xFFFF,
            _ => {}
        }
    }

    pub fn asks(&self) -> bool {
        // The bits for interrupts stand below their flags, but the overrun belongs to what is heard.
        let [one, _, three] = self.controls;
        let flags = self.status;
        flags & one & (IDLE | HEARD | SENT | EMPTY) != 0
            || flags & OVERRUN != 0 && one & HEARD != 0
            || flags & PARITY != 0 && one & 1 << 8 != 0
            || flags & (OVERRUN | FRAMING) != 0 && three & 1 != 0 && three & 1 << 6 != 0
    }

    /// Whether it wants a transfer: out, and in.
    pub fn transfers(&self) -> (bool, bool) {
        let three = self.controls[2];
        let sends = three & 1 << 7 != 0 && self.sends_on() && self.status & EMPTY != 0;
        (sends, three & 1 << 6 != 0 && self.status & HEARD != 0)
    }
}
