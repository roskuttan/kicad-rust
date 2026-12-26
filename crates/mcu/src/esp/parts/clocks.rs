//! Clocks, what stays on while the chip sleeps, what is burnt in, and the parts that aren't digital.

use super::{FAST, HZ, Parts, QUARTZ, SLOW, base, due, reset, source, ticks_of};

/// A quartz for a watch, if one is there.
const WATCH: f64 = 32_768.0;
/// Bits of the clock that runs on in sleep.
const LONG: u64 = (1 << 48) - 1;

impl Parts {
    /// Ticks of a cycle of the processor, by what is chosen now.
    fn processor_step(&self) -> u32 {
        let from = self.bits(base::CLOCKS + 0x110, 16, 2);
        let by = self.get(base::CLOCKS + 0x118);
        match from {
            0 => QUARTZ as u32 * ((by & 0xFF) + 1),
            1 if by >> 16 & 1 != 0 => (HZ / 120_000_000) as u32,
            // 480 MHz divided by three, and by what is chosen.
            1 => 3 * ((by >> 8 & 0xFF) + 1),
            _ => (HZ as f64 / FAST) as u32 * ((by & 0xFF) + 1),
        }
    }

    pub(super) fn write_clocks(&mut self, k: u32, value: u32, now: u64) {
        let old = self.get(base::CLOCKS + k);
        self.set(base::CLOCKS + k, value);
        if value & !old & 2 != 0 {
            self.renew(k, now);
        }
        match k {
            0x110 | 0x118 => {
                let step = self.processor_step();
                if step != self.step {
                    self.step = step;
                    self.is_urgent = true;
                }
            }
            0x00..=0x14 => self.see_serials(now),
            0x38 => self.see_light(now),
            _ => {}
        }
    }

    /// A part begins anew, because the program pulls its reset.
    fn renew(&mut self, k: u32, now: u64) {
        // Its registers, how many bytes of them, its interrupt, its moment, and its wires with their rest.
        let (at, size, source, moment, wires, rest) = match k {
            0x20 => (base::WIRES, 0x100, source::WIRES, Some(due::WIRES), 45..47, true),
            // What is in the memory of the pulses stays.
            0x2C => (base::PULSES, 0x100, source::PULSES, Some(due::PULSES), 71..73, false),
            0x34 => (base::LIGHT, 0x1000, source::LIGHT, Some(due::LIGHT), 0..6, false),
            0x80 => (base::VOLTS, 0x1000, source::VOLTS, Some(due::VOLTS), 0..0, false),
            0x94 => (base::COUNTS, 0x1000, source::COUNTS, None, 0..0, false),
            0x9C => (base::BRIDGE, 0x1000, source::BRIDGE, Some(due::BRIDGE), 87..93, false),
            0xC0 => (base::BUS, 0x1000, source::BUS, Some(due::BUS), 0..0, false),
            _ => return,
        };
        for word in (at..at + size).step_by(4) {
            if self.get(word) != 0 {
                self.set(word, 0);
            }
        }
        let resets = self.resets.clone();
        for (word, value) in resets.iter().filter(|(word, _)| (at..at + size).contains(word)) {
            self.set(*word, *value);
        }
        match k {
            0x20 => self.wires = Default::default(),
            0x2C => self.pulses = Default::default(),
            0x34 => self.light = Default::default(),
            0x80 => self.volts = Default::default(),
            0x94 => self.counts = Default::default(),
            0x9C => self.bridge = Default::default(),
            _ => self.bus = Default::default(),
        }
        if let Some(moment) = moment {
            self.set_due(moment, u64::MAX);
        }
        self.raise(source, false);
        for wire in wires {
            self.put_signal(wire, rest, now);
        }
    }

    /// Hertz of the slow clock that is chosen.
    pub(super) fn slow(&self) -> f64 {
        match self.bits(base::LOW_CLOCKS, 0, 2) {
            1 => WATCH,
            _ => SLOW,
        }
    }

