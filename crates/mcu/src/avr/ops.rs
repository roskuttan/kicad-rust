//! The instructions of an AVR, taken apart once when a program is loaded.

/// `d` and `r` are registers, `k` a number, `b` a bit, `a` an address.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Op {
    Nop,
    /// Nothing that this processor knows.
    Unknown,
    Movw(u8, u8),
    Muls(u8, u8),
    Mulsu(u8, u8),
    Fmul(u8, u8),
    Fmuls(u8, u8),
    Fmulsu(u8, u8),
    Mul(u8, u8),
    Cpc(u8, u8),
    Sbc(u8, u8),
    Add(u8, u8),
    Cpse(u8, u8),
    Cp(u8, u8),
    Sub(u8, u8),
    Adc(u8, u8),
    And(u8, u8),
    Eor(u8, u8),
    Or(u8, u8),
    Mov(u8, u8),
    Cpi(u8, u8),
    Sbci(u8, u8),
    Subi(u8, u8),
    Ori(u8, u8),
    Andi(u8, u8),
    Ldi(u8, u8),
    /// From where a pair of registers points, with what is added to it.
    Ldd(u8, u8, u8),
    Std(u8, u8, u8),
    /// The pair goes on by one after it, or back by one before it.
    LdAfter(u8, u8),
    LdBefore(u8, u8),
    StAfter(u8, u8),
    StBefore(u8, u8),
    Lds(u8, u16),
    Sts(u8, u16),
    Lpm(u8),
    LpmAfter(u8),
    Pop(u8),
    Push(u8),
    Com(u8),
    Neg(u8),
    Swap(u8),
    Inc(u8),
    Asr(u8),
    Lsr(u8),
    Ror(u8),
    Dec(u8),
    /// The bits of the status that are set or cleared.
    Set(u8),
    Clear(u8),
    Ret,
    Reti,
    Sleep,
    Wdr,
    Spm,
    Ijmp,
    Icall,
    Jmp(u16),
    Call(u16),
    Rjmp(i16),
    Rcall(i16),
    Adiw(u8, u8),
    Sbiw(u8, u8),
    Cbi(u8, u8),
    Sbi(u8, u8),
    Sbic(u8, u8),
    Sbis(u8, u8),
    In(u8, u8),
    Out(u8, u8),
    /// The bit of the status, and how far to go if it is set or cleared.
    IfSet(u8, i8),
    IfClear(u8, i8),
    Bld(u8, u8),
    Bst(u8, u8),
    Sbrc(u8, u8),
    Sbrs(u8, u8),
}

pub(super) const X: u8 = 26;
pub(super) const Y: u8 = 28;
pub(super) const Z: u8 = 30;

/// Whether an instruction takes two words.
pub(super) fn is_long(w: u16) -> bool {
    w & 0xFC0F == 0x9000 || w & 0xFE0C == 0x940C
}

