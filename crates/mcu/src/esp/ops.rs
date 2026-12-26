//! The instructions of a RISC-V processor with the parts I, M, A and C, taken apart.

/// What an instruction does. `d` is where its result goes, `a` and `b` are its registers.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug)]
#[repr(u8)]
pub enum Kind {
    Unknown,
    Nop,
    /// `d` becomes the number, also for `lui` and `auipc`.
    Set,
    AddI,
    SltI,
    SltIu,
    XorI,
    OrI,
    AndI,
    SllI,
    SrlI,
    SraI,
    Move,
    Add,
    Sub,
    Sll,
    Slt,
    Sltu,
    Xor,
    Srl,
    Sra,
    Or,
    And,
    Mul,
    Mulh,
    Mulhsu,
    Mulhu,
    Div,
    Divu,
    Rem,
    Remu,
    LoadB,
    LoadH,
    LoadW,
    LoadBu,
    LoadHu,
    StoreB,
    StoreH,
    StoreW,
    Alone,
    StoreAlone,
    /// Changes a word in memory. `v` says how.
    Change,
    // From here on each one ends a piece.
    Jump,
    JumpTo,
    Beq,
    Bne,
    Blt,
    Bge,
    Bltu,
    Bgeu,
    /// Control registers: `b` is the way, `v` the number of the register.
    Control,
    /// The code in memory may have changed.
    Fence,
    Call,
    Break,
    Return,
    Wait,
}

impl Kind {
    /// Whether nothing can come behind it without looking around first.
    pub fn ends(self) -> bool {
        self as u8 >= Kind::Jump as u8 || self == Kind::Unknown
    }
}

/// One instruction, eight bytes. An address to jump to is whole in `v`.
#[derive(Clone, Copy, Debug)]
pub struct Op {
    pub kind: Kind,
    pub d: u8,
    pub a: u8,
    pub b: u8,
    pub v: i32,
}

/// Whether an instruction that begins like this has four bytes.
pub fn is_long(first: u16) -> bool {
    first & 3 == 3
}

fn op(kind: Kind, d: u32, a: u32, b: u32, v: i32) -> Op {
    Op { kind, d: d as u8 & 31, a: a as u8 & 31, b: b as u8 & 31, v }
}

/// Takes the instruction at an address apart.
pub fn decode(first: u16, second: u16, at: u32) -> Op {
    let out = if is_long(first) {
        long(u32::from(second) << 16 | u32::from(first), at)
    } else {
        short(first.into(), at)
    };
    // What only has a result does nothing if that goes nowhere.
    let is_plain = (out.kind as u8) >= Kind::Set as u8 && (out.kind as u8) <= Kind::Remu as u8;
    match out.kind {
        _ if is_plain && out.d == 0 => op(Kind::Nop, 0, 0, 0, 0),
        Kind::AddI if out.a == 0 => op(Kind::Set, out.d.into(), 0, 0, out.v),
        Kind::AddI if out.v == 0 => op(Kind::Move, out.d.into(), out.a.into(), 0, 0),
        _ => out,
    }
}

