//! The memory of a Cortex-M, and the registers of its core.

use super::interrupts::number::{LATER, OUTER, TICK};
use super::{Arm, Fault, Line, SP, Size};

/// Where the flash and the memory begin.
pub(super) const FLASH: u32 = 0x0800_0000;
pub(super) const RAM: u32 = 0x2000_0000;

/// The timer inside the core. It counts down to zero, again and again.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Tick {
    control: u32,
    load: u32,
    /// What it stands at while it is off.
    value: u32,
    /// The cycle at which it gets to zero next.
    pub zero: Option<u64>,
}

impl Tick {
    fn step(&self) -> u64 {
        if self.control & 4 != 0 { 1 } else { 8 }
    }

    fn now(&self, now: u64) -> u32 {
        match self.zero {
            Some(zero) => {
                let left = zero.saturating_sub(now).div_ceil(self.step()) as u32;
                if left > self.load { 0 } else { left }
            }
            None => self.value,
        }
    }

    fn start(&mut self, now: u64) {
        let left = if self.value == 0 { u64::from(self.load) + 1 } else { self.value.into() };
        let runs = self.control & 1 != 0 && self.load != 0;
        self.zero = runs.then(|| now + left * self.step());
    }

    fn write(&mut self, at: u32, value: u32, now: u64) {
        self.value = self.now(now);
        match at {
            0x10 => self.control = value & 7,
            // The new one counts from the next zero on.
            0x14 => {
                self.load = value & 0xFF_FFFF;
                if self.zero.is_some() && self.value != 0 {
                    return;
                }
            }
            _ => (self.value, self.control) = (0, self.control & 7),
        }
        self.start(now);
    }

    /// It got to zero. Gives whether the program wants to know.
    pub fn pass(&mut self) -> bool {
        self.control |= 1 << 16;
        self.value = 0;
        let step = self.step();
        let next = |zero| zero + (u64::from(self.load) + 1) * step;
        self.zero = self.zero.map(next).filter(|_| self.load != 0);
        self.control & 2 != 0
    }
}

impl Arm {
    pub(super) fn line(&self, at: u32) -> Option<Line> {
        if at < 0x1000_0000 {
            return self.program.lines.get((at & 0x7FF_FFFF) as usize >> 1).copied();
        }
        let k = at.wrapping_sub(RAM) as usize;
        let half = |k: usize| Some(u16::from_le_bytes(self.ram.get(k..k + 2)?.try_into().ok()?));
        Some(Line::new(half(k)?, half(k + 2).unwrap_or(0), at))
    }

    pub(super) fn load_word(&mut self, at: u32) -> u32 {
        self.load(at, Size::Word)
    }

    pub(super) fn store_word(&mut self, at: u32, value: u32) {
        self.store(at, Size::Word, value);
    }

    #[inline]
    pub(super) fn load(&mut self, at: u32, size: Size) -> u32 {
        let k = at.wrapping_sub(RAM) as usize;
        if let Some(value) = take(&self.ram, k, size) {
            return value;
        }
        if at < 0x1000_0000
            && let Some(value) = take(&self.program.bytes, (at & 0x7FF_FFFF) as usize, size)
        {
            self.core.now += self.waits;
            return value;
        }
        self.load_far(at, size)
    }

    #[inline]
    pub(super) fn store(&mut self, at: u32, size: Size, value: u32) {
        let k = at.wrapping_sub(RAM) as usize;
        let count = bytes(size);
        match self.ram.get_mut(k..k.wrapping_add(count)) {
            Some(place) => {
                let new = &value.to_le_bytes()[..count];
                if place != new {
                    self.is_busy = true;
                    place.copy_from_slice(new);
                }
            }
            None => self.store_far(at, size, value),
        }
    }

    fn load_far(&mut self, at: u32, size: Size) -> u32 {
        // A bit of its own for each word.
        if let Some((from, bit)) = bit_of(at) {
            return self.load(from & !3, Size::Word) >> (bit | (from & 3) << 3) & 1;
        }
        let shift = (at & 3) * 8;
        let whole = match at >> 24 {
            0xE0 => {
                self.is_busy = true;
                self.read_core(at & !3)
            }
            0x40..=0x5F => match self.read_part(at & !3) {
                Some(value) => value,
                None => return self.nothing(at),
            },
            0x1F => match self.system(at & !3) {
                Some(value) => value,
                None => return self.nothing(at),
            },
            _ => return self.nothing(at),
        };
        cut(whole >> shift, size)
    }

    fn nothing(&mut self, at: u32) -> u32 {
        self.core.fault = Some(Fault::Address(at));
        0
    }

