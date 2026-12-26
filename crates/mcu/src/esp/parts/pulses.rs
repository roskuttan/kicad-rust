//! Two ways out and two into the chip for rows of pulses with lengths of their own (RMT), as remote
//! controls and coloured lights take them.

use super::{Parts, base, due, source};

/// Words of memory for each way, and its first address.
const ROOM: u32 = 48;
const MEMORY: u32 = base::PULSES + 0x400;
const INTS: u32 = base::PULSES + 0x38;
/// The signal of the first way, in both directions.
pub const FIRST: u8 = 71;

mod tells {
    pub const END: u32 = 0;
    pub const HEARD: u32 = 2;
    pub const WRONG: u32 = 4;
    pub const FULL: u32 = 6;
    pub const PART: u32 = 8;
    pub const HEARD_PART: u32 = 10;
    pub const ROUNDS: u32 = 12;
}

#[derive(Clone, Copy, Debug, Default)]
struct Out {
    runs: bool,
    /// The half of a word that comes next, from the start of its memory.
    half: u32,
    words: u32,
    rounds: u32,
    /// When the half that goes on now ends, and the next change of a carrier.
    ends: f64,
    wave: Option<(f64, bool)>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Into {
    half: u32,
    words: u32,
    /// Since when the level is what it is, if something has come.
    since: Option<u64>,
    level: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Pulses {
    out: [Out; 2],
    into: [Into; 2],
}

fn conf_out(k: usize) -> u32 {
    base::PULSES + 0x10 + k as u32 * 4
}

fn conf_into(k: usize) -> u32 {
    base::PULSES + 0x18 + k as u32 * 8
}

impl Parts {
    fn pulses_clock(&self) -> f64 {
        self.clock(0x30, [80e6, 80e6, super::FAST, 40e6], true)
    }

    fn happens_to_pulses(&mut self, bit: u32) {
        self.set(INTS, self.get(INTS) | 1 << bit);
    }

    fn tell_pulses(&mut self) {
        let told = self.get(INTS) & self.get(INTS + 8);
        self.raise(source::PULSES, told != 0);
    }

    /// Goes to the next half of a word, at the moment at which the last one ended.
    fn next_pulse(&mut self, k: usize) {
        let conf = self.get(conf_out(k));
        let by = f64::from(if conf >> 8 & 0xFF == 0 { 256 } else { conf >> 8 & 0xFF });
        let step = self.pulses_clock() * by;
        let size = (conf >> 16 & 7).max(1) * ROOM;
        for _ in 0..=size * 2 {
            let o = self.pulses.out[k];
            if o.half >= size * 2 {
                if conf >> 4 & 1 == 0 {
                    // The memory ended before the row did.
                    self.happens_to_pulses(tells::WRONG + k as u32);
                    return self.pulses_end(k);
                }
                self.pulses.out[k].half = 0;
                continue;
            }
            let word = self.get(MEMORY + (k as u32 * ROOM + o.half / 2) * 4);
            let part = if o.half & 1 == 0 { word & 0xFFFF } else { word >> 16 };
            let length = part & 0x7FFF;
            if length == 0 {
                if conf >> 3 & 1 != 0 && o.half != 0 {
                    let limit = self.get(base::PULSES + 0x58 + k as u32 * 4);
                    let o = &mut self.pulses.out[k];
                    (o.half, o.words) = (0, 0);
                    if limit >> 19 & 1 != 0 {
                        o.rounds += 1;
                        if o.rounds >= (limit >> 9 & 0x3FF).max(1) {
                            o.rounds = 0;
                            self.happens_to_pulses(tells::ROUNDS + k as u32);
                            if limit >> 21 & 1 != 0 {
                                return self.pulses_end(k);
                            }
                        }
                    }
                    continue;
                }
                self.happens_to_pulses(tells::END + k as u32);
                return self.pulses_end(k);
            }
            let o = &mut self.pulses.out[k];
            let begins = o.ends;
            o.ends += f64::from(length) * step;
            o.half += 1;
            let is_whole = o.half & 1 == 0;
            o.words += u32::from(is_whole);
            let words = o.words;
            let limit = self.get(base::PULSES + 0x58 + k as u32 * 4) & 0x1FF;
            if is_whole && limit != 0 && words >= limit {
                self.pulses.out[k].words = 0;
                self.happens_to_pulses(tells::PART + k as u32);
            }
            let level = part >> 15 != 0;
            // A carrier runs while the level is the chosen one.
            let has_wave = conf >> 21 & 1 != 0 && (conf >> 22 & 1 != 0) == level;
            self.pulses.out[k].wave = has_wave.then(|| (begins + self.wave_part(k, true), true));
            let now = begins as u64;
            return self.put_signal(FIRST + k as u8, level, now);
        }
    }

    fn wave_part(&self, k: usize, is_high: bool) -> f64 {
        let duty = self.get(base::PULSES + 0x48 + k as u32 * 4);
        let cycles = if is_high { duty >> 16 } else { duty & 0xFFFF };
        f64::from(cycles + 1) * self.pulses_clock()
    }

    fn pulses_end(&mut self, k: usize) {
        self.pulses.out[k].runs = false;
        self.pulses.out[k].wave = None;
        let conf = self.get(conf_out(k));
        let level = conf >> 6 & 1 != 0 && conf >> 5 & 1 != 0;
        let now = self.pulses.out[k].ends as u64;
        self.put_signal(FIRST + k as u8, level, now);
    }

    pub(super) fn pulses_move(&mut self, now: u64) {
        let until = now as f64 + 0.5;
        for k in 0..2 {
            while self.pulses.out[k].runs {
                let o = self.pulses.out[k];
                if let Some((at, high)) = o.wave
                    && at < o.ends
                {
                    if at > until {
                        break;
                    }
                    let next = at + self.wave_part(k, !high);
                    self.pulses.out[k].wave = Some((next, !high));
                    let level = self.has(conf_out(k), 22) == !high;
                    self.put_signal(FIRST + k as u8, level, at as u64);
                } else if o.ends > until {
                    break;
                } else {
                    self.next_pulse(k);
                }
            }
            self.is_it_quiet(k, now);
        }
        self.tell_pulses();
        self.plan_pulses(now);
    }

    fn plan_pulses(&mut self, now: u64) {
        let mut next = f64::INFINITY;
        for o in self.pulses.out.iter().filter(|o| o.runs) {
            next = next.min(o.ends).min(o.wave.map_or(f64::INFINITY, |w| w.0));
        }
        for k in 0..2 {
            if let Some(ends) = self.quiet_from(k) {
                next = next.min(ends);
            }
        }
        let next = if next.is_finite() { (next.ceil() as u64).max(now + 1) } else { u64::MAX };
        self.set_due(due::PULSES, next);
    }

    // What comes in.

    fn step_into(&self, k: usize) -> f64 {
        let by = match self.get(conf_into(k)) & 0xFF {
            0 => 256,
            by => by,
        };
        self.pulses_clock() * f64::from(by)
    }

    fn quiet_from(&self, k: usize) -> Option<f64> {
        let limit = f64::from(self.get(conf_into(k)) >> 8 & 0x7FFF);
        let since = self.pulses.into[k].since?;
        Some(since as f64 + limit * self.step_into(k))
    }

    fn is_it_quiet(&mut self, k: usize, now: u64) {
        if self.quiet_from(k).is_some_and(|at| at <= now as f64 + 0.5) {
            self.keep_pulse(k, 0);
            self.pulses.into[k].since = None;
            self.happens_to_pulses(tells::HEARD + k as u32);
        }
    }

    fn keep_pulse(&mut self, k: usize, length: u32) {
        let conf = self.get(conf_into(k));
        let size = (conf >> 23 & 7).max(1) * ROOM;
        let mut i = self.pulses.into[k];
        if i.half >= size * 2 {
            if !self.has(conf_into(k) + 4, 13) {
                return self.happens_to_pulses(tells::FULL + k as u32);
            }
            i.half = 0;
        }
        let at = MEMORY + ((k as u32 + 2) * ROOM + i.half / 2) * 4;
        let part = length.min(0x7FFF) | u32::from(i.level) << 15;
        let old = self.get(at);
        let new = if i.half & 1 == 0 { part } else { old & 0xFFFF | part << 16 };
        self.set(at, new);
        i.half += 1;
        if i.half & 1 == 0 {
            i.words += 1;
            if i.words >= (self.get(base::PULSES + 0x60 + k as u32 * 4) & 0x1FF).max(1) {
                i.words = 0;
                self.happens_to_pulses(tells::HEARD_PART + k as u32);
            }
        }
        self.pulses.into[k] = i;
    }

    pub(super) fn pulses_hear(&mut self, k: usize, level: bool, now: u64) {
        if !self.has(conf_into(k) + 4, 0) {
            return;
        }
        if let Some(since) = self.pulses.into[k].since {
            let length = ((now - since) as f64 / self.step_into(k)).round() as u32;
            self.keep_pulse(k, length.max(1));
        }
        self.pulses.into[k].since = Some(now);
        self.pulses.into[k].level = level;
        self.tell_pulses();
        self.plan_pulses(now);
    }

    pub(super) fn read_pulses(&self, k: u32) -> u32 {
        let at = base::PULSES + k;
        match k {
            0x28 | 0x2C => {
                let way = (k - 0x28) / 4;
                let o = &self.pulses.out[way as usize];
                way * ROOM + o.half / 2 | u32::from(o.runs) << 9
            }
            0x30 | 0x34 => {
                let way = (k - 0x30) / 4;
                (way + 2) * ROOM + self.pulses.into[way as usize].half.div_ceil(2)
            }
            0x3C => self.get(INTS) & self.get(INTS + 8),
            _ => self.get(at),
        }
    }

    pub(super) fn write_pulses(&mut self, k: u32, value: u32, now: u64) {
        let at = base::PULSES + k;
        match k {
            0x400.. => return self.set(at, value),
            0x10 | 0x14 => {
                let way = ((k - 0x10) / 4) as usize;
                self.set(at, value & !(7 | 1 << 7 | 3 << 23));
                if value >> 1 & 1 != 0 {
                    (self.pulses.out[way].half, self.pulses.out[way].words) = (0, 0);
                }
                if value >> 7 & 1 != 0 && self.pulses.out[way].runs {
                    self.pulses.out[way].ends = now as f64;
                    self.pulses_end(way);
                }
                if value & 1 != 0 {
                    let o = &mut self.pulses.out[way];
                    (o.runs, o.ends, o.words) = (true, now as f64, 0);
                } else if !self.pulses.out[way].runs {
                    let level = value >> 6 & 1 != 0 && value >> 5 & 1 != 0;
                    self.put_signal(FIRST + way as u8, level, now);
                }
            }
            0x1C | 0x24 => {
                let way = ((k - 0x1C) / 8) as usize;
                self.set(at, value & !(6 | 3 << 14));
                if value >> 1 & 1 != 0 || value & 1 == 0 {
                    let i = &mut self.pulses.into[way];
                    i.since = None;
                    if value >> 1 & 1 != 0 {
                        (i.half, i.words) = (0, 0);
                    }
                }
            }
            0x28..=0x34 | 0x3C => {}
            0x44 => self.set(INTS, self.get(INTS) & !value),
            0x58 | 0x5C => {
                if value >> 20 & 1 != 0 {
                    self.pulses.out[((k - 0x58) / 4) as usize].rounds = 0;
                }
                self.set(at, value & !(1 << 20));
            }
            _ => self.set(at, value),
        }
        self.pulses_move(now);
    }
}