fn long(w: u32, at: u32) -> Op {
    let (d, how, a, b) = (w >> 7 & 31, w >> 12 & 7, w >> 15 & 31, w >> 20 & 31);
    let imm = w as i32 >> 20;
    let far = |by: i32| at.wrapping_add_signed(by) as i32;
    let bad = op(Kind::Unknown, 0, 0, 0, w as i32);
    match w & 0x7F {
        0x37 => op(Kind::Set, d, 0, 0, (w & 0xFFFF_F000) as i32),
        0x17 => op(Kind::Set, d, 0, 0, far((w & 0xFFFF_F000) as i32)),
        0x6F => {
            let by = (w as i32 >> 31) << 20
                | (w & 0xF_F000) as i32
                | (w >> 9 & 0x800) as i32
                | (w >> 20 & 0x7FE) as i32;
            op(Kind::Jump, d, 0, 0, far(by))
        }
        0x67 if how == 0 => op(Kind::JumpTo, d, a, 0, imm),
        0x63 => {
            let by = (w as i32 >> 31) << 12
                | (w << 4 & 0x800) as i32
                | (w >> 20 & 0x7E0) as i32
                | (w >> 7 & 0x1E) as i32;
            let kind = match how {
                0 => Kind::Beq,
                1 => Kind::Bne,
                4 => Kind::Blt,
                5 => Kind::Bge,
                6 => Kind::Bltu,
                7 => Kind::Bgeu,
                _ => return bad,
            };
            op(kind, 0, a, b, far(by))
        }
        0x03 => {
            let kind = match how {
                0 => Kind::LoadB,
                1 => Kind::LoadH,
                2 => Kind::LoadW,
                4 => Kind::LoadBu,
                5 => Kind::LoadHu,
                _ => return bad,
            };
            op(kind, d, a, 0, imm)
        }
        0x23 => {
            let kind = match how {
                0 => Kind::StoreB,
                1 => Kind::StoreH,
                2 => Kind::StoreW,
                _ => return bad,
            };
            op(kind, 0, a, b, imm & !31 | d as i32)
        }
        0x13 => {
            let by = b as i32;
            let kind = match (how, w >> 25) {
                (0, _) => Kind::AddI,
                (2, _) => Kind::SltI,
                (3, _) => Kind::SltIu,
                (4, _) => Kind::XorI,
                (6, _) => Kind::OrI,
                (7, _) => Kind::AndI,
                (1, 0) => return op(Kind::SllI, d, a, 0, by),
                (5, 0) => return op(Kind::SrlI, d, a, 0, by),
                (5, 0x20) => return op(Kind::SraI, d, a, 0, by),
                _ => return bad,
            };
            op(kind, d, a, 0, imm)
        }
        0x33 => {
            let kind = match (w >> 25, how) {
                (0, 0) => Kind::Add,
                (0x20, 0) => Kind::Sub,
                (0, 1) => Kind::Sll,
                (0, 2) => Kind::Slt,
                (0, 3) => Kind::Sltu,
                (0, 4) => Kind::Xor,
                (0, 5) => Kind::Srl,
                (0x20, 5) => Kind::Sra,
                (0, 6) => Kind::Or,
                (0, 7) => Kind::And,
                (1, 0) => Kind::Mul,
                (1, 1) => Kind::Mulh,
                (1, 2) => Kind::Mulhsu,
                (1, 3) => Kind::Mulhu,
                (1, 4) => Kind::Div,
                (1, 5) => Kind::Divu,
                (1, 6) => Kind::Rem,
                (1, 7) => Kind::Remu,
                _ => return bad,
            };
            op(kind, d, a, b, 0)
        }
        0x0F if how == 0 => op(Kind::Nop, 0, 0, 0, 0),
        0x0F if how == 1 => op(Kind::Fence, 0, 0, 0, 0),
        0x2F if how == 2 => match w >> 27 {
            2 if b == 0 => op(Kind::Alone, d, a, 0, 0),
            3 => op(Kind::StoreAlone, d, a, b, 0),
            k @ (0 | 1 | 4 | 8 | 12 | 16 | 20 | 24 | 28) => op(Kind::Change, d, a, b, k as i32),
            _ => bad,
        },
        0x73 => match (how, w >> 20) {
            (0, 0) if a == 0 && d == 0 => op(Kind::Call, 0, 0, 0, 0),
            (0, 1) if a == 0 && d == 0 => op(Kind::Break, 0, 0, 0, 0),
            (0, 0x302 | 0x002) => op(Kind::Return, 0, 0, 0, (w >> 28) as i32),
            (0, 0x105) => op(Kind::Wait, 0, 0, 0, 0),
            (1..=3 | 5..=7, k) => op(Kind::Control, d, a, how, k as i32),
            _ => bad,
        },
        _ => bad,
    }
}

