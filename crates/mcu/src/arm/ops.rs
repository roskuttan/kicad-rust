//! The instructions of a Cortex-M0 to M4 (Thumb-2, without floating point), taken apart once when a
//! program is loaded.

/// Reads as zero.
pub(super) const ZERO: u8 = 16;
/// Takes what nobody wants.
pub(super) const SINK: u8 = 17;
const SP: u8 = 13;
const LR: u8 = 14;
const PC: u8 = 15;

/// What two values become.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Alu {
    And,
    Bic,
    Orr,
    Orn,
    Eor,
    Add,
    Adc,
    Sbc,
    Sub,
    Rsb,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Shift {
    Left,
    Right,
    /// The sign stays.
    Signed,
    Round,
    /// By one through the carry.
    Carry,
}

/// Whether the flags are set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Flags {
    Keep,
    Set,
    /// Not in a block of `IT`.
    Usual,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Size {
    Word,
    Half,
    Byte,
    SignedHalf,
    SignedByte,
}

/// When the register with the address changes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mode {
    Stays,
    Before,
    After,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Turn {
    Rev,
    Rev16,
    RevSigned,
    Bits,
    Zeros,
}

/// `d` takes the result of `n` and `m`, or of `n` and `v`. `t` is loaded or stored.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Op {
    Unknown,
    Nop,
    Imm {
        alu: Alu,
        flags: Flags,
        d: u8,
        n: u8,
        v: u32,
    },
    /// The same with a value that was turned, which gives a carry.
    Turned {
        alu: Alu,
        flags: Flags,
        d: u8,
        n: u8,
        v: u32,
    },
    Reg {
        alu: Alu,
        flags: Flags,
        d: u8,
        n: u8,
        m: u8,
    },
    Shifted {
        alu: Alu,
        flags: Flags,
        d: u8,
        n: u8,
        m: u8,
        shift: Shift,
        by: u8,
    },
    ShiftBy {
        shift: Shift,
        flags: Flags,
        d: u8,
        n: u8,
        m: u8,
    },
    /// Goes on somewhere else.
    MovPc {
        m: u8,
    },
    AddPc {
        m: u8,
    },
    Load {
        size: Size,
        t: u8,
        n: u8,
        off: i32,
    },
    LoadMoves {
        size: Size,
        t: u8,
        n: u8,
        off: i16,
        mode: Mode,
    },
    LoadReg {
        size: Size,
        t: u8,
        n: u8,
        m: u8,
        by: u8,
    },
    LoadAt {
        size: Size,
        t: u8,
        at: u32,
    },
    Store {
        size: Size,
        t: u8,
        n: u8,
        off: i32,
    },
    StoreMoves {
        size: Size,
        t: u8,
        n: u8,
        off: i16,
        mode: Mode,
    },
    StoreReg {
        size: Size,
        t: u8,
        n: u8,
        m: u8,
        by: u8,
    },
    LoadTwo {
        t: u8,
        u: u8,
        n: u8,
        off: i16,
        mode: Mode,
    },
    StoreTwo {
        t: u8,
        u: u8,
        n: u8,
        off: i16,
        mode: Mode,
    },
    LoadMany {
        n: u8,
        list: u16,
        down: bool,
        moves: bool,
    },
    StoreMany {
        n: u8,
        list: u16,
        down: bool,
        moves: bool,
    },
    LoadAlone {
        size: Size,
        t: u8,
        n: u8,
        off: u16,
    },
    StoreAlone {
        size: Size,
        d: u8,
        t: u8,
        n: u8,
        off: u16,
    },
    ClearAlone,
    Table {
        n: u8,
        m: u8,
        half: bool,
    },
    Jump {
        far: i32,
    },
    JumpIf {
        cond: u8,
        far: i32,
    },
    Call {
        far: i32,
    },
    JumpTo {
        m: u8,
    },
    CallTo {
        m: u8,
    },
    /// If the register is zero, or if it isn't.
    JumpZero {
        n: u8,
        not: bool,
        far: u8,
    },
    If {
        state: u8,
    },
    Mul {
        flags: Flags,
        d: u8,
        n: u8,
        m: u8,
    },
    MulAdd {
        d: u8,
        n: u8,
        m: u8,
        a: u8,
    },
    MulSub {
        d: u8,
        n: u8,
        m: u8,
        a: u8,
    },
    Long {
        signed: bool,
        adds: bool,
        low: u8,
        high: u8,
        n: u8,
        m: u8,
    },
    Div {
        signed: bool,
        d: u8,
        n: u8,
        m: u8,
    },
    Extend {
        size: Size,
        d: u8,
        n: u8,
        m: u8,
        by: u8,
    },
    Turn {
        turn: Turn,
        d: u8,
        m: u8,
    },
    MovTop {
        d: u8,
        v: u16,
    },
    Insert {
        d: u8,
        n: u8,
        low: u8,
        count: u8,
    },
    Extract {
        signed: bool,
        d: u8,
        n: u8,
        low: u8,
        count: u8,
    },
    Saturate {
        signed: bool,
        d: u8,
        n: u8,
        bits: u8,
        shift: Shift,
        by: u8,
    },
    ReadSpecial {
        d: u8,
        which: u8,
    },
    WriteSpecial {
        n: u8,
        which: u8,
    },
    /// Holds interrupts off or lets them come.
    Mask {
        off: bool,
        primask: bool,
        faultmask: bool,
    },
    Service,
    Break,
    WaitInterrupt,
    WaitEvent,
    Event,
}

