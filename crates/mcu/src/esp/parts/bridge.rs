//! Three counters and three pairs of outputs for the bridges of motors (MCPWM), with a pause between the
//! two switches of a pair, a stop when something goes wrong, and three inputs that take the time.

use super::{Parts, base, due, source};

const INTS: u32 = base::BRIDGE + 0x114;
/// Signals: the first output, the inputs that report a fault, and those whose time is taken.
const FIRST: u8 = 87;
pub const FAULT: u8 = 90;
pub const TIMED: u8 = 93;
pub const MEETS: u8 = 87;

/// A counter: ticks of a count, where it is, and which way it goes.
#[derive(Clone, Copy, Debug, Default)]
struct Count {
    step: f64,
    peak: u32,
    /// 0 stands, 1 up, 2 down, 3 up and down.
    mode: u8,
    /// The value at a moment, and whether it goes down.
    value: u32,
    down: bool,
    at: f64,
    /// 1: it stops at zero; 2: at its peak.
    stops: u8,
    new_peak: bool,
}

/// A pair of outputs.
#[derive(Clone, Copy, Debug, Default)]
struct Pair {
    marks: [u32; 2],
    raw: [bool; 2],
    /// Changes that wait for the end of a pause: when, and the level.
    late: [Option<(f64, bool)>; 2],
    delayed: [bool; 2],
    /// Stopped until the program says so, or until the next period.
    fault: bool,
    skips: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Bridge {
    counts: [Count; 3],
    pairs: [Pair; 3],
    timed_since: u64,
    taken: [(u32, bool); 3],
    skipped: [u32; 3],
}

fn pair_at(p: usize) -> u32 {
    base::BRIDGE + 0x3C + p as u32 * 0x38
}

impl Parts {
    fn bridge_clock(&self) -> f64 {
        let clock = self.get(base::CLOCKS + 0xA0);
        let hz = [160e6, 160e6, 40e6, super::FAST][(clock >> 20 & 3) as usize];
        super::HZ as f64 / hz * f64::from((clock >> 12 & 0xFF) + 1)
    }

    fn count_step(&self, t: usize) -> f64 {
        let pre = self.get(base::BRIDGE) & 0xFF;
        let own = self.get(base::BRIDGE + 4 + t as u32 * 16) & 0xFF;
        self.bridge_clock() * f64::from(pre + 1) * f64::from(own + 1)
    }

    fn count_of(&self, p: usize) -> usize {
        (self.get(base::BRIDGE + 0x38) >> (p * 2) & 3).min(2) as usize
    }

    fn happens_to_bridge(&mut self, bit: usize) {
        self.set(INTS, self.get(INTS) | 1 << bit);
    }

    /// Where a counter is at a moment, without passing an event.
    fn count_now(&self, t: usize, now: f64) -> u32 {
        let c = &self.bridge.counts[t];
        if c.mode == 0 || c.step == 0.0 {
            return c.value;
        }
        let gone = ((now - c.at) / c.step + 1e-6).max(0.0) as u32;
        if c.down { c.value.saturating_sub(gone) } else { (c.value + gone).min(c.peak) }
    }

    /// The next value at which something happens, and when.
    fn next_mark(&self, t: usize) -> Option<(u32, f64)> {
        let c = &self.bridge.counts[t];
        if c.mode == 0 || c.step == 0.0 {
            return None;
        }
        let marks =
            (0..3).filter(|p| self.count_of(*p) == t).flat_map(|p| self.bridge.pairs[p].marks);
        let value = if c.down {
            marks.chain([0]).filter(|m| *m < c.value).max()
        } else {
            marks.chain([c.peak]).filter(|m| *m > c.value && *m <= c.peak).min()
        };
        // At its end it goes on with the next period.
        let (value, away) = match value {
            Some(v) => (v, v.abs_diff(c.value)),
            None => (if c.down { 0 } else { c.peak }, 1),
        };
        Some((value, c.at + f64::from(away) * c.step))
    }

    pub(super) fn bridge_moves(&mut self, now: u64) {
        let until = now as f64 + 0.5;
        for t in 0..3 {
            while let Some((value, at)) = self.next_mark(t).filter(|m| m.1 <= until) {
                self.count_reaches(t, value, at);
            }
        }
        for p in 0..3 {
            for k in 0..2 {
                if let Some((at, level)) = self.bridge.pairs[p].late[k]
                    && at <= until
                {
                    self.bridge.pairs[p].late[k] = None;
                    self.bridge.pairs[p].delayed[k] = level;
                    self.show_pair(p, at as u64);
                }
            }
        }
        self.tell_bridge();
        self.plan_bridge(now);
    }

