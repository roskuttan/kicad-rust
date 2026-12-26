//! Interrupts and faults of a Cortex-M, by their priority.

use super::{Arm, Fault, LR, SP};

/// Lower than everything.
pub(super) const NOTHING: i16 = 256;

pub(super) mod number {
    pub const NMI: u8 = 2;
    pub const HARD: u8 = 3;
    pub const BUS: u8 = 5;
    pub const USAGE: u8 = 6;
    pub const SERVICE: u8 = 11;
    pub const LATER: u8 = 14;
    pub const TICK: u8 = 15;
    pub const OUTER: u8 = 16;
}
use number::*;

/// Numbers are those of the table at the start of the program: 16 is the first from outside of the core.
#[derive(Clone, Debug)]
pub(super) struct Interrupts {
    pub pending: u128,
    pub active: u128,
    pub enabled: u128,
    /// Lines that are held now.
    pub lines: u128,
    pub priority: [u8; 128],
    /// How many of the lowest bits of a priority don't matter for going first.
    pub group: u8,
    /// What the chip has of the eight bits.
    pub bits: u8,
    pub primask: bool,
    pub faultmask: bool,
    pub base: u8,
    /// The table.
    pub table: u32,
    pub sleep: u32,
    pub config: u32,
    pub handlers: u32,
    pub causes: u32,
    pub hard: u32,
    pub address: u32,
    /// The one that runs, or 0.
    pub runs: u8,
    /// Something waits that may go first.
    pub is_due: bool,
}

/// Those that are always listened to: reset, NMI, the hard fault, the service call and what follows.
const ALWAYS: u128 = 0b1101_1000_0000_1110;

impl Interrupts {
    pub fn new(bits: u8, config: u32) -> Interrupts {
        Interrupts {
            pending: 0,
            active: 0,
            enabled: ALWAYS,
            lines: 0,
            priority: [0; 128],
            group: 1,
            bits,
            primask: false,
            faultmask: false,
            base: 0,
            table: 0,
            sleep: 0,
            config,
            handlers: 0,
            causes: 0,
            hard: 0,
            address: 0,
            runs: 0,
            is_due: false,
        }
    }

    fn of(&self, which: u8) -> i16 {
        match which {
            1 => -3,
            NMI => -2,
            HARD => -1,
            k => i16::from(self.priority[usize::from(k)]),
        }
    }

    /// Only what counts for going first.
    fn grouped(&self, priority: i16) -> i16 {
        if priority < 0 { priority } else { priority & (0xFF << self.group & 0xFF) }
    }

    /// How urgent what runs now is. `masked` counts that interrupts may be held off.
    fn level(&self, masked: bool) -> i16 {
        let mut level = NOTHING;
        let mut left = self.active;
        while left != 0 {
            let k = left.trailing_zeros() as u8;
            left &= left - 1;
            level = level.min(self.grouped(self.of(k)));
        }
        if self.base != 0 {
            level = level.min(self.grouped(self.base.into()));
        }
        if self.primask && masked {
            level = level.min(0);
        }
        if self.faultmask {
            level = level.min(-1);
        }
        level
    }

    /// The most urgent one that waits.
    fn first(&self) -> Option<(u8, i16)> {
        let mut left = self.pending & self.enabled;
        let mut best: Option<(u8, i16)> = None;
        while left != 0 {
            let k = left.trailing_zeros() as u8;
            left &= left - 1;
            let priority = self.of(k);
            if best.is_none_or(|b| priority < b.1) {
                best = Some((k, priority));
            }
        }
        best
    }

    pub fn see(&mut self) {
        self.is_due = self.pending & self.enabled != 0
            && self.first().is_some_and(|(_, p)| self.grouped(p) < self.level(true));
    }

    /// Whether something ends a sleep. It does even while interrupts are held off.
    pub fn wakes(&self) -> bool {
        self.pending & self.enabled != 0
            && self.first().is_some_and(|(_, p)| self.grouped(p) < self.level(false))
    }

    pub fn raise(&mut self, which: u8) {
        self.pending |= 1 << which;
        self.see();
    }

    /// The lines from outside of the core, a bit for each from the first on.
    pub fn hold(&mut self, lines: u128) {
        let lines = lines << OUTER;
        let new = lines & !self.lines;
        self.lines = lines;
        if new != 0 {
            self.pending |= new;
            self.see();
        }
    }
}

impl Arm {
    /// Lets the most urgent interrupt run.
    pub(super) fn interrupt(&mut self) {
        let Some((which, _)) = self.irq.first() else { return };
        self.enter(which);
    }

    fn enter(&mut self, which: u8) {
        self.core.sleeps = false;
        let status = self.status();
        let is_thread = self.irq.runs == 0;
        let mut to = self.core.r[SP];
        // A place on the stack that is a multiple of eight, if the program wants that.
        let odd = self.irq.config >> 9 & 1 != 0 && to & 4 != 0;
        to = to.wrapping_sub(32) & if odd { !7 } else { !3 };
        let r = &self.core.r;
        let frame =
            [r[0], r[1], r[2], r[3], r[12], r[LR], self.core.pc, status | u32::from(odd) << 9];
        for (k, value) in frame.into_iter().enumerate() {
            self.store_word(to.wrapping_add(k as u32 * 4), value);
        }
        self.core.r[SP] = to;
        let back = match (is_thread, self.core.own_stack) {
            (false, _) => 0xFFFF_FFF1,
            (true, false) => 0xFFFF_FFF9,
            (true, true) => 0xFFFF_FFFD,
        };
        if is_thread && self.core.own_stack {
            std::mem::swap(&mut self.core.r[SP], &mut self.core.other);
        }
        self.core.r[LR] = back;
        self.core.fault = None;
        self.jump_to_handler(which);
        self.core.now += 12 + self.refill;
    }

