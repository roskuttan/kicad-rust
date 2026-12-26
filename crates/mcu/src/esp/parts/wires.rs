//! The part that leads a bus of two wires (I2C). It works bit by bit on the pins: what is on the bus holds
//! the wires itself, and how fast they rise is the matter of their resistors.

use super::{Parts, base, due, source};
use std::collections::VecDeque;

const CLOCK: u8 = 45;
const DATA: u8 = 46;
/// Bytes that wait, on each side.
const ROOM: usize = 32;

mod tells {
    pub const FULL: u32 = 1;
    pub const EMPTY: u32 = 1 << 1;
    pub const LOST: u32 = 1 << 2;
    pub const END: u32 = 1 << 3;
    pub const TAKEN: u32 = 1 << 5;
    pub const DONE: u32 = 1 << 7;
    pub const LATE: u32 = 1 << 8;
    pub const BEGUN: u32 = 1 << 9;
    pub const REFUSED: u32 = 1 << 10;
}

/// What it does next.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Now {
    #[default]
    Rests,
    /// Looks at the next command.
    Command,
    /// A start: both wires let go, the data wire down, the clock down.
    Start(u8),
    Stop(u8),
    /// A bit: the clock is down and the data wire is set; the clock is let go; it is up; it ends.
    Set,
    Release,
    Wait,
    Sample,
    Fall,
}

#[derive(Clone, Debug, Default)]
pub struct Wires {
    does: Now,
    command: u32,
    /// Bytes left of a command, bits done of a byte, and the byte.
    left: u32,
    bit: u32,
    byte: u32,
    /// The clock wire is held down between commands.
    holds: bool,
    waits_since: u64,
    out: VecDeque<u8>,
    into: VecDeque<u8>,
    refused: bool,
    tells: u32,
}

const WRITE: u32 = 1;
const STOP: u32 = 2;
const READ: u32 = 3;
const END: u32 = 4;
const START: u32 = 6;

impl Parts {
    fn wires_step(&self) -> f64 {
        let from = if self.has(base::CLOCKS + 0x24, 20) { super::FAST } else { 40e6 };
        let clock = self.get(base::CLOCKS + 0x24);
        let (a, b) = (f64::from(clock & 63), f64::from(clock >> 6 & 63));
        let by = f64::from((clock >> 12 & 0xFF) + 1) + if a > 0.0 { b / a } else { 0.0 };
        by * super::HZ as f64 / from
    }

    /// Ticks of what a register says, in cycles of its clock.
    fn wires_time(&self, k: u32, more: u32) -> u64 {
        let cycles = (self.get(base::WIRES + k) & 0x1FF) + more;
        (f64::from(cycles) * self.wires_step()).max(1.0) as u64
    }

    fn command(&self) -> u32 {
        self.get(base::WIRES + 0x58 + self.wires.command * 4)
    }

    fn high_time(&self) -> u64 {
        let high = self.get(base::WIRES + 0x38);
        let cycles = (high & 0x1FF) + (high >> 9 & 0x7F) + 1;
        (f64::from(cycles) * self.wires_step()) as u64
    }

    pub(super) fn wires_move(&mut self, now: u64) {
        let mut wait = 0;
        // Several steps can fall on one moment.
        while wait == 0 && self.wires.does != Now::Rests {
            wait = self.wire_step(now);
        }
        let next = if self.wires.does == Now::Rests { u64::MAX } else { now + wait };
        self.set_due(due::WIRES, next);
        self.tell_wires();
    }

