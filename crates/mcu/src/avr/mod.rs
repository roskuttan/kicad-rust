//! An ATmega328P and its smaller relatives: the instructions with their cycles, the pins, timers,
//! serial port, converter, interrupts and sleep.
//!
//! It runs ahead of the circuit around it until one of its pins changes or it has to know a voltage.
//! It is small and quick to copy, so that whoever runs it can go back if an input changes meanwhile.

mod io;
mod ops;
mod serial;
mod timer;

use io::{Eeprom, Sampler, Watchdog};
use ops::{Op, decode, is_long};
use serial::{Bus, Usart, Wire};
use std::sync::Arc;
use timer::Timer;

/// Registers, their neighbours, and the memory.
const DATA: usize = 0x900;
const SPL: usize = 0x5D;
const SPH: usize = 0x5E;
const SREG: usize = 0x5F;

// The bits of the status.
const C: u8 = 1;
const Z: u8 = 2;
const N: u8 = 4;
const V: u8 = 8;
const S: u8 = 16;
const H: u8 = 32;
const T: u8 = 64;
const I: u8 = 128;

/// What a pin does.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Pin {
    #[default]
    Free,
    /// Only a weak resistor to the supply is on.
    Up,
    Low,
    High,
}

/// What a voltage is asked of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// A pin, from 0 on: `ADC0` to `ADC7`.
    Pin(u8),
    /// The sensor inside for the temperature.
    Warmth,
    /// 1.1 V, made inside.
    Band,
    Ground,
}

/// What a voltage is compared with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reference {
    /// The pin `AREF`.
    Outside,
    Supply,
    /// 1.1 V, made inside.
    Band,
}

/// Why it stopped.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stop {
    /// It got to where it should.
    Time,
    /// A pin does something else.
    Pins,
    /// It has to know a voltage now: [`Avr::give`].
    Sample(Source, Reference),
}

/// A program, ready to run.
#[derive(Debug)]
struct Program {
    words: Vec<u16>,
    ops: Vec<Op>,
}

/// Places of interrupts, as in the table of the data sheet, from 1 on.
mod reason {
    pub const EDGE: u8 = 1;
    pub const CHANGE: u8 = 3;
    pub const WATCHDOG: u8 = 6;
    pub const TIMER2: u8 = 7;
    pub const CAPTURE: u8 = 10;
    pub const TIMER1: u8 = 11;
    pub const TIMER0: u8 = 14;
    pub const BUS: u8 = 17;
    pub const HEARD: u8 = 18;
    pub const EMPTY: u8 = 19;
    pub const SENT: u8 = 20;
    pub const SAMPLE: u8 = 21;
    pub const EEPROM: u8 = 22;
    pub const WIRE: u8 = 24;
}

/// Pins are counted from `PB0`: port B has 0 to 7, port C 8 to 15, port D 16 to 23.
#[derive(Clone, Debug)]
pub struct Avr {
    program: Arc<Program>,
    data: Box<[u8; DATA]>,
    pc: u16,
    status: u8,
    /// Cycles of the quartz since the start.
    now: u64,
    /// For each cycle of the processor so many of the quartz pass, by its own divider.
    slow: u8,
    /// When something inside happens next.
    next: u64,
    /// Clock cycles in a second.
    hz: f64,
    /// The clock is off, and so are the timers.
    is_frozen: bool,
    /// When the pins changed last. An instruction may run a little past it.
    changed: u64,
    /// The upper half of what is written or read in two parts.
    half: u8,
    /// Interrupts that happened, and those that are listened to, a bit for each.
    raised: u32,
    heeded: u32,
    /// One more instruction runs before any interrupt.
    is_held: bool,
    sleeps: bool,
    timers: [Timer; 3],
    usart: Usart,
    sampler: Sampler,
    eeprom: Eeprom,
    watchdog: Watchdog,
    bus: Bus,
    wire: Wire,
    /// The levels that others make, those that it sees, and what its pins do. A byte for each port.
    around: [u8; 3],
    levels: [u8; 3],
    pins: [Pin; 24],
    watched: u32,
    stop: Option<Stop>,
    /// Something that isn't known here, at an address in bytes.
    pub trouble: Option<u32>,
}

