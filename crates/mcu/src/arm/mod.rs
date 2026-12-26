//! Processors with a Cortex-M3: the instructions with their cycles, interrupts, sleep, and the parts of
//! an STM32F1 around them.
//!
//! Like the [`Avr`](crate::Avr) it runs ahead of the circuit until one of its pins changes or it has to
//! know a voltage, and whoever runs it can go back to a copy.

mod interrupts;
mod memory;
mod ops;

use interrupts::Interrupts;
use memory::Tick;
use ops::{Alu, Flags, Mode, Op, Shift, Size, Turn, decode, is_long};
use std::sync::Arc;

const SP: usize = 13;
const LR: usize = 14;
const PC: usize = 15;

/// One instruction, taken apart, and its length in bytes.
#[derive(Clone, Copy, Debug)]
struct Line {
    op: Op,
    size: u8,
}

#[derive(Debug)]
struct Program {
    bytes: Vec<u8>,
    lines: Vec<Line>,
}

impl Program {
    fn new(bytes: Vec<u8>, base: u32) -> Program {
        let half = |k: usize| match bytes.get(k * 2..k * 2 + 2) {
            Some(b) => u16::from_le_bytes([b[0], b[1]]),
            None => 0xFFFF,
        };
        let line = |k: usize| Line::new(half(k), half(k + 1), base + k as u32 * 2);
        let lines = (0..bytes.len() / 2).map(line).collect();
        Program { bytes, lines }
    }
}

impl Line {
    fn new(first: u16, second: u16, at: u32) -> Line {
        Line { op: decode(first, second, at), size: if is_long(first) { 4 } else { 2 } }
    }
}

/// Why the program can't go on as it was written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fault {
    /// No instruction that this processor has.
    Instruction,
    /// Nothing is at this address.
    Address(u32),
    /// Several words from an address that isn't a multiple of four.
    Aligned(u32),
    /// A division by zero, where the program asked to be told.
    Division,
    /// A breakpoint, without anyone who looks.
    Break,
    /// It jumped to code of another kind of ARM.
    Kind,
    /// It came back from an interrupt in a way that can't be.
    Return,
}

/// The processor itself.
#[derive(Clone, Debug)]
struct Core {
    /// `R0` to `R15`, then one that is always zero and one that nobody reads.
    r: [u32; 32],
    /// Where the next instruction is.
    pc: u32,
    /// The other of the two stack pointers.
    other: u32,
    /// The program outside of interrupts has a stack of its own.
    own_stack: bool,
    is_limited: bool,
    n: bool,
    z: bool,
    c: bool,
    v: bool,
    q: bool,
    /// What is left of a block of `IT`.
    block: u8,
    /// An address that is watched for a store of its own.
    alone: Option<u32>,
    event: bool,
    sleeps: bool,
    fault: Option<Fault>,
    /// Cycles since the start.
    now: u64,
    /// When the instructions that are at hand were read from the flash.
    fetched: u64,
}

/// A processor with its program and its parts.
#[derive(Clone, Debug)]
pub struct Arm {
    program: Arc<Program>,
    core: Core,
    irq: Interrupts,
    tick: Tick,
    ram: Box<[u8]>,
    /// Cycles that the flash makes it wait.
    waits: u64,
    /// The counter of cycles: its control, where it began, and what a debugger would set.
    counts: (u32, u64, u32),
    /// When something inside happens next.
    next: u64,
    wants_reset: bool,
    /// It failed while it handled a failure, and does nothing more.
    is_dead: bool,
    /// The first thing that went wrong, and where.
    pub trouble: Option<(u32, Fault)>,
    pub said: Vec<u8>,
}

impl Arm {
    pub fn new(flash: &[u8], ram: usize) -> Arm {
        let core = Core {
            r: [0; 32],
            pc: 0,
            other: 0,
            own_stack: false,
            is_limited: false,
            n: false,
            z: false,
            c: false,
            v: false,
            q: false,
            block: 0,
            alone: None,
            event: false,
            sleeps: false,
            fault: None,
            now: 0,
            fetched: 0,
        };
        let mut arm = Arm {
            program: Arc::new(Program::new(flash.to_vec(), memory::FLASH)),
            core,
            irq: Interrupts::new(0xF0, 0),
            tick: Tick::default(),
            ram: vec![0; ram].into(),
            waits: 0,
            counts: (0, 0, 0),
            next: u64::MAX,
            wants_reset: false,
            is_dead: false,
            trouble: None,
            said: Vec::new(),
        };
        arm.reset();
        arm
    }