    /// Does one step, and says how long it takes until the next.
    fn wire_step(&mut self, now: u64) -> u64 {
        let low = self.wires_time(0x00, 1);
        let hold = self.wires_time(0x30, 1).min(low);
        match self.wires.does {
            Now::Rests => 0,
            Now::Command => {
                if self.wires.command >= 8 {
                    self.wires.does = Now::Rests;
                    return 0;
                }
                let command = self.command();
                self.wires.left = command & 0xFF;
                match command >> 11 & 7 {
                    START => self.wires.does = Now::Start(0),
                    STOP => self.wires.does = Now::Stop(0),
                    END => {
                        self.command_done();
                        self.wires.tells |= tells::END;
                        self.wires.does = Now::Rests;
                    }
                    WRITE | READ if self.wires.left > 0 => {
                        (self.wires.bit, self.wires.byte) = (0, 0);
                        self.wires.does = Now::Set;
                    }
                    _ => self.command_done(),
                }
                0
            }
            Now::Start(0) => {
                self.wires.does = Now::Start(1);
                if self.wires.holds {
                    self.put_signal(DATA, true, now);
                    low
                } else {
                    0
                }
            }
            Now::Start(1) => {
                self.put_signal(CLOCK, true, now);
                self.wires.does = Now::Start(2);
                if self.wires.holds { self.wires_time(0x44, 1) } else { 0 }
            }
            Now::Start(2) => {
                if !self.input(DATA) || !self.input(CLOCK) {
                    // Somebody else has the bus, or holds a wire down.
                    self.wires.tells |= tells::TAKEN;
                    self.wires.does = Now::Rests;
                    self.wires.holds = false;
                    return 0;
                }
                self.put_signal(DATA, false, now);
                self.wires.does = Now::Start(3);
                self.wires_time(0x40, 1)
            }
            Now::Start(_) => {
                self.put_signal(CLOCK, false, now);
                self.wires.holds = true;
                self.wires.tells |= tells::BEGUN;
                self.command_done();
                0
            }
            Now::Stop(0) => {
                self.wires.does = Now::Stop(1);
                hold
            }
            Now::Stop(1) => {
                self.put_signal(DATA, false, now);
                self.wires.does = Now::Stop(2);
                low - hold
            }
            Now::Stop(2) => {
                self.put_signal(CLOCK, true, now);
                self.wires.does = Now::Stop(3);
                self.wires_time(0x4C, 1)
            }
            Now::Stop(3) => {
                self.put_signal(DATA, true, now);
                self.wires.does = Now::Stop(4);
                self.wires_time(0x48, 1)
            }
            Now::Stop(_) => {
                self.wires.holds = false;
                self.wires.tells |= tells::DONE;
                self.command_done();
                self.wires.does = Now::Rests;
                0
            }
            Now::Set if self.wires.bit == 0 && self.wires.byte == 0 => {
                // The byte that comes next: one bit above it says that it is there.
                let is_read = self.command() >> 11 & 7 == READ;
                self.wires.byte = 0x100
                    | if is_read {
                        0
                    } else {
                        match self.wires.out.pop_front() {
                            Some(byte) => byte.into(),
                            None => {
                                // It has nothing to send and holds the clock until it has.
                                self.wires.byte = 0;
                                return low;
                            }
                        }
                    };
                hold
            }
            Now::Set => {
                let command = self.command();
                let is_read = command >> 11 & 7 == READ;
                let level = match (self.wires.bit, is_read) {
                    (8, true) => command >> 10 & 1 != 0,
                    (8, false) | (_, true) => true,
                    (k, false) => self.wires.byte >> (7 - k) & 1 != 0,
                };
                self.put_signal(DATA, level, now);
                self.wires.does = Now::Release;
                (low - hold).max(1)
            }
            Now::Release => {
                self.put_signal(CLOCK, true, now);
                self.wires.does = Now::Wait;
                self.wires.waits_since = now;
                (self.wires_step() * 3.0) as u64
            }
            Now::Wait => {
                if self.input(CLOCK) {
                    self.wires.does = Now::Sample;
                    return self.high_time() / 2;
                }
                let limit = self.get(base::WIRES + 0x0C);
                let ticks = f64::from(1u32 << (limit & 31).min(22)) * self.wires_step();
                if limit >> 5 & 1 != 0 && (now - self.wires.waits_since) as f64 > ticks {
                    self.wires.tells |= tells::LATE;
                    self.wires.does = Now::Rests;
                    self.wires.holds = false;
                    return 0;
                }
                (self.wires_step() * 2.0) as u64
            }
            Now::Sample => {
                let level = self.input(DATA);
                let command = self.command();
                let is_read = command >> 11 & 7 == READ;
                match (self.wires.bit, is_read) {
                    (0..=7, true) => {
                        self.wires.byte |= u32::from(level) << (7 - self.wires.bit);
                    }
                    (8, false) => {
                        self.set(base::WIRES + 8, u32::from(level));
                        let should = command >> 9 & 1 != 0;
                        self.wires.refused = command >> 8 & 1 != 0 && level != should;
                    }
                    _ => {}
                }
                self.wires.does = Now::Fall;
                let high = self.high_time();
                high - high / 2
            }
            Now::Fall => {
                self.put_signal(CLOCK, false, now);
                self.wires.does = Now::Set;
                self.wires.bit += 1;
                if self.wires.bit <= 8 {
                    return hold;
                }
                if self.command() >> 11 & 7 == READ {
                    if self.wires.into.len() < ROOM {
                        self.wires.into.push_back(self.wires.byte as u8);
                    } else {
                        self.wires.tells |= tells::LOST;
                    }
                }
                (self.wires.bit, self.wires.byte) = (0, 0);
                self.wires.left -= 1;
                if self.wires.refused {
                    self.wires.refused = false;
                    self.wires.tells |= tells::REFUSED;
                    self.wires.does = Now::Stop(0);
                } else if self.wires.left == 0 {
                    self.command_done();
                }
                0
            }
        }
    }

