//! Memory that can go back to how it was, without a copy of all of it.
//!
//! A chip like this has half a megabyte of memory and several of flash, and a processor on a board often
//! goes back a few microseconds. So only the lines are kept that are written to.

/// Bytes of a line, as a power of two.
const LINE: usize = 6;
const SIZE: usize = 1 << LINE;
/// The line has to be kept before it changes.
const KEEP: u8 = 1;
/// Instructions of this line are taken apart already.
const CODE: u8 = 2;

#[derive(Clone, Debug)]
pub struct Memory {
    pub bytes: Box<[u8]>,
    marks: Box<[u8]>,
    /// Lines as they were before they changed, the oldest first.
    kept: Vec<(u32, [u8; SIZE])>,
    /// How many there were before the first of them, and how many when a moment was kept last.
    gone: u64,
    last: u64,
    keeps: bool,
    /// Something was written where instructions had been taken apart.
    pub is_stale: bool,
}

impl Memory {
    /// Its size is a multiple of a line.
    pub fn new(size: usize, fill: u8) -> Memory {
        Memory {
            bytes: vec![fill; size].into(),
            marks: vec![0; size >> LINE].into(),
            kept: Vec::new(),
            gone: 0,
            last: 0,
            keeps: false,
            is_stale: false,
        }
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// From here on it can go back to how it is now, by what this gives.
    pub fn keep(&mut self) -> u64 {
        if self.keeps {
            // Lines that changed since the last moment have to be kept again.
            let from = (self.last - self.gone) as usize;
            for (line, _) in &self.kept[from..] {
                self.marks[*line as usize] |= KEEP;
            }
        } else {
            self.keeps = true;
            self.marks.iter_mut().for_each(|m| *m |= KEEP);
        }
        self.last = self.gone + self.kept.len() as u64;
        self.last
    }

    /// Nobody goes back to before this moment any more.
    pub fn forget(&mut self, before: u64) {
        let count = before.saturating_sub(self.gone) as usize;
        // Moving the others costs something, so it is done when it is worth it.
        if count == self.kept.len() || count > 256 && count > self.kept.len() / 2 {
            self.kept.drain(..count);
            self.gone += count as u64;
        }
    }

    pub fn go_back(&mut self, to: u64) {
        let count = to.saturating_sub(self.gone) as usize;
        while self.kept.len() > count
            && let Some((line, bytes)) = self.kept.pop()
        {
            let line = line as usize;
            self.is_stale |= self.marks[line] & CODE != 0;
            self.marks[line] |= KEEP;
            self.bytes[line << LINE..][..SIZE].copy_from_slice(&bytes);
        }
        self.last = to;
    }

    #[cold]
    fn touch(&mut self, line: usize) {
        let mark = &mut self.marks[line];
        if *mark & KEEP != 0 {
            let bytes = self.bytes[line << LINE..][..SIZE].try_into();
            self.kept.push((line as u32, bytes.unwrap_or([0; SIZE])));
        }
        self.is_stale |= *mark & CODE != 0;
        *mark &= CODE;
    }

    /// Instructions between two places are taken apart.
    pub fn is_code(&mut self, from: usize, to: usize) {
        for mark in &mut self.marks[from >> LINE..=(to - 1) >> LINE] {
            *mark |= CODE;
        }
    }

    /// Nothing is taken apart any more.
    pub fn forget_code(&mut self) {
        self.marks.iter_mut().for_each(|m| *m &= !CODE);
        self.is_stale = false;
    }

    #[inline(always)]
    fn look(&mut self, at: usize, size: usize) {
        if self.marks[at >> LINE] != 0 {
            self.touch(at >> LINE);
        }
        let last = (at + size - 1) >> LINE;
        if last != at >> LINE && self.marks[last] != 0 {
            self.touch(last);
        }
    }

    #[inline(always)]
    pub fn byte(&self, at: usize) -> u32 {
        self.bytes[at].into()
    }

    #[inline(always)]
    pub fn half(&self, at: usize) -> u32 {
        match self.bytes.get(at..at + 2) {
            Some(b) => u16::from_le_bytes([b[0], b[1]]).into(),
            None => 0,
        }
    }

    #[inline(always)]
    pub fn word(&self, at: usize) -> u32 {
        match self.bytes.get(at..at + 4) {
            Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    }

    #[inline(always)]
    pub fn set_byte(&mut self, at: usize, value: u32) {
        self.look(at, 1);
        self.bytes[at] = value as u8;
    }

    #[inline(always)]
    pub fn set_half(&mut self, at: usize, value: u32) {
        self.look(at, 2);
        if let Some(b) = self.bytes.get_mut(at..at + 2) {
            b.copy_from_slice(&(value as u16).to_le_bytes());
        }
    }

    #[inline(always)]
    pub fn set_word(&mut self, at: usize, value: u32) {
        self.look(at, 4);
        if let Some(b) = self.bytes.get_mut(at..at + 4) {
            b.copy_from_slice(&value.to_le_bytes());
        }
    }

    /// Writes many bytes. What lies behind the end is lost.
    pub fn put(&mut self, at: usize, bytes: &[u8]) {
        let end = (at + bytes.len()).min(self.len());
        if at >= end {
            return;
        }
        for line in at >> LINE..=(end - 1) >> LINE {
            if self.marks[line] != 0 {
                self.touch(line);
            }
        }
        self.bytes[at..end].copy_from_slice(&bytes[..end - at]);
    }

    pub fn fill(&mut self, at: usize, size: usize, value: u8) {
        self.put(at, &vec![value; size]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_back_to_how_it_was() {
        let mut m = Memory::new(256, 7);
        m.set_word(4, 1);
        let first = m.keep();
        let was = m.bytes.clone();
        m.set_word(62, 0x0102_0304);
        m.set_byte(200, 1);
        m.go_back(first);
        assert_eq!(m.bytes, was);
        m.set_half(127, 5);
        m.put(10, &[1; 100]);
        m.go_back(first);
        assert_eq!(m.bytes, was);
        // A moment within another one.
        m.set_byte(0, 9);
        m.set_byte(100, 3);
        let second = m.keep();
        let then = m.bytes.clone();
        m.set_byte(0, 8);
        m.set_byte(201, 8);
        m.go_back(second);
        assert_eq!(m.bytes, then);
        m.set_byte(0, 7);
        m.go_back(first);
        assert_eq!(m.bytes, was);
        // Nobody needs the first one any more.
        m.set_byte(0, 6);
        let third = m.keep();
        m.forget(third);
        m.set_byte(0, 5);
        m.go_back(third);
        assert_eq!(m.byte(0), 6);
    }
}