    fn store_far(&mut self, at: u32, size: Size, value: u32) {
        if let Some((from, bit)) = bit_of(at) {
            let (from, bit) = (from & !3, bit | (from & 3) << 3);
            let old = self.load(from, Size::Word);
            return self.store(from, Size::Word, old & !(1 << bit) | (value & 1) << bit);
        }
        match at >> 24 {
            0xE0 => {
                self.is_busy = true;
                let shift = (at & 3) * 8;
                match size {
                    Size::Word => self.write_core(at & !3, value, !0),
                    _ => {
                        let mask = if bytes(size) == 1 { 0xFF } else { 0xFFFF };
                        self.write_core(at & !3, (value & mask) << shift, mask << shift);
                    }
                }
            }
            0x40..=0x5F => {
                // The way to the parts repeats what is shorter than a word.
                let whole = match bytes(size) {
                    1 => (value & 0xFF) * 0x0101_0101,
                    2 => (value & 0xFFFF) * 0x1_0001,
                    _ => value,
                };
                if !self.write_part(at & !3, whole) {
                    self.nothing(at);
                }
            }
            _ => {
                self.nothing(at);
            }
        }
    }

    /// Registers of the core.
    fn read_core(&mut self, at: u32) -> u32 {
        let (irq, now) = (&mut self.irq, self.core.now);
        let bank = (at & 0x7F) / 4;
        let part = |bits: u128| if bank < 4 { (bits >> OUTER >> (bank * 32)) as u32 } else { 0 };
        match at {
            0xE000_1000 => self.counts.0,
            0xE000_1004 if self.counts.0 & 1 != 0 => now.wrapping_sub(self.counts.1) as u32,
            0xE000_1004 => self.counts.1 as u32,
            0xE000_EDFC => self.counts.2,
            0xE000_E010 => {
                let value = self.tick.control;
                self.tick.control &= 7;
                value
            }
            0xE000_E014 => self.tick.load,
            0xE000_E018 => self.tick.now(now),
            0xE000_E01C => 9000,
            0xE000_E100..0xE000_E200 => part(irq.enabled),
            0xE000_E200..0xE000_E300 => part(irq.pending),
            0xE000_E300..0xE000_E380 => part(irq.active),
            0xE000_E400..0xE000_E470 => {
                let k = (at - 0xE000_E400) as usize + usize::from(OUTER);
                u32::from_le_bytes([0, 1, 2, 3].map(|i| irq.priority[k + i]))
            }
            0xE000_ED00 => 0x411F_C231,
            0xE000_ED04 => {
                let waits = irq.pending & irq.enabled;
                let first = if waits == 0 { 0 } else { waits.trailing_zeros() };
                let outer = u32::from(irq.pending >> OUTER != 0) << 22;
                let core = u32::from(irq.pending >> LATER & 1 != 0) << 28
                    | u32::from(irq.pending >> TICK & 1 != 0) << 26;
                let alone = u32::from(irq.active.count_ones() < 2) << 11;
                u32::from(irq.runs) | first << 12 | outer | core | alone
            }
            0xE000_ED08 => irq.table,
            0xE000_ED0C => 0xFA05_0000 | u32::from(irq.group - 1) << 8,
            0xE000_ED10 => irq.sleep,
            0xE000_ED14 => irq.config,
            0xE000_ED18..0xE000_ED24 => {
                let k = (at - 0xE000_ED18) as usize + 4;
                u32::from_le_bytes([0, 1, 2, 3].map(|i| irq.priority[k + i]))
            }
            0xE000_ED24 => {
                let bit = |bits: u128, k: u32, to: u32| u32::from(bits >> k & 1 != 0) << to;
                let a = irq.active;
                irq.handlers
                    | bit(a, 4, 0)
                    | bit(a, 5, 1)
                    | bit(a, 6, 3)
                    | bit(a, 11, 7)
                    | bit(a, 14, 10)
                    | bit(a, 15, 11)
            }
            0xE000_ED28 => irq.causes,
            0xE000_ED2C => irq.hard,
            0xE000_ED34 | 0xE000_ED38 => irq.address,
            _ => 0,
        }
    }