    fn command_done(&mut self) {
        let k = self.wires.command.min(7);
        let at = base::WIRES + 0x58 + k * 4;
        self.set(at, self.get(at) | 1 << 31);
        self.wires.command = k + 1;
        self.wires.does = Now::Command;
    }

    fn tell_wires(&mut self) {
        let conf = self.get(base::WIRES + 0x18);
        let w = &mut self.wires;
        if w.into.len() as u32 > conf & 31 {
            w.tells |= tells::FULL;
        }
        if (w.out.len() as u32) < conf >> 5 & 31 {
            w.tells |= tells::EMPTY;
        }
        let told = w.tells & self.get(base::WIRES + 0x28);
        self.raise(source::WIRES, told != 0);
    }

    pub(super) fn read_wires(&mut self, k: u32) -> u32 {
        match k {
            0x08 => {
                let w = &self.wires;
                let is_busy = w.does != Now::Rests;
                self.get(base::WIRES + 8) & 1
                    | u32::from(is_busy) << 4
                    | (w.into.len() as u32) << 8
                    | (w.out.len() as u32) << 18
            }
            0x1C => {
                let byte = self.wires.into.pop_front().unwrap_or(0);
                self.tell_wires();
                byte.into()
            }
            0x20 => self.wires.tells,
            0x2C => self.wires.tells & self.get(base::WIRES + 0x28),
            _ => self.get(base::WIRES + k),
        }
    }

    pub(super) fn write_wires(&mut self, k: u32, value: u32, now: u64) {
        let at = base::WIRES + k;
        match k {
            0x04 => {
                self.set(at, value & !(1 << 5 | 3 << 10));
                if value >> 10 & 1 != 0 {
                    self.start_wires(now);
                }
                if value >> 5 & 1 != 0 && value >> 4 & 1 != 0 {
                    self.wires.command = 0;
                    self.wires.does = Now::Command;
                    self.set_due(due::WIRES, now + self.wires_step() as u64);
                }
            }
            0x18 => {
                self.set(at, value & !(3 << 12));
                if value >> 12 & 1 != 0 {
                    self.wires.into.clear();
                }
                if value >> 13 & 1 != 0 {
                    self.wires.out.clear();
                }
            }
            0x1C => {
                if self.wires.out.len() < ROOM {
                    self.wires.out.push_back(value as u8);
                }
            }
            0x24 => self.wires.tells &= !value,
            0x80 => {
                self.set(at, value & !1);
                if value & 1 != 0 {
                    // Pulses on the clock, for something that hangs.
                    self.wires.holds = false;
                }
            }
            0x08 | 0x20 | 0x2C => {}
            _ => self.set(at, value),
        }
        self.tell_wires();
    }

    pub(super) fn start_wires(&mut self, now: u64) {
        self.wires = Wires::default();
        self.set_due(due::WIRES, u64::MAX);
        self.put_signal(CLOCK, true, now);
        self.put_signal(DATA, true, now);
    }
}
