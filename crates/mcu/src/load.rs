//! Reads a program as the usual tools write it: Intel HEX, ELF, or plain bytes.

use std::fmt;

/// A program, with where each piece of it goes.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Firmware {
    pub pieces: Vec<(u32, Vec<u8>)>,
    /// The processor that an ELF file names: 83 is an AVR, 40 an ARM.
    pub machine: Option<u16>,
    /// Only bytes, so nothing tells whether it is a program at all.
    pub is_plain: bool,
}

/// Why a file can't be read, in words for a person.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Trouble(pub String);

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Trouble {}

fn trouble<T>(text: impl Into<String>) -> Result<T, Trouble> {
    Err(Trouble(text.into()))
}

impl Firmware {
    fn put(&mut self, at: u32, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Some((from, last)) = self.pieces.last_mut()
            && u64::from(*from) + last.len() as u64 == u64::from(at)
        {
            last.extend(bytes);
            return;
        }
        self.pieces.push((at, bytes.to_vec()));
    }

    /// What lies in a range, with 0xFF where nothing is, up to the last byte of the program.
    pub fn image(&self, from: u32, size: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for (at, bytes) in &self.pieces {
            for (k, byte) in bytes.iter().enumerate() {
                let place = u64::from(*at) + k as u64;
                let Some(place) = place.checked_sub(from.into()) else { continue };
                let place = place as usize;
                if place < size {
                    if out.len() <= place {
                        out.resize(place + 1, 0xFF);
                    }
                    out[place] = *byte;
                }
            }
        }
        out
    }

    /// Bytes that lie outside of a range.
    pub fn outside(&self, from: u32, size: usize) -> usize {
        let end = u64::from(from) + size as u64;
        let is_out = |at: u64| at < from.into() || at >= end;
        let count = |(at, bytes): &(u32, Vec<u8>)| {
            (0..bytes.len() as u64).filter(|k| is_out(u64::from(*at) + k)).count()
        };
        self.pieces.iter().map(count).sum()
    }
}

/// Reads a program. What kind of file it is shows in its first bytes.
pub fn read(bytes: &[u8]) -> Result<Firmware, Trouble> {
    if bytes.starts_with(b"\x7FELF") {
        return elf(bytes);
    }
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace());
    match start.map(|k| bytes[k]) {
        None => trouble("The file is empty."),
        Some(b':') => hex(bytes),
        Some(_) => {
            Ok(Firmware { pieces: vec![(0, bytes.to_vec())], machine: None, is_plain: true })
        }
    }
}

fn hex(bytes: &[u8]) -> Result<Firmware, Trouble> {
    let mut out = Firmware::default();
    let mut base = 0u32;
    for (k, line) in bytes.split(|b| *b == b'\n').enumerate() {
        let line = line.trim_ascii();
        if line.is_empty() {
            continue;
        }
        let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
        let row: Option<Vec<u8>> =
            line[1..].chunks(2).map(|c| Some(digit(c[0])? << 4 | digit(*c.get(1)?)?)).collect();
        let Some(row) = row.filter(|r| line[0] == b':' && r.len() >= 5) else {
            return trouble(format!("Line {} is not Intel HEX.", k + 1));
        };
        if row.len() != usize::from(row[0]) + 5 {
            return trouble(format!("Line {} is cut off.", k + 1));
        }
        if row.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != 0 {
            return trouble(format!("Line {} has a wrong sum, so the file is damaged.", k + 1));
        }
        let at = u32::from(row[1]) << 8 | u32::from(row[2]);
        let data = &row[4..row.len() - 1];
        let word = || data.iter().fold(0u32, |sum, b| sum << 8 | u32::from(*b));
        match row[3] {
            0 => out.put(base.wrapping_add(at), data),
            1 => return Ok(out),
            2 => base = word() << 4,
            4 => base = word() << 16,
            _ => {}
        }
    }
    trouble("The file has no end, so a part of it is missing.")
}

fn elf(bytes: &[u8]) -> Result<Firmware, Trouble> {
    let short = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let long = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    if bytes.get(4..6) != Some(&[1, 1]) {
        return trouble("This program is for a computer, not for a processor on a board.");
    }
    let parts = || -> Option<Firmware> {
        let mut out = Firmware { machine: short(18), ..Firmware::default() };
        let (table, size, count) = (long(28)? as usize, short(42)? as usize, short(44)? as usize);
        for k in 0..count {
            let at = table.checked_add(size * k)?;
            // Only what is loaded, at the place where it is stored.
            let (from, place, length) = (long(at + 4)? as usize, long(at + 12)?, long(at + 16)?);
            if long(at)? == 1 && length > 0 {
                out.put(place, bytes.get(from..from.checked_add(length as usize)?)?);
            }
        }
        Some(out)
    };
    match parts() {
        None => trouble("The file is cut off."),
        Some(out) if out.pieces.is_empty() => trouble("There is no program in the file."),
        Some(out) => Ok(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hex_file_gives_its_bytes() {
        let text = b":100000000C945C000C946E000C946E000C946E00CA\r\n:020000040001F9\n\
            :0200020012 34B6\n";
        assert!(read(text).is_err());
        let text = b":0400000001020304F2\n:020000040001F9\n:020002001234B6\n:00000001FF\n";
        let f = read(text).unwrap();
        assert_eq!(f.pieces, vec![(0, vec![1, 2, 3, 4]), (0x1_0002, vec![0x12, 0x34])]);
        assert_eq!(f.image(0, 0x8000), vec![1, 2, 3, 4]);
        assert_eq!(f.outside(0, 0x8000), 2);
    }

    #[test]
    fn a_damaged_file_says_where() {
        let said = |text: &[u8]| read(text).unwrap_err().0;
        assert_eq!(
            said(b":0400000001020305F2\n"),
            "Line 1 has a wrong sum, so the file is damaged."
        );
        assert_eq!(said(b":04000000010203F3\n"), "Line 1 is cut off.");
        assert!(said(b":0400000001020304F2\n").contains("no end"));
        assert_eq!(said(b" \n"), "The file is empty.");
    }
}
