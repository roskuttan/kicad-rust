//! The processor of an ESP32-C6: it takes pieces of the program apart once, and runs them from then on.

use super::ops::{Kind, Op, decode, is_long};
use super::parts::Parts;
use super::space::Space;

/// Why a program can't go on, as the processor names it.
pub mod cause {
    pub const FETCH: u32 = 1;
    pub const INSTRUCTION: u32 = 2;
    pub const BREAK: u32 = 3;
    pub const LOAD: u32 = 5;
    pub const STORE: u32 = 7;
    pub const CALL: u32 = 8;
}

/// What stands behind a jump that is taken waits so many cycles longer.
const JUMP: u32 = 1;
/// The longest piece.
const LONGEST: usize = 64;
const SLOTS: usize = 1 << 14;

#[derive(Clone, Copy, Debug)]
struct Slot {
    pc: u32,
    /// The address behind it.
    after: u32,
    first: u32,
    count: u16,
}

const NONE: Slot = Slot { pc: !0, after: 0, first: 0, count: 0 };

/// Pieces of the program, taken apart. A copy of a processor begins without them.
#[derive(Debug)]
pub struct Code {
    slots: Box<[Slot]>,
    ops: Vec<Op>,
    /// How many cycles and half words come before each instruction in its piece.
    before: Vec<(u16, u16)>,
}

/// What is burnt in puts the state of the cache at 0 when it goes to sleep, as Espressif's own program gives
/// it no place for that. Real chips let that pass, and a program that does the same fails.
fn is_let_go(pc: u32, to: u32) -> bool {
    to == 0 && pc < 0x4005_0000
}

impl Default for Code {
    fn default() -> Code {
        Code { slots: vec![NONE; SLOTS].into(), ops: Vec::new(), before: Vec::new() }
    }
}

impl Clone for Code {
    fn clone(&self) -> Code {
        Code { slots: Box::default(), ops: Vec::new(), before: Vec::new() }
    }
}

/// Cycles of an instruction if nothing holds it up.
fn cycles(kind: Kind) -> u16 {
    match kind {
        Kind::Div | Kind::Divu | Kind::Rem | Kind::Remu => 10,
        Kind::Change => 3,
        Kind::StoreAlone => 2,
        Kind::Fence => 4,
        _ => 1,
    }
}

impl Code {
    fn forget(&mut self) {
        if self.slots.is_empty() {
            self.slots = vec![NONE; SLOTS].into();
        }
        self.slots.fill(NONE);
        self.ops.clear();
        self.before.clear();
    }

    #[inline(always)]
    fn find(&mut self, pc: u32, space: &mut Space) -> Slot {
        match self.slots.get(pc as usize >> 1 & (SLOTS - 1)) {
            Some(slot) if slot.pc == pc && !space.ram.is_stale => *slot,
            _ => self.make(pc, space),
        }
    }

    #[cold]
    #[inline(never)]
    fn make(&mut self, pc: u32, space: &mut Space) -> Slot {
        if space.is_stale() || self.slots.is_empty() || self.ops.len() > 1 << 20 {
            self.forget();
            space.forget_code();
        }
        let first = self.ops.len();
        let (mut at, mut spent) = (pc, 0);
        let mut loads = 0;
        while self.ops.len() - first < LONGEST {
            let Some(low) = space.load(at, 2) else { break };
            let is_long = is_long(low as u16);
            let high = if is_long { space.load(at.wrapping_add(2), 2) } else { Some(0) };
            let Some(high) = high else { break };
            let op = decode(low as u16, high as u16, at);
            // What was just loaded comes a cycle too late for the next one.
            if loads != 0 && (op.a == loads || op.b == loads && op.kind != Kind::Control) {
                spent += 1;
            }
            loads = if op.kind >= Kind::LoadB && op.kind <= Kind::LoadHu { op.d } else { 0 };
            self.ops.push(op);
            self.before.push((spent, ((at.wrapping_sub(pc)) >> 1) as u16));
            spent += cycles(op.kind);
            at = at.wrapping_add(if is_long { 4 } else { 2 });
            if op.kind.ends() {
                break;
            }
        }
        // One more, for how long it takes in all.
        self.ops.push(Op { kind: Kind::Nop, d: 0, a: 0, b: 0, v: 0 });
        self.before.push((spent, ((at.wrapping_sub(pc)) >> 1) as u16));
        let count = (self.ops.len() - first - 1) as u16;
        if count > 0 {
            space.is_code(pc, at.wrapping_sub(pc));
        }
        let slot = Slot { pc, after: at, first: first as u32, count };
        self.slots[pc as usize >> 1 & (SLOTS - 1)] = slot;
        slot
    }
}