    /// It has got to a value. From one end it turns round, or begins again.
    fn count_reaches(&mut self, t: usize, value: u32, at: f64) {
        let c = &mut self.bridge.counts[t];
        let wraps = c.value == value;
        c.at = at;
        c.value = value;
        let (mut is_zero, mut is_peak) = (false, false);
        match c.mode {
            1 if wraps => (c.value, is_zero) = (0, true),
            2 if wraps => (c.value, is_peak) = (c.peak, true),
            _ => {
                is_zero = value == 0;
                is_peak = value == c.peak;
            }
        }
        if c.mode == 3 {
            // The peak and zero each last one count.
            if is_peak {
                c.down = true;
            } else if is_zero {
                c.down = false;
            }
        }
        let (value, down) = (c.value, c.down);
        if is_zero {
            self.happens_to_bridge(3 + t);
        }
        if is_peak {
            self.happens_to_bridge(6 + t);
        }
        if is_zero && self.bridge.counts[t].new_peak {
            self.take_peak(t);
        }
        let stops = self.bridge.counts[t].stops;
        if stops == 1 && is_zero || stops == 2 && is_peak {
            self.bridge.counts[t].mode = 0;
            self.happens_to_bridge(t);
        }
        for p in 0..3 {
            if self.count_of(p) != t {
                continue;
            }
            self.take_marks(p, is_zero, is_peak);
            if is_zero && self.bridge.pairs[p].skips {
                self.bridge.pairs[p].skips = false;
            }
            let marks = self.bridge.pairs[p].marks;
            for k in 0..2 {
                if marks[k] == value {
                    self.happens_to_bridge(15 + p + k * 3);
                }
            }
            let mut raw = self.bridge.pairs[p].raw;
            for (k, level) in raw.iter_mut().enumerate() {
                let acts = self.get(pair_at(p) + 0x14 + k as u32 * 4);
                let acts = if down { acts >> 12 } else { acts };
                let mut act = |bit: u32| match acts >> bit & 3 {
                    1 => *level = false,
                    2 => *level = true,
                    3 => *level = !*level,
                    _ => {}
                };
                // The later ones win over the earlier.
                for (is, bit) in
                    [(is_zero, 0), (is_peak, 2), (marks[0] == value, 4), (marks[1] == value, 6)]
                {
                    if is {
                        act(bit);
                    }
                }
            }
            self.set_pair(p, raw, at);
        }
    }

    fn take_peak(&mut self, t: usize) {
        let conf = self.get(base::BRIDGE + 4 + t as u32 * 16);
        let c = &mut self.bridge.counts[t];
        c.peak = conf >> 8 & 0xFFFF;
        c.new_peak = false;
        c.value = c.value.min(c.peak);
    }

    fn take_marks(&mut self, p: usize, is_zero: bool, is_peak: bool) {
        let conf = self.get(pair_at(p));
        for k in 0..2 {
            let how = conf >> (k * 4) & 15;
            if how == 0 || how & 1 != 0 && is_zero || how & 2 != 0 && is_peak {
                self.bridge.pairs[p].marks[k] = self.get(pair_at(p) + 4 + k as u32 * 4) & 0xFFFF;
                self.set(pair_at(p), self.get(pair_at(p)) & !(1 << (8 + k)));
            }
        }
    }

    /// The outputs before their pause have new levels.
    fn set_pair(&mut self, p: usize, raw: [bool; 2], at: f64) {
        self.bridge.pairs[p].raw = raw;
        let conf = self.get(pair_at(p) + 0x1C);
        let bit = |k: u32| conf >> k & 1 != 0;
        let step = if bit(17) { self.count_step(self.count_of(p)) } else { self.bridge_clock() };
        let falls_late = f64::from(self.get(pair_at(p) + 0x20) & 0xFFFF);
        let rises_late = f64::from(self.get(pair_at(p) + 0x24) & 0xFFFF);
        // One of the two waits when it rises, the other when it falls.
        let mut from = [raw[usize::from(bit(11))], raw[usize::from(bit(12))]];
        if bit(8) {
            // Both edges are late on the second one.
            from[1] = from[0];
        }
        for k in 0..2 {
            let now = self.bridge.pairs[p].late[k].map_or(self.bridge.pairs[p].delayed[k], |l| l.1);
            if now == from[k] {
                continue;
            }
            let is_slow_edge = from[k] == (k == 0) || bit(8);
            let waits = if from[k] { rises_late } else { falls_late };
            let wait = if is_slow_edge { waits * step } else { 0.0 };
            if wait > 0.0 {
                self.bridge.pairs[p].late[k] = Some((at + wait, from[k]));
            } else {
                self.bridge.pairs[p].late[k] = None;
                self.bridge.pairs[p].delayed[k] = from[k];
            }
        }
        self.show_pair(p, at as u64);
    }

