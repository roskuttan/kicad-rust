//! The clocks of Wi-Fi: each counts microseconds as the network does that it belongs to, and says when the
//! next notice of the router is due. A program sleeps in between and only listens then.
//!
//! Espressif doesn't describe them, but the ROM has a function for each of their bits.

use super::{HZ, Parts, due, source};

const TIME: u32 = 0x600A_D000;
/// Bits 0 to 3 ask for the count of a clock, 4 to 7 set it, 8 to 11 set when the next notice is due.
const ASKS: u32 = TIME + 0x14;
const NEW: u32 = TIME + 0x18;
const COUNT: u32 = TIME + 0x20;
const START: u32 = TIME + 0x2C;
/// For each clock: whether it runs and tells of notices, and 1024 µs between two of them with the
/// microseconds by which it tells it earlier.
const RUNS: u32 = TIME + 0x50;
const EVERY: u32 = TIME + 0x54;
/// An alarm for each clock.
const ALARM: u32 = TIME + 0x74;
const ALARM_AT: u32 = TIME + 0x78;
const LISTENS: u32 = TIME + 0xA8;
const RAW: u32 = TIME + 0xAC;
const HAPPENED: u32 = TIME + 0xB0;
const CLEARS: u32 = TIME + 0xB4;

const TELLS: u32 = 1 << 26;
/// The beginning of a notice is given in so many bits.
const PART: u64 = (1 << 26) - 1;

#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    /// What it is ahead of the time since the start, in microseconds.
    ahead: u64,
    /// The next notice, by its own count.
    next: u64,
    alarm: u64,
}

fn micros(now: u64) -> u64 {
    now / (HZ / 1_000_000)
}

impl Parts {
    pub(super) fn network_time(&self, k: usize, now: u64) -> u64 {
        micros(now).wrapping_add(self.beats[k].ahead)
    }

    pub(super) fn read_beat(&self, at: u32) -> u32 {
        match at {
            HAPPENED => self.get(RAW) & self.get(LISTENS),
            _ => self.get(at),
        }
    }

    pub(super) fn write_beat(&mut self, at: u32, value: u32, now: u64) {
        match at {
            ASKS => {
                let new = value & !self.get(ASKS);
                // Those that set something are done at once.
                self.set(ASKS, value & 15);
                for k in 0..4 {
                    if new >> k & 1 != 0 {
                        let count = self.network_time(k, now);
                        self.set(COUNT, count as u32);
                        self.set(COUNT + 4, (count >> 32) as u32);
                    }
                    if new >> (4 + k) & 1 != 0 {
                        let count = u64::from(self.get(NEW)) | u64::from(self.get(NEW + 4)) << 32;
                        self.set_clock(k, count, now);
                    }
                    if new >> (8 + k) & 1 != 0 {
                        // The next moment with these last bits.
                        let count = self.network_time(k, now);
                        let more = u64::from(self.get(START)).wrapping_sub(count) & PART;
                        let is_past = more > PART / 2;
                        self.beats[k].next =
                            (count + more).saturating_sub(if is_past { PART + 1 } else { 0 });
                    }
                }
            }
            CLEARS => {
                self.set(RAW, self.get(RAW) & !value);
                self.tell_beat();
            }
            LISTENS => {
                self.set(at, value);
                self.tell_beat();
            }
            _ => {
                self.set(at, value);
                if at >= ALARM_AT && (at - ALARM_AT) % 8 == 0 && at < ALARM_AT + 32 {
                    let k = ((at - ALARM_AT) / 8) as usize;
                    // Up to half an hour ahead, or just missed.
                    let count = self.network_time(k, now);
                    let more = value.wrapping_sub(count as u32);
                    self.beats[k].alarm = count + if more >> 31 == 0 { u64::from(more) } else { 0 };
                }
            }
        }
        self.plan_beat(now);
    }

    fn tell_beat(&mut self) {
        self.raise(source::BEAT, self.get(RAW) & self.get(LISTENS) != 0);
    }

    pub(super) fn set_clock(&mut self, k: usize, count: u64, now: u64) {
        self.beats[k].ahead = count.wrapping_sub(micros(now));
        self.plan_beat(now);
    }

    /// Which clocks go by the network with a number.
    pub(super) fn follows(&self, k: usize, network: u32) -> bool {
        self.get(RUNS + k as u32 * 8) >> (19 + network) & 1 != 0
    }

    /// The moment of the next notice, and that of the alarm, in counts of the clock.
    fn dues(&self, k: usize) -> [Option<u64>; 2] {
        let at = k as u32 * 8;
        let every = self.get(EVERY + at);
        let tells = self.get(RUNS + at) & TELLS != 0 && every & 0xFFFF != 0;
        let notice = tells.then(|| self.beats[k].next.saturating_sub(u64::from(every >> 16)));
        let alarm = (self.get(ALARM + at) >> 31 != 0 && self.beats[k].alarm != 0)
            .then_some(self.beats[k].alarm);
        [notice, alarm]
    }

    fn plan_beat(&mut self, now: u64) {
        let next = (0..4).flat_map(|k| {
            let ahead = self.beats[k].ahead;
            self.dues(k).into_iter().flatten().map(move |at| {
                let more = at.wrapping_sub(ahead).wrapping_sub(micros(now)) as i64;
                now + 1 + more.clamp(0, 1 << 40) as u64 * (HZ / 1_000_000)
            })
        });
        let next = next.min().unwrap_or(u64::MAX);
        self.set_due(due::BEAT, next);
    }

    pub(super) fn beat(&mut self, now: u64) {
        for k in 0..4 {
            let count = self.network_time(k, now);
            let [notice, alarm] = self.dues(k);
            if notice.is_some_and(|at| at <= count) {
                let step = u64::from(self.get(EVERY + k as u32 * 8) & 0xFFFF) * 1024;
                let early = count - notice.unwrap_or(count);
                self.beats[k].next += (early / step + 1) * step;
                self.set(RAW, self.get(RAW) | 8 >> k);
            }
            if alarm.is_some_and(|at| at <= count) {
                self.beats[k].alarm = 0;
                self.set(RAW, self.get(RAW) | 0x80 >> k);
            }
        }
        self.tell_beat();
        self.plan_beat(now);
    }
}
