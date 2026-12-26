//! The bytes of a stream and the frames around its records.

use ecad_geom::{Pt, pt};
use ecad_import::letters::latin;

pub type Props = Vec<(String, String)>;

/// Records can hold others. Files that go deeper than this are damaged.
const DEEPEST: usize = 48;
const MARK: [u8; 4] = [0xff, 0xe4, 0x5c, 0x39];
/// The unit is 10 mil. Nothing in a file is farther out than what fits our own coordinates.
const FARTHEST: i32 = 8000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Age {
    /// Version 1: no display mode of values and no boxes of symbols on a page.
    First,
    /// Before version 3: records have no lengths.
    Old,
    New,
}

/// What stands before a record.
pub struct Frame {
    pub kind: u8,
    pub props: Props,
    /// Ends of the parts of the record, that of the whole one first. None in old files.
    pub stops: Vec<usize>,
}

impl Frame {
    pub fn end(&self) -> Option<usize> {
        self.stops.first().copied()
    }
}

pub struct Bytes<'a> {
    data: &'a [u8],
    pub at: usize,
    depth: usize,
    strings: &'a [String],
    pub age: Age,
    /// Records that could not be read: how many, and their bytes.
    pub gaps: (usize, usize),
}

/// How many lengths a record of this kind begins with.
fn lengths(kind: u8) -> Option<usize> {
    Some(match kind {
        9 | 66..=69 | 82 | 91 => 1,
        10 | 16 | 17 | 20 | 21 | 26 | 27 | 29 | 32 | 37..=39 | 48 | 49 | 55..=62 | 88 | 89 => 2,
        2 | 6 | 12 | 23 | 31 | 65 | 77 => 3,
        13 | 33..=35 | 64 | 75 | 76 => 4,
        24 => 5,
        _ => return None,
    })
}