/// `next` is the word behind it.
pub(super) fn decode(w: u16, next: u16) -> Op {
    let d = (w >> 4 & 31) as u8;
    let r = (w & 15 | w >> 5 & 16) as u8;
    let high = (w >> 4 & 15) as u8 + 16;
    let k = (w & 15 | w >> 4 & 0xF0) as u8;
    let bit = (w & 7) as u8;
    let port = (w >> 3 & 31) as u8;
    match w >> 12 {
        0x0 => match w >> 8 & 15 {
            0 if w == 0 => Op::Nop,
            1 => Op::Movw((w >> 4 & 15) as u8 * 2, (w & 15) as u8 * 2),
            2 => Op::Muls(high, (w & 15) as u8 + 16),
            3 => {
                let (d, r) = ((w >> 4 & 7) as u8 + 16, (w & 7) as u8 + 16);
                match (w >> 7 & 1, w >> 3 & 1) {
                    (0, 0) => Op::Mulsu(d, r),
                    (0, _) => Op::Fmul(d, r),
                    (_, 0) => Op::Fmuls(d, r),
                    _ => Op::Fmulsu(d, r),
                }
            }
            4..=7 => Op::Cpc(d, r),
            8..=11 => Op::Sbc(d, r),
            12..=15 => Op::Add(d, r),
            _ => Op::Unknown,
        },
        0x1 => match w >> 10 & 3 {
            0 => Op::Cpse(d, r),
            1 => Op::Cp(d, r),
            2 => Op::Sub(d, r),
            _ => Op::Adc(d, r),
        },
        0x2 => match w >> 10 & 3 {
            0 => Op::And(d, r),
            1 => Op::Eor(d, r),
            2 => Op::Or(d, r),
            _ => Op::Mov(d, r),
        },
        0x3 => Op::Cpi(high, k),
        0x4 => Op::Sbci(high, k),
        0x5 => Op::Subi(high, k),
        0x6 => Op::Ori(high, k),
        0x7 => Op::Andi(high, k),
        0x8 | 0xA => {
            let q = (w & 7 | w >> 7 & 0x18 | w >> 8 & 0x20) as u8;
            let pair = if w & 8 == 0 { Z } else { Y };
            if w & 0x200 == 0 { Op::Ldd(d, pair, q) } else { Op::Std(d, pair, q) }
        }
        0x9 => match w >> 8 & 15 {
            0 | 1 => match w & 15 {
                0 => Op::Lds(d, next),
                1 => Op::LdAfter(d, Z),
                2 => Op::LdBefore(d, Z),
                4 | 6 => Op::Lpm(d),
                5 | 7 => Op::LpmAfter(d),
                9 => Op::LdAfter(d, Y),
                10 => Op::LdBefore(d, Y),
                12 => Op::Ldd(d, X, 0),
                13 => Op::LdAfter(d, X),
                14 => Op::LdBefore(d, X),
                15 => Op::Pop(d),
                _ => Op::Unknown,
            },
            2 | 3 => match w & 15 {
                0 => Op::Sts(d, next),
                1 => Op::StAfter(d, Z),
                2 => Op::StBefore(d, Z),
                9 => Op::StAfter(d, Y),
                10 => Op::StBefore(d, Y),
                12 => Op::Std(d, X, 0),
                13 => Op::StAfter(d, X),
                14 => Op::StBefore(d, X),
                15 => Op::Push(d),
                _ => Op::Unknown,
            },
            4 | 5 => match (w & 15, w) {
                (0, _) => Op::Com(d),
                (1, _) => Op::Neg(d),
                (2, _) => Op::Swap(d),
                (3, _) => Op::Inc(d),
                (5, _) => Op::Asr(d),
                (6, _) => Op::Lsr(d),
                (7, _) => Op::Ror(d),
                (10, _) => Op::Dec(d),
                (8, 0x9508) => Op::Ret,
                (8, 0x9518) => Op::Reti,
                (8, 0x9588) => Op::Sleep,
                // A stop for a debugger is nothing without one.
                (8, 0x9598) => Op::Nop,
                (8, 0x95A8) => Op::Wdr,
                (8, 0x95C8 | 0x95D8) => Op::Lpm(0),
                (8, 0x95E8 | 0x95F8) => Op::Spm,
                (8, _) if w & 0xFF80 == 0x9400 => Op::Set(1 << (w >> 4 & 7)),
                (8, _) if w & 0xFF80 == 0x9480 => Op::Clear(1 << (w >> 4 & 7)),
                (9, 0x9409) => Op::Ijmp,
                (9, 0x9509) => Op::Icall,
                // More than 64 Ki words are in none of those that are known here.
                (12 | 13, _) => Op::Jmp(next),
                (14 | 15, _) => Op::Call(next),
                _ => Op::Unknown,
            },
            6 | 7 => {
                let pair = 24 + (w >> 4 & 3) as u8 * 2;
                let k = (w & 15 | w >> 2 & 0x30) as u8;
                if w & 0x100 == 0 { Op::Adiw(pair, k) } else { Op::Sbiw(pair, k) }
            }
            8 => Op::Cbi(port, bit),
            9 => Op::Sbic(port, bit),
            10 => Op::Sbi(port, bit),
            11 => Op::Sbis(port, bit),
            _ => Op::Mul(d, r),
        },
        0xB => {
            let a = (w & 15 | w >> 5 & 0x30) as u8;
            if w & 0x800 == 0 { Op::In(d, a) } else { Op::Out(d, a) }
        }
        0xC => Op::Rjmp((w << 4) as i16 >> 4),
        0xD => Op::Rcall((w << 4) as i16 >> 4),
        0xE => Op::Ldi(high, k),
        _ => {
            let far = ((w >> 3 & 127) << 9) as i16 >> 9;
            match w >> 10 & 3 {
                0 => Op::IfSet(bit, far as i8),
                1 => Op::IfClear(bit, far as i8),
                _ if w & 8 != 0 => Op::Unknown,
                2 if w & 0x200 == 0 => Op::Bld(d, bit),
                2 => Op::Bst(d, bit),
                _ if w & 0x200 == 0 => Op::Sbrc(d, bit),
                _ => Op::Sbrs(d, bit),
            }
        }
    }
}
