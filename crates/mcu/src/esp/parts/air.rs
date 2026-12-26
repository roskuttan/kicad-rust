//! Wi-Fi: the part that sends and hears frames.
//!
//! Espressif doesn't describe it. What is here was found by watching how its open library uses it. A program
//! puts frames in memory and names them to one of the queues. What comes is put in a chain of buffers.

use super::{HZ, Parts, Space, due, source};
use crate::ccmp;
use std::collections::VecDeque;
use std::sync::Arc;

/// Something that goes through the air: a frame without its checksum, and how.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub bytes: Arc<[u8]>,
    /// The middle of its channel.
    pub megahertz: u16,
    /// How strong it is where it is heard.
    pub dbm: i8,
    /// Bits per microsecond.
    pub rate: f64,
    /// The moment at which it ends.
    pub at: f64,
}

impl Frame {
    /// How long it is on the air, with what goes before it.
    pub fn seconds(&self) -> f64 {
        let bits = (self.bytes.len() + 4) as f64 * 8.0;
        let micros = match self.rate {
            r if r <= 11.0 => 192.0 + bits / r,
            r => 26.0 + ((bits + 22.0) / (4.0 * r)).ceil() * 4.0,
        };
        micros * 1e-6
    }
}

const MAC: u32 = 0x600A_4000;
/// Bit 31 lets it hear, and bit 0 asks to look at the end of the chain again.
/// 25 keys of 40 bytes: whose it is, of what kind, and the key.
const KEYS: u32 = MAC + 0x1800;
const KEYS_USED: u32 = MAC + 0x814;
const HEARS: u32 = MAC + 0x80;
const FIRST: u32 = MAC + 0x84;
const NEXT: u32 = MAC + 0x88;
const LAST: u32 = MAC + 0x8C;
const LAST_TOP: u32 = MAC + 0xC70;
const ENABLED: u32 = MAC + 0xC40;
const EVENTS: u32 = MAC + 0xC48;
const CLEARS: u32 = MAC + 0xC4C;
const DONE_CLEARS: u32 = MAC + 0xCB4;
const DONE: u32 = MAC + 0xCB8;
/// The queues lie one before the other.
const QUEUES: u32 = 5;
const QUEUE: u32 = MAC + 0xD6C;
/// What becomes of a frame, in a block of 116 bytes for each queue.
const RATE: u32 = MAC + 0x1488;
const RESULT: u32 = MAC + 0x14EC;

const SENT: u32 = 1 << 7;
const CAME: u32 = 1 << 14;
/// Nobody said that the frame came.
const UNHEARD: u32 = 5 << 12;

const OWNED: u32 = 1 << 31;
const LAST_PIECE: u32 = 1 << 30;
const LENGTH: u32 = 0x3FFF;
/// Bytes before a frame that goes out.
const BEFORE: usize = 8;
/// Bytes before a frame that say how it came.
const HEAD: usize = 92;

/// Bits per microsecond by the number that the programs use: with short and long starts, then the others.
const RATES: [f64; 16] =
    [1.0, 2.0, 5.5, 11.0, 1.0, 2.0, 5.5, 11.0, 48.0, 24.0, 12.0, 6.0, 54.0, 36.0, 18.0, 9.0];

#[derive(Clone, Debug, Default)]
pub struct Air {
    /// What comes, in the order in which it ends.
    comes: VecDeque<Frame>,
    /// What goes out now: when it ends, and from which queue.
    goes: Option<(u64, u32, Frame)>,
    /// Queues that wait.
    waits: u32,
    sent: Vec<Frame>,
    /// Those who are near and would say that a frame came.
    near: Arc<[[u8; 6]]>,
}

fn queue(q: u32) -> u32 {
    QUEUE - q * 16
}

impl Parts {
    /// The middle of its channel. With twice the width it listens around the middle of both halves, and
    /// this is that of the first one.
    pub(super) fn megahertz(&self) -> u16 {
        let middle = 2400 + (self.get(0x600A_00C0) >> 7 & 127) as u16;
        match self.get(MAC + 0x400) & 3 {
            1 => middle + 10,
            2 => middle.saturating_sub(10),
            _ => middle,
        }
    }