/// The processor itself.
#[derive(Clone, Debug)]
pub struct Cpu {
    pub x: [u32; 32],
    pub pc: u32,
    /// The clock in ticks, and how many of them a cycle takes.
    pub now: u64,
    pub step: u32,
    /// An address that is watched for a store of its own.
    alone: Option<u32>,
    pub is_machine: bool,
    pub status: u32,
    pub table: u32,
    pub scratch: u32,
    pub back: u32,
    pub cause: u32,
    pub value: u32,
    pub enabled: u32,
    /// The counter of cycles: what it had, and since when it counts from there.
    count: (u32, u64),
    /// The pins that belong to the processor itself: which it drives, and how.
    pub own_pins: [u32; 2],
    /// Registers that only keep what is written.
    others: Vec<(u16, u32)>,
    pub sleeps: bool,
}

/// An instruction that couldn't be done: why, and with what.
type Fault = (u32, u32);

impl Cpu {
    pub fn new(pc: u32, now: u64, step: u32) -> Cpu {
        Cpu {
            x: [0; 32],
            pc,
            now,
            step,
            alone: None,
            is_machine: true,
            status: 0x1800,
            table: 1,
            scratch: 0,
            back: 0,
            cause: 0,
            value: 0,
            enabled: 0,
            count: (0, now),
            own_pins: [0; 2],
            others: Vec::new(),
            sleeps: false,
        }
    }

    fn counted(&self, now: u64) -> u32 {
        let (had, since) = self.count;
        had.wrapping_add(((now - since) / u64::from(self.step)) as u32)
    }

    /// Runs at another speed from now on.
    pub fn set_step(&mut self, step: u32) {
        if step != self.step {
            self.count = (self.counted(self.now), self.now);
            self.step = step;
        }
    }

    /// Goes to where interrupts and exceptions are handled.
    pub fn trap(&mut self, cause: u32, value: u32) {
        self.back = self.pc;
        self.cause = cause;
        self.value = value;
        let was = self.status >> 3 & 1;
        let mode = if self.is_machine { 0x1800 } else { 0 };
        self.status = self.status & !0x1888 | was << 7 | mode;
        self.is_machine = true;
        let base = self.table & !0xFF;
        let is_wave = cause >> 31 != 0 && self.table & 1 != 0;
        self.pc = base + if is_wave { (cause & 31) * 4 } else { 0 };
        self.now += u64::from(self.step) * 4;
    }

    fn come_back(&mut self) {
        let was = self.status >> 7 & 1;
        self.is_machine = self.status & 0x1800 != 0;
        self.status = self.status & !0x1808 | was << 3 | 0x80;
        self.pc = self.back;
    }

    pub fn takes_interrupts(&self) -> bool {
        !self.is_machine || self.status & 8 != 0
    }

    fn control(&mut self, number: u32, now: u64, parts: &Parts) -> u32 {
        match number {
            0x300 => self.status,
            0x301 => 0x4010_1105,
            0x304 => self.enabled,
            0x305 => self.table,
            0x340 => self.scratch,
            0x341 => self.back,
            0x342 => self.cause,
            0x343 => self.value,
            0x344 => parts.lines(),
            // Counters of cycles, also those that Espressif has added.
            0x7E2 | 0x802 | 0xB00 | 0xC00 => self.counted(now),
            0x803 => self.own_pins[0],
            0x804 => parts.own_inputs(),
            0x805 => self.own_pins[1],
            0xF11 => 0x612,
            0xF12 => 0x8000_0002,
            0xF13 => 2,
            _ => self.others.iter().find(|o| u32::from(o.0) == number).map_or(0, |o| o.1),
        }
    }

    fn set_control(&mut self, number: u32, value: u32, now: u64, parts: &mut Parts) {
        match number {
            0x300 => self.status = value,
            0x304 => self.enabled = value,
            0x305 => self.table = value,
            0x340 => self.scratch = value,
            0x341 => self.back = value & !1,
            0x342 => self.cause = value,
            0x343 => self.value = value,
            0x7E2 | 0x802 | 0xB00 => self.count = (value, now),
            0x803 | 0x805 => {
                self.own_pins[usize::from(number == 0x805)] = value;
                parts.drive_own(self.own_pins, now);
            }
            0x301 | 0x344 | 0xF00.. => {}
            _ => match self.others.iter_mut().find(|o| u32::from(o.0) == number) {
                Some(o) => o.1 = value,
                None => self.others.push((number as u16, value)),
            },
        }
    }