fn part(w: u16, low: u8, bits: u8) -> u8 {
    (w >> low & ((1 << bits) - 1)) as u8
}

/// Makes a number of so many bits signed.
fn signed(value: u32, bits: u32) -> i32 {
    (value << (32 - bits)) as i32 >> (32 - bits)
}

pub(super) fn is_long(w: u16) -> bool {
    w >> 11 > 0b11100
}

/// `at` is the address of the instruction. `next` is what follows the first half.
pub(super) fn decode(w: u16, next: u16, at: u32) -> Op {
    if is_long(w) { long(w, next, at) } else { short(w, at) }
}

fn short(w: u16, at: u32) -> Op {
    let (d, n, m) = (part(w, 0, 3), part(w, 3, 3), part(w, 6, 3));
    let (wide, k) = (part(w, 8, 3), u32::from(w & 0xFF));
    let flags = Flags::Usual;
    let five = part(w, 6, 5);
    // From where on the program is counted for addresses.
    let here = (at & !3).wrapping_add(4);
    match w >> 11 {
        0 if five == 0 => Op::Reg { alu: Alu::Orr, flags, d, n: ZERO, m: n },
        kind @ 0..=2 => {
            let shift = [Shift::Left, Shift::Right, Shift::Signed][kind as usize];
            let by = if five == 0 { 32 } else { five };
            Op::Shifted { alu: Alu::Orr, flags, d, n: ZERO, m: n, shift, by }
        }
        3 => {
            let alu = if w & 0x200 == 0 { Alu::Add } else { Alu::Sub };
            match w & 0x400 {
                0 => Op::Reg { alu, flags, d, n, m },
                _ => Op::Imm { alu, flags, d, n, v: m.into() },
            }
        }
        4 => Op::Imm { alu: Alu::Orr, flags, d: wide, n: ZERO, v: k },
        5 => Op::Imm { alu: Alu::Sub, flags: Flags::Set, d: SINK, n: wide, v: k },
        6 => Op::Imm { alu: Alu::Add, flags, d: wide, n: wide, v: k },
        7 => Op::Imm { alu: Alu::Sub, flags, d: wide, n: wide, v: k },
        8 if w & 0x400 == 0 => {
            let two = |alu| Op::Reg { alu, flags, d, n: d, m: n };
            let by = |shift| Op::ShiftBy { shift, flags, d, n: d, m: n };
            let only = |alu| Op::Reg { alu, flags: Flags::Set, d: SINK, n: d, m: n };
            match w >> 6 & 15 {
                0 => two(Alu::And),
                1 => two(Alu::Eor),
                2 => by(Shift::Left),
                3 => by(Shift::Right),
                4 => by(Shift::Signed),
                5 => two(Alu::Adc),
                6 => two(Alu::Sbc),
                7 => by(Shift::Round),
                8 => only(Alu::And),
                9 => Op::Imm { alu: Alu::Rsb, flags, d, n, v: 0 },
                10 => only(Alu::Sub),
                11 => only(Alu::Add),
                12 => two(Alu::Orr),
                13 => Op::Mul { flags, d, n, m: d },
                14 => two(Alu::Bic),
                _ => Op::Reg { alu: Alu::Orn, flags, d, n: ZERO, m: n },
            }
        }
        8 => {
            let (d, m) = (d | part(w, 7, 1) << 3, part(w, 3, 4));
            let flags = Flags::Keep;
            match w >> 8 & 3 {
                0 if d == PC => Op::AddPc { m },
                0 => Op::Reg { alu: Alu::Add, flags, d, n: d, m },
                1 => Op::Reg { alu: Alu::Sub, flags: Flags::Set, d: SINK, n: d, m },
                2 if d == PC => Op::MovPc { m },
                2 => Op::Reg { alu: Alu::Orr, flags, d, n: ZERO, m },
                _ if w & 0x80 == 0 => Op::JumpTo { m },
                _ => Op::CallTo { m },
            }
        }
        9 => Op::LoadAt { size: Size::Word, t: wide, at: here.wrapping_add(k * 4) },
        10 | 11 => {
            let (t, by) = (d, 0);
            let store = |size| Op::StoreReg { size, t, n, m, by };
            let load = |size| Op::LoadReg { size, t, n, m, by };
            match w >> 9 & 7 {
                0 => store(Size::Word),
                1 => store(Size::Half),
                2 => store(Size::Byte),
                3 => load(Size::SignedByte),
                4 => load(Size::Word),
                5 => load(Size::Half),
                6 => load(Size::Byte),
                _ => load(Size::SignedHalf),
            }
        }
        kind @ 12..=17 => {
            let off = i32::from(five);
            match kind {
                12 => Op::Store { size: Size::Word, t: d, n, off: off * 4 },
                13 => Op::Load { size: Size::Word, t: d, n, off: off * 4 },
                14 => Op::Store { size: Size::Byte, t: d, n, off },
                15 => Op::Load { size: Size::Byte, t: d, n, off },
                16 => Op::Store { size: Size::Half, t: d, n, off: off * 2 },
                _ => Op::Load { size: Size::Half, t: d, n, off: off * 2 },
            }
        }
        18 => Op::Store { size: Size::Word, t: wide, n: SP, off: k as i32 * 4 },
        19 => Op::Load { size: Size::Word, t: wide, n: SP, off: k as i32 * 4 },
        20 => Op::Imm {
            alu: Alu::Orr,
            flags: Flags::Keep,
            d: wide,
            n: ZERO,
            v: here.wrapping_add(k * 4),
        },
        21 => Op::Imm { alu: Alu::Add, flags: Flags::Keep, d: wide, n: SP, v: k * 4 },
        22 | 23 => mixed(w),
        24 => Op::StoreMany { n: wide, list: w & 0xFF, down: false, moves: true },
        25 => {
            // What is loaded itself keeps that.
            let moves = w >> wide & 1 == 0;
            Op::LoadMany { n: wide, list: w & 0xFF, down: false, moves }
        }
        26 | 27 => match part(w, 8, 4) {
            14 => Op::Unknown,
            15 => Op::Service,
            cond => Op::JumpIf { cond, far: signed(k, 8) * 2 },
        },
        _ => Op::Jump { far: signed(u32::from(w & 0x7FF), 11) * 2 },
    }
}