    fn show_pair(&mut self, p: usize, now: u64) {
        let pair = self.bridge.pairs[p];
        let conf = self.get(pair_at(p) + 0x1C);
        let bit = |k: u32| conf >> k & 1 != 0;
        let rises = pair.delayed[0] != bit(13);
        let falls = pair.delayed[1] != bit(14);
        let a = if bit(15) { pair.raw[0] } else { rises };
        let b = if bit(16) { pair.raw[1] } else { falls };
        let mut out = [if bit(9) { b } else { a }, if bit(10) { a } else { b }];
        // The program holds them at a level.
        let force = self.get(pair_at(p) + 0x10);
        for (k, level) in out.iter_mut().enumerate() {
            match force >> (6 + k * 2) & 3 {
                1 => *level = false,
                2 => *level = true,
                _ => {}
            }
        }
        if pair.fault || pair.skips {
            let conf = self.get(pair_at(p) + 0x2C);
            for (k, level) in out.iter_mut().enumerate() {
                let at = 8 + k * 8 + if pair.fault { 4 } else { 0 };
                match conf >> at & 3 {
                    1 => *level = false,
                    2 => *level = true,
                    3 => *level = !*level,
                    _ => {}
                }
            }
        }
        for (k, level) in out.into_iter().enumerate() {
            self.put_signal(FIRST + (p * 2 + k) as u8, level, now);
        }
    }

    fn plan_bridge(&mut self, now: u64) {
        let marks = (0..3).filter_map(|t| self.next_mark(t)).map(|m| m.1);
        let late = self.bridge.pairs.iter().flat_map(|p| p.late).flatten().map(|l| l.0);
        let next = marks.chain(late).fold(f64::INFINITY, f64::min);
        let next = if next.is_finite() { (next.ceil() as u64).max(now + 1) } else { u64::MAX };
        self.set_due(due::BRIDGE, next);
    }

    fn tell_bridge(&mut self) {
        let told = self.get(INTS) & self.get(INTS - 4);
        self.raise(source::BRIDGE, told != 0);
    }

    fn see_bridge_count(&mut self, t: usize, now: u64) {
        let value = self.count_now(t, now as f64);
        let step = self.count_step(t);
        let conf = self.get(base::BRIDGE + 8 + t as u32 * 16);
        let c = &mut self.bridge.counts[t];
        (c.value, c.at, c.step) = (value, now as f64, step);
        let mode = (conf >> 3 & 3) as u8;
        match conf & 7 {
            0 | 1 => {
                c.stops = 1 + (conf & 1) as u8;
                if mode != 0 && c.mode != 0 {
                    c.mode = mode;
                }
            }
            2 => (c.mode, c.stops) = (mode, 0),
            k => (c.mode, c.stops) = (mode, k as u8 - 2),
        }
        if c.mode == 1 {
            c.down = false;
        } else if c.mode == 2 {
            c.down = true;
        }
    }

    fn bridge_time(&self, now: u64) -> u32 {
        // 80 MHz, always.
        (self.get(base::BRIDGE + 0xEC) as u64 + (now - self.bridge.timed_since) / 6) as u32
    }

    /// One of its inputs changed.
    pub(super) fn bridge_hears(&mut self, signal: u8, level: bool, now: u64) {
        match signal {
            TIMED..=95 => {
                let k = usize::from(signal - TIMED);
                let conf = self.get(base::BRIDGE + 0xF0 + k as u32 * 4);
                let level = level != (conf >> 11 & 1 != 0);
                let is_wanted = conf >> if level { 2 } else { 1 } & 1 != 0;
                if conf & 1 != 0 && is_wanted {
                    self.bridge.skipped[k] += 1;
                    if !level || self.bridge.skipped[k] > conf >> 3 & 0xFF {
                        self.bridge.skipped[k] = 0;
                        self.bridge.taken[k] = (self.bridge_time(now), !level);
                        self.happens_to_bridge(27 + k);
                    }
                }
            }
            FAULT..=92 => {
                let k = usize::from(signal - FAULT);
                let conf = self.get(base::BRIDGE + 0xE4);
                if conf >> k & 1 == 0 {
                    return;
                }
                let is_fault = level == (conf >> (3 + k) & 1 != 0);
                self.happens_to_bridge(if is_fault { 9 } else { 12 } + k);
                let bit = 1 << (6 + k);
                self.set(base::BRIDGE + 0xE4, if is_fault { conf | bit } else { conf & !bit });
                if is_fault {
                    for p in 0..3 {
                        let conf = self.get(pair_at(p) + 0x2C);
                        if conf >> (7 - k) & 1 != 0 {
                            self.bridge.pairs[p].fault = true;
                            self.happens_to_bridge(24 + p);
                        }
                        if conf >> (3 - k) & 1 != 0 {
                            self.bridge.pairs[p].skips = true;
                            self.happens_to_bridge(21 + p);
                        }
                        self.show_pair(p, now);
                    }
                }
            }
            MEETS..=89 if level => {
                for t in 0..3 {
                    let from = self.get(base::BRIDGE + 0x34) >> (t * 3) & 7;
                    if self.has(base::BRIDGE + 0x0C + t as u32 * 16, 0)
                        && from == u32::from(signal - MEETS) + 4
                    {
                        self.meet_phase(t, now);
                    }
                }
            }
            _ => {}
        }
        self.tell_bridge();
        self.plan_bridge(now);
    }