impl<'a> Bytes<'a> {
    pub fn new(data: &'a [u8], strings: &'a [String], age: Age) -> Bytes<'a> {
        Bytes { data, at: 0, depth: 0, strings, age, gaps: (0, 0) }
    }

    pub fn old(&self) -> bool {
        self.age != Age::New
    }

    pub fn left(&self) -> usize {
        self.data.len().saturating_sub(self.at)
    }

    pub fn bytes(&mut self, count: usize) -> Option<&'a [u8]> {
        let out = self.data.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(out)
    }

    pub fn skip(&mut self, count: usize) -> Option<()> {
        self.bytes(count).map(|_| ())
    }

    pub fn seek(&mut self, to: usize) -> Option<()> {
        self.at = Some(to).filter(|to| *to <= self.data.len())?;
        Some(())
    }

    pub fn starts_with(&self, what: &[u8]) -> bool {
        self.data.get(self.at..).is_some_and(|d| d.starts_with(what))
    }

    pub fn peek(&self, ahead: usize) -> Option<u8> {
        self.data.get(self.at + ahead).copied()
    }

    pub fn u8(&mut self) -> Option<u8> {
        Some(self.bytes(1)?[0])
    }

    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.bytes(2)?.try_into().ok()?))
    }

    pub fn i16(&mut self) -> Option<i16> {
        self.u16().map(|v| v as i16)
    }

    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }

    pub fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }

    /// A flag or a choice, for which 4 bytes are spent.
    pub fn choice(&mut self) -> Option<u8> {
        self.u32().map(|v| v.min(255) as u8)
    }

    pub fn byte_is(&mut self, wanted: u8) -> Option<()> {
        (self.u8()? == wanted).then_some(())
    }

    fn far(v: i32) -> i32 {
        v.clamp(-FARTHEST, FARTHEST)
    }

    /// A place in 4 bytes each.
    pub fn wide(&mut self) -> Option<Pt> {
        Some(pt(Bytes::far(self.i32()?), Bytes::far(self.i32()?)))
    }

    /// A place in 2 bytes each.
    pub fn place(&mut self) -> Option<Pt> {
        Some(pt(Bytes::far(self.i16()?.into()), Bytes::far(self.i16()?.into())))
    }

    /// The same with the height first.
    pub fn swapped(&mut self) -> Option<Pt> {
        self.place().map(|p| pt(p.y, p.x))
    }

    /// How many records follow. No record is empty.
    pub fn count(&mut self) -> Option<usize> {
        let count = self.u16()? as usize;
        (count <= self.left()).then_some(count)
    }

    pub fn text(&mut self) -> Option<String> {
        let len = self.u16()? as usize;
        let text = self.bytes(len)?;
        self.byte_is(0)?;
        Some(latin(text).replace("\r\n", "\n").replace('\r', "\n"))
    }

    /// A text of the table that the whole file shares. Empty where there is none.
    pub fn shared(&mut self) -> Option<String> {
        let at = if self.old() { self.u16()? as usize } else { self.u32()? as usize };
        Some(self.strings.get(at).cloned().unwrap_or_default())
    }

    /// The mark that ends a frame, and what later versions added after it.
    pub fn mark(&mut self) -> Option<()> {
        if self.bytes(4)? != MARK {
            return None;
        }
        let more = self.u32()? as usize;
        self.skip(more)
    }

    pub fn mark_if_there(&mut self) -> Option<()> {
        if self.starts_with(&MARK) { self.mark() } else { Some(()) }
    }

    pub fn frame(&mut self) -> Option<Frame> {
        let kind = self.peek(0)?;
        // In old files every kind has the same frame.
        let lengths = if self.old() { 0 } else { lengths(kind)? };
        self.frame_of(lengths)
    }

    pub fn frame_of(&mut self, lengths: usize) -> Option<Frame> {
        let kind = self.peek(0)?;
        let mut stops = Vec::new();
        if !self.old() {
            for _ in 0..lengths {
                self.byte_is(kind)?;
                let len = self.u32()? as usize;
                if self.u32()? != 0 {
                    return None;
                }
                stops.push(self.at.checked_add(len).filter(|s| *s <= self.data.len())?);
            }
        }
        self.byte_is(kind)?;
        let count = self.i16()?.max(0) as usize;
        let mut props = Props::new();
        for _ in 0..count {
            let (name, value) = (self.shared()?, self.shared()?);
            if !name.is_empty() {
                props.push((name, value));
            }
        }
        if !self.old() {
            self.mark()?;
        }
        stops.iter().all(|s| *s >= self.at).then_some(Frame { kind, props, stops })
    }

    /// Reads one record. One that does not make sense counts as a gap, and what comes after it is
    /// still read, if the file says where that is.
    pub fn record<T>(
        &mut self,
        read: impl FnOnce(&mut Bytes<'a>, &Frame) -> Option<T>,
    ) -> Option<Option<T>> {
        let frame = self.frame()?;
        self.framed(&frame, read)
    }

    pub fn framed<T>(
        &mut self,
        frame: &Frame,
        read: impl FnOnce(&mut Bytes<'a>, &Frame) -> Option<T>,
    ) -> Option<Option<T>> {
        if self.depth >= DEEPEST {
            return None;
        }
        let from = self.at;
        let whole = self.data;
        if let Some(end) = frame.end() {
            self.data = whole.get(..end)?;
        }
        self.depth += 1;
        let gaps = self.gaps;
        let out = read(self, frame);
        self.depth -= 1;
        self.data = whole;
        match frame.end() {
            Some(end) => {
                self.at = end;
                if out.is_none() {
                    self.gaps = (gaps.0 + 1, gaps.1 + end - from);
                }
                Some(out)
            }
            None => Some(Some(out?)),
        }
    }

    /// A list of records of the same kind.
    pub fn list<T>(
        &mut self,
        mut read: impl FnMut(&mut Bytes<'a>, &Frame) -> Option<T>,
    ) -> Option<Vec<T>> {
        let count = self.count()?;
        let mut out = Vec::with_capacity(count.min(1000));
        for _ in 0..count {
            out.extend(self.record(&mut read)?);
        }
        Some(out)
    }
}
