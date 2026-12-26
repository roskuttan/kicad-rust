//! The serial port behind the USB pins. A computer is taken to be there, as when the board is plugged in.

use super::{HZ, Parts, base, due, source};
use std::collections::VecDeque;

/// Bytes of a packet.
const ROOM: usize = 64;
/// A computer asks for the next packet after about this long, and gives one each millisecond the time.
const ASKS: u64 = HZ / 20_000;
const FRAME: u64 = HZ / 1000;

mod tells {
    pub const TIME: u32 = 1 << 1;
    pub const CAME: u32 = 1 << 2;
    pub const EMPTY: u32 = 1 << 3;
}

#[derive(Clone, Default, Debug)]
pub struct Usb {
    out: VecDeque<u8>,
    /// The packet is closed and goes at this moment.
    goes: Option<u64>,
    into: VecDeque<u8>,
    typed: VecDeque<u8>,
    comes: Option<u64>,
    tells: u32,
    /// The time is only told by itself while the program listens to it.
    time: Option<u64>,
    /// When the program put away the last one.
    told: u64,
    /// A line that isn't at its end.
    line: Vec<u8>,
    /// Lines that may still come over the other port.
    lines: VecDeque<Vec<u8>>,
    /// The program said something here that it didn't say on the other port.
    pub is_console: bool,
}

impl Parts {
    fn plan_usb(&mut self) {
        let u = &self.usb;
        let at = [u.goes, u.comes, u.time].into_iter().flatten().min().unwrap_or(u64::MAX);
        self.set_due(due::USB, at);
    }

    pub(super) fn usb_moves(&mut self, now: u64) {
        if self.usb.goes.is_some_and(|g| g <= now) {
            self.usb.goes = None;
            self.usb.tells |= tells::EMPTY;
            for byte in std::mem::take(&mut self.usb.out) {
                self.usb.line.push(byte);
                if byte == b'\n' {
                    let line = std::mem::take(&mut self.usb.line);
                    self.usb.lines.push_back(line);
                }
            }
        }
        if self.usb.comes.is_some_and(|c| c <= now) {
            let u = &mut self.usb;
            u.comes = None;
            if u.into.is_empty() {
                let count = u.typed.len().min(ROOM);
                u.into.extend(u.typed.drain(..count));
                u.tells |= tells::CAME;
            }
            if !u.typed.is_empty() {
                u.comes = Some(now + ASKS);
            }
        }
        if self.usb.time.is_some_and(|t| t <= now) {
            self.usb.tells |= tells::TIME;
            self.usb.time = Some(now + FRAME);
        }
        self.tell_usb();
        self.plan_usb();
    }

    /// Lines of this port that the other one didn't have.
    pub(super) fn usb_says(&mut self) {
        if !self.is_quiet() {
            return;
        }
        while let Some(line) = self.usb.lines.pop_front() {
            let had = self.said.len();
            self.says(&line);
            self.usb.is_console |= self.said.len() != had;
        }
        if self.usb.is_console && self.usb.goes.is_none() {
            let line = std::mem::take(&mut self.usb.line);
            self.said.extend(line);
        }
    }

    pub(super) fn type_to_usb(&mut self, bytes: &[u8], now: u64) {
        self.usb.typed.extend(bytes);
        self.usb.comes.get_or_insert(now + ASKS);
        self.plan_usb();
    }

    fn tell_usb(&mut self) {
        let is_on = self.usb.tells & self.get(base::USB + 0x10) != 0;
        self.raise(source::USB, is_on);
    }

    pub(super) fn read_usb(&mut self, k: u32, now: u64) -> u32 {
        match k {
            0x00 => {
                let byte = self.usb.into.pop_front().unwrap_or(0);
                byte.into()
            }
            0x04 => {
                let has_room = self.usb.goes.is_none() && self.usb.out.len() < ROOM;
                u32::from(has_room) << 1 | u32::from(!self.usb.into.is_empty()) << 2
            }
            0x08 => {
                if now / FRAME != self.usb.told / FRAME {
                    self.usb.tells |= tells::TIME;
                }
                self.usb.tells
            }
            0x0C => self.usb.tells & self.get(base::USB + 0x10),
            0x24 => (now / FRAME) as u32 & 0x7FF,
            _ => self.get(base::USB + k),
        }
    }

    pub(super) fn write_usb(&mut self, k: u32, value: u32, now: u64) {
        match k {
            0x00 => {
                if self.usb.goes.is_none() && self.usb.out.len() < ROOM {
                    self.usb.out.push_back(value as u8);
                    if self.usb.out.len() == ROOM {
                        self.usb.goes = Some(now + ASKS);
                    }
                }
            }
            0x04 if value & 1 != 0 => {
                self.usb.goes.get_or_insert(now + ASKS);
            }
            0x14 => {
                self.usb.tells &= !value;
                if value & tells::TIME != 0 {
                    self.usb.told = now;
                }
            }
            0x10 => {
                self.set(base::USB + k, value);
                self.usb.time = (value & tells::TIME != 0).then_some(now + FRAME - now % FRAME);
            }
            _ => self.set(base::USB + k, value),
        }
        self.tell_usb();
        self.plan_usb();
    }

    pub(super) fn start_usb(&mut self) {
        let (typed, line, lines) = (
            std::mem::take(&mut self.usb.typed),
            std::mem::take(&mut self.usb.line),
            std::mem::take(&mut self.usb.lines),
        );
        self.usb = Usb { typed, line, lines, tells: tells::EMPTY, ..Usb::default() };
    }
}