impl Avr {
    /// `flash` is the program, in bytes from the start on. `hz` is the clock.
    pub fn new(flash: &[u8], hz: f64) -> Avr {
        let mut words: Vec<u16> = flash
            .chunks(2)
            .map(|b| u16::from_le_bytes([b[0], b.get(1).copied().unwrap_or(0xFF)]))
            .collect();
        words.resize(0x4000, 0xFFFF);
        let next = |i: usize| words.get(i + 1).copied().unwrap_or(0xFFFF);
        let ops = (0..words.len()).map(|i| decode(words[i], next(i))).collect();
        let mut avr = Avr {
            program: Arc::new(Program { words, ops }),
            data: Box::new([0; DATA]),
            pc: 0,
            status: 0,
            now: 0,
            slow: 1,
            next: u64::MAX,
            hz,
            is_frozen: false,
            changed: 0,
            half: 0,
            raised: 0,
            heeded: 0,
            is_held: false,
            sleeps: false,
            timers: [Timer::new(false, false), Timer::new(true, false), Timer::new(false, true)],
            usart: Usart::default(),
            sampler: Sampler::default(),
            eeprom: Eeprom::default(),
            watchdog: Watchdog::default(),
            bus: Bus::default(),
            wire: Wire::default(),
            around: [0; 3],
            levels: [0; 3],
            pins: [Pin::Free; 24],
            watched: 0,
            stop: None,
            trouble: None,
        };
        avr.reset(1);
        avr
    }

    /// Begins again. What is in the memory stays, and so does the time. `why` is the bit in `MCUSR`.
    pub fn reset(&mut self, why: u8) {
        self.data[0x20..0x100].fill(0);
        self.data[0x54] = why;
        let end = DATA as u16 - 1;
        [self.data[SPL], self.data[SPH]] = end.to_le_bytes();
        (self.pc, self.status, self.slow) = (0, 0, 1);
        (self.raised, self.heeded) = (0, 0);
        (self.is_held, self.sleeps, self.is_frozen) = (false, false, false);
        self.timers =
            [Timer::new(false, false), Timer::new(true, false), Timer::new(false, true)];
        self.usart.reset();
        self.sampler = Sampler::default();
        self.eeprom.reset();
        self.watchdog = Watchdog::default();
        self.bus = Bus::default();
        self.wire = Wire::default();
        self.data[0xB9] = 0xF8;
        self.data[0xBB] = 0xFF;
        (self.data[0xC0], self.data[0xC2]) = (0x20, 0x06);
        for t in &mut self.timers {
            t.skip(self.now);
        }
        self.see_pins(self.now);
        self.look_ahead();
    }

    /// Cycles of the clock since the start.
    pub fn now(&self) -> u64 {
        self.now
    }

    /// Lets time pass without it, as while it is held in reset.
    pub fn skip_to(&mut self, now: u64) {
        self.now = self.now.max(now);
        for t in &mut self.timers {
            t.skip(self.now);
        }
        self.look_ahead();
    }

    /// The cycle at which its pins changed last.
    pub fn changed(&self) -> u64 {
        self.changed
    }

    /// Pins that are joined to something, a bit for each. Others change without a stop.
    pub fn watch(&mut self, pins: u32) {
        self.watched = pins;
        self.see_levels(self.now);
        self.look_ahead();
    }

    pub fn pin(&self, pin: usize) -> Pin {
        self.pins[pin]
    }

    /// What the program has written to a place in its memory.
    pub fn memory(&self, at: usize) -> u8 {
        self.data[at]
    }

    pub fn register(&self, r: usize) -> u8 {
        self.data[r]
    }

    /// Where it is, in bytes.
    pub fn place(&self) -> u32 {
        u32::from(self.pc) * 2
    }

    /// Whether it does nothing until something wakes it.
    pub fn sleeps(&self) -> bool {
        self.sleeps
    }

