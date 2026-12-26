//! The flash behind its own bus, with the commands that all makers share, and the table that shows it to
//! the processor.

use super::super::space::{Space, VALID};
use super::{HZ, Parts, base, ticks_of};

#[derive(Clone, Copy, Default, Debug)]
pub struct Flash {
    may_write: bool,
    status: [u8; 3],
    /// It is busy with itself until then, and the bus until then.
    busy: u64,
    sends: u64,
    row: u32,
}

/// Typical times from the data sheet of a W25Q32JV: a page, a sector, half a block, a block, all of it.
const PAGE: u64 = HZ / 2500;
const SECTOR: u64 = HZ * 45 / 1000;
const HALF: u64 = HZ * 120 / 1000;
const BLOCK: u64 = HZ * 150 / 1000;
const ALL: u64 = HZ * 10;
const STATUS: u64 = HZ / 100;

/// What the bus has for the words that go out and come in.
const WORDS: u32 = 0x58;

impl Parts {
    /// Does what the flash is told, and gives what it answers.
    fn tell_flash(
        &mut self,
        command: u8,
        at: u32,
        out: &[u8],
        count: usize,
        now: u64,
        space: &mut Space,
    ) -> Vec<u8> {
        let f = &mut self.flash;
        let is_busy = now < f.busy;
        let size = space.flash.len();
        let place = at as usize % size.max(1);
        let mut answer = vec![0xFF; count];
        let repeat = |answer: &mut Vec<u8>, what: &[u8]| {
            for (a, w) in answer.iter_mut().zip(what.iter().cycle()) {
                *a = *w;
            }
        };
        if command == 0x05 {
            let status = f.status[0] & 0xFC | u8::from(is_busy) | u8::from(f.may_write) << 1;
            repeat(&mut answer, &[status]);
            return answer;
        }
        if is_busy {
            return answer;
        }
        let mut wiped = None;
        match command {
            0x35 => repeat(&mut answer, &[f.status[1]]),
            0x15 => repeat(&mut answer, &[f.status[2]]),
            0x06 | 0x50 => f.may_write = true,
            0x04 => f.may_write = false,
            0x01 | 0x31 | 0x11 if f.may_write => {
                let first = [0x01, 0x31, 0x11].iter().position(|c| *c == command).unwrap_or(0);
                for (s, new) in f.status[first..].iter_mut().zip(out) {
                    *s = *new;
                }
                f.may_write = false;
                f.busy = now + STATUS;
            }
            0x02 | 0x32 if f.may_write => {
                // Only bits that are one can become zero, and behind the end of a page it goes on at
                // its beginning.
                let page = place & !0xFF;
                for (k, byte) in out.iter().enumerate() {
                    let to = page | (place + k) & 0xFF;
                    let old = space.flash.byte(to);
                    space.flash.set_byte(to, old & u32::from(*byte));
                }
                f.may_write = false;
                f.busy = now + PAGE;
            }
            0x20 => wiped = Some((place, 0x1000, SECTOR)),
            0x52 => wiped = Some((place, 0x8000, HALF)),
            0xD8 => wiped = Some((place, 0x1_0000, BLOCK)),
            0x60 | 0xC7 => wiped = Some((0, size, ALL)),
            0x9F => repeat(&mut answer, &[0xEF, 0x40, size.trailing_zeros() as u8]),
            0x90 | 0xAB => repeat(&mut answer, &[size.trailing_zeros() as u8 - 1]),
            0x4B => repeat(&mut answer, &[0xD1, 0x64, 0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC]),
            0x03 | 0x0B | 0x3B | 0xBB | 0x6B | 0xEB => {
                for (k, a) in answer.iter_mut().enumerate() {
                    *a = space.flash.byte((place + k) % size) as u8;
                }
            }
            _ => {}
        }
        if let (Some((from, length, takes)), true) = (wiped, f.may_write) {
            space.flash.fill(from & !(length - 1), length, 0xFF);
            f.busy = now + takes;
            f.may_write = false;
        }
        answer
    }

    fn words(&self, count: usize) -> Vec<u8> {
        let word = |k: u32| self.get(base::FLASH + WORDS + k * 4).to_le_bytes();
        (0..16).flat_map(word).take(count).collect()
    }

    fn answer_words(&mut self, bytes: &[u8]) {
        for (k, part) in bytes.chunks(4).enumerate().take(16) {
            let at = base::FLASH + WORDS + k as u32 * 4;
            let mut word = self.get(at).to_le_bytes();
            word[..part.len()].copy_from_slice(part);
            self.set(at, u32::from_le_bytes(word));
        }
    }

    pub(super) fn read_flash(&mut self, k: u32, now: u64) -> u32 {
        match k {
            0x00 if now < self.flash.sends => self.get(base::FLASH),
            0x00 => 0,
            _ => self.get(base::FLASH + k),
        }
    }