/// The group that begins with 1011.
fn mixed(w: u16) -> Op {
    let (d, m) = (part(w, 0, 3), part(w, 3, 3));
    let low = u32::from(w & 0x7F) * 4;
    let extend = |size| Op::Extend { size, d, n: ZERO, m, by: 0 };
    let turn = |turn| Op::Turn { turn, d, m };
    let on_stack = |alu| Op::Imm { alu, flags: Flags::Keep, d: SP, n: SP, v: low };
    match w >> 8 & 15 {
        0 if w & 0x80 == 0 => on_stack(Alu::Add),
        0 => on_stack(Alu::Sub),
        1 | 3 | 9 | 11 => {
            let far = part(w, 3, 5) << 1 | part(w, 9, 1) << 6;
            Op::JumpZero { n: d, not: w & 0x800 != 0, far }
        }
        2 => match w >> 6 & 3 {
            0 => extend(Size::SignedHalf),
            1 => extend(Size::SignedByte),
            2 => extend(Size::Half),
            _ => extend(Size::Byte),
        },
        4 | 5 => {
            let list = w & 0xFF | (w & 0x100) << 6;
            Op::StoreMany { n: SP, list, down: true, moves: true }
        }
        6 if w & 0xE8 == 0x60 => {
            Op::Mask { off: w & 0x10 != 0, primask: w & 2 != 0, faultmask: w & 1 != 0 }
        }
        10 => match w >> 6 & 3 {
            0 => turn(Turn::Rev),
            1 => turn(Turn::Rev16),
            3 => turn(Turn::RevSigned),
            _ => Op::Unknown,
        },
        12 | 13 => {
            let list = w & 0xFF | (w & 0x100) << 7;
            Op::LoadMany { n: SP, list, down: false, moves: true }
        }
        14 => Op::Break,
        15 if w & 15 != 0 => Op::If { state: (w & 0xFF) as u8 },
        15 => hint(w >> 4 & 15),
        _ => Op::Unknown,
    }
}

