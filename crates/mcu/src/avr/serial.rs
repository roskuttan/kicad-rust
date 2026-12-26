//! What an AVR says and hears over wires: the serial port, SPI and I²C, bit by bit at its pins.

use super::io::NEVER;
use super::{Avr, reason};
use std::collections::VecDeque;

const UCSRA: usize = 0xC0;
const UCSRB: usize = 0xC1;
const UCSRC: usize = 0xC2;

/// Bits on their way, the lowest first.
#[derive(Clone, Copy, Debug)]
struct Frame {
    bits: u16,
    done: u8,
    count: u8,
    begins: u64,
    /// Cycles for each bit.
    bit: u64,
}

#[derive(Clone, Debug)]
pub(super) struct Usart {
    sending: Option<Frame>,
    waiting: Option<u16>,
    hearing: Option<Frame>,
    /// What came and is not read yet: at most two, with their errors.
    got: VecDeque<(u8, u8)>,
    /// What someone types, and when the next of it has come.
    typed: VecDeque<u8>,
    typed_at: u64,
    said: Vec<u8>,
    /// The level at the pin.
    pub line: bool,
}

impl Default for Usart {
    fn default() -> Usart {
        Usart {
            sending: None,
            waiting: None,
            hearing: None,
            got: VecDeque::new(),
            typed: VecDeque::new(),
            typed_at: NEVER,
            said: Vec::new(),
            line: true,
        }
    }
}

impl Usart {
    pub fn reset(&mut self) {
        let (said, typed) = (std::mem::take(&mut self.said), std::mem::take(&mut self.typed));
        *self = Usart { said, typed, ..Usart::default() };
    }
}

/// SPI, as the one that gives the clock.
#[derive(Clone, Debug)]
pub(super) struct Bus {
    out: u8,
    seen: u8,
    /// Edges of the clock that came.
    edges: u8,
    half: u64,
    pub next: u64,
    pub data: bool,
    pub clock: bool,
    /// The flag was read, so what is read next takes it back.
    is_flag_read: bool,
}

