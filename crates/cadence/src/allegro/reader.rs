//! Bytes of a file, whose layout depends on the version that wrote it.

use ecad_import::letters::decoded;

/// The layouts we know. Files only say a number, whose lowest byte does not matter.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Version {
    V160,
    V161,
    V162,
    V164,
    V165,
    V166,
    V172,
    V174,
    V175,
    V180,
    V181,
    V190,
}

use Version::*;

impl Version {
    /// The version of a file by its first word. The second value is false for a number that is
    /// newer than what we know.
    pub fn of(magic: u32) -> Option<(Version, bool)> {
        const KNOWN: [(u32, Version); 18] = [
            (0x0013_00, V160),
            (0x0013_02, V161),
            (0x0013_04, V162),
            (0x0013_05, V162),
            (0x0013_0c, V164),
            (0x0013_10, V165),
            (0x0013_15, V166),
            (0x0014_04, V172),
            (0x0014_05, V172),
            (0x0014_06, V172),
            (0x0014_07, V172),
            (0x0014_09, V174),
            (0x0014_0e, V174),
            (0x0014_15, V175),
            (0x0015_00, V180),
            (0x0015_02, V181),
            (0x0016_01, V190),
            (u32::MAX, V190),
        ];
        let own = magic >> 8;
        // Two kinds of numbers were in use before 16.0, all of them for another kind of file.
        if own < KNOWN[0].0 || own > 0xff_ff {
            return None;
        }
        let at = KNOWN.partition_point(|k| k.0 <= own) - 1;
        Some((KNOWN[at].1, KNOWN[at].0 == own))
    }
}

/// Where reading had to end.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Broken;

pub type Read<T> = Result<T, Broken>;

#[derive(Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
    pub at: usize,
    pub version: Version,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8], version: Version) -> Reader<'a> {
        Reader { data, at: 0, version }
    }

    pub fn left(&self) -> usize {
        self.data.len().saturating_sub(self.at)
    }

    pub fn bytes(&mut self, count: usize) -> Read<&'a [u8]> {
        let end = self.at.checked_add(count).ok_or(Broken)?;
        let all = self.data.get(self.at..end).ok_or(Broken)?;
        self.at = end;
        Ok(all)
    }

    pub fn byte(&mut self) -> Read<u8> {
        Ok(self.bytes(1)?[0])
    }

    pub fn short(&mut self) -> Read<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn word(&mut self) -> Read<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn int(&mut self) -> Read<i32> {
        Ok(self.word()? as i32)
    }

    pub fn ints<const N: usize>(&mut self) -> Read<[i32; N]> {
        let mut all = [0; N];
        for v in &mut all {
            *v = self.int()?;
        }
        Ok(all)
    }

    /// A number with its two halves the wrong way round.
    pub fn float(&mut self) -> Read<f64> {
        let (high, low) = (self.word()?, self.word()?);
        Ok(f64::from_bits(u64::from(high) << 32 | u64::from(low)))
    }

    /// Goes past some words that say nothing to us.
    pub fn skip(&mut self, words: usize) -> Read<()> {
        self.bytes(words.checked_mul(4).ok_or(Broken)?).map(|_| ())
    }

    pub fn has(&self, since: Version) -> bool {
        self.version >= since
    }

    /// The same for words that only files from some version on have.
    pub fn skip_since(&mut self, since: Version, words: usize) -> Read<()> {
        if self.has(since) { self.skip(words) } else { Ok(()) }
    }

    /// A text with room for so many bytes.
    pub fn text(&mut self, room: usize) -> Read<String> {
        let b = self.bytes(room)?;
        self.align()?;
        Ok(decoded(b.split(|c| *c == 0).next().unwrap_or(b)))
    }

    /// A text that ends with a zero.
    pub fn open_text(&mut self) -> Read<String> {
        let rest = self.data.get(self.at..).ok_or(Broken)?;
        let end = rest.iter().position(|c| *c == 0).ok_or(Broken)?;
        self.at += end + 1;
        self.align()?;
        Ok(decoded(&rest[..end]))
    }

    /// Where the next byte is that is not zero, on a word's border.
    pub fn next_filled(&self) -> Option<usize> {
        let off = self.data.get(self.at..)?.iter().position(|b| *b != 0)?;
        Some((self.at + off) / 4 * 4)
    }

    /// Goes to the next border of a word.
    pub fn align(&mut self) -> Read<()> {
        let off = self.at.next_multiple_of(4) - self.at;
        self.bytes(off.min(self.left())).map(|_| ())
    }
}
