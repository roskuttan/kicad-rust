//! What moves bytes between memory and the other parts without the processor (Espressif calls it GDMA):
//! three ways out of memory and three into it, each along a chain of descriptors in memory.

use super::{Parts, base, source};
use crate::esp::space::Space;

/// The parts that it works with, by the number that a program chooses them with.
pub const BUS: u32 = 0;
pub const CIPHER: u32 = 6;
pub const DIGEST: u32 = 7;
pub const VOLTS: u32 = 8;

const WAYS: u32 = 3;
/// Bits of a descriptor: it is the last of a message, and it belongs to this part.
const LAST: u32 = 1 << 30;
const OWNED: u32 = 1 << 31;

/// A place in a chain.
#[derive(Clone, Copy, Debug, Default)]
pub struct Link {
    at: u32,
    done: u32,
    runs: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Carrier {
    out: [Link; 3],
    into: [Link; 3],
}

const IN_INTS: u32 = 0x00;
const OUT_INTS: u32 = 0x30;
/// The settings of a way, 0xC0 bytes each.
const IN: u32 = 0x70;
const OUT: u32 = 0xD0;

fn conf(base_of: u32, way: u32) -> u32 {
    base::CARRIER + base_of + way * 0xC0
}

impl Parts {
    pub(super) fn read_carrier(&self, k: u32) -> u32 {
        let at = base::CARRIER + k;
        match k {
            0x00..=0x5F if k & 0xF == 4 => self.get(at - 4) & self.get(at + 4),
            // It is parked while nothing runs.
            IN..=0x2A0 if (k - IN) % 0xC0 == 0x10 => {
                let way = ((k - IN) / 0xC0) as usize;
                self.get(at) & !(1 << 24) | u32::from(!self.carrier.into[way].runs) << 24
            }
            IN..=0x2A0 if (k - IN) % 0xC0 == 0x70 => {
                let way = ((k - IN) / 0xC0) as usize;
                self.get(at) & !(1 << 23) | u32::from(!self.carrier.out[way].runs) << 23
            }
            _ => self.get(at),
        }
    }

    pub(super) fn write_carrier(&mut self, k: u32, value: u32, space: &mut Space) {
        let at = base::CARRIER + k;
        match k {
            0x00..=0x5F => {
                match k & 0xF {
                    0x0 | 0x8 => self.set(at, value),
                    0xC => self.set(at - 12, self.get(at - 12) & !value),
                    _ => {}
                }
                self.tell_carrier();
            }
            IN..=0x2A0 => {
                let (way, r) = ((k - IN) / 0xC0, (k - IN) % 0xC0);
                let w = way as usize;
                let list = 0x4080_0000 | value & 0xF_FFFF;
                self.set(at, value);
                match r {
                    0x00 if value & 1 != 0 => self.carrier.into[w] = Link::default(),
                    0x60 if value & 1 != 0 => self.carrier.out[w] = Link::default(),
                    0x10 => {
                        self.set(at, value & 0x1F_FFFF);
                        let link = &mut self.carrier.into[w];
                        match value {
                            v if v >> 22 & 1 != 0 => *link = Link { at: list, done: 0, runs: true },
                            v if v >> 21 & 1 != 0 => link.runs = false,
                            v if v >> 23 & 1 != 0 => link.runs = link.at != 0,
                            _ => {}
                        }
                        self.carry_within(way, space);
                    }
                    0x70 => {
                        self.set(at, value & 0xF_FFFF);
                        let link = &mut self.carrier.out[w];
                        match value {
                            v if v >> 21 & 1 != 0 => *link = Link { at: list, done: 0, runs: true },
                            v if v >> 20 & 1 != 0 => link.runs = false,
                            v if v >> 22 & 1 != 0 => link.runs = link.at != 0,
                            _ => {}
                        }
                        self.carry_within(way, space);
                    }
                    _ => {}
                }
            }
            _ => self.set(at, value),
        }
    }

    fn tell_carrier(&mut self) {
        for way in 0..WAYS {
            let is_told = |p: &Parts, ints: u32| {
                let at = base::CARRIER + ints + way * 0x10;
                p.get(at) & p.get(at + 8) != 0
            };
            let (into, out) = (is_told(self, IN_INTS), is_told(self, OUT_INTS));
            self.raise(source::CARRIER_IN + way as u8, into);
            self.raise(source::CARRIER_OUT + way as u8, out);
        }
    }

    fn happens(&mut self, ints: u32, way: u32, bits: u32) {
        let at = base::CARRIER + ints + way * 0x10;
        self.set(at, self.get(at) | bits);
        self.tell_carrier();
    }

