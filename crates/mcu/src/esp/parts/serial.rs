//! The two serial ports.

use super::{FAST, HZ, Parts, base, due, source};
use std::collections::VecDeque;

/// Bytes that wait, on each side.
const ROOM: usize = 128;
/// The numbers of the signals of the first port, and how far those of the second are away.
const LINE: u8 = 6;
const NEXT: u8 = 3;

/// What the port tells of.
mod tells {
    pub const FULL: u32 = 1;
    pub const EMPTY: u32 = 1 << 1;
    pub const PARITY: u32 = 1 << 2;
    pub const FRAME: u32 = 1 << 3;
    pub const LOST: u32 = 1 << 4;
    pub const BREAK: u32 = 1 << 7;
    pub const QUIET: u32 = 1 << 8;
    pub const DONE: u32 = 1 << 14;
}

#[derive(Clone, Default, Debug)]
pub struct Serial {
    out: VecDeque<u8>,
    /// The byte on its way: its bits from the lowest on, how many are left, and when the next begins.
    sends: Option<(u32, u32, u64)>,
    into: VecDeque<u8>,
    /// The byte that comes in: what came of it, how many bits are left, when to look again.
    comes: Option<(u32, u32, u64)>,
    /// Typed by a person, and when the next one is there.
    typed: VecDeque<u8>,
    typed_at: u64,
    /// When it has been quiet for long enough to say so.
    quiet_at: u64,
    tells: u32,
    level: bool,
}

impl Parts {
    fn port(which: usize) -> u32 {
        base::UART + which as u32 * 0x1000
    }

    /// Ticks of a bit.
    fn bit(&self, which: usize) -> f64 {
        let at = Self::port(which);
        let clock = self.get(base::CLOCKS + 4 + which as u32 * 0x0C);
        let from = match clock >> 20 & 3 {
            1 => 80e6,
            2 => FAST,
            _ => 40e6,
        };
        let (a, b) = (f64::from(clock & 63), f64::from(clock >> 6 & 63));
        let by = f64::from((clock >> 12 & 0xFF) + 1) + if a > 0.0 { b / a } else { 0.0 };
        let div = self.get(at + 0x14);
        let div = f64::from(div & 0xFFF) + f64::from(div >> 20 & 15) / 16.0;
        div.max(1.0) * by * HZ as f64 / from
    }

    /// Bits of a byte, whether there is one for the parity, and those that end it.
    fn shape(&self, which: usize) -> (u32, bool, u32) {
        let conf = self.get(Self::port(which) + 0x20);
        let stops = if conf >> 4 & 3 == 3 { 2 } else { 1 };
        ((conf >> 2 & 3) + 5, conf >> 1 & 1 != 0, stops)
    }

    fn parity(&self, which: usize, byte: u8) -> u32 {
        (byte.count_ones() + self.get(Self::port(which) + 0x20)) & 1
    }

    pub(super) fn see_serials(&mut self, now: u64) {
        for k in 0..2 {
            self.plan_serial(k, now);
        }
    }

    fn plan_serial(&mut self, which: usize, now: u64) {
        let s = &self.serials[which];
        let mut at = u64::MAX;
        for next in [s.sends.map(|s| s.2), s.comes.map(|c| c.2)].into_iter().flatten() {
            at = at.min(next);
        }
        if !s.typed.is_empty() {
            at = at.min(s.typed_at);
        }
        if s.quiet_at != 0 {
            at = at.min(s.quiet_at);
        }
        self.set_due(due::SERIAL + which, at.max(now.min(at)));
    }