    fn plan_air(&mut self, now: u64) {
        let goes = self.air.goes.as_ref().map(|g| g.0);
        let comes = self.air.comes.front().map(|f| ((f.at * HZ as f64) as u64).max(now + 1));
        self.set_due(due::AIR, goes.or(comes).unwrap_or(u64::MAX));
    }

    fn tell_air(&mut self) {
        let is_told = self.get(EVENTS) & self.get(ENABLED) != 0;
        self.raise(source::AIR, is_told);
    }

    fn air_happens(&mut self, what: u32) {
        self.set(EVENTS, self.get(EVENTS) | what);
        self.tell_air();
    }

    pub(super) fn write_air(&mut self, at: u32, value: u32, now: u64, space: &mut Space) {
        match at {
            HEARS => {
                self.set(at, value & !1);
                if value & 1 != 0 && self.get(NEXT) == 0 {
                    // The program put more buffers at the end of the chain.
                    let next = space.load(self.last_buffer().wrapping_add(8), 4).unwrap_or(0);
                    self.set(NEXT, next);
                }
            }
            FIRST => {
                self.set(at, value);
                self.set(NEXT, value);
            }
            CLEARS => {
                self.set(EVENTS, self.get(EVENTS) & !value);
                self.tell_air();
            }
            ENABLED => {
                self.set(at, value);
                self.tell_air();
            }
            DONE_CLEARS => self.set(DONE, self.get(DONE) & !value),
            _ => {
                self.set(at, value);
                let q = QUEUE.wrapping_sub(at) / 16;
                if q < QUEUES && at == queue(q) && value >> 30 == 3 {
                    self.air.waits |= 1 << q;
                    self.begin_to_send(now, space);
                }
            }
        }
    }

    fn last_buffer(&self) -> u32 {
        self.get(LAST_TOP) & 0xFFF0_0000 | self.get(LAST) & 0xF_FFFF
    }

    fn begin_to_send(&mut self, now: u64, space: &mut Space) {
        if self.air.goes.is_some() || self.air.waits == 0 {
            return;
        }
        // The first queue is the one for the most urgent.
        let q = self.air.waits.trailing_zeros();
        self.air.waits &= !(1 << q);
        let mut link = 0x4080_0000 | self.get(queue(q)) & 0xF_FFFF;
        let mut bytes = Vec::new();
        for _ in 0..64 {
            let word = |k: u32| space.load(link + k, 4).unwrap_or(0);
            let (head, from, next) = (word(0), word(4), word(8));
            bytes.extend(space.read(from, (head >> 14 & LENGTH) as usize));
            if head & LAST_PIECE != 0 || next == 0 {
                break;
            }
            link = next;
        }
        // Before the frame stands how long it is with its checksum.
        let size = bytes.first_chunk().map_or(0, |b| u16::from_le_bytes(*b) as usize);
        bytes.truncate((size + BEFORE - 4).min(bytes.len()));
        bytes.drain(..BEFORE.min(bytes.len()));
        if bytes.len() > 24 && bytes[1] & 0x40 != 0 {
            bytes = self.protected(&bytes).unwrap_or(bytes);
        }
        let rate = self.get(RATE - q * 116) >> 12 & 31;
        let mut frame = Frame {
            bytes: bytes.into(),
            megahertz: self.megahertz(),
            dbm: -40,
            rate: RATES.get(rate as usize).copied().unwrap_or(54.0),
            at: 0.0,
        };
        // Some time to listen first, and then the frame.
        let ends = now + 50 * HZ / 1_000_000 + (frame.seconds() * HZ as f64) as u64;
        frame.at = ends as f64 / HZ as f64;
        self.air.goes = Some((ends, q, frame));
        self.plan_air(now);
    }