    /// Runs until a cycle, or until the world around it has to know something.
    pub fn run(&mut self, until: u64) -> Stop {
        loop {
            if let Some(stop) = self.stop.take() {
                return stop;
            }
            if self.now >= self.next {
                self.look_inside();
                continue;
            }
            if self.now >= until {
                return Stop::Time;
            }
            let waits = self.raised & self.heeded;
            // While interrupts are off nothing wakes it.
            if waits != 0 && self.status & I != 0 {
                if self.sleeps && self.may_wake(waits) {
                    self.wake();
                }
                if !self.is_held && !self.sleeps {
                    self.interrupt(waits.trailing_zeros() as u8);
                    continue;
                }
            }
            self.is_held = false;
            if self.sleeps {
                self.now = self.next.min(until).max(self.now);
                continue;
            }
            self.step();
        }
    }

    fn interrupt(&mut self, reason: u8) {
        self.answered(reason);
        self.push_place();
        self.status &= !I;
        self.pc = u16::from(reason) * 2;
        self.now += 4 * u64::from(self.slow);
    }

    // The memory.

    fn pair(&self, r: u8) -> u16 {
        u16::from_le_bytes([self.data[r as usize], self.data[r as usize + 1]])
    }

    fn set_pair(&mut self, r: u8, value: u16) {
        let [low, high] = value.to_le_bytes();
        (self.data[r as usize], self.data[r as usize + 1]) = (low, high);
    }

    fn load(&mut self, at: u16) -> u8 {
        let at = at as usize;
        if (0x20..0x100).contains(&at) {
            return self.read(at);
        }
        self.data.get(at).copied().unwrap_or(0)
    }

    fn store(&mut self, at: u16, value: u8) {
        let at = at as usize;
        if (0x20..0x100).contains(&at) {
            self.write(at, value);
        } else if let Some(place) = self.data.get_mut(at) {
            *place = value;
        }
    }

    fn push(&mut self, value: u8) {
        let at = u16::from_le_bytes([self.data[SPL], self.data[SPH]]);
        self.store(at, value);
        [self.data[SPL], self.data[SPH]] = at.wrapping_sub(1).to_le_bytes();
    }

    fn pop(&mut self) -> u8 {
        let at = u16::from_le_bytes([self.data[SPL], self.data[SPH]]).wrapping_add(1);
        [self.data[SPL], self.data[SPH]] = at.to_le_bytes();
        self.load(at)
    }

    fn push_place(&mut self) {
        let [low, high] = self.pc.to_le_bytes();
        self.push(low);
        self.push(high);
    }

    fn pop_place(&mut self) {
        let high = self.pop();
        let low = self.pop();
        self.pc = u16::from_le_bytes([low, high]);
    }

    fn flash(&self, at: u16) -> u8 {
        let word = self.program.words[(at >> 1) as usize & 0x3FFF];
        word.to_le_bytes()[(at & 1) as usize]
    }

    // Arithmetic, with what it leaves in the status.

    fn mark(&mut self, which: u8, bits: u8) {
        self.status = self.status & !which | bits;
    }

    /// Of a result: zero, negative, and the sign with an overflow.
    fn signs(result: u8, over: bool) -> u8 {
        let is_low = result & 0x80 != 0;
        let mut bits = if result == 0 { Z } else { 0 };
        bits |= if is_low { N } else { 0 };
        bits |= if over { V } else { 0 };
        bits | if is_low != over { S } else { 0 }
    }

    fn add(&mut self, a: u8, b: u8, carry: u8) -> u8 {
        let sum = u16::from(a) + u16::from(b) + u16::from(carry);
        let out = sum as u8;
        let mut bits = Self::signs(out, (a ^ out) & (b ^ out) & 0x80 != 0);
        bits |= if sum > 0xFF { C } else { 0 };
        bits |= if (a & 15) + (b & 15) + carry > 15 { H } else { 0 };
        self.mark(C | Z | N | V | S | H, bits);
        out
    }