    /// Takes the next byte that waits and sends it.
    fn send_next(&mut self, which: usize, at: u64) {
        let (bits, has_parity, stops) = self.shape(which);
        let is_seen = self.is_listened(LINE + which as u8 * NEXT);
        let step = self.bit(which);
        let Some(byte) = self.serials[which].out.pop_front() else {
            self.serials[which].sends = None;
            self.serials[which].tells |= tells::DONE;
            return;
        };
        let byte = byte & (0xFF >> (8 - bits));
        let mut line = u32::from(byte) << 1;
        let mut count = 1 + bits;
        if has_parity {
            line |= self.parity(which, byte) << count;
            count += 1;
        }
        line |= 3 << count;
        count += stops;
        if self.has(Self::port(which) + 0x20, 12) {
            // It hears itself.
            self.take(which, byte, at);
        }
        if which == 0 {
            self.says_byte(byte);
        }
        if is_seen {
            self.serials[which].sends = Some((line, count, at));
            self.send_bit(which, at);
        } else {
            // Nobody looks at the line, so only the end of the byte matters.
            let ends = at + (step * f64::from(count)) as u64;
            self.serials[which].sends = Some((1, 0, ends));
        }
    }

    fn send_bit(&mut self, which: usize, at: u64) {
        let step = self.bit(which);
        let s = &mut self.serials[which];
        if let Some((line, left, next)) = &mut s.sends
            && *left > 0
        {
            let level = *line & 1 != 0;
            *line >>= 1;
            *left -= 1;
            *next = at + step as u64;
            // Bits that don't change the line need no stop of their own.
            while *left > 0 && (*line & 1 != 0) == level {
                *line >>= 1;
                *left -= 1;
                *next += step as u64;
            }
            s.level = level;
            self.put_signal(LINE + which as u8 * NEXT, level, at);
        }
    }

    /// A byte has come in.
    fn take(&mut self, which: usize, byte: u8, now: u64) {
        let conf = self.get(Self::port(which) + 0x64);
        let quiet = (self.bit(which) * f64::from(conf >> 2 & 0x3FF)) as u64;
        let s = &mut self.serials[which];
        if s.into.len() < ROOM {
            s.into.push_back(byte);
        } else {
            s.tells |= tells::LOST;
        }
        s.quiet_at = if conf & 1 != 0 { now + quiet.max(1) } else { 0 };
    }

    pub(super) fn serial_moves(&mut self, which: usize, now: u64) {
        if let Some((_, left, at)) = self.serials[which].sends
            && at <= now
        {
            if left > 0 { self.send_bit(which, at) } else { self.send_next(which, at) }
        }
        if let Some((_, _, at)) = self.serials[which].comes
            && at <= now
        {
            self.hear_bit(which, at);
        }
        if !self.serials[which].typed.is_empty() && self.serials[which].typed_at <= now {
            // As over a wire: no faster than its bits, and it waits if there is no room.
            let step = (self.bit(which) * 10.0) as u64;
            let s = &mut self.serials[which];
            s.typed_at = now + step;
            if s.into.len() < ROOM
                && let Some(byte) = s.typed.pop_front()
            {
                self.take(which, byte, now);
            }
        }
        let s = &mut self.serials[which];
        if s.quiet_at != 0 && s.quiet_at <= now {
            s.quiet_at = 0;
            if !s.into.is_empty() {
                s.tells |= tells::QUIET;
            }
        }
        self.tell_serial(which);
        self.plan_serial(which, now);
    }

    /// Looks at a pin in the middle of a bit that comes in.
    fn hear_bit(&mut self, which: usize, at: u64) {
        let (bits, has_parity, _) = self.shape(which);
        let level = self.input(LINE + which as u8 * NEXT);
        let step = self.bit(which) as u64;
        let whole = 1 + bits + u32::from(has_parity) + 1;
        let Some((mut line, left, _)) = self.serials[which].comes else { return };
        let k = whole - left;
        line |= u32::from(level) << k;
        if k == 0 && level {
            // It was too short for a beginning.
            self.serials[which].comes = None;
            return;
        }
        if left > 1 {
            self.serials[which].comes = Some((line, left - 1, at + step));
            return;
        }
        self.serials[which].comes = None;
        let byte = (line >> 1) as u8 & (0xFF >> (8 - bits));
        if !level {
            let is_break = line == 0;
            self.serials[which].tells |= if is_break { tells::BREAK } else { tells::FRAME };
        }
        if has_parity && line >> (1 + bits) & 1 != self.parity(which, byte) {
            self.serials[which].tells |= tells::PARITY;
        }
        self.take(which, byte, at);
    }