    fn jump_to_handler(&mut self, which: u8) {
        self.irq.pending &= !(1 << which);
        self.irq.active |= 1 << which;
        self.is_busy = true;
        self.irq.runs = which;
        self.irq.see();
        self.core.block = 0;
        self.core.alone = None;
        self.core.event = true;
        let to = self.load_word(self.irq.table.wrapping_add(u32::from(which) * 4));
        self.core.pc = to & !1;
        if to & 1 == 0 {
            self.core.fault = Some(Fault::Kind);
        }
    }

    /// Comes back from an interrupt.
    pub(super) fn leave(&mut self, back: u32) {
        let which = self.irq.runs;
        let to_thread = back & 8 != 0;
        let own = back & 4 != 0;
        if !matches!(back & 15, 1 | 9 | 13) || self.irq.active >> which & 1 == 0 {
            self.core.fault = Some(Fault::Return);
            return;
        }
        self.irq.active &= !(1 << which);
        self.is_busy = true;
        if which != HARD && which != NMI {
            self.irq.faultmask = false;
        }
        // A line that is still held asks again.
        self.irq.pending |= self.irq.lines & 1 << which;
        self.irq.see();
        if self.irq.is_due
            && let Some((next, _)) = self.irq.first()
        {
            // The next one follows at once, and the stack stays.
            self.core.r[LR] = back;
            self.jump_to_handler(next);
            self.core.now += 6 + self.refill;
            return;
        }
        if to_thread && own {
            std::mem::swap(&mut self.core.r[SP], &mut self.core.other);
        }
        self.core.own_stack = if to_thread { own } else { self.core.own_stack };
        let from = self.core.r[SP];
        let word = |arm: &mut Arm, k: u32| arm.load_word(from.wrapping_add(k * 4));
        for (k, r) in [0, 1, 2, 3, 12, LR].into_iter().enumerate() {
            self.core.r[r] = word(self, k as u32);
        }
        let pc = word(self, 6);
        let status = word(self, 7);
        self.core.pc = pc & !1;
        self.core.r[SP] = from.wrapping_add(32) | if status >> 9 & 1 != 0 { 4 } else { 0 };
        self.set_flags(status);
        self.core.block = (status >> 25 & 3 | status >> 8 & 0xFC) as u8;
        self.irq.runs = (status & 0x7F) as u8;
        self.core.alone = None;
        self.core.event = true;
        self.core.now += 12 + self.refill;
        self.irq.see();
        // Sleeps between interrupts, if the program wants that.
        if to_thread && self.irq.sleep & 2 != 0 {
            self.core.sleeps = true;
        }
    }

    /// Tells the program of a fault, or stops for good if that fails too.
    pub(super) fn fail(&mut self, fault: Fault) {
        let at = self.core.pc;
        self.trouble.get_or_insert((at, fault));
        let (which, cause) = match fault {
            Fault::Instruction => (USAGE, 1 << 16),
            Fault::Kind => (USAGE, 1 << 17),
            Fault::Return => (USAGE, 1 << 18),
            Fault::Aligned(_) => (USAGE, 1 << 24),
            Fault::Division => (USAGE, 1 << 25),
            Fault::Address(at) => {
                self.irq.address = at;
                (BUS, 1 << 9 | 1 << 15)
            }
            Fault::Break => (HARD, 0),
        };
        self.irq.causes |= cause;
        let level = self.irq.level(true);
        if level <= -1 {
            self.is_dead = true;
            return;
        }
        let listens = which != HARD
            && self.irq.handlers >> (which + 12) & 1 != 0
            && self.irq.grouped(self.irq.of(which)) < level;
        if listens {
            self.enter(which);
        } else {
            self.irq.hard |= if fault == Fault::Break { 1 << 31 } else { 1 << 30 };
            self.enter(HARD);
        }
    }

    /// `XPSR`.
    pub(super) fn status(&self) -> u32 {
        let c = &self.core;
        let block = u32::from(c.block);
        self.flags() | 1 << 24 | (block & 3) << 25 | (block & 0xFC) << 8 | u32::from(self.irq.runs)
    }

    pub(super) fn flags(&self) -> u32 {
        let c = &self.core;
        [c.n, c.z, c.c, c.v, c.q].iter().fold(0, |all, bit| all << 1 | u32::from(*bit)) << 27
    }

    pub(super) fn set_flags(&mut self, status: u32) {
        let bit = |k: u32| status >> k & 1 != 0;
        let c = &mut self.core;
        (c.n, c.z, c.c, c.v, c.q) = (bit(31), bit(30), bit(29), bit(28), bit(27));
    }
}