impl Default for Bus {
    fn default() -> Bus {
        Bus {
            out: 0,
            seen: 0,
            edges: 0,
            half: 0,
            next: NEVER,
            data: true,
            clock: false,
            is_flag_read: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Doing {
    Nothing,
    Start,
    Send,
    Hear,
    Stop,
}

/// I²C, as the one that gives the clock.
#[derive(Clone, Debug)]
pub(super) struct Wire {
    doing: Doing,
    /// Steps of a quarter of a bit that are over.
    step: u8,
    begins: u64,
    bit: u64,
    pub next: u64,
    pub data_low: bool,
    pub clock_low: bool,
    byte: u8,
    /// Whether what comes is answered.
    is_answered: bool,
    status: u8,
}

impl Default for Wire {
    fn default() -> Wire {
        Wire {
            doing: Doing::Nothing,
            step: 0,
            begins: 0,
            bit: 0,
            next: NEVER,
            data_low: false,
            clock_low: false,
            byte: 0xFF,
            is_answered: false,
            status: 0xF8,
        }
    }
}

impl Avr {
    pub(super) fn read_serial(&mut self, at: usize) -> u8 {
        let flag = |reason: u8, bit: u8| ((self.raised >> reason & 1) as u8) << bit;
        match at {
            0x4D => {
                self.bus.is_flag_read = self.raised >> reason::BUS & 1 != 0;
                self.data[at] & 1 | flag(reason::BUS, 7)
            }
            0x4E => {
                self.take_bus_flag();
                self.bus.seen
            }
            0xB9 => self.wire.status | self.data[at] & 3,
            0xBB => self.wire.byte,
            0xBC => self.data[at] & 0x7F | flag(reason::WIRE, 7),
            UCSRA => {
                let errors = self.usart.got.front().map_or(0, |g| g.1);
                self.data[at] & 3
                    | errors
                    | flag(reason::HEARD, 7)
                    | flag(reason::SENT, 6)
                    | flag(reason::EMPTY, 5)
            }
            0xC6 => {
                let byte = self.usart.got.pop_front().map_or(0, |g| g.0);
                if self.usart.got.is_empty() {
                    self.drop_flag(reason::HEARD);
                }
                byte
            }
            _ => self.data[at],
        }
    }

    pub(super) fn write_serial(&mut self, at: usize, value: u8) {
        match at {
            0x4C => {
                self.data[at] = value;
                if self.bus.next == NEVER {
                    self.bus.clock = value & 8 != 0;
                }
            }
            0x4D => self.data[at] = value & 1,
            0x4E => {
                self.take_bus_flag();
                self.begin_bus(value);
            }
            0xB9 => self.data[at] = value & 3,
            0xBB => self.wire.byte = value,
            0xBC => self.set_wire(value),
            UCSRA => {
                self.data[at] = value & 3;
                if value & 0x40 != 0 {
                    self.drop_flag(reason::SENT);
                }
            }
            UCSRB => {
                self.data[at] = value;
                if value & 0x10 == 0 {
                    self.usart.got.clear();
                    self.usart.hearing = None;
                    self.drop_flag(reason::HEARD);
                }
                // There is always room before the first one is sent.
                if self.usart.waiting.is_none() {
                    self.raise(reason::EMPTY);
                }
                self.await_typed(self.now);
            }
            0xC6 => {
                if self.data[UCSRB] & 8 == 0 {
                    return;
                }
                let ninth = u16::from(self.data[UCSRB] & 1) << 8;
                self.usart.waiting = Some(ninth | u16::from(value));
                self.drop_flag(reason::EMPTY);
                if self.usart.sending.is_none() {
                    self.send_next(self.now);
                }
            }
            _ => self.data[at] = value,
        }
    }

    // The serial port.

    /// Takes what it said since the last time.
    pub fn said(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.usart.said)
    }

    /// Types something to it. It comes as fast as its serial port is set.
    pub fn hear(&mut self, bytes: &[u8]) {
        self.usart.typed.extend(bytes);
        self.await_typed(self.now);
        self.look_ahead();
    }

    fn bit_time(&self) -> u64 {
        let rate = u64::from(self.data[0xC5] & 15) << 8 | u64::from(self.data[0xC4]);
        let by = if self.data[UCSRA] & 2 != 0 { 8 } else { 16 };
        (rate + 1) * by * u64::from(self.slow)
    }

    /// How many bits of data there are, whether an even or odd one follows, and how many ends.
    fn shape(&self) -> (u8, Option<bool>, u8) {
        let set = self.data[UCSRC];
        let size = set >> 1 & 3 | self.data[UCSRB] & 4;
        let bits = if size == 7 { 9 } else { 5 + size.min(3) };
        let parity = match set >> 4 & 3 {
            2 => Some(false),
            3 => Some(true),
            _ => None,
        };
        (bits, parity, 1 + (set >> 3 & 1))
    }

    fn send_next(&mut self, at: u64) {
        let Some(value) = self.usart.waiting.take() else { return };
        let (size, parity, ends) = self.shape();
        let value = value & ((1 << size) - 1);
        let mut bits = value << 1;
        let mut count = 1 + size;
        if let Some(is_odd) = parity {
            let is_one = (value.count_ones() % 2 == 1) != is_odd;
            bits |= u16::from(is_one) << count;
            count += 1;
        }
        for _ in 0..ends {
            bits |= 1 << count;
            count += 1;
        }
        let bit = self.bit_time();
        self.usart.sending = Some(Frame { bits, done: 0, count, begins: at, bit });
        self.usart.line = false;
        self.raise(reason::EMPTY);
    }

    fn sending_next(&self) -> u64 {
        let Some(f) = self.usart.sending else { return NEVER };
        // Its bits only matter where someone looks at the pin.
        let steps = if self.is_watched(17) { f.done + 1 } else { f.count };
        f.begins + f.bit * u64::from(steps)
    }

    fn hearing_next(&self) -> u64 {
        let Some(f) = self.usart.hearing else { return NEVER };
        f.begins + f.bit * u64::from(f.done) + f.bit / 2
    }

    pub(super) fn usart_next(&self) -> u64 {
        self.sending_next().min(self.hearing_next()).min(self.usart.typed_at)
    }

    pub(super) fn usart_step(&mut self, at: u64) {
        if self.sending_next() <= at
            && let Some(f) = &mut self.usart.sending
        {
            f.done = (((at - f.begins) / f.bit) as u8).min(f.count);
            let f = *f;
            if f.done < f.count {
                self.usart.line = f.bits >> f.done & 1 != 0;
            } else {
                self.usart.said.push((f.bits >> 1) as u8);
                (self.usart.line, self.usart.sending) = (true, None);
                if self.usart.waiting.is_some() {
                    self.send_next(at);
                } else {
                    self.raise(reason::SENT);
                }
            }
        }
        if self.hearing_next() <= at {
            self.hear_bit();
        }
        if self.usart.typed_at <= at {
            self.usart.typed_at = NEVER;
            if let Some(byte) = self.usart.typed.pop_front() {
                self.heard(byte, 0);
            }
            self.await_typed(at);
        }
    }

    fn await_typed(&mut self, at: u64) {
        let is_on = self.data[UCSRB] & 0x10 != 0;
        if !is_on || self.usart.typed.is_empty() {
            self.usart.typed_at = NEVER;
        } else if self.usart.typed_at == NEVER {
            let (size, parity, ends) = self.shape();
            let bits = 1 + size + u8::from(parity.is_some()) + ends;
            self.usart.typed_at = at + self.bit_time() * u64::from(bits);
        }
    }

    fn heard(&mut self, byte: u8, errors: u8) {
        if self.usart.got.len() < 2 {
            self.usart.got.push_back((byte, errors));
        } else if let Some(last) = self.usart.got.back_mut() {
            // Lost, as nobody read the ones before.
            last.1 |= 8;
        }
        self.raise(reason::HEARD);
    }

    /// Its line fell, so a byte begins.
    pub(super) fn hear_start(&mut self, at: u64) {
        if self.data[UCSRB] & 0x10 == 0 || self.usart.hearing.is_some() {
            return;
        }
        let (size, parity, _) = self.shape();
        let count = 2 + size + u8::from(parity.is_some());
        let bit = self.bit_time();
        self.usart.hearing = Some(Frame { bits: 0, done: 0, count, begins: at, bit });
    }

    fn hear_bit(&mut self) {
        let is_high = self.level(16);
        let (size, parity, _) = self.shape();
        let Some(f) = &mut self.usart.hearing else { return };
        if f.done == 0 && is_high {
            // Only a spike.
            self.usart.hearing = None;
            return;
        }
        f.bits |= u16::from(is_high) << f.done;
        f.done += 1;
        if f.done < f.count {
            return;
        }
        let value = f.bits >> 1 & ((1 << size) - 1);
        let mut errors = if is_high { 0 } else { 0x10 };
        if let Some(is_odd) = parity {
            let ones = (f.bits >> 1 & ((2 << size) - 1)).count_ones();
            errors |= if (ones % 2 == 1) == is_odd { 0 } else { 4 };
        }
        self.usart.hearing = None;
        self.heard(value as u8, errors);
    }

    // SPI.

    fn take_bus_flag(&mut self) {
        if std::mem::take(&mut self.bus.is_flag_read) {
            self.drop_flag(reason::BUS);
        }
    }

    fn begin_bus(&mut self, value: u8) {
        let set = self.data[0x4C];
        if set & 0x50 != 0x50 || self.bus.next != NEVER {
            return;
        }
        let by = [4, 16, 64, 128][usize::from(set & 3)] >> (self.data[0x4D] & 1);
        let is_last_first = set & 0x20 != 0;
        let bus = &mut self.bus;
        bus.half = by / 2 * u64::from(self.slow);
        bus.out = if is_last_first { value.reverse_bits() } else { value };
        (bus.edges, bus.next) = (0, self.now + bus.half);
        bus.clock = set & 8 != 0;
        if set & 4 == 0 {
            bus.data = bus.out & 0x80 != 0;
        }
        if self.watched & 0b11_1000 == 0 {
            // Nobody looks, so only its end matters.
            bus.next = self.now + bus.half * 16;
            (bus.edges, bus.out) = (15, 0);
        }
    }

    pub(super) fn bus_step(&mut self, at: u64) {
        let set = self.data[0x4C];
        let is_in = self.level(12 - 8);
        let bus = &mut self.bus;
        bus.edges += 1;
        bus.clock = (bus.edges % 2 == 1) != (set & 8 != 0);
        // Half of the edges are for looking, the others for the next bit.
        let is_late = set & 4 != 0;
        if (bus.edges % 2 == 1) != is_late {
            bus.seen = bus.seen << 1 | u8::from(is_in);
        } else if bus.edges < 16 {
            let k = if is_late { bus.edges / 2 } else { bus.edges / 2 };
            bus.data = bus.out << k & 0x80 != 0;
        }
        bus.next = at + bus.half;
        if bus.edges >= 16 {
            bus.next = NEVER;
            if set & 0x20 != 0 {
                bus.seen = bus.seen.reverse_bits();
            }
            self.raise(reason::BUS);
        }
    }

    // I²C.

    fn set_wire(&mut self, value: u8) {
        self.data[0xBC] = value & 0x75;
        if value & 4 == 0 {
            self.wire = Wire { byte: self.wire.byte, ..Wire::default() };
            self.drop_flag(reason::WIRE);
            return;
        }
        if value & 0x80 == 0 {
            return;
        }
        // Taking the flag back begins what comes next.
        self.drop_flag(reason::WIRE);
        self.wire.is_answered = value & 0x40 != 0;
        let doing = if value & 0x10 != 0 {
            Doing::Stop
        } else if value & 0x20 != 0 {
            Doing::Start
        } else {
            match self.wire.status {
                0x08 | 0x10 | 0x18 | 0x20 | 0x28 | 0x30 => Doing::Send,
                0x40 | 0x50 => Doing::Hear,
                _ => return,
            }
        };
        let shift = 2 * (self.data[0xB9] & 3);
        let bit = (16 + (2 * u64::from(self.data[0xB8]) << shift)) * u64::from(self.slow);
        let w = &mut self.wire;
        (w.doing, w.step, w.begins, w.bit) = (doing, 0, self.now, bit);
        w.next = self.now + bit / 4;
    }

    pub(super) fn wire_step(&mut self, at: u64) {
        let is_high = self.level(12);
        let w = &mut self.wire;
        w.step += 1;
        let mut ends = None;
        match (w.doing, w.step) {
            (Doing::Nothing, _) => {}
            (Doing::Start, 1) => w.data_low = false,
            (Doing::Start, 2) => w.clock_low = false,
            (Doing::Start, 3) => w.data_low = true,
            (Doing::Start, _) => {
                w.clock_low = true;
                ends = Some(if w.status == 0xF8 { 0x08 } else { 0x10 });
            }
            (Doing::Stop, 1) => w.data_low = true,
            (Doing::Stop, 2) => w.clock_low = false,
            (Doing::Stop, 3) => {
                w.data_low = false;
                (w.doing, w.status) = (Doing::Nothing, 0xF8);
                self.data[0xBC] &= !0x10;
            }
            (Doing::Stop, _) => {}
            (doing, step) => {
                let (bit, part) = ((step - 1) / 4, (step - 1) % 4);
                let is_answer = bit == 8;
                let is_ours = (doing == Doing::Send) != is_answer;
                match part {
                    0 if is_ours && is_answer => w.data_low = w.is_answered,
                    0 if is_ours => w.data_low = w.byte << bit & 0x80 == 0,
                    0 => w.data_low = false,
                    1 => w.clock_low = false,
                    3 => {
                        w.clock_low = true;
                        if doing == Doing::Hear && !is_answer {
                            w.byte = w.byte << 1 | u8::from(is_high);
                        }
                        if is_answer {
                            let heard = u8::from(is_high);
                            ends = Some(match (w.status, w.byte & 1) {
                                (0x08 | 0x10, 0) => 0x18 + 8 * heard,
                                (0x08 | 0x10, _) => 0x40 + 8 * heard,
                                (0x40 | 0x50, _) => {
                                    if w.is_answered {
                                        0x50
                                    } else {
                                        0x58
                                    }
                                }
                                _ => 0x28 + 8 * heard,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        w.next = w.begins + w.bit * u64::from(w.step + 1) / 4;
        if let Some(status) = ends {
            (w.doing, w.status) = (Doing::Nothing, status);
        }
        if w.doing == Doing::Nothing {
            w.next = NEVER;
        }
        if ends.is_some() {
            self.raise(reason::WIRE);
        }
        let _ = at;
    }
}