    /// The line of an input has changed.
    pub(super) fn serial_hears(&mut self, which: usize, level: bool, now: u64) {
        if !level && self.serials[which].comes.is_none() {
            let (bits, has_parity, _) = self.shape(which);
            let whole = 1 + bits + u32::from(has_parity) + 1;
            let half = (self.bit(which) / 2.0) as u64;
            self.serials[which].comes = Some((0, whole, now + half));
            self.plan_serial(which, now);
        }
    }

    pub(super) fn type_to_serial(&mut self, bytes: &[u8], now: u64) {
        let s = &mut self.serials[0];
        s.typed.extend(bytes);
        s.typed_at = s.typed_at.max(now);
        self.plan_serial(0, now);
    }

    pub(super) fn is_quiet(&self) -> bool {
        self.serials[0].sends.is_none()
    }

    fn tell_serial(&mut self, which: usize) {
        let at = Self::port(which);
        let conf = self.get(at + 0x24);
        let s = &mut self.serials[which];
        if s.into.len() as u32 >= (conf & 0xFF).max(1) {
            s.tells |= tells::FULL;
        }
        if s.out.len() as u32 <= conf >> 8 & 0xFF {
            s.tells |= tells::EMPTY;
        }
        let is_on = s.tells & self.get(at + 0x0C) != 0;
        self.raise(source::UART + which as u8, is_on);
    }

    pub(super) fn read_serial(&mut self, which: usize, k: u32, now: u64) -> u32 {
        let at = Self::port(which);
        match k {
            0x00 => {
                let byte = self.serials[which].into.pop_front().unwrap_or(0);
                self.tell_serial(which);
                self.plan_serial(which, now);
                byte.into()
            }
            0x04 => self.serials[which].tells,
            0x08 => self.serials[which].tells & self.get(at + 0x0C),
            0x1C => {
                let s = &self.serials[which];
                let hears = u32::from(self.input(LINE + which as u8 * NEXT));
                (s.into.len() as u32).min(255)
                    | hears << 15
                    | (s.out.len() as u32) << 16
                    | 0xE000_4000
            }
            0x70 => u32::from(self.serials[which].sends.is_some()) << 4,
            0x90 => 0x0A,
            0x98 => 0,
            _ => self.get(at + k),
        }
    }

    pub(super) fn write_serial(&mut self, which: usize, k: u32, value: u32, now: u64) {
        let at = Self::port(which);
        match k {
            0x00 => {
                let s = &mut self.serials[which];
                if s.out.len() < ROOM {
                    s.out.push_back(value as u8);
                }
                if s.sends.is_none() {
                    self.send_next(which, now);
                }
                self.plan_serial(which, now);
            }
            0x10 => self.serials[which].tells &= !value,
            0x20 => {
                self.set(at + k, value);
                let s = &mut self.serials[which];
                if value >> 22 & 1 != 0 {
                    s.into.clear();
                }
                if value >> 23 & 1 != 0 {
                    s.out.clear();
                }
                // It sends nothing but holds the line, as long as the program wants.
                let level = value >> 6 & 1 == 0;
                self.put_signal(LINE + which as u8 * NEXT, level, now);
            }
            _ => self.set(at + k, value),
        }
        self.tell_serial(which);
    }

    pub(super) fn start_serials(&mut self, now: u64) {
        for k in 0..2 {
            let typed = std::mem::take(&mut self.serials[k].typed);
            self.serials[k] = Serial { typed, typed_at: now, ..Serial::default() };
            self.put_signal(LINE + k as u8 * NEXT, true, now);
            self.plan_serial(k, now);
        }
    }

    /// A moment that a wave of so many cycles takes, for the tests of the speed.
    pub fn serial_hz(&self, which: usize) -> f64 {
        HZ as f64 / self.bit(which)
    }
}