    /// The key for the frames between this chip and somebody.
    fn key_for(&self, whose: &[u8], slot: u32) -> Option<ccmp::Block> {
        let used = self.get(KEYS_USED);
        let entry = (0..25).filter(|k| used >> k & 1 != 0).map(|k| KEYS + k * 40).find(|at| {
            let more = self.get(at + 4);
            let mac = u64::from(self.get(*at)) | u64::from(more & 0xFFFF) << 32;
            mac.to_le_bytes()[..6] == *whose && more >> 30 == slot
        })?;
        let words: Vec<u8> =
            (0..4).flat_map(|k| self.get(entry + 8 + k * 4).to_le_bytes()).collect();
        words.try_into().ok()
    }

    /// The program leaves a place for the sum, and the chip hides what is before it.
    fn protected(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let head = ccmp::head_of(bytes);
        let slot = bytes.get(head + 3)? >> 6;
        let is_to_all = bytes[4] & 1 != 0 && bytes[1] & 1 == 0;
        let whose = if is_to_all { &bytes[10..16] } else { &bytes[4..10] };
        // That of a network that it opens itself stands under the address of all.
        let of_all = || self.key_for(&[0xFF; 6], slot.into()).filter(|_| is_to_all);
        let key = self.key_for(whose, slot.into()).or_else(of_all)?;
        let body = bytes.get(head + 8..bytes.len() - 8)?;
        let plain = [&bytes[..head], body].concat();
        Some(ccmp::protect(&key, &plain, ccmp::number_of(bytes)?, slot))
    }

    /// The other way: the frame keeps its number and its sum. None if it isn't right.
    fn opened(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let head = ccmp::head_of(bytes);
        let slot = bytes.get(head + 3)? >> 6;
        let key = self.key_for(&bytes[10..16], slot.into())?;
        let plain = ccmp::open(&key, bytes)?;
        let end = bytes.len() - 8;
        Some([&bytes[..head + 8], &plain[head..], &bytes[end..]].concat())
    }

    pub(super) fn air_moves(&mut self, now: u64, space: &mut Space) {
        if let Some((ends, q, frame)) = self.air.goes.take_if(|g| g.0 <= now) {
            let to = frame.bytes.get(4..10).unwrap_or(&[1; 6]);
            let is_heard = to[0] & 1 != 0 || self.air.near.iter().any(|n| n == to);
            let block = q * 116;
            self.set(RESULT - block, if is_heard { 60 << 24 } else { UNHEARD });
            self.set(queue(q), self.get(queue(q)) & !(3 << 30));
            self.set(DONE, self.get(DONE) | 1 << q);
            self.air.sent.push(frame);
            self.air_happens(SENT);
            self.begin_to_send(ends, space);
        }
        let is_due = |f: &mut Frame| f.at * HZ as f64 <= now as f64;
        if self.air.goes.is_none()
            && let Some(frame) = self.air.comes.pop_front_if(is_due)
        {
            self.take_frame(&frame, now, space);
        }
        self.plan_air(now);
    }

    /// Whether somebody is the router of the network that the chip belongs to.
    fn is_network(&self, who: u32, mac: &[u8]) -> bool {
        let more = self.get(MAC + 4 + who * 8);
        more >> 31 != 0
            && mac[..4] == self.get(MAC + who * 8).to_le_bytes()
            && mac[4..6] == more.to_le_bytes()[..2]
    }

    /// Whether a frame is for this chip, as one that is joined and as one that others join.
    fn is_for(&self, bytes: &[u8], who: u32) -> bool {
        let word = |at: u32| self.get(at + who * 8);
        let is = |low: u32, high: u32, bytes: &[u8]| {
            bytes[..4] == low.to_le_bytes() && bytes[4..6] == high.to_le_bytes()[..2]
        };
        let own = word(MAC + 0x60) >> 16 & 1 != 0
            && is(word(MAC + 0x5C), word(MAC + 0x60), &bytes[4..10]);
        let is_group = bytes[4] & 1 != 0;
        let has_group = word(MAC + 4) >> 31 != 0;
        let from = if bytes[1] & 3 == 2 { &bytes[10..16] } else { &bytes[16..22] };
        own || is_group && (!has_group || from == [0xFF; 6] || is(word(MAC), word(MAC + 4), from))
    }