    pub fn reset(&mut self) {
        let now = self.core.now;
        self.irq = Interrupts::new(0xF0, 0);
        self.tick = Tick::default();
        self.counts = (0, 0, 0);
        (self.is_dead, self.wants_reset, self.waits) = (false, false, 0);
        self.core.r = [0; 32];
        self.core.r[LR] = !0;
        self.core.r[SP] = self.load_word(0) & !3;
        let to = self.load_word(4);
        let core = &mut self.core;
        core.pc = to & !1;
        (core.own_stack, core.is_limited, core.sleeps) = (false, false, false);
        (core.block, core.alone, core.event) = (0, None, false);
        core.fault = (to & 1 == 0).then_some(Fault::Kind);
        core.now = now;
        self.look_ahead();
    }

    fn look_ahead(&mut self) {
        self.next = self.tick.zero.unwrap_or(u64::MAX);
    }

    fn look_inside(&mut self) {
        if self.tick.zero.is_some_and(|z| z <= self.core.now) && self.tick.pass() {
            self.irq.raise(interrupts::number::TICK);
        }
        self.look_ahead();
    }

    pub fn run(&mut self, until: u64) {
        loop {
            if self.core.now >= self.next {
                self.look_inside();
                continue;
            }
            if self.core.now >= until {
                return;
            }
            if self.core.sleeps && self.irq.wakes() {
                self.core.sleeps = false;
            }
            if self.irq.is_due {
                self.interrupt();
                continue;
            }
            if self.core.sleeps || self.is_dead {
                self.core.now = self.next.min(until).max(self.core.now);
                continue;
            }
            self.step();
        }
    }

    fn holds(&self, cond: u8) -> bool {
        let c = &self.core;
        let holds = match cond >> 1 {
            0 => c.z,
            1 => c.c,
            2 => c.n,
            3 => c.v,
            4 => c.c && !c.z,
            5 => c.n == c.v,
            6 => c.n == c.v && !c.z,
            _ => return true,
        };
        holds != (cond & 1 != 0)
    }

    /// Goes on somewhere else, and gives the cycles that this takes.
    fn go(&mut self, to: u32) -> u64 {
        self.core.pc = to & !1;
        self.core.fetched = 0;
        1
    }

    /// Goes to an address that says by its lowest bit what kind of code is there.
    fn go_kind(&mut self, to: u32) -> u64 {
        if to >= 0xF000_0000 && self.irq.runs != 0 {
            self.leave(to);
            return 0;
        }
        if to & 1 == 0 {
            self.core.fault = Some(Fault::Kind);
        }
        self.go(to) + 1
    }

    fn put(&mut self, t: u8, value: u32) -> u64 {
        if usize::from(t) == PC {
            return self.go_kind(value) + 1;
        }
        self.core.r[usize::from(t)] = value;
        0
    }

    fn sum(&mut self, a: u32, b: u32, carry: bool, sets: bool) -> u32 {
        let (half, over) = a.overflowing_add(b);
        let (out, more) = half.overflowing_add(carry.into());
        if sets {
            self.core.c = over | more;
            self.core.v = (a ^ out) & (b ^ out) & 1 << 31 != 0;
            self.signs(out);
        }
        out
    }

    fn signs(&mut self, out: u32) {
        self.core.n = out >> 31 != 0;
        self.core.z = out == 0;
    }

    /// `carry` is that of a shift, if there was one.
    #[inline]
    fn alu(&mut self, alu: Alu, sets: bool, d: u8, a: u32, b: u32, carry: bool) {
        let out = match alu {
            Alu::Add => self.sum(a, b, false, sets),
            Alu::Adc => self.sum(a, b, self.core.c, sets),
            Alu::Sbc => self.sum(a, !b, self.core.c, sets),
            Alu::Sub => self.sum(a, !b, true, sets),
            Alu::Rsb => self.sum(!a, b, true, sets),
            _ => {
                let out = match alu {
                    Alu::And => a & b,
                    Alu::Bic => a & !b,
                    Alu::Orn => a | !b,
                    Alu::Eor => a ^ b,
                    _ => a | b,
                };
                if sets {
                    self.core.c = carry;
                    self.signs(out);
                }
                out
            }
        };
        self.core.r[usize::from(d)] = if usize::from(d) == SP { out & !3 } else { out };
    }

