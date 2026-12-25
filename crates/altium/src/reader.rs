use crate::props::nm;
use ecad_geom::{Nm, Pt, pt};
use ecad_import::letters::windows_letter;

/// Reads numbers off a record. Past the end everything is 0 and [`Reader::failed`] says so.
#[derive(Clone, Debug)]
pub struct Reader<'a> {
    data: &'a [u8],
    pub failed: bool,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, failed: false }
    }

    pub fn left(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn bytes(&mut self, n: usize) -> &'a [u8] {
        let Some((head, rest)) = self.data.split_at_checked(n) else {
            self.failed = true;
            return std::mem::take(&mut self.data);
        };
        self.data = rest;
        head
    }

    /// All that is left.
    pub fn bytes_left(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.data)
    }

    pub fn skip(&mut self, n: usize) {
        self.bytes(n);
    }

    fn array<const N: usize>(&mut self) -> [u8; N] {
        self.bytes(N).try_into().unwrap_or([0; N])
    }

    pub fn u8(&mut self) -> u8 {
        self.array::<1>()[0]
    }

    pub fn yes(&mut self) -> bool {
        self.u8() != 0
    }

    pub fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.array())
    }

    pub fn i16(&mut self) -> i16 {
        i16::from_le_bytes(self.array())
    }

    pub fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.array())
    }

    pub fn i32(&mut self) -> i32 {
        i32::from_le_bytes(self.array())
    }

    pub fn f64(&mut self) -> f64 {
        let v = f64::from_le_bytes(self.array());
        if v.is_finite() { v } else { 0.0 }
    }

    pub fn length(&mut self) -> Nm {
        nm(self.i32() as f64)
    }

    /// Altium's y axis points up.
    pub fn position(&mut self) -> Pt {
        let (x, y) = (self.length(), self.length());
        pt(x, -y)
    }

    pub fn exact_position(&mut self) -> Pt {
        let (x, y) = (nm(self.f64()), nm(self.f64()));
        pt(x, -y)
    }

    pub fn size(&mut self) -> Pt {
        let (x, y) = (self.length(), self.length());
        pt(x, y)
    }

    /// A part with its length in front. The highest byte of the length marks binary records.
    pub fn part(&mut self) -> Reader<'a> {
        let n = self.u32() & 0x00ff_ffff;
        let part = self.bytes(n as usize);
        Reader { data: part, failed: self.failed }
    }

    /// Like [`Reader::part`], with that mark.
    pub fn marked_part(&mut self) -> (u8, Reader<'a>) {
        let n = self.u32();
        let part = self.bytes((n & 0x00ff_ffff) as usize);
        ((n >> 24) as u8, Reader { data: part, failed: self.failed })
    }

    /// Text with its length in one byte before it.
    pub fn short_text(&mut self) -> String {
        let n = self.u8() as usize;
        self.bytes(n).iter().map(|b| windows_letter(*b)).collect()
    }

    /// Text in a field of fixed size, two bytes per letter.
    pub fn wide_text(&mut self, bytes: usize) -> String {
        wide(self.bytes(bytes))
    }
}

/// Up to the first zero.
pub fn wide(bytes: &[u8]) -> String {
    let units = bytes.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c));
    let units: Vec<u16> = units.take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn past_the_end_is_zero() {
        let mut r = Reader::new(&[1, 2, 3]);
        assert_eq!(r.u16(), 0x201);
        assert_eq!(r.u32(), 0);
        assert!(r.failed && r.is_empty());
    }

    #[test]
    fn y_points_down_here() {
        let mut r = Reader::new(&[0x10, 0x27, 0, 0, 0x10, 0x27, 0, 0]);
        assert_eq!(r.position(), pt(25_400, -25_400));
    }
}