fn hint(which: u16) -> Op {
    match which {
        2 => Op::WaitEvent,
        3 => Op::WaitInterrupt,
        4 => Op::Event,
        _ => Op::Nop,
    }
}

/// A number of 12 bits that stands for one of 32, and whether it was turned.
fn expand(v: u32) -> (u32, bool) {
    let low = v & 0xFF;
    match v >> 8 {
        0 => (low, false),
        1 => (low << 16 | low, false),
        2 => (low << 24 | low << 8, false),
        3 => (low * 0x0101_0101, false),
        _ => ((0x80 | v & 0x7F).rotate_right(v >> 7), true),
    }
}

fn shift_of(kind: u8, by: u8) -> (Shift, u8) {
    match (kind, by) {
        (0, _) => (Shift::Left, by),
        (1, 0) => (Shift::Right, 32),
        (1, _) => (Shift::Right, by),
        (2, 0) => (Shift::Signed, 32),
        (2, _) => (Shift::Signed, by),
        (_, 0) => (Shift::Carry, 1),
        _ => (Shift::Round, by),
    }
}

/// The kind of arithmetic, where its result goes, and what it begins with.
fn arithmetic(w: u16, d: u8) -> Option<(Alu, Flags, u8, u8)> {
    let n = part(w, 0, 4);
    let sets = w & 0x10 != 0;
    let alu = match w >> 5 & 15 {
        0 => Alu::And,
        1 => Alu::Bic,
        2 => Alu::Orr,
        3 => Alu::Orn,
        4 => Alu::Eor,
        8 => Alu::Add,
        10 => Alu::Adc,
        11 => Alu::Sbc,
        13 => Alu::Sub,
        14 => Alu::Rsb,
        _ => return None,
    };
    let d = if d == PC && sets { SINK } else { d };
    let n = if n == PC && matches!(alu, Alu::Orr | Alu::Orn) { ZERO } else { n };
    Some((alu, if sets { Flags::Set } else { Flags::Keep }, d, n))
}