    /// The way that a part uses, if it is set up and runs.
    fn way_of(&self, base_of: u32, part: u32) -> Option<u32> {
        (0..WAYS).find(|way| {
            let w = *way as usize;
            let runs =
                if base_of == IN { self.carrier.into[w].runs } else { self.carrier.out[w].runs };
            runs && self.get(conf(base_of, *way) + 0x30) & 63 == part && !self.is_within(*way)
        })
    }

    fn is_within(&self, way: u32) -> bool {
        self.has(conf(IN, way), 4)
    }

    /// Takes up to so many bytes out of memory for a part, and says if there is a way for it.
    pub(super) fn fetch(&mut self, part: u32, count: usize, space: &mut Space) -> Option<Vec<u8>> {
        let way = self.way_of(OUT, part)?;
        Some(self.fetch_way(way, count, space).0)
    }

    /// Also says if a message ended there.
    fn fetch_way(&mut self, way: u32, count: usize, space: &mut Space) -> (Vec<u8>, bool) {
        let w = way as usize;
        let mut bytes = Vec::new();
        while bytes.len() < count && self.carrier.out[w].runs {
            let link = self.carrier.out[w];
            let word = |k: u32| space.load(link.at + k, 4).unwrap_or(0);
            let (head, from, next) = (word(0), word(4), word(8));
            let length = head >> 12 & 0xFFF;
            let some = (length.saturating_sub(link.done)).min((count - bytes.len()) as u32);
            bytes.extend(space.read(from.wrapping_add(link.done), some as usize));
            if link.done + some < length {
                self.carrier.out[w].done += some;
                break;
            }
            if self.has(conf(OUT, way), 2) {
                space.store(link.at, 4, head & !OWNED);
            }
            let is_last = head & LAST != 0;
            let mut told = 1;
            if is_last {
                self.set(conf(OUT, way) + 0x18, link.at);
                told |= if next == 0 { 2 | 8 } else { 2 };
            }
            self.set(conf(OUT, way) + 0x20, next);
            self.carrier.out[w] =
                Link { at: if next == 0 { link.at } else { next }, done: 0, runs: next != 0 };
            self.happens(OUT_INTS, way, told);
            if is_last && self.is_within(way) {
                return (bytes, true);
            }
        }
        (bytes, false)
    }

    /// Puts bytes of a part into memory. `is_end` closes the message.
    pub(super) fn deliver(&mut self, part: u32, bytes: &[u8], is_end: bool, space: &mut Space) {
        if let Some(way) = self.way_of(IN, part) {
            self.deliver_way(way, bytes, is_end, space);
        }
    }

    fn deliver_way(&mut self, way: u32, mut bytes: &[u8], is_end: bool, space: &mut Space) {
        let w = way as usize;
        loop {
            let link = self.carrier.into[w];
            if !link.runs {
                if !bytes.is_empty() {
                    // Nowhere left to put them.
                    self.happens(IN_INTS, way, 1 << 4);
                }
                return;
            }
            let word = |k: u32| space.load(link.at + k, 4).unwrap_or(0);
            let (head, to, next) = (word(0), word(4), word(8));
            let size = head & 0xFFF;
            let some = (size.saturating_sub(link.done) as usize).min(bytes.len());
            space.write(to.wrapping_add(link.done), &bytes[..some]);
            bytes = &bytes[some..];
            let done = link.done + some as u32;
            let ends = is_end && bytes.is_empty();
            if done < size && !ends {
                self.carrier.into[w].done = done;
                return;
            }
            let head =
                head & !(0xFFF << 12 | LAST | OWNED) | done << 12 | if ends { LAST } else { 0 };
            space.store(link.at, 4, head);
            self.set(conf(IN, way) + 0x20, next);
            self.carrier.into[w] =
                Link { at: if next == 0 { link.at } else { next }, done: 0, runs: next != 0 };
            if ends {
                self.set(conf(IN, way) + 0x18, link.at);
            }
            self.happens(IN_INTS, way, if ends { 3 } else { 1 });
            if bytes.is_empty() {
                return;
            }
        }
    }

    /// From memory to memory, or a part that waited for its bytes.
    fn carry_within(&mut self, way: u32, space: &mut Space) {
        let w = way as usize;
        if self.is_within(way) {
            while self.carrier.out[w].runs && self.carrier.into[w].runs {
                let (bytes, is_end) = self.fetch_way(way, 4096, space);
                self.deliver_way(way, &bytes, is_end, space);
                if is_end || bytes.is_empty() {
                    break;
                }
            }
        } else if self.carrier.out[w].runs {
            self.try_digest(space);
            self.try_cipher(space);
        }
    }
}