    pub(super) fn write_flash(&mut self, k: u32, value: u32, now: u64, space: &mut Space) {
        self.set(base::FLASH + k, value);
        if k != 0 || value >> 17 == 0 {
            return;
        }
        let address = self.get(base::FLASH + 4);
        let near = address & 0xFF_FFFF;
        let out_count = (self.get(base::FLASH + 0x24) & 0x3FF) as usize / 8 + 1;
        let in_count = (self.get(base::FLASH + 0x28) & 0x3FF) as usize / 8 + 1;
        let mut bits = 8;
        if value >> 18 & 1 != 0 {
            let user = self.get(base::FLASH + 0x18);
            let has = |bit: u32| user >> bit & 1 != 0;
            let command = if has(31) { self.get(base::FLASH + 0x20) as u8 } else { 0 };
            let length = (self.get(base::FLASH + 0x1C) >> 26) + 1;
            // The address stands there as it is; bits of the length beyond it are the mode of the flash.
            let at = if has(30) { near } else { 0 };
            let out = if has(27) { self.words(out_count) } else { Vec::new() };
            let count = if has(28) { in_count } else { 0 };
            let answer = self.tell_flash(command, at, &out, count, now, space);
            self.answer_words(&answer);
            bits += if has(30) { length } else { 0 };
            bits += if has(29) { (self.get(base::FLASH + 0x1C) & 63) + 1 } else { 0 };
            bits += (out.len() + count) as u32 * 8 / self.wires();
        } else {
            let short = [
                (24, 0x20),
                (23, 0xD8),
                (22, 0xC7),
                (29, 0x04),
                (30, 0x06),
                (20, 0xAB),
                (21, 0xB9),
            ];
            for (bit, command) in short {
                if value >> bit & 1 != 0 {
                    self.tell_flash(command, near, &[], 0, now, space);
                }
            }
            if value >> 25 & 1 != 0 {
                // The length may be in the upper bits of the address.
                let count = if address >> 24 != 0 { (address >> 24) as usize } else { out_count };
                let out = self.words(count);
                self.tell_flash(0x02, near, &out, 0, now, space);
                bits += 24 + count as u32 * 8;
            }
            if value >> 26 & 1 != 0 {
                let status = self.get(base::FLASH + 0x2C).to_le_bytes();
                self.tell_flash(0x01, 0, &status[..2], 0, now, space);
            }
            if value >> 27 & 1 != 0 {
                let status = self.tell_flash(0x05, 0, &[], 1, now, space);
                self.set(base::FLASH + 0x2C, status[0].into());
            }
            if value >> 28 & 1 != 0 {
                let id = self.tell_flash(0x9F, 0, &[], 3, now, space);
                self.answer_words(&id);
            }
            if value >> 31 != 0 {
                let answer = self.tell_flash(0x03, near, &[], in_count, now, space);
                self.answer_words(&answer);
                bits += 24 + in_count as u32 * 8 / self.wires();
            }
        }
        self.flash.sends = now + ticks_of(bits.into(), self.flash_hz());
    }

    /// Bits that go over the bus at a time.
    fn wires(&self) -> u32 {
        let control = self.get(base::FLASH + 8);
        if control & (1 << 20 | 1 << 24) != 0 {
            4
        } else if control & (1 << 14 | 1 << 23) != 0 {
            2
        } else {
            1
        }
    }

    fn flash_hz(&self) -> f64 {
        let clock = self.get(base::FLASH + 0x14);
        let by = if clock >> 31 != 0 { 1 } else { (clock >> 16 & 0xFF) + 1 };
        80e6 / f64::from(by)
    }

    // The table.

    pub(super) fn read_table(&mut self, k: u32, space: &Space) -> u32 {
        match k {
            0x37C => space.table[(self.flash.row & 0xFF) as usize].into(),
            0x380 => self.flash.row,
            _ => self.get(base::FLASH_TABLE + k),
        }
    }

    pub(super) fn write_table(&mut self, k: u32, value: u32, space: &mut Space) {
        self.set(base::FLASH_TABLE + k, value);
        match k {
            0x37C => {
                let row = &mut space.table[(self.flash.row & 0xFF) as usize];
                // Above the place are only the marks for a valid row and an encrypted one.
                let value = value as u16 & (VALID | VALID - 1);
                space.other_table |= *row != value;
                *row = value;
            }
            0x380 => self.flash.row = value,
            0x384 => {
                let page = 16 - (value >> 3 & 3);
                space.other_table |= page != space.page;
                space.page = page;
            }
            _ => {}
        }
        self.is_urgent |= space.other_table;
    }

    /// What the program asks of the cache is done at once.
    pub(super) fn read_cache(&self, k: u32) -> u32 {
        let value = self.get(base::CACHE + k);
        match k {
            0x2C => value & !(1 << 18) | (value >> 16 & 1) << 18,
            0x98 => value | 1 << 4,
            0xD8 => value | 1 << 1,
            _ => value,
        }
    }
}