fn long(w: u16, x: u16, at: u32) -> Op {
    let n = part(w, 0, 4);
    let (t, d, m) = (part(x, 12, 4), part(x, 8, 4), part(x, 0, 4));
    match (w >> 11 & 3, w >> 4 & 0x7F) {
        (1, op) if op & 0x64 == 0 => {
            let (moves, is_load) = (w & 0x20 != 0, w & 0x10 != 0);
            let down = match w >> 7 & 3 {
                1 => false,
                2 => true,
                _ => return Op::Unknown,
            };
            let moves = moves && !(is_load && x >> n & 1 != 0);
            if is_load {
                Op::LoadMany { n, list: x, down, moves }
            } else {
                Op::StoreMany { n, list: x, down, moves }
            }
        }
        (1, op) if op & 0x64 == 4 => {
            let (before, up, moves, is_load) =
                (w & 0x100 != 0, w & 0x80 != 0, w & 0x20 != 0, w & 0x10 != 0);
            let far = (x & 0xFF) * 4;
            if !before && !moves {
                let size = if x & 0x10 == 0 { Size::Byte } else { Size::Half };
                return match (up, is_load, x >> 4 & 15) {
                    (false, false, _) => Op::StoreAlone { size: Size::Word, d, t, n, off: far },
                    (false, true, _) => Op::LoadAlone { size: Size::Word, t, n, off: far },
                    (true, false, 4 | 5) => Op::StoreAlone { size, d: m, t, n, off: 0 },
                    (true, true, 0 | 1) => Op::Table { n, m, half: x & 0x10 != 0 },
                    (true, true, 4 | 5) => Op::LoadAlone { size, t, n, off: 0 },
                    _ => Op::Unknown,
                };
            }
            let off = if up { far as i16 } else { -(far as i16) };
            let mode = match (before, moves) {
                (true, false) => Mode::Stays,
                (true, true) => Mode::Before,
                _ => Mode::After,
            };
            if is_load {
                Op::LoadTwo { t, u: d, n, off, mode }
            } else {
                Op::StoreTwo { t, u: d, n, off, mode }
            }
        }
        (1, op) if op & 0x60 == 0x20 => {
            let Some((alu, flags, d, n)) = arithmetic(w, d) else { return Op::Unknown };
            let (shift, by) = shift_of(part(x, 4, 2), part(x, 12, 3) << 2 | part(x, 6, 2));
            if shift == Shift::Left && by == 0 {
                Op::Reg { alu, flags, d, n, m }
            } else {
                Op::Shifted { alu, flags, d, n, m, shift, by }
            }
        }
        (2, op) if x & 0x8000 == 0 => {
            let v =
                u32::from(w >> 10 & 1) << 11 | u32::from(x >> 12 & 7) << 8 | u32::from(x & 0xFF);
            if op & 0x20 != 0 {
                return plain(w, x, v, at);
            }
            let Some((alu, flags, d, n)) = arithmetic(w, d) else { return Op::Unknown };
            match expand(v) {
                (v, true) => Op::Turned { alu, flags, d, n, v },
                (v, false) => Op::Imm { alu, flags, d, n, v },
            }
        }
        (2, op) => branch(w, x, op),
        (3, op) if op & 0x71 == 0 => {
            let size = match w >> 5 & 3 {
                0 => Size::Byte,
                1 => Size::Half,
                2 => Size::Word,
                _ => return Op::Unknown,
            };
            if w & 0x80 != 0 {
                return Op::Store { size, t, n, off: i32::from(x & 0xFFF) };
            }
            match moving(x) {
                Some((off, Mode::Stays)) => Op::Store { size, t, n, off: off.into() },
                Some((off, mode)) => Op::StoreMoves { size, t, n, off, mode },
                None if x & 0xFC0 == 0 => Op::StoreReg { size, t, n, m, by: part(x, 4, 2) },
                None => Op::Unknown,
            }
        }
        (3, op) if op & 0x60 == 0 && op & 1 == 1 => {
            let size = match (w >> 5 & 3, w & 0x100 != 0) {
                (0, false) => Size::Byte,
                (0, true) => Size::SignedByte,
                (1, false) => Size::Half,
                (1, true) => Size::SignedHalf,
                (2, false) => Size::Word,
                _ => return Op::Unknown,
            };
            if t == PC && size != Size::Word {
                // Only tells the memory what will be wanted.
                return Op::Nop;
            }
            let far = i32::from(x & 0xFFF);
            if n == PC {
                let far = if w & 0x80 != 0 { far } else { -far };
                return Op::LoadAt {
                    size,
                    t,
                    at: (at & !3).wrapping_add(4).wrapping_add_signed(far),
                };
            }
            if w & 0x80 != 0 {
                return Op::Load { size, t, n, off: far };
            }
            match moving(x) {
                Some((off, Mode::Stays)) => Op::Load { size, t, n, off: off.into() },
                Some((off, mode)) => Op::LoadMoves { size, t, n, off, mode },
                None if x & 0xFC0 == 0 => Op::LoadReg { size, t, n, m, by: part(x, 4, 2) },
                None => Op::Unknown,
            }
        }
        (3, op) if op & 0x70 == 0x20 && x & 0xF000 == 0xF000 => {
            let kind = w >> 4 & 15;
            if x & 0xF0 == 0 && kind < 8 {
                let shift = [Shift::Left, Shift::Right, Shift::Signed, Shift::Round];
                let flags = if kind & 1 != 0 { Flags::Set } else { Flags::Keep };
                return Op::ShiftBy { shift: shift[usize::from(kind >> 1)], flags, d, n, m };
            }
            if x & 0x80 != 0 && kind < 8 {
                let size = match kind {
                    0 => Size::SignedHalf,
                    1 => Size::Half,
                    4 => Size::SignedByte,
                    5 => Size::Byte,
                    _ => return Op::Unknown,
                };
                let n = if n == PC { ZERO } else { n };
                return Op::Extend { size, d, n, m, by: part(x, 4, 2) * 8 };
            }
            let turn = match (kind, x >> 4 & 15) {
                (9, 8) => Turn::Rev,
                (9, 9) => Turn::Rev16,
                (9, 10) => Turn::Bits,
                (9, 11) => Turn::RevSigned,
                (11, 8) => Turn::Zeros,
                _ => return Op::Unknown,
            };
            Op::Turn { turn, d, m }
        }
        (3, 0x30) if x & 0xE0 == 0 => match (x & 0x10, t) {
            (0, PC) => Op::Mul { flags: Flags::Keep, d, n, m },
            (0, a) => Op::MulAdd { d, n, m, a },
            (_, a) => Op::MulSub { d, n, m, a },
        },
        (3, op) if op & 0x78 == 0x38 => match (op & 7, x >> 4 & 15) {
            (1, 15) => Op::Div { signed: true, d, n, m },
            (3, 15) => Op::Div { signed: false, d, n, m },
            (k @ (0 | 2 | 4 | 6), 0) => {
                Op::Long { signed: k & 2 == 0, adds: k & 4 != 0, low: t, high: d, n, m }
            }
            _ => Op::Unknown,
        },
        _ => Op::Unknown,
    }
}