    /// `goes_on` keeps what lower bytes said about zero.
    fn subtract(&mut self, a: u8, b: u8, carry: u8, goes_on: bool) -> u8 {
        let out = a.wrapping_sub(b).wrapping_sub(carry);
        let mut bits = Self::signs(out, (a ^ b) & (a ^ out) & 0x80 != 0);
        bits |= if u16::from(b) + u16::from(carry) > u16::from(a) { C } else { 0 };
        bits |= if (b & 15) + carry > (a & 15) { H } else { 0 };
        if goes_on && self.status & Z == 0 {
            bits &= !Z;
        }
        self.mark(C | Z | N | V | S | H, bits);
        out
    }

    fn logic(&mut self, out: u8) -> u8 {
        self.mark(Z | N | V | S, Self::signs(out, false));
        out
    }

    /// To the right, with what falls out.
    fn shifted(&mut self, from: u8, out: u8) -> u8 {
        let carry = from & 1;
        let is_low = out & 0x80 != 0;
        self.mark(C | Z | N | V | S, Self::signs(out, is_low != (carry != 0)) | carry);
        out
    }

    fn product(&mut self, value: u16, carry: bool) {
        self.set_pair(0, value);
        let zero = if value == 0 { Z } else { 0 };
        self.mark(C | Z, zero | u8::from(carry));
    }

    fn skip_if(&mut self, holds: bool) -> u64 {
        if !holds {
            return 1;
        }
        let word = self.program.words[self.pc as usize & 0x3FFF];
        let far = if is_long(word) { 2 } else { 1 };
        self.pc = self.pc.wrapping_add(far);
        1 + u64::from(far)
    }