    /// It counts cycles of the quartz while so many of a slow clock pass.
    pub(super) fn begin_measure(&mut self, group: usize, value: u32, now: u64) {
        if value >> 31 != 0 {
            let at = base::TIMERS + group as u32 * 0x1000;
            let hz = [SLOW, FAST / 256.0, WATCH, SLOW][(value >> 13 & 3) as usize];
            let count = f64::from(value >> 16 & 0x7FFF);
            let ends = now + ticks_of(count, hz);
            let found = (count * (HZ / QUARTZ) as f64 / hz) as u32;
            self.measured[group] = (ends, found);
            self.set(at + 0x68, value);
        }
    }

    pub(super) fn read_measure(&self, group: usize, k: u32, now: u64) -> u32 {
        let value = self.get(base::TIMERS + group as u32 * 0x1000 + k);
        let (ends, found) = self.measured[group];
        let is_ready = now >= ends;
        match k {
            0x68 => value & !(1 << 15) | u32::from(is_ready) << 15,
            _ if is_ready => found << 7 | 1,
            _ => 0,
        }
    }

    // What isn't digital has its registers behind a small bus.

    pub(super) fn read_analog(&self, k: u32) -> u32 {
        match k {
            // The clock of 480 MHz is always tuned already.
            0x18 => self.get(base::ANALOG + k) | 1 << 24,
            _ => self.get(base::ANALOG + k) & !(1 << 25),
        }
    }

    pub(super) fn write_analog(&mut self, at: u32, value: u32) {
        self.set(at, value);
        if at < base::ANALOG + 8 {
            let found = self.ask_analog(value);
            self.set(at, value & 0xFF00_FFFF | u32::from(found) << 16);
        }
    }

    /// The block, the register, what to write, and whether to write.
    fn ask_analog(&mut self, value: u32) -> u8 {
        let (block, number, new) = (value as u8, (value >> 8) as u8, (value >> 16) as u8);
        let old = self.analog.iter_mut().find(|a| a.0 == block && a.1 == number);
        if value >> 24 & 1 != 0 {
            match old {
                Some(a) => a.2 = new,
                None => self.analog.push((block, number, new)),
            }
            self.asked_analog.forget();
            return new;
        }
        let value = old.map_or(0, |a| a.2);
        if (block, number) == (0x63, 0) {
            // The clock of the radio is steady with this answer.
            return 0x5B;
        }
        self.asked_analog.answer(u32::from(block) << 8 | u32::from(number), value.into()) as u8
    }

    // What is burnt in.

    /// Each of several chips has an address of its own, with three more after it for its other radios.
    pub fn be_one_of(&mut self, number: u32) {
        self.number = number;
        self.set(base::FUSES + 0x44, 0xCAFE_0001 + number * 4);
    }

    pub(super) fn burn_fuses(&mut self) {
        // An address of its own that nobody has: the second bit says that nobody gave it out.
        self.be_one_of(self.number);
        self.set(base::FUSES + 0x48, 0xFFFE_0242);
        // Revision 0.2 of the chip, 4 MB of flash not inside.
        self.set(base::FUSES + 0x50, 2 << 18 | 3 << 27);
        self.set(base::FUSES + 0x38, 0x0008_0000);
        // What the factory measured: for the voltage that all others are made of, and the converter.
        self.burn(137, 0x50);
        for k in 0..4 {
            self.burn(145 + k * 10, 600);
        }
        for k in 0..4 {
            self.burn(k * 32, 0x5A17_0000 | k);
        }
    }

    /// Puts a value into the second block, from a bit on.
    fn burn(&mut self, bit: u32, value: u32) {
        let at = base::FUSES + 0x5C + bit / 32 * 4;
        let both = u64::from(value) << (bit % 32);
        self.set(at, self.get(at) | both as u32);
        if both >> 32 != 0 {
            self.set(at + 4, self.get(at + 4) | (both >> 32) as u32);
        }
    }

    // What stays on.

    fn low_time(&self, now: u64) -> u64 {
        let now = now + self.rest.slept;
        (self.low_begun.0 + ((now - self.low_begun.1) as f64 * self.slow() / HZ as f64) as u64)
            & LONG
    }