    /// Shifts, and gives what falls out.
    fn shift(&self, value: u32, shift: Shift, by: u32) -> (u32, bool) {
        let old = self.core.c;
        match (shift, by) {
            (Shift::Carry, _) => (value >> 1 | u32::from(old) << 31, value & 1 != 0),
            (_, 0) => (value, old),
            (Shift::Left, 1..=31) => (value << by, value >> (32 - by) & 1 != 0),
            (Shift::Left, 32) => (0, value & 1 != 0),
            (Shift::Right, 1..=31) => (value >> by, value >> (by - 1) & 1 != 0),
            (Shift::Right, 32) => (0, value >> 31 != 0),
            (Shift::Signed, 1..=31) => ((value as i32 >> by) as u32, value >> (by - 1) & 1 != 0),
            (Shift::Signed, _) => ((value as i32 >> 31) as u32, value >> 31 != 0),
            (Shift::Round, _) => {
                let out = value.rotate_right(by);
                (out, out >> 31 != 0)
            }
            _ => (0, false),
        }
    }

    /// Runs one instruction.
    fn step(&mut self) {
        let at = self.core.pc;
        let Some(Line { op, size }) = self.line(at) else {
            self.fail(self.core.fault.unwrap_or(Fault::Address(at)));
            return;
        };
        self.core.pc = at.wrapping_add(size.into());
        self.core.r[PC] = at.wrapping_add(4);
        let in_block = self.core.block != 0;
        if in_block {
            let block = self.core.block;
            self.core.block = if block & 7 == 0 { 0 } else { block & 0xE0 | block << 1 & 0x1F };
            if !self.holds(block >> 4) {
                self.core.now += 1;
                return;
            }
        }
        macro_rules! r {
            ($k:expr) => {
                self.core.r[usize::from($k) & 31]
            };
        }
        let sets = |flags| flags == Flags::Set || flags == Flags::Usual && !in_block;
        let cycles = match op {
            Op::Unknown => {
                self.core.fault = Some(Fault::Instruction);
                1
            }
            Op::Nop => 1,
            Op::Imm { alu, flags, d, n, v } => {
                self.alu(alu, sets(flags), d, r!(n), v, self.core.c);
                1
            }
            Op::Turned { alu, flags, d, n, v } => {
                self.alu(alu, sets(flags), d, r!(n), v, v >> 31 != 0);
                1
            }
            Op::Reg { alu, flags, d, n, m } => {
                self.alu(alu, sets(flags), d, r!(n), r!(m), self.core.c);
                1
            }
            Op::Shifted { alu, flags, d, n, m, shift, by } => {
                let (value, carry) = self.shift(r!(m), shift, by.into());
                self.alu(alu, sets(flags), d, r!(n), value, carry);
                1
            }
            Op::ShiftBy { shift, flags, d, n, m } => {
                let (value, carry) = self.shift(r!(n), shift, r!(m) & 0xFF);
                self.alu(Alu::Orr, sets(flags), d, 0, value, carry);
                1
            }
            Op::MovPc { m } => 1 + self.go(r!(m)),
            Op::AddPc { m } => {
                let to = r!(PC as u8).wrapping_add(r!(m));
                1 + self.go(to)
            }
            Op::Load { size, t, n, off } => {
                let value = self.load(r!(n).wrapping_add_signed(off), size);
                2 + self.put(t, value)
            }
            Op::LoadMoves { size, t, n, off, mode } => {
                let to = r!(n).wrapping_add_signed(off.into());
                let value = self.load(if mode == Mode::Before { to } else { r!(n) }, size);
                r!(n) = to;
                2 + self.put(t, value)
            }
            Op::LoadReg { size, t, n, m, by } => {
                let value = self.load(r!(n).wrapping_add(r!(m) << by), size);
                2 + self.put(t, value)
            }
            Op::LoadAt { size, t, at } => {
                let value = self.load(at, size);
                2 + self.put(t, value)
            }
            Op::Store { size, t, n, off } => {
                self.store(r!(n).wrapping_add_signed(off), size, r!(t));
                1
            }
            Op::StoreMoves { size, t, n, off, mode } => {
                let to = r!(n).wrapping_add_signed(off.into());
                self.store(if mode == Mode::Before { to } else { r!(n) }, size, r!(t));
                r!(n) = to;
                1
            }
            Op::StoreReg { size, t, n, m, by } => {
                self.store(r!(n).wrapping_add(r!(m) << by), size, r!(t));
                2
            }
            Op::LoadTwo { t, u, n, off, mode } => {
                let base = if usize::from(n) == PC { r!(n) & !3 } else { r!(n) };
                let to = base.wrapping_add_signed(off.into());
                let at = if mode == Mode::After { base } else { to };
                self.align(at);
                let (a, b) = (self.load_word(at), self.load_word(at.wrapping_add(4)));
                if mode != Mode::Stays {
                    r!(n) = to;
                }
                (r!(t), r!(u)) = (a, b);
                3
            }
            Op::StoreTwo { t, u, n, off, mode } => {
                let to = r!(n).wrapping_add_signed(off.into());
                let at = if mode == Mode::After { r!(n) } else { to };
                self.align(at);
                self.store_word(at, r!(t));
                self.store_word(at.wrapping_add(4), r!(u));
                if mode != Mode::Stays {
                    r!(n) = to;
                }
                3
            }
            Op::LoadMany { n, list, down, moves } => {
                let count = list.count_ones();
                let base = r!(n);
                let mut from = if down { base.wrapping_sub(count * 4) } else { base };
                self.align(from);
                if moves {
                    r!(n) = if down { from } else { base.wrapping_add(count * 4) };
                }
                let mut more = 0;
                let mut left = list;
                while left != 0 {
                    let value = self.load_word(from);
                    more += self.put(left.trailing_zeros() as u8, value);
                    left &= left - 1;
                    from = from.wrapping_add(4);
                }
                1 + u64::from(count) + more
            }
            Op::StoreMany { n, list, down, moves } => {
                let count = list.count_ones();
                let base = r!(n);
                let mut to = if down { base.wrapping_sub(count * 4) } else { base };
                self.align(to);
                let end = if down { to } else { base.wrapping_add(count * 4) };
                let mut left = list;
                while left != 0 {
                    self.store_word(to, r!(left.trailing_zeros() as u8));
                    left &= left - 1;
                    to = to.wrapping_add(4);
                }
                if moves {
                    r!(n) = end;
                }
                1 + u64::from(count)
            }
            Op::LoadAlone { size, t, n, off } => {
                let at = r!(n).wrapping_add(off.into());
                let value = self.load(at, size);
                self.core.alone = Some(at);
                2 + self.put(t, value)
            }
            Op::StoreAlone { size, d, t, n, off } => {
                let at = r!(n).wrapping_add(off.into());
                let may = self.core.alone.take().is_some();
                if may {
                    self.store(at, size, r!(t));
                }
                r!(d) = (!may).into();
                2
            }
            Op::ClearAlone => {
                self.core.alone = None;
                1
            }
            Op::Table { n, m, half } => {
                let (n, m) = (r!(n), r!(m));
                let far = if half {
                    self.load(n.wrapping_add(m << 1), Size::Half)
                } else {
                    self.load(n.wrapping_add(m), Size::Byte)
                };
                let to = at.wrapping_add(4).wrapping_add(far * 2);
                3 + self.go(to)
            }
            Op::Jump { far } => 1 + self.go(at.wrapping_add(4).wrapping_add_signed(far)),
            Op::JumpIf { cond, far } => {
                if self.holds(cond) {
                    1 + self.go(at.wrapping_add(4).wrapping_add_signed(far))
                } else {
                    1
                }
            }
            Op::Call { far } => {
                self.core.r[LR] = self.core.pc | 1;
                1 + self.go(at.wrapping_add(4).wrapping_add_signed(far))
            }
            Op::JumpTo { m } => 1 + self.go_kind(r!(m)),
            Op::CallTo { m } => {
                let to = r!(m);
                self.core.r[LR] = self.core.pc | 1;
                1 + self.go_kind(to)
            }
            Op::JumpZero { n, not, far } => {
                if (r!(n) == 0) != not {
                    1 + self.go(at.wrapping_add(4 + u32::from(far)))
                } else {
                    1
                }
            }
            Op::If { state } => {
                self.core.block = state;
                1
            }
            Op::Mul { flags, d, n, m } => {
                let out = r!(n).wrapping_mul(r!(m));
                r!(d) = out;
                if sets(flags) {
                    self.signs(out);
                }
                1
            }
            Op::MulAdd { d, n, m, a } => {
                r!(d) = r!(n).wrapping_mul(r!(m)).wrapping_add(r!(a));
                2
            }
            Op::MulSub { d, n, m, a } => {
                r!(d) = r!(a).wrapping_sub(r!(n).wrapping_mul(r!(m)));
                2
            }
            Op::Long { signed, adds, low, high, n, m } => {
                let (n, m) = (r!(n), r!(m));
                let mut out = if signed {
                    (i64::from(n as i32) * i64::from(m as i32)) as u64
                } else {
                    u64::from(n) * u64::from(m)
                };
                if adds {
                    out = out.wrapping_add(u64::from(r!(high)) << 32 | u64::from(r!(low)));
                }
                (r!(low), r!(high)) = (out as u32, (out >> 32) as u32);
                // Small numbers are quicker.
                let bits = |x: u32| {
                    let x = if signed && x >> 31 != 0 { !x } else { x };
                    32 - x.leading_zeros()
                };
                (if bits(n) <= 16 && bits(m) <= 16 { 3 } else { 5 }) + u64::from(adds)
            }
            Op::Div { signed, d, n, m } => {
                let (a, b) = (r!(n), r!(m));
                if b == 0 && self.irq.config & 1 << 4 != 0 {
                    self.core.fault = Some(Fault::Division);
                }
                r!(d) = match (b, signed) {
                    (0, _) => 0,
                    (_, true) => (a as i32).wrapping_div(b as i32) as u32,
                    _ => a / b,
                };
                let size = |x: u32| {
                    if signed { (x as i32).unsigned_abs().leading_zeros() } else { x.leading_zeros() }
                };
                // Two to twelve cycles, by how long the result is.
                2 + u64::from((size(b).saturating_sub(size(a)) + 1).min(32)) * 10 / 32
            }
            Op::Extend { size, d, n, m, by } => {
                let value = memory::cut(r!(m).rotate_right(by.into()), size);
                r!(d) = r!(n).wrapping_add(value);
                1
            }
            Op::Turn { turn, d, m } => {
                let m = r!(m);
                r!(d) = match turn {
                    Turn::Rev => m.swap_bytes(),
                    Turn::Rev16 => m.swap_bytes().rotate_left(16),
                    Turn::RevSigned => (m as u16).swap_bytes() as i16 as u32,
                    Turn::Bits => m.reverse_bits(),
                    Turn::Zeros => m.leading_zeros(),
                };
                1
            }
            Op::MovTop { d, v } => {
                r!(d) = r!(d) & 0xFFFF | u32::from(v) << 16;
                1
            }
            Op::Insert { d, n, low, count } => {
                let mask = (!0u32 >> (32 - count)) << low;
                r!(d) = r!(d) & !mask | r!(n) << low & mask;
                1
            }
            Op::Extract { signed, d, n, low, count } => {
                let left = 32u32.saturating_sub(u32::from(low) + u32::from(count));
                let value = r!(n) << left;
                let back = 32 - u32::from(count);
                r!(d) = if signed { (value as i32 >> back) as u32 } else { value >> back };
                1
            }
            Op::Saturate { signed, d, n, bits, shift, by } => {
                let value = i64::from(self.shift(r!(n), shift, by.into()).0 as i32);
                let (low, high) = if signed {
                    (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1)
                } else {
                    (0, (1i64 << bits) - 1)
                };
                let out = value.clamp(low, high);
                self.core.q |= out != value;
                r!(d) = out as u32;
                1
            }
            Op::ReadSpecial { d, which } => {
                r!(d) = self.special(which);
                2
            }
            Op::WriteSpecial { n, which } => {
                self.set_special(which, r!(n));
                2
            }
            Op::Mask { off, primask, faultmask } => {
                if primask {
                    self.irq.primask = off;
                }
                if faultmask {
                    self.irq.faultmask = off;
                }
                self.irq.see();
                1
            }
            Op::Service => {
                self.irq.raise(interrupts::number::SERVICE);
                if !self.irq.is_due {
                    // Nobody may answer now.
                    self.irq.pending &= !(1 << interrupts::number::SERVICE);
                    self.core.fault = Some(Fault::Break);
                }
                1
            }
            Op::Break => {
                self.core.fault = Some(Fault::Break);
                1
            }
            Op::WaitInterrupt => {
                self.core.sleeps = true;
                1
            }
            Op::WaitEvent => {
                self.core.sleeps = !std::mem::take(&mut self.core.event);
                1
            }
            Op::Event => {
                self.core.event = true;
                1
            }
        };
        self.core.now += cycles;
        if let Some(fault) = self.core.fault.take() {
            self.core.pc = at;
            self.fail(fault);
        }
        if self.wants_reset {
            self.reset();
        }
    }

    fn align(&mut self, at: u32) {
        if at & 3 != 0 {
            self.core.fault = Some(Fault::Aligned(at));
        }
    }

    // Parts around the core.

    fn read_part(&mut self, _at: u32) -> Option<u32> {
        Some(0)
    }

    fn write_part(&mut self, at: u32, value: u32) -> bool {
        if at == 0x4001_3804 {
            self.said.push(value as u8);
        }
        true
    }

    fn system(&self, _at: u32) -> Option<u32> {
        Some(!0)
    }
}