fn short(w: u32, at: u32) -> Op {
    let bit = |from: u32, to: u32| (w >> from & 1) << to;
    // The short names of registers, and the whole ones.
    let (x, y) = (8 + (w >> 7 & 7), 8 + (w >> 2 & 7));
    let (d, s) = (w >> 7 & 31, w >> 2 & 31);
    let small = (w << 19) as i32 >> 31 << 5 | s as i32;
    let far = |by: i32| at.wrapping_add_signed(by) as i32;
    let bad = op(Kind::Unknown, 0, 0, 0, w as i32);
    match (w & 3, w >> 13 & 7) {
        (0, 0) => {
            let v = (w >> 7 & 0x30) | (w >> 1 & 0x3C0) | bit(6, 2) | bit(5, 3);
            if v == 0 { bad } else { op(Kind::AddI, y, 2, 0, v as i32) }
        }
        (0, 2 | 6) => {
            let v = (w >> 7 & 0x38 | bit(6, 2) | bit(5, 6)) as i32;
            if w >> 13 & 7 == 2 { op(Kind::LoadW, y, x, 0, v) } else { op(Kind::StoreW, 0, x, y, v) }
        }
        (1, 0) => op(Kind::AddI, d, d, 0, small),
        (1, 1 | 5) => {
            let v = bit(12, 11)
                | bit(11, 4)
                | (w >> 1 & 0x300)
                | bit(8, 10)
                | bit(7, 6)
                | bit(6, 7)
                | (w >> 2 & 0xE)
                | bit(2, 5);
            let link = if w >> 13 & 7 == 1 { 1 } else { 0 };
            op(Kind::Jump, link, 0, 0, far((v << 20) as i32 >> 20))
        }
        (1, 2) => op(Kind::Set, d, 0, 0, small),
        (1, 3) if d == 2 => {
            let v = bit(12, 9) | bit(6, 4) | bit(5, 6) | (w << 4 & 0x180) | bit(2, 5);
            if v == 0 { bad } else { op(Kind::AddI, 2, 2, 0, (v << 22) as i32 >> 22) }
        }
        (1, 3) => {
            if small == 0 {
                bad
            } else {
                op(Kind::Set, d, 0, 0, small << 12)
            }
        }
        (1, 4) => {
            let by = small & 31;
            match w >> 10 & 7 {
                0 => op(Kind::SrlI, x, x, 0, by),
                1 => op(Kind::SraI, x, x, 0, by),
                2 | 6 => op(Kind::AndI, x, x, 0, small),
                3 => {
                    let kinds = [Kind::Sub, Kind::Xor, Kind::Or, Kind::And];
                    op(kinds[(w >> 5 & 3) as usize], x, x, y, 0)
                }
                _ => bad,
            }
        }
        (1, 6 | 7) => {
            let v = bit(12, 8)
                | bit(11, 4)
                | bit(10, 3)
                | (w << 1 & 0xC0)
                | (w >> 2 & 6)
                | bit(2, 5);
            let kind = if w >> 13 & 1 == 0 { Kind::Beq } else { Kind::Bne };
            op(kind, 0, x, 0, far((v << 23) as i32 >> 23))
        }
        (2, 0) => op(Kind::SllI, d, d, 0, small & 31),
        (2, 2) if d != 0 => {
            let v = bit(12, 5) | (w >> 2 & 0x1C) | (w << 4 & 0xC0);
            op(Kind::LoadW, d, 2, 0, v as i32)
        }
        (2, 4) => match (w >> 12 & 1, d, s) {
            (0, 0, 0) => bad,
            (0, _, 0) => op(Kind::JumpTo, 0, d, 0, 0),
            (0, ..) => op(Kind::AddI, d, s, 0, 0),
            (_, 0, 0) => op(Kind::Break, 0, 0, 0, 0),
            (_, _, 0) => op(Kind::JumpTo, 1, d, 0, 0),
            _ => op(Kind::Add, d, d, s, 0),
        },
        (2, 6) => {
            let v = (w >> 7 & 0x3C) | (w >> 1 & 0xC0);
            op(Kind::StoreW, 0, 2, s, v as i32)
        }
        _ => bad,
    }
}