/// An offset of 8 bits, and when it is added.
fn moving(x: u16) -> Option<(i16, Mode)> {
    if x & 0x800 == 0 {
        return None;
    }
    let far = (x & 0xFF) as i16;
    let off = if x & 0x200 != 0 { far } else { -far };
    let mode = match (x & 0x400 != 0, x & 0x100 != 0) {
        (true, true) => Mode::Before,
        (true, false) => Mode::Stays,
        _ => Mode::After,
    };
    Some((off, mode))
}

/// With a number that is taken as it is.
fn plain(w: u16, x: u16, v: u32, at: u32) -> Op {
    let (n, d) = (part(w, 0, 4), part(x, 8, 4));
    let flags = Flags::Keep;
    let here = (at & !3).wrapping_add(4);
    let low = part(x, 12, 3) << 2 | part(x, 6, 2);
    let last = part(x, 0, 5);
    let whole = (u32::from(n) << 12 | v) as u16;
    let from = if n == PC { ZERO } else { n };
    let base = if n == PC { here } else { 0 };
    let shift = if w & 0x20 != 0 && low == 0 {
        None
    } else if w & 0x20 != 0 {
        Some(Shift::Signed)
    } else {
        Some(Shift::Left)
    };
    match w >> 4 & 31 {
        0 => Op::Imm { alu: Alu::Add, flags, d, n: from, v: base.wrapping_add(v) },
        10 if n == PC => Op::Imm { alu: Alu::Orr, flags, d, n: ZERO, v: base.wrapping_sub(v) },
        10 => Op::Imm { alu: Alu::Sub, flags, d, n, v },
        4 => Op::Imm { alu: Alu::Orr, flags, d, n: ZERO, v: whole.into() },
        12 => Op::MovTop { d, v: whole },
        20 => Op::Extract { signed: true, d, n, low, count: last + 1 },
        28 => Op::Extract { signed: false, d, n, low, count: last + 1 },
        22 if last >= low => Op::Insert { d, n: from, low, count: last + 1 - low },
        k @ (16 | 18 | 24 | 26) => match shift {
            Some(shift) => {
                let signed = k < 20;
                let bits = if signed { last + 1 } else { last };
                Op::Saturate { signed, d, n, bits, shift, by: low }
            }
            None => Op::Unknown,
        },
        _ => Op::Unknown,
    }
}

fn branch(w: u16, x: u16, op: u16) -> Op {
    let sign = u32::from(w >> 10 & 1);
    let (a, b) = (u32::from(x >> 13 & 1), u32::from(x >> 11 & 1));
    let low = u32::from(x & 0x7FF);
    let far = || {
        let (a, b) = (1 ^ a ^ sign, 1 ^ b ^ sign);
        let all = sign << 23 | a << 22 | b << 21 | u32::from(w & 0x3FF) << 11 | low;
        signed(all, 24) * 2
    };
    match x >> 12 & 5 {
        0 if op & 0x38 != 0x38 => {
            let all = sign << 19 | b << 18 | a << 17 | u32::from(w & 0x3F) << 11 | low;
            Op::JumpIf { cond: part(w, 6, 4), far: signed(all, 20) * 2 }
        }
        0 => match op & 0x7F {
            0x38 | 0x39 => Op::WriteSpecial { n: part(w, 0, 4), which: x as u8 },
            0x3A if x & 0x700 == 0 => hint(x & 0xFF),
            0x3B if x >> 4 & 15 == 2 => Op::ClearAlone,
            0x3B => Op::Nop,
            0x3E | 0x3F => Op::ReadSpecial { d: part(x, 8, 4), which: x as u8 },
            _ => Op::Unknown,
        },
        1 => Op::Jump { far: far() },
        5 => Op::Call { far: far() },
        _ => Op::Unknown,
    }
}

const _: () = assert!(LR == 14 && size_of::<Op>() <= 12);