    pub(super) fn look_at_low_timer(&mut self, now: u64) {
        let word = |k: u32| u64::from(self.get(base::LOW_TIMER + k));
        let target = (word(4) & 0xFFFF) << 32 | word(0);
        let is_on = word(4) >> 31 != 0;
        let left = target.saturating_sub(self.low_time(now));
        let at = if is_on { now + ticks_of(left as f64, self.slow()).max(1) } else { u64::MAX };
        self.set_due(due::LOW_TIMER, at);
    }

    pub(super) fn low_timer_rings(&mut self, now: u64) {
        let _ = now;
        let at = base::LOW_TIMER + 4;
        self.set(at, self.get(at) & !(1 << 31));
        self.low_rang |= 1 << 31;
        self.tell_low_timer();
    }

    fn tell_low_timer(&mut self) {
        let is_on = self.low_rang & self.get(base::LOW_TIMER + 0x30) != 0;
        self.raise(source::LOW_TIMER, is_on);
    }

    pub(super) fn read_low(&mut self, at: u32, now: u64) -> u32 {
        let block = at & !0x3FF;
        let k = at & 0x3FF;
        match block {
            base::LOW_TIMER => match k {
                0x28 => self.low_rang,
                0x2C => self.low_rang & self.get(base::LOW_TIMER + 0x30),
                _ => self.get(at),
            },
            base::LOW_GUARD => self.read_low_guard(k),
            base::POWER => self.read_power(k),
            base::LOW_CLOCKS if k == 0x10 => self.why | 1 << 5,
            // Nobody burns anything in, so it is idle.
            base::FUSES if k == 0x1D0 => self.get(at) & !15 | 1,
            base::LOW_ANALOG if k == 0 => self.get(at) & !(1 << 25),
            // Two sources of chance, which only have to look like that.
            base::LOW_PARTS if k == 0x08 => {
                self.chance = self.chance.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(now | 1);
                (self.chance >> 32) as u32
            }
            base::LOW_PINS if k == 0x24 => self.levels() & 0xFF,
            _ => self.get(at),
        }
    }

    pub(super) fn write_low(&mut self, at: u32, value: u32, now: u64) {
        let block = at & !0x3FF;
        let k = at & 0x3FF;
        match (block, k) {
            (base::LOW_TIMER, 0x10) if value >> 28 & 1 != 0 => {
                // The last value moves on to the second place.
                let time = self.low_time(now);
                for k in [0x14, 0x18] {
                    self.set(block + k + 8, self.get(block + k));
                }
                self.set(block + 0x14, time as u32);
                self.set(block + 0x18, (time >> 32) as u32);
            }
            (base::LOW_TIMER, 0x34) => {
                self.low_rang &= !value;
                self.tell_low_timer();
            }
            (base::LOW_TIMER, _) => {
                self.set(at, value);
                if k < 8 {
                    self.look_at_low_timer(now);
                }
                self.tell_low_timer();
            }
            (base::LOW_GUARD, _) => self.write_low_guard(k, value, now),
            (base::POWER, _) => self.write_power(k, value),
            (base::ALWAYS, 0x40) => {
                // The pins that woke it are forgotten with the bit for that.
                let woke = if value >> 14 & 1 != 0 { 0 } else { self.get(at) & 0xFF };
                self.set(at, value & !0x40FF | woke);
            }
            (base::LOW_CLOCKS, 0x00) => {
                self.low_begun = (self.low_time(now), now + self.rest.slept);
                self.set(at, value);
                self.look_at_low_timer(now);
            }
            (base::ALWAYS, 0x34) if value >> 31 != 0 => self.wants_reset = Some(reset::PROGRAM),
            (base::ALWAYS, 0x38) if value >> 28 & 1 != 0 => {
                self.wants_reset = Some(reset::PROCESSOR);
            }
            (base::LOW_ANALOG, 0x00) => {
                let found = self.ask_analog(value);
                self.set(at, value);
                let data = self.get(block + 8);
                self.set(block + 8, data & !0xFF | u32::from(found));
            }
            (base::LOW_PINS, _) => self.write_low_pins(k, value, now),
            (base::FUSES, 0x1D4) => {}
            (base::FUSES, 0x1D8 | 0x1DC) => {}
            _ => self.set(at, value),
        }
        if self.wants_reset.is_some() {
            self.is_urgent = true;
        }
    }
}