    /// Puts a frame that came in the next buffer.
    fn take_frame(&mut self, frame: &Frame, now: u64, space: &mut Space) {
        let at = self.get(NEXT);
        let off = frame.megahertz.abs_diff(self.megahertz());
        if self.get(HEARS) >> 31 == 0 || at == 0 || off > 5 || frame.bytes.len() < 24 {
            return;
        }
        // What it can't open, it doesn't take.
        let opened;
        let b: &[u8] = if frame.bytes[1] & 0x40 != 0 {
            let Some(some) = self.opened(&frame.bytes) else { return };
            opened = some;
            &opened
        } else {
            &frame.bytes
        };
        let whos = (0..2).fold(0, |all, who| all | u8::from(self.is_for(b, who)) << who);
        // The clocks go by the notices and answers of their network.
        if (b[0] == 0x80 || b[0] == 0x50) && b.len() > 32 {
            let left = (b.len() - 24 + 4) as f64 * 8.0 / frame.rate;
            let count = b[24..32].iter().rev().fold(0, |all, b| all << 8 | u64::from(*b));
            for (who, k) in (0..2).flat_map(|who| (0..4).map(move |k| (who, k))) {
                if self.is_network(who, &b[16..22]) && self.follows(k, who) {
                    self.set_clock(k, count.wrapping_add(left as u64), now);
                }
            }
        }
        let rate = RATES.iter().position(|r| *r == frame.rate).unwrap_or(11) as u8;
        let mut out = vec![0; HEAD];
        out[0] = frame.dbm as u8;
        out[1] = rate;
        out[3] = whos << 4;
        out[11] = b[4] & 1 << 7;
        out[12..16].copy_from_slice(&((now / (HZ / 1_000_000)) as u32).to_le_bytes());
        out[20] = -96i8 as u8;
        out[39] = u8::from(frame.rate > 11.0 || frame.rate == 6.0 || frame.rate == 9.0);
        let size = b.len() as u16;
        out[84..86].copy_from_slice(&(size + 4).to_le_bytes());
        out[86..88].copy_from_slice(&size.to_le_bytes());
        out.extend(b.iter());
        out.extend([0; 4]);
        // Long ones take more than one buffer.
        let (mut link, mut left) = (at, &out[..]);
        loop {
            let word = |k: u32| space.load(link + k, 4).unwrap_or(0);
            let (head, to, next) = (word(0), word(4), word(8));
            let some = left.len().min((head & LENGTH) as usize);
            space.write(to, &left[..some]);
            left = &left[some..];
            let is_last = left.is_empty();
            let head = head & !(LENGTH << 14 | LAST_PIECE | OWNED) | (some as u32) << 14;
            space.store(link, 4, head | if is_last { LAST_PIECE } else { 0 });
            if is_last || next == 0 || some == 0 {
                self.set(LAST, link & 0xF_FFFF);
                self.set(LAST_TOP, self.get(LAST_TOP) & 0xF_FFFF | link & 0xFFF0_0000);
                self.set(NEXT, next);
                break;
            }
            link = next;
        }
        self.air_happens(CAME);
    }

    /// What it sent since the last time.
    pub fn take_sent(&mut self) -> Vec<Frame> {
        std::mem::take(&mut self.air.sent)
    }

    /// Something is on its way, and ends at a moment to come.
    pub fn catch(&mut self, frame: Frame, now: u64) {
        let k = self.air.comes.partition_point(|f| f.at <= frame.at);
        self.air.comes.insert(k, frame);
        self.plan_air(now);
        self.is_urgent = true;
    }

    pub fn meet(&mut self, near: Arc<[[u8; 6]]>) {
        self.air.near = near;
    }

    /// Whether it uses Wi-Fi at all.
    pub fn is_on_air(&self) -> bool {
        self.get(HEARS) >> 31 != 0
    }
}