    /// Runs a piece of the program, but nothing that would begin at the limit or later.
    pub fn piece(&mut self, code: &mut Code, space: &mut Space, parts: &mut Parts, limit: u64) {
        let slot = code.find(self.pc, space);
        let first = slot.first as usize;
        let Some(all) = code.ops.get(first..first + usize::from(slot.count)) else { return };
        let Some(before) = code.before.get(first..=first + usize::from(slot.count)) else { return };
        if all.is_empty() {
            return self.trap(cause::FETCH, self.pc);
        }
        let begun = self.now;
        let step = u64::from(self.step);
        let at = |k: usize| begun + u64::from(before[k].0) * step;
        let mut count = all.len();
        if at(count) >= limit {
            while count > 1 && at(count - 1) >= limit {
                count -= 1;
            }
        }
        let (mut to, mut more) = (None, 0);
        let mut fault: Option<Fault> = None;
        let (ram_from, ram_size) = (space.map.ram.0, (space.map.ram.1 - space.map.ram.0) - 3);
        macro_rules! x {
            ($k:expr) => {
                self.x[usize::from($k) & 31]
            };
        }
        for (k, op) in all[..count].iter().enumerate() {
            let Op { kind, d, a, b, v } = *op;
            macro_rules! load {
                ($get:ident, $size:expr) => {
                    load!($get, $size, v)
                };
                ($get:ident, $size:expr, $further:expr) => {{
                    let from = x!(a).wrapping_add_signed($further);
                    let near = from.wrapping_sub(ram_from);
                    if near < ram_size {
                        space.ram.$get(near as usize)
                    } else {
                        match space.load(from, $size) {
                            Some(value) => value,
                            None => match parts.load(from, $size, at(k), space) {
                                Some(value) => {
                                    if parts.is_urgent {
                                        count = k + 1;
                                    }
                                    value
                                }
                                None => {
                                    fault = Some((cause::LOAD, from));
                                    count = k;
                                    break;
                                }
                            },
                        }
                    }
                }};
            }
            macro_rules! store {
                ($put:ident, $size:expr) => {{
                    let to = x!(a).wrapping_add_signed(v);
                    let near = to.wrapping_sub(ram_from);
                    if near < ram_size {
                        space.ram.$put(near as usize, x!(b));
                    } else if space.store(to, $size, x!(b)).is_none() && !is_let_go(slot.pc, to) {
                        if parts.store(to, $size, x!(b), at(k), space).is_none() {
                            fault = Some((cause::STORE, to));
                            count = k;
                            break;
                        }
                        if parts.is_urgent {
                            count = k + 1;
                            break;
                        }
                    }
                }};
            }
            macro_rules! jump_if {
                ($is:expr) => {
                    if $is {
                        to = Some(v as u32);
                        more = JUMP;
                    }
                };
            }
            match kind {
                Kind::Nop => {}
                Kind::Set => x!(d) = v as u32,
                Kind::Move => x!(d) = x!(a),
                Kind::AddI => x!(d) = x!(a).wrapping_add_signed(v),
                Kind::SltI => x!(d) = ((x!(a) as i32) < v).into(),
                Kind::SltIu => x!(d) = (x!(a) < v as u32).into(),
                Kind::XorI => x!(d) = x!(a) ^ v as u32,
                Kind::OrI => x!(d) = x!(a) | v as u32,
                Kind::AndI => x!(d) = x!(a) & v as u32,
                Kind::SllI => x!(d) = x!(a) << (v & 31),
                Kind::SrlI => x!(d) = x!(a) >> (v & 31),
                Kind::SraI => x!(d) = (x!(a) as i32 >> (v & 31)) as u32,
                Kind::Add => x!(d) = x!(a).wrapping_add(x!(b)),
                Kind::Sub => x!(d) = x!(a).wrapping_sub(x!(b)),
                Kind::Sll => x!(d) = x!(a) << (x!(b) & 31),
                Kind::Slt => x!(d) = ((x!(a) as i32) < x!(b) as i32).into(),
                Kind::Sltu => x!(d) = (x!(a) < x!(b)).into(),
                Kind::Xor => x!(d) = x!(a) ^ x!(b),
                Kind::Srl => x!(d) = x!(a) >> (x!(b) & 31),
                Kind::Sra => x!(d) = (x!(a) as i32 >> (x!(b) & 31)) as u32,
                Kind::Or => x!(d) = x!(a) | x!(b),
                Kind::And => x!(d) = x!(a) & x!(b),
                Kind::Mul => x!(d) = x!(a).wrapping_mul(x!(b)),
                Kind::Mulh => {
                    x!(d) = (i64::from(x!(a) as i32) * i64::from(x!(b) as i32) >> 32) as u32
                }
                Kind::Mulhsu => x!(d) = (i64::from(x!(a) as i32) * i64::from(x!(b)) >> 32) as u32,
                Kind::Mulhu => x!(d) = (u64::from(x!(a)) * u64::from(x!(b)) >> 32) as u32,
                Kind::Div => {
                    let (n, by) = (x!(a) as i32, x!(b) as i32);
                    x!(d) = if by == 0 { !0 } else { n.wrapping_div(by) as u32 };
                }
                Kind::Divu => x!(d) = x!(a).checked_div(x!(b)).unwrap_or(!0),
                Kind::Rem => {
                    let (n, by) = (x!(a) as i32, x!(b) as i32);
                    x!(d) = if by == 0 { n } else { n.wrapping_rem(by) } as u32;
                }
                Kind::Remu => x!(d) = x!(a).checked_rem(x!(b)).unwrap_or(x!(a)),
                Kind::LoadB => {
                    let value = load!(byte, 1);
                    x!(d) = value as i8 as u32;
                }
                Kind::LoadH => {
                    let value = load!(half, 2);
                    x!(d) = value as i16 as u32;
                }
                Kind::LoadW => {
                    let value = load!(word, 4);
                    x!(d) = value;
                }
                Kind::LoadBu => {
                    let value = load!(byte, 1);
                    x!(d) = value;
                }
                Kind::LoadHu => {
                    let value = load!(half, 2);
                    x!(d) = value;
                }
                Kind::StoreB => store!(set_byte, 1),
                Kind::StoreH => store!(set_half, 2),
                Kind::StoreW => store!(set_word, 4),
                Kind::Alone => {
                    let value = load!(word, 4);
                    self.alone = Some(x!(a));
                    x!(d) = value;
                }
                Kind::StoreAlone => {
                    let may = self.alone.take() == Some(x!(a));
                    if may {
                        store!(set_word, 4);
                    }
                    x!(d) = (!may).into();
                }
                Kind::Change => {
                    let how = v;
                    let old = load!(word, 4, 0);
                    let by = x!(b);
                    let new = match how {
                        0 => old.wrapping_add(by),
                        1 => by,
                        4 => old ^ by,
                        8 => old | by,
                        12 => old & by,
                        16 => (old as i32).min(by as i32) as u32,
                        20 => (old as i32).max(by as i32) as u32,
                        24 => old.min(by),
                        _ => old.max(by),
                    };
                    let at_word = x!(a);
                    if space.store(at_word, 4, new).is_none()
                        && parts.store(at_word, 4, new, at(k), space).is_none()
                    {
                        fault = Some((cause::STORE, at_word));
                        count = k;
                        break;
                    }
                    x!(d) = old;
                }
                Kind::Jump => {
                    x!(d) = slot.after;
                    to = Some(v as u32);
                    more = JUMP;
                }
                Kind::JumpTo => {
                    to = Some(x!(a).wrapping_add_signed(v) & !1);
                    x!(d) = slot.after;
                    more = JUMP + 1;
                }
                Kind::Beq => jump_if!(x!(a) == x!(b)),
                Kind::Bne => jump_if!(x!(a) != x!(b)),
                Kind::Blt => jump_if!((x!(a) as i32) < x!(b) as i32),
                Kind::Bge => jump_if!(x!(a) as i32 >= x!(b) as i32),
                Kind::Bltu => jump_if!(x!(a) < x!(b)),
                Kind::Bgeu => jump_if!(x!(a) >= x!(b)),
                Kind::Control => {
                    let number = v as u32;
                    let now = at(k);
                    let old = self.control(number, now, parts);
                    let with = if b & 4 != 0 { a.into() } else { x!(a) };
                    match b & 3 {
                        1 => self.set_control(number, with, now, parts),
                        _ if a == 0 => {}
                        2 => self.set_control(number, old | with, now, parts),
                        _ => self.set_control(number, old & !with, now, parts),
                    }
                    x!(d) = old;
                }
                Kind::Fence => {}
                Kind::Call => {
                    fault = Some((cause::CALL + if self.is_machine { 3 } else { 0 }, 0));
                    count = k;
                }
                Kind::Break => {
                    fault = Some((cause::BREAK, slot.pc + u32::from(before[k].1) * 2));
                    count = k;
                }
                Kind::Return => {
                    self.come_back();
                    to = Some(self.pc);
                    more = 2;
                }
                Kind::Wait => self.sleeps = true,
                Kind::Unknown => {
                    fault = Some((cause::INSTRUCTION, v as u32));
                    count = k;
                }
            }
            self.x[0] = 0;
            if count <= k + 1 {
                break;
            }
        }
        self.now = at(count) + u64::from(more) * step;
        self.pc = match to {
            Some(to) if count == all.len() => to,
            _ => slot.pc.wrapping_add(u32::from(before[count].1) * 2),
        };
        if let Some((cause, value)) = fault {
            self.trap(cause, value);
        }
    }
}
