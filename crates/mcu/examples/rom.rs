//! Takes what Espressif has burnt into a chip out of its ELF file, as the program needs it:
//! `rom esp32c6_rev0_rom.elf 0x40000000 0x50000 esp32c6.rom.gz`.
//!
//! The files are at <https://github.com/espressif/esp-rom-elfs>, under the license Apache-2.0.

use flate2::{Compression, write::GzEncoder};
use std::io::Write;

fn number(text: &str) -> Result<u32, std::num::ParseIntError> {
    u32::from_str_radix(text.trim_start_matches("0x"), 16)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, from, size, out] = args.as_slice() else {
        return Err("Name the ELF file, the address, the size and the file to write.".into());
    };
    let (from, size) = (number(from)?, number(size)? as usize);
    let file = std::fs::read(path)?;
    let short = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]) as usize;
    let long =
        |at: usize| u32::from_le_bytes([file[at], file[at + 1], file[at + 2], file[at + 3]]) as usize;
    let (table, each, count, names) = (long(32), short(46), short(48), short(50));
    // Name, kind, address, place in the file, size.
    let part = |k: usize| {
        let at = table + k * each;
        let name = &file[long(table + names * each + 16) + long(at)..];
        let end = name.iter().position(|b| *b == 0).unwrap_or(0);
        let name = String::from_utf8_lossy(&name[..end]).into_owned();
        (name, long(at + 4), long(at + 12) as u32, long(at + 16), long(at + 20))
    };
    let mut rom = vec![0u8; size];
    let parts: Vec<_> = (0..count).map(part).filter(|p| p.1 == 1 && p.4 > 0).collect();
    let put = |rom: &mut Vec<u8>, at: u32, bytes: &[u8]| {
        if let Some(at) = at.checked_sub(from).map(|a| a as usize).filter(|a| a + bytes.len() <= size)
        {
            rom[at..at + bytes.len()].copy_from_slice(bytes);
        }
    };
    for (name, _, at, place, length) in &parts {
        if !name.starts_with(".debug") && !name.starts_with(".comment") {
            put(&mut rom, *at, &file[*place..place + length]);
        }
    }
    // What variables begin with is copied by the start, from places that a table names.
    let symbol = |wanted: &str| {
        let k = (0..count).find(|k| long(table + k * each + 4) == 2)?;
        let (at, length) = (long(table + k * each + 16), long(table + k * each + 20));
        let names = long(table + long(table + k * each + 24) * each + 16);
        (0..length / 16).map(|s| at + s * 16).find_map(|s| {
            let name = &file[names + long(s)..];
            let is_it = name.starts_with(wanted.as_bytes()) && name[wanted.len()] == 0;
            is_it.then(|| long(s + 4) as u32)
        })
    };
    let begins = symbol("_data_table_start").or_else(|| symbol("_data_seg_org"));
    let ends = symbol("_bss_start").or_else(|| symbol("_bss_table_start"));
    if let (Some(begins), Some(ends)) = (begins, ends) {
        for row in (begins..ends).step_by(12) {
            let word = |k: u32| {
                let at = (row + k - from) as usize;
                u32::from_le_bytes([rom[at], rom[at + 1], rom[at + 2], rom[at + 3]])
            };
            let (start, end, image) = (word(0), word(4), word(8));
            for (name, _, at, place, length) in &parts {
                if *at >= start && *at < end && !name.starts_with(".bss") {
                    eprintln!("{name}: {length} bytes from {:#x}", image + (at - start));
                    put(&mut rom, image + (at - start), &file[*place..place + length]);
                }
            }
        }
    } else {
        eprintln!("No table of variables.");
    }
    let mut gz = GzEncoder::new(Vec::new(), Compression::best());
    gz.write_all(&rom)?;
    std::fs::write(out, gz.finish()?)?;
    Ok(())
}