    fn write_core(&mut self, at: u32, value: u32, mask: u32) {
        let now = self.core.now;
        let irq = &mut self.irq;
        let bank = (at & 0x7F) / 4;
        let part = if bank < 3 { u128::from(value) << (bank * 32) << OUTER } else { 0 };
        let bytes = |irq: &mut super::Interrupts, k: usize| {
            for i in (0..4).filter(|i| mask >> (i * 8) & 0xFF != 0) {
                irq.priority[k + i] = value.to_le_bytes()[i] & irq.bits;
            }
        };
        match at {
            0xE000_1000 => {
                // Starting and stopping keeps the count.
                let count =
                    if self.counts.0 & 1 != 0 { now - self.counts.1 } else { self.counts.1 };
                self.counts.0 = value;
                self.counts.1 = if value & 1 != 0 { now.wrapping_sub(count) } else { count };
            }
            0xE000_1004 if self.counts.0 & 1 != 0 => self.counts.1 = now.wrapping_sub(value.into()),
            0xE000_1004 => self.counts.1 = value.into(),
            0xE000_EDFC => self.counts.2 = value,
            0xE000_E010 | 0xE000_E014 | 0xE000_E018 => {
                self.tick.write(at & 0xFF, value, now);
                self.look_ahead();
            }
            0xE000_E100..0xE000_E180 => irq.enabled |= part,
            0xE000_E180..0xE000_E200 => irq.enabled &= !part,
            0xE000_E200..0xE000_E280 => irq.pending |= part,
            0xE000_E280..0xE000_E300 => irq.pending = irq.pending & !part | irq.lines & part,
            0xE000_E400..0xE000_E470 => bytes(irq, (at - 0xE000_E400) as usize + 16),
            0xE000_ED04 => {
                let bit = |k: u32| value >> k & 1 != 0;
                if bit(31) {
                    irq.pending |= 1 << 2;
                }
                for (set, clear, which) in [(28, 27, LATER), (26, 25, TICK)] {
                    if bit(set) {
                        irq.pending |= 1 << which;
                    } else if bit(clear) {
                        irq.pending &= !(1 << which);
                    }
                }
            }
            0xE000_ED08 => irq.table = value & 0x3FFF_FF80,
            0xE000_ED0C if value >> 16 == 0x05FA => {
                irq.group = (value >> 8 & 7) as u8 + 1;
                self.wants_reset |= value & 4 != 0;
            }
            0xE000_ED10 => irq.sleep = value & 0x16,
            0xE000_ED14 => irq.config = value,
            0xE000_ED18..0xE000_ED24 => bytes(irq, (at - 0xE000_ED18) as usize + 4),
            0xE000_ED24 => irq.handlers = value & 7 << 16,
            0xE000_ED28 => irq.causes &= !value,
            0xE000_ED2C => irq.hard &= !value,
            0xE000_EF00 => irq.pending |= 1 << (value & 0x7F) << OUTER & !0xFFFF,
            _ => {}
        }
        self.irq.see();
    }

    /// `MRS`.
    pub(super) fn special(&self, which: u8) -> u32 {
        let c = &self.core;
        let process = c.own_stack && self.irq.runs == 0;
        match which {
            0..=7 => {
                let runs = if which & 1 != 0 { u32::from(self.irq.runs) } else { 0 };
                let flags = if which & 4 == 0 { self.flags() } else { 0 };
                flags | runs
            }
            8 if process => c.other,
            9 if !process => c.other,
            8 | 9 => c.r[SP],
            16 => self.irq.primask.into(),
            17 | 18 => self.irq.base.into(),
            19 => self.irq.faultmask.into(),
            20 => u32::from(c.is_limited) | u32::from(process) << 1,
            _ => 0,
        }
    }

    /// `MSR`.
    pub(super) fn set_special(&mut self, which: u8, value: u32) {
        let process = self.core.own_stack && self.irq.runs == 0;
        match which {
            0..=3 => self.set_flags(value),
            8 | 9 if (which == 9) == process => self.core.r[SP] = value & !3,
            8 | 9 => self.core.other = value & !3,
            16 => self.irq.primask = value & 1 != 0,
            17 => self.irq.base = value as u8 & self.irq.bits,
            18 => {
                let value = value as u8 & self.irq.bits;
                if value != 0 && (self.irq.base == 0 || value < self.irq.base) {
                    self.irq.base = value;
                }
            }
            19 => self.irq.faultmask = value & 1 != 0,
            20 => {
                self.core.is_limited = value & 1 != 0;
                if self.irq.runs == 0 && process != (value & 2 != 0) {
                    self.core.own_stack = !process;
                    let core = &mut self.core;
                    std::mem::swap(&mut core.r[SP], &mut core.other);
                }
            }
            _ => {}
        }
        self.irq.see();
    }
}

fn bytes(size: Size) -> usize {
    match size {
        Size::Word => 4,
        Size::Half | Size::SignedHalf => 2,
        Size::Byte | Size::SignedByte => 1,
    }
}

/// The lower part of a value, with its sign if it has one.
pub(super) fn cut(value: u32, size: Size) -> u32 {
    match size {
        Size::Word => value,
        Size::Half => value & 0xFFFF,
        Size::Byte => value & 0xFF,
        Size::SignedHalf => value as i16 as u32,
        Size::SignedByte => value as i8 as u32,
    }
}

#[inline]
fn take(from: &[u8], at: usize, size: Size) -> Option<u32> {
    Some(match size {
        Size::Word => u32::from_le_bytes(from.get(at..at.wrapping_add(4))?.try_into().ok()?),
        Size::Half => u16::from_le_bytes(from.get(at..at.wrapping_add(2))?.try_into().ok()?).into(),
        Size::Byte => (*from.get(at)?).into(),
        Size::SignedHalf => {
            i16::from_le_bytes(from.get(at..at.wrapping_add(2))?.try_into().ok()?) as u32
        }
        Size::SignedByte => *from.get(at)? as i8 as u32,
    })
}

/// Addresses where each word stands for one bit elsewhere.
fn bit_of(at: u32) -> Option<(u32, u32)> {
    let base = match at >> 20 {
        0x220..=0x23F => 0x2000_0000,
        0x420..=0x43F => 0x4000_0000,
        _ => return None,
    };
    let k = at & 0x1FF_FFFF;
    Some((base + (k >> 5), k >> 2 & 7))
}