    fn meet_phase(&mut self, t: usize, now: u64) {
        let conf = self.get(base::BRIDGE + 0x0C + t as u32 * 16);
        let c = &mut self.bridge.counts[t];
        c.value = (conf >> 4 & 0xFFFF).min(c.peak);
        c.at = now as f64;
        if c.mode == 3 {
            c.down = conf >> 20 & 1 != 0;
        }
    }

    pub(super) fn read_bridge(&self, k: u32, now: u64) -> u32 {
        match k {
            0x10 | 0x20 | 0x30 => {
                let t = (k / 16 - 1) as usize;
                self.count_now(t, now as f64) | u32::from(self.bridge.counts[t].down) << 16
            }
            0xFC..=0x104 => self.bridge.taken[((k - 0xFC) / 4) as usize].0,
            0x108 => (0..3).map(|k| u32::from(self.bridge.taken[k].1) << k).sum(),
            0x118 => self.get(INTS) & self.get(INTS - 4),
            0x70 | 0xA8 | 0xE0 => {
                let p = &self.bridge.pairs[((k - 0x70) / 0x38) as usize];
                u32::from(p.skips) | u32::from(p.fault) << 1
            }
            _ => self.get(base::BRIDGE + k),
        }
    }

    pub(super) fn write_bridge(&mut self, k: u32, value: u32, now: u64) {
        let at = base::BRIDGE + k;
        match k {
            0x10 | 0x20 | 0x30 | 0x70 | 0xA8 | 0xE0 | 0xFC..=0x108 | 0x118 => return,
            0x11C => self.set(INTS, self.get(INTS) & !value),
            0xE8 => {
                if value & 1 != 0 && self.get(at) & 1 == 0 || value >> 5 & 1 != 0 {
                    self.bridge.timed_since = now;
                }
                self.set(at, value & !(1 << 5));
            }
            0xF0..=0xF8 => {
                self.set(at, value & !(1 << 12));
                if value >> 12 & 1 != 0 {
                    let i = ((k - 0xF0) / 4) as usize;
                    self.bridge.taken[i] = (self.bridge_time(now), false);
                    self.happens_to_bridge(27 + i);
                }
            }
            _ => {
                let old = self.get(at);
                self.set(at, value);
                match k {
                    0x00 => (0..3).for_each(|t| self.see_bridge_count(t, now)),
                    0x04 | 0x14 | 0x24 => {
                        let t = (k / 16) as usize;
                        self.bridge.counts[t].new_peak = true;
                        if self.bridge.counts[t].mode == 0 || value >> 24 & 3 == 0 {
                            self.take_peak(t);
                        }
                        self.see_bridge_count(t, now);
                    }
                    0x08 | 0x18 | 0x28 => self.see_bridge_count((k / 16) as usize, now),
                    0x0C | 0x1C | 0x2C => {
                        if (value ^ old) >> 1 & 1 != 0 && value & 1 != 0 {
                            self.meet_phase((k / 16) as usize, now);
                        }
                    }
                    0x3C..=0xE3 => {
                        let p = ((k - 0x3C) / 0x38) as usize;
                        match (k - 0x3C) % 0x38 {
                            0 | 4 | 8 => {
                                let stands = self.bridge.counts[self.count_of(p)].mode == 0;
                                self.take_marks(p, stands, stands);
                            }
                            0x10 => {
                                let mut raw = self.bridge.pairs[p].raw;
                                for (k, level) in raw.iter_mut().enumerate() {
                                    let by = k * 3 + 10;
                                    if (value ^ old) >> by & 1 != 0 {
                                        match value >> (by + 1) & 3 {
                                            1 => *level = false,
                                            2 => *level = true,
                                            _ => {}
                                        }
                                    }
                                }
                                self.set_pair(p, raw, now as f64);
                            }
                            0x30 => {
                                let turns = value ^ old;
                                let pair = &mut self.bridge.pairs[p];
                                if turns & 1 != 0 {
                                    pair.fault = false;
                                }
                                pair.skips |= turns >> 3 & 1 != 0;
                                pair.fault |= turns >> 4 & 1 != 0;
                                self.show_pair(p, now);
                            }
                            _ => {
                                let raw = self.bridge.pairs[p].raw;
                                self.set_pair(p, raw, now as f64);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        self.bridge_moves(now);
    }
}