    /// Runs one instruction.
    fn step(&mut self) {
        let at = self.pc as usize & 0x3FFF;
        let op = self.program.ops[at];
        self.pc = (at + 1) as u16;
        let carry = self.status & C;
        macro_rules! reg {
            ($r:expr) => {
                self.data[$r as usize]
            };
        }
        let cycles = match op {
            Op::Nop => 1,
            Op::Unknown => {
                self.trouble.get_or_insert(at as u32 * 2);
                1
            }
            Op::Movw(d, r) => {
                let value = self.pair(r);
                self.set_pair(d, value);
                1
            }
            Op::Mul(d, r) => {
                let value = u16::from(reg!(d)) * u16::from(reg!(r));
                self.product(value, value & 0x8000 != 0);
                2
            }
            Op::Muls(d, r) => {
                let value = (i16::from(reg!(d) as i8) * i16::from(reg!(r) as i8)) as u16;
                self.product(value, value & 0x8000 != 0);
                2
            }
            Op::Mulsu(d, r) => {
                let value = (i16::from(reg!(d) as i8)).wrapping_mul(i16::from(reg!(r))) as u16;
                self.product(value, value & 0x8000 != 0);
                2
            }
            Op::Fmul(d, r) => {
                let value = u16::from(reg!(d)) * u16::from(reg!(r));
                self.product(value << 1, value & 0x8000 != 0);
                2
            }
            Op::Fmuls(d, r) => {
                let value = (i16::from(reg!(d) as i8) * i16::from(reg!(r) as i8)) as u16;
                self.product(value << 1, value & 0x8000 != 0);
                2
            }
            Op::Fmulsu(d, r) => {
                let value = (i16::from(reg!(d) as i8)).wrapping_mul(i16::from(reg!(r))) as u16;
                self.product(value << 1, value & 0x8000 != 0);
                2
            }
            Op::Cpc(d, r) => {
                self.subtract(reg!(d), reg!(r), carry, true);
                1
            }
            Op::Sbc(d, r) => {
                reg!(d) = self.subtract(reg!(d), reg!(r), carry, true);
                1
            }
            Op::Add(d, r) => {
                reg!(d) = self.add(reg!(d), reg!(r), 0);
                1
            }
            Op::Adc(d, r) => {
                reg!(d) = self.add(reg!(d), reg!(r), carry);
                1
            }
            Op::Cpse(d, r) => self.skip_if(reg!(d) == reg!(r)),
            Op::Cp(d, r) => {
                self.subtract(reg!(d), reg!(r), 0, false);
                1
            }
            Op::Sub(d, r) => {
                reg!(d) = self.subtract(reg!(d), reg!(r), 0, false);
                1
            }
            Op::And(d, r) => {
                reg!(d) = self.logic(reg!(d) & reg!(r));
                1
            }
            Op::Eor(d, r) => {
                reg!(d) = self.logic(reg!(d) ^ reg!(r));
                1
            }
            Op::Or(d, r) => {
                reg!(d) = self.logic(reg!(d) | reg!(r));
                1
            }
            Op::Mov(d, r) => {
                reg!(d) = reg!(r);
                1
            }
            Op::Cpi(d, k) => {
                self.subtract(reg!(d), k, 0, false);
                1
            }
            Op::Sbci(d, k) => {
                reg!(d) = self.subtract(reg!(d), k, carry, true);
                1
            }
            Op::Subi(d, k) => {
                reg!(d) = self.subtract(reg!(d), k, 0, false);
                1
            }
            Op::Ori(d, k) => {
                reg!(d) = self.logic(reg!(d) | k);
                1
            }
            Op::Andi(d, k) => {
                reg!(d) = self.logic(reg!(d) & k);
                1
            }
            Op::Ldi(d, k) => {
                reg!(d) = k;
                1
            }
            Op::Ldd(d, p, q) => {
                reg!(d) = self.load(self.pair(p).wrapping_add(q.into()));
                2
            }
            Op::Std(d, p, q) => {
                self.store(self.pair(p).wrapping_add(q.into()), reg!(d));
                2
            }
            Op::LdAfter(d, p) => {
                let at = self.pair(p);
                self.set_pair(p, at.wrapping_add(1));
                reg!(d) = self.load(at);
                2
            }
            Op::LdBefore(d, p) => {
                let at = self.pair(p).wrapping_sub(1);
                self.set_pair(p, at);
                reg!(d) = self.load(at);
                2
            }
            Op::StAfter(d, p) => {
                let (at, value) = (self.pair(p), reg!(d));
                self.set_pair(p, at.wrapping_add(1));
                self.store(at, value);
                2
            }
            Op::StBefore(d, p) => {
                let (at, value) = (self.pair(p).wrapping_sub(1), reg!(d));
                self.set_pair(p, at);
                self.store(at, value);
                2
            }
            Op::Lds(d, a) => {
                self.pc += 1;
                reg!(d) = self.load(a);
                2
            }
            Op::Sts(d, a) => {
                self.pc += 1;
                self.store(a, reg!(d));
                2
            }
            Op::Lpm(d) => {
                reg!(d) = self.flash(self.pair(ops::Z));
                3
            }
            Op::LpmAfter(d) => {
                let at = self.pair(ops::Z);
                self.set_pair(ops::Z, at.wrapping_add(1));
                reg!(d) = self.flash(at);
                3
            }
            Op::Pop(d) => {
                reg!(d) = self.pop();
                2
            }
            Op::Push(d) => {
                self.push(reg!(d));
                2
            }
            Op::Com(d) => {
                reg!(d) = self.logic(!reg!(d));
                self.status |= C;
                1
            }
            Op::Neg(d) => {
                reg!(d) = self.subtract(0, reg!(d), 0, false);
                1
            }
            Op::Swap(d) => {
                reg!(d) = reg!(d).rotate_left(4);
                1
            }
            Op::Inc(d) => {
                let out = reg!(d).wrapping_add(1);
                reg!(d) = out;
                self.mark(Z | N | V | S, Self::signs(out, out == 0x80));
                1
            }
            Op::Dec(d) => {
                let out = reg!(d).wrapping_sub(1);
                reg!(d) = out;
                self.mark(Z | N | V | S, Self::signs(out, out == 0x7F));
                1
            }
            Op::Asr(d) => {
                let from = reg!(d);
                reg!(d) = self.shifted(from, from >> 1 | from & 0x80);
                1
            }
            Op::Lsr(d) => {
                let from = reg!(d);
                reg!(d) = self.shifted(from, from >> 1);
                1
            }
            Op::Ror(d) => {
                let from = reg!(d);
                reg!(d) = self.shifted(from, from >> 1 | carry << 7);
                1
            }
            Op::Set(bits) => {
                // What follows `sei` always runs.
                self.is_held |= bits == I && self.status & I == 0;
                self.status |= bits;
                1
            }
            Op::Clear(bits) => {
                self.status &= !bits;
                1
            }
            Op::Ret => {
                self.pop_place();
                4
            }
            Op::Reti => {
                self.pop_place();
                self.status |= I;
                self.is_held = true;
                4
            }
            Op::Sleep => {
                self.fall_asleep();
                1
            }
            Op::Wdr => {
                self.watchdog.fed(self.now);
                self.look_ahead();
                1
            }
            // Programs that change themselves aren't followed.
            Op::Spm => 1,
            Op::Ijmp => {
                self.pc = self.pair(ops::Z);
                2
            }
            Op::Icall => {
                self.push_place();
                self.pc = self.pair(ops::Z);
                3
            }
            Op::Jmp(to) => {
                self.pc = to;
                3
            }
            Op::Call(to) => {
                self.pc += 1;
                self.push_place();
                self.pc = to;
                4
            }
            Op::Rjmp(far) => {
                self.pc = self.pc.wrapping_add_signed(far);
                2
            }
            Op::Rcall(far) => {
                self.push_place();
                self.pc = self.pc.wrapping_add_signed(far);
                3
            }
            Op::Adiw(p, k) => {
                let before = self.pair(p);
                let out = before.wrapping_add(k.into());
                self.set_pair(p, out);
                self.wide(out, !before & out & 0x8000 != 0, before & !out & 0x8000 != 0);
                2
            }
            Op::Sbiw(p, k) => {
                let before = self.pair(p);
                let out = before.wrapping_sub(k.into());
                self.set_pair(p, out);
                self.wide(out, before & !out & 0x8000 != 0, !before & out & 0x8000 != 0);
                2
            }
            Op::Cbi(a, b) => {
                self.change_bit(a, b, false);
                2
            }
            Op::Sbi(a, b) => {
                self.change_bit(a, b, true);
                2
            }
            Op::Sbic(a, b) => {
                let is_set = self.read(a as usize + 0x20) >> b & 1 != 0;
                self.skip_if(!is_set)
            }
            Op::Sbis(a, b) => {
                let is_set = self.read(a as usize + 0x20) >> b & 1 != 0;
                self.skip_if(is_set)
            }
            Op::In(d, a) => {
                reg!(d) = self.read(a as usize + 0x20);
                1
            }
            Op::Out(d, a) => {
                self.write(a as usize + 0x20, reg!(d));
                1
            }
            Op::IfSet(b, far) => self.branch(self.status >> b & 1 != 0, far),
            Op::IfClear(b, far) => self.branch(self.status >> b & 1 == 0, far),
            Op::Bld(d, b) => {
                let bit = self.status >> 6 & 1;
                reg!(d) = reg!(d) & !(1 << b) | bit << b;
                1
            }
            Op::Bst(d, b) => {
                let bit = reg!(d) >> b & 1;
                self.mark(T, bit << 6);
                1
            }
            Op::Sbrc(d, b) => self.skip_if(reg!(d) >> b & 1 == 0),
            Op::Sbrs(d, b) => self.skip_if(reg!(d) >> b & 1 != 0),
        };
        self.now += cycles * u64::from(self.slow);
    }

    fn branch(&mut self, holds: bool, far: i8) -> u64 {
        if holds {
            self.pc = self.pc.wrapping_add_signed(far.into());
        }
        1 + u64::from(holds)
    }

    fn wide(&mut self, out: u16, over: bool, carry: bool) {
        let bits = Self::signs((out >> 8) as u8, over) & !Z;
        let zero = if out == 0 { Z } else { 0 };
        self.mark(C | Z | N | V | S, bits | zero | u8::from(carry));
    }

    /// Sets or clears one bit, and no flags beside it.
    fn change_bit(&mut self, a: u8, b: u8, on: bool) {
        let at = a as usize + 0x20;
        let bit = 1 << b;
        // Ones written to these mean something, zeros nothing.
        let old = if matches!(at, 0x23 | 0x26 | 0x29 | 0x35..=0x3C) { 0 } else { self.read(at) };
        self.write(at, if on { old | bit } else { old & !bit });
    }
}
