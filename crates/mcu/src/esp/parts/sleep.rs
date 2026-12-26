//! Sleep. In light sleep all stands still but the small part that stays on, and goes on afterwards as if
//! nothing had been. From deep sleep the program begins anew.

use super::{Parts, base, due, source};

const WANTS: u32 = 0x120;
const REFUSES: u32 = 0x124;
const WAKERS: u32 = 0x128;
const CLEAR_REFUSED: u32 = 0x130;
const WOKE_BY: u32 = 0x140;
const REFUSED_BY: u32 = 0x144;
const TOLD: u32 = 0x15C;
const TOLD_NOW: u32 = 0x160;
const TELLS: u32 = 0x164;
const CLEAR: u32 = 0x168;

/// What can wake it, as the registers count it.
mod by {
    /// Levels of the first eight pins.
    pub const FIRST_PINS: u32 = 1 << 1;
    pub const PINS: u32 = 1 << 2;
    pub const CLOCK: u32 = 1 << 4;
    pub const RADIO: u32 = 1 << 3 | 1 << 5 | 1 << 10;
    pub const SERIAL: u32 = 1 << 6 | 1 << 7;
}

/// Bits of what it tells afterwards.
const REFUSED: u32 = 1 << 30;
const WOKE: u32 = 1 << 31;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Sleep {
    #[default]
    Awake,
    /// The program wants it.
    Soon,
    Light,
    Deep,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Rest {
    pub sleep: Sleep,
    /// All the time that it has slept, in ticks. The rest of the chip doesn't notice that it went by.
    pub slept: u64,
    /// The serial ports at which something came while it slept.
    stirred: u32,
}

impl Parts {
    pub(super) fn read_power(&self, k: u32) -> u32 {
        let at = |k| self.get(base::POWER + k);
        match k {
            WANTS => at(WANTS) & !(1 << 31),
            TOLD_NOW => at(TOLD) & at(TELLS),
            _ => at(k),
        }
    }

    pub(super) fn write_power(&mut self, k: u32, value: u32) {
        let at = base::POWER + k;
        match k {
            WANTS if value >> 31 != 0 => {
                self.set(at, value & !(1 << 31));
                self.rest.sleep = Sleep::Soon;
                self.is_urgent = true;
            }
            CLEAR_REFUSED if value >> 31 != 0 => self.set(base::POWER + REFUSED_BY, 0),
            CLEAR => {
                self.set(base::POWER + TOLD, self.get(base::POWER + TOLD) & !value);
                self.tell_power();
            }
            WOKE_BY | REFUSED_BY | TOLD_NOW => {}
            _ => {
                self.set(at, value);
                self.tell_power();
            }
        }
    }

    fn tell_power(&mut self) {
        let is_on = self.read_power(TOLD_NOW) != 0;
        self.raise(source::POWER, is_on);
    }

    fn tells_power(&mut self, what: u32) {
        self.set(base::POWER + TOLD, self.get(base::POWER + TOLD) | what);
        self.tell_power();
    }

    /// Everything that would wake it now, whether it may or not.
    fn wakers(&self) -> u32 {
        let levels = self.levels();
        let first = self.get(base::ALWAYS + 0x40);
        let (chosen, wanted) = (first >> 15 & 0xFF, first >> 23 & 0xFF);
        let mut out = 0;
        if chosen & !(levels ^ wanted) != 0 {
            out |= by::FIRST_PINS;
        }
        if self.pins_wake() {
            out |= by::PINS;
        }
        if self.low_rang >> 31 != 0 {
            out |= by::CLOCK;
        }
        if self.wakes() {
            out |= by::RADIO;
        }
        out | self.rest.stirred << 6 & by::SERIAL
    }

    /// Goes to sleep as the program wants it, unless something speaks against it. True for deep sleep.
    pub fn fall_asleep(&mut self) -> bool {
        self.rest.sleep = Sleep::Awake;
        self.rest.stirred = 0;
        let refuses = self.get(base::POWER + REFUSES);
        let against = self.wakers() & refuses & 0x7FFF_FFFF;
        if refuses >> 31 != 0 && against != 0 {
            self.set(base::POWER + REFUSED_BY, against);
            self.tells_power(REFUSED);
            return false;
        }
        // The program leaves a note for what is burnt in, which looks at it when it wakes.
        let is_deep = self.get(base::ALWAYS + 0x24) & 1 != 0;
        self.rest.sleep = if is_deep { Sleep::Deep } else { Sleep::Light };
        is_deep
    }

    /// Wakes if there is a reason to.
    pub fn wakes_up(&mut self) -> bool {
        let why = self.wakers() & self.get(base::POWER + WAKERS);
        if why == 0 {
            return false;
        }
        if why & by::FIRST_PINS != 0 {
            let at = base::ALWAYS + 0x40;
            let (conf, levels) = (self.get(at), self.levels());
            let right = conf >> 15 & !(levels ^ conf >> 23) & 0xFF;
            self.set(at, conf & !0xFF | right);
        }
        self.set(base::POWER + WOKE_BY, why);
        self.rest.sleep = Sleep::Awake;
        self.tells_power(WOKE);
        true
    }

    /// So many ticks until its clock wakes it.
    pub fn until_ring(&self, now: u64) -> u64 {
        self.due[due::LOW_TIMER].saturating_sub(now)
    }

    /// Time goes by that only the small part notices that stays on.
    pub fn pass(&mut self, ticks: u64, now: u64) {
        self.rest.slept += ticks;
        let ring = &mut self.due[due::LOW_TIMER];
        if *ring != u64::MAX {
            *ring = ring.saturating_sub(ticks).max(now);
        }
        self.next = self.due.iter().copied().min().unwrap_or(u64::MAX);
        if self.due[due::LOW_TIMER] <= now {
            self.due[due::LOW_TIMER] = u64::MAX;
            self.low_timer_rings(now);
        }
    }

    pub fn stir(&mut self, port: u32) {
        self.rest.stirred |= 1 << port;
    }

    pub fn is_asleep(&self) -> bool {
        matches!(self.rest.sleep, Sleep::Light | Sleep::Deep)
    }
}
