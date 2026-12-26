//! What a processor finds at its addresses: memory, the burnt-in program, and the flash through its table.

use super::memory::Memory;
use std::sync::Arc;

/// Where things are in a chip.
#[derive(Clone, Copy, Debug)]
pub struct Map {
    pub rom: u32,
    pub ram: (u32, u32),
    pub low: (u32, u32),
    pub flash: (u32, u32),
    pub parts: (u32, u32),
}

/// A row of the table for the flash that points somewhere.
pub const VALID: u16 = 1 << 9;

#[derive(Clone, Debug)]
pub struct Space {
    pub map: Map,
    pub rom: Arc<[u8]>,
    pub ram: Memory,
    /// The small memory that stays on in deep sleep.
    pub low: Memory,
    pub flash: Memory,
    pub table: [u16; 256],
    /// Bytes of a page of the table, as a power of two.
    pub page: u32,
    pub other_table: bool,
}

/// Where a byte is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Rom(usize),
    Ram(usize),
    Low(usize),
    Flash(usize),
}

impl Space {
    pub fn new(map: Map, rom: Arc<[u8]>, flash: Memory) -> Space {
        let size = |r: (u32, u32)| (r.1 - r.0) as usize;
        Space {
            map,
            rom,
            ram: Memory::new(size(map.ram), 0),
            low: Memory::new(size(map.low), 0),
            flash,
            table: [0; 256],
            page: 16,
            other_table: false,
        }
    }

    /// Finds what is at an address, if so many bytes from there are of one kind.
    pub fn place(&self, at: u32, size: u32) -> Option<Place> {
        let m = &self.map;
        let within = |r: (u32, u32)| at >= r.0 && at < r.1 && r.1 - at >= size;
        let off = |from: u32| (at - from) as usize;
        if within(m.ram) {
            Some(Place::Ram(off(m.ram.0)))
        } else if within(m.flash) {
            let k = off(m.flash.0);
            let row = *self.table.get(k >> self.page)?;
            let at = usize::from(row & (VALID - 1)) << self.page | k & ((1 << self.page) - 1);
            // Nothing answers behind the end of the flash, and it shows its first bytes again.
            (row & VALID != 0).then(|| Place::Flash(at % self.flash.len()))
        } else if within((m.rom, m.rom + self.rom.len() as u32)) {
            Some(Place::Rom(off(m.rom)))
        } else if within(m.low) {
            Some(Place::Low(off(m.low.0)))
        } else {
            None
        }
    }

    pub fn load(&self, at: u32, size: u32) -> Option<u32> {
        let get = |m: &Memory, k| match size {
            1 => m.byte(k),
            2 => m.half(k),
            _ => m.word(k),
        };
        Some(match self.place(at, size)? {
            Place::Ram(k) => get(&self.ram, k),
            Place::Low(k) => get(&self.low, k),
            Place::Flash(k) => get(&self.flash, k),
            Place::Rom(k) => {
                let bytes = self.rom.get(k..k + size as usize)?;
                bytes.iter().rev().fold(0, |sum, b| sum << 8 | u32::from(*b))
            }
        })
    }

    pub fn store(&mut self, at: u32, size: u32, value: u32) -> Option<()> {
        let put = |m: &mut Memory, k| match size {
            1 => m.set_byte(k, value),
            2 => m.set_half(k, value),
            _ => m.set_word(k, value),
        };
        match self.place(at, size)? {
            Place::Ram(k) => put(&mut self.ram, k),
            Place::Low(k) => put(&mut self.low, k),
            _ => return None,
        }
        Some(())
    }

    /// Many bytes, for parts that move them without the processor.
    pub fn read(&self, at: u32, size: usize) -> Vec<u8> {
        (0..size as u32).map(|k| self.load(at.wrapping_add(k), 1).unwrap_or(0) as u8).collect()
    }

    pub fn write(&mut self, at: u32, bytes: &[u8]) {
        for (k, b) in bytes.iter().enumerate() {
            self.store(at.wrapping_add(k as u32), 1, (*b).into());
        }
    }

    /// Says that instructions from here have been taken apart.
    pub fn is_code(&mut self, at: u32, size: u32) {
        let end = |k: usize| k + size as usize;
        match self.place(at, size) {
            Some(Place::Ram(k)) => self.ram.is_code(k, end(k)),
            Some(Place::Low(k)) => self.low.is_code(k, end(k)),
            Some(Place::Flash(k)) => self.flash.is_code(k, end(k)),
            _ => {}
        }
    }

    pub fn is_stale(&self) -> bool {
        self.ram.is_stale | self.low.is_stale | self.flash.is_stale | self.other_table
    }

    pub fn forget_code(&mut self) {
        for m in [&mut self.ram, &mut self.low, &mut self.flash] {
            m.forget_code();
        }
        self.other_table = false;
    }
}
