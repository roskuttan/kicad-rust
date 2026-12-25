//! Puts files into one archive, as board houses want to get them.

use crate::{File, Stamp};
use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use std::io::Write;

/// The version of the format that is needed to unpack, 2.0.
const VERSION: u16 = 20;
/// Names are in UTF-8.
const UTF8: u16 = 1 << 11;
const DEFLATE: u16 = 8;

/// A date and time as DOS had them, which archives still use.
fn dos_time(stamp: &Stamp) -> (u16, u16) {
    let mut numbers = stamp.time.split(['-', 'T', ':']).map(|n| n.parse::<u16>().unwrap_or(0));
    let mut next = || numbers.next().unwrap_or(0);
    let (year, month, day, hour, minute, second) = (next(), next(), next(), next(), next(), next());
    let date = (year.saturating_sub(1980).min(127) << 9) | (month.max(1) << 5) | day.max(1);
    ((hour << 11) | (minute << 5) | (second / 2), date)
}

/// An archive of the files, in their order.
pub fn zip(files: &[File], stamp: &Stamp) -> Vec<u8> {
    let (time, date) = dos_time(stamp);
    let mut out = Vec::new();
    let mut list = Vec::new();
    for f in files {
        let mut sum = Crc::new();
        sum.update(f.text.as_bytes());
        let mut packed = DeflateEncoder::new(Vec::new(), Compression::default());
        packed.write_all(f.text.as_bytes()).expect("memory can be written to");
        let packed = packed.finish().expect("memory can be written to");

        // The same for the file itself and for the list at the end.
        let mut about = Vec::new();
        for n in [VERSION, UTF8, DEFLATE, time, date] {
            about.extend(n.to_le_bytes());
        }
        for n in [sum.sum(), packed.len() as u32, f.text.len() as u32] {
            about.extend(n.to_le_bytes());
        }
        about.extend((f.name.len() as u16).to_le_bytes());
        about.extend(0u16.to_le_bytes());

        let start = out.len() as u32;
        out.extend(b"PK\x03\x04");
        out.extend(&about);
        out.extend(f.name.as_bytes());
        out.extend(packed);

        list.extend(b"PK\x01\x02");
        list.extend(VERSION.to_le_bytes());
        list.extend(&about);
        // No comment, first disk, and nothing special about the file.
        list.extend([0; 10]);
        list.extend(start.to_le_bytes());
        list.extend(f.name.as_bytes());
    }
    let (start, count) = (out.len() as u32, files.len() as u16);
    out.extend(&list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0; 2]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::DeflateDecoder;
    use std::io::Read;

    #[test]
    fn what_is_packed_can_be_unpacked() {
        let file = |name: &str, text: &str| File { name: name.to_owned(), text: text.to_owned() };
        let files = [file("a.gbr", &"G04 a*\n".repeat(500)), file("ü.drl", "")];
        let all = zip(&files, &Stamp::at(1_766_656_800));
        let number = |at: usize| u32::from_le_bytes(all[at..at + 4].try_into().unwrap()) as usize;
        let end = all.len() - 22;
        assert_eq!((&all[end..end + 4], all[end + 10]), (&b"PK\x05\x06"[..], 2));
        let mut entry = number(end + 16);
        for f in &files {
            assert_eq!(&all[entry..entry + 4], b"PK\x01\x02");
            let (packed, name, start) = (number(entry + 20), f.name.len(), number(entry + 42));
            assert_eq!(&all[entry + 46..entry + 46 + name], f.name.as_bytes());
            let from = start + 30 + name;
            let mut text = String::new();
            DeflateDecoder::new(&all[from..from + packed]).read_to_string(&mut text).unwrap();
            assert_eq!(text, f.text);
            entry += 46 + name;
        }
        assert_eq!(entry, end);
    }

    #[test]
    fn time_of_an_archive() {
        // 2025-12-25T10:00:00
        let (time, date) = dos_time(&Stamp::at(1_766_656_800));
        assert_eq!((time >> 11, date >> 9, (date >> 5) & 15, date & 31), (10, 45, 12, 25));
    }
}
