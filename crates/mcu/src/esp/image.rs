//! Puts together what is in the flash of an ESP32, as the tools of Espressif do: the bootloader, the
//! table of what is where, and the program.
//!
//! The bootloader is that of ESP-IDF 5.4.1 with its usual settings (Apache-2.0, by Espressif). It is only
//! taken where the program comes without its own.

use crate::Firmware;
use md5::Md5;
use sha2::{Digest, Sha256};
use std::io::Read;

/// What a file for a chip of Espressif begins with.
const MAGIC: u8 = 0xE9;
/// Where the table is, unless a program says otherwise, and what each of its rows begins with.
const TABLE: usize = 0x8000;
const ROW: [u8; 2] = [0xAA, 0x50];
const ROWS: usize = 0xC00;
/// What the description of a program begins with.
const TOLD: u32 = 0xABCD_5432;
/// How an ELF file calls the processor, and the older kind that Espressif used.
pub const RISC: u16 = 243;
const XTENSA: u16 = 94;
/// Where the program begins in the flash, and the bytes of a page of it unless the program says otherwise.
const PAGE: usize = 0x1_0000;

/// The rows of a table, as Arduino has it: name, kind, kind within, where and how large.
const USUAL: [(&str, u8, u8, u32, u32); 6] = [
    ("nvs", 1, 0x02, 0x9000, 0x5000),
    ("otadata", 1, 0x00, 0xE000, 0x2000),
    ("app0", 0, 0x10, 0x1_0000, 0x14_0000),
    ("app1", 0, 0x11, 0x15_0000, 0x14_0000),
    ("spiffs", 1, 0x82, 0x29_0000, 0x16_0000),
    ("coredump", 1, 0x03, 0x3F_0000, 0x1_0000),
];

/// The chips of Espressif by their numbers in a file.
fn chip_name(number: u16) -> &'static str {
    match number {
        0 => "an ESP32",
        2 => "an ESP32-S2",
        5 => "an ESP32-C3",
        9 => "an ESP32-S3",
        12 => "an ESP32-C2",
        13 => "an ESP32-C6",
        16 => "an ESP32-H2",
        18 => "an ESP32-P4",
        20 => "an ESP32-C61",
        23 => "an ESP32-C5",
        _ => "another chip",
    }
}

/// Its number in a file, and where its memory and its flash are.
#[derive(Clone, Copy, Debug)]
pub struct Kind {
    pub number: u16,
    pub ram: (u32, u32),
    pub low: (u32, u32),
    pub flash: (u32, u32),
    pub bootloader: &'static [u8],
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn has_table(flash: &[u8]) -> bool {
    flash.get(TABLE..TABLE + 2) == Some(&ROW)
}

/// All that is in the flash, for a program in any form.
pub fn image(firmware: &Firmware, kind: &Kind, size: usize) -> Result<Vec<u8>, String> {
    let beside = Firmware { pieces: firmware.beside.clone(), ..Firmware::default() };
    let mut flash = beside.image(0, usize::MAX);
    let app = match firmware.machine {
        Some(RISC) => app_of(firmware, kind)?,
        Some(XTENSA) => return Err("This program is for an ESP32 of the older kind.".to_owned()),
        Some(_) => return Err("This program is for another kind of processor.".to_owned()),
        None => firmware.image(0, usize::MAX),
    };
    let begins = app.first() == Some(&MAGIC);
    if !begins && !(app.is_empty() && flash.first() == Some(&MAGIC)) {
        return Err(if firmware.is_plain {
            "This file is no program for a chip of Espressif.".to_owned()
        } else {
            "This program is for another kind of processor.".to_owned()
        });
    }
    let number = app.get(12..14).map_or(kind.number, |b| u16::from_le_bytes([b[0], b[1]]));
    if number != kind.number {
        return Err(format!(
            "This program is for {}, and here is {}.",
            chip_name(number),
            chip_name(kind.number)
        ));
    }
    if has_table(&app) {
        flash = app;
    } else if !app.is_empty() {
        if flash.first() != Some(&MAGIC) {
            let mut own = unpack(kind.bootloader);
            set_size(&mut own, size);
            put(&mut flash, 0, &own);
        }
        if !has_table(&flash) {
            put(&mut flash, TABLE, &table(size, app.len()));
        }
        let at = first_app(&flash).unwrap_or(PAGE);
        put(&mut flash, at, &app);
    }
    if flash.len() > size {
        return Err(format!(
            "The program needs {} bytes of flash, and there are {size}.",
            flash.len()
        ));
    }
    Ok(flash)
}

pub fn unpack(packed: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    // It is part of this program, so it can't be damaged.
    let _ = flate2::read::GzDecoder::new(packed).read_to_end(&mut out);
    out
}

fn put(flash: &mut Vec<u8>, at: usize, bytes: &[u8]) {
    if flash.len() < at + bytes.len() {
        flash.resize(at + bytes.len(), 0xFF);
    }
    flash[at..at + bytes.len()].copy_from_slice(bytes);
}

/// The size of the flash, in megabytes, as the head of a file says it.
fn set_size(file: &mut [u8], size: usize) {
    let power = (size >> 20).max(1).ilog2() as u8;
    if let Some(byte) = file.get_mut(3) {
        *byte = *byte & 0x0F | power << 4;
    }
    // Its last bytes are the sum over all others.
    if file.get(23) == Some(&1)
        && let Some(end) = file.len().checked_sub(32)
    {
        let sum = Sha256::digest(&file[..end]);
        file[end..].copy_from_slice(&sum);
    }
}

/// A row of the table: where it begins, how large it is, its kind, and its kind within.
fn rows(flash: &[u8]) -> impl Iterator<Item = (usize, usize, u8, u8)> {
    let table = flash.get(TABLE..).unwrap_or_default();
    table.chunks_exact(32).take_while(|r| r[..2] == ROW).map(|r| {
        let at = |k| word(r, k).unwrap_or(0) as usize;
        (at(4), at(8), r[2], r[3])
    })
}

fn first_app(flash: &[u8]) -> Option<usize> {
    rows(flash).find(|r| r.2 == 0).map(|r| r.0)
}

/// Where the files of a program are kept, for a file with them that lies beside it.
pub fn place_of_files(table: &[u8]) -> Option<u32> {
    let mut flash = vec![0xFF; TABLE];
    flash.extend(table);
    rows(&flash).find(|r| r.2 == 1 && matches!(r.3, 0x81..=0x83)).map(|r| r.0 as u32)
}

/// The usual table, or one with a single large place if the program doesn't fit in it.
fn table(size: usize, app: usize) -> Vec<u8> {
    let mut rows = USUAL.to_vec();
    if app > USUAL[2].4 as usize || size < 4 << 20 {
        rows.truncate(2);
        rows.push(("factory", 0, 0, PAGE as u32, size.saturating_sub(PAGE) as u32));
    }
    let mut out = Vec::new();
    for (name, kind, within, at, long) in rows {
        out.extend(ROW);
        out.extend([kind, within]);
        out.extend(at.to_le_bytes());
        out.extend(long.to_le_bytes());
        let mut text = [0; 20];
        text[..name.len()].copy_from_slice(name.as_bytes());
        out.extend(text);
    }
    let sum = Md5::digest(&out);
    out.extend([0xEB, 0xEB]);
    out.extend([0xFF; 14]);
    out.extend(sum);
    out.resize(ROWS, 0xFF);
    out
}

/// Makes the file that goes into the flash from an ELF file. Each piece of it that is read from the flash
/// itself has to lie as far into a page there as in the memory of the chip.
fn app_of(firmware: &Firmware, kind: &Kind) -> Result<Vec<u8>, String> {
    let within = |r: (u32, u32), at: u32| (r.0..r.1).contains(&at);
    let mut pieces: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut sorted: Vec<_> = firmware.pieces.iter().collect();
    sorted.sort_by_key(|p| p.0);
    for (at, bytes) in sorted {
        let is_flash = within(kind.flash, *at);
        if !is_flash && !within(kind.ram, *at) && !within(kind.low, *at) {
            return Err(format!(
                "This program is for another chip than {}: it has something at {at:#x}.",
                chip_name(kind.number)
            ));
        }
        if let Some((from, last)) = pieces.last_mut() {
            let gap = (at - *from) as usize - last.len().min((at - *from) as usize);
            if within(kind.flash, *from) == is_flash && gap < 64 && word(bytes, 0) != Some(TOLD) {
                let end = (at - *from) as usize;
                last.resize(end, 0);
                last.extend(bytes);
                continue;
            }
        }
        pieces.push((*at, bytes.clone()));
    }
    let mut entry = firmware.entry;
    let (mut mapped, mut loaded): (Vec<_>, Vec<_>) =
        pieces.into_iter().partition(|p| within(kind.flash, p.0));
    // The one with the description of the program comes first.
    mapped.sort_by_key(|p| word(&p.1, 0) != Some(TOLD));
    if entry == 0 {
        entry = loaded.first().map_or(0, |p| p.0);
    }
    // Programs for a small flash have smaller pages.
    let page = mapped.first().and_then(|p| p.1.get(180)).filter(|k| (13..=16).contains(*k));
    let page = page.map_or(PAGE, |k| 1 << k);
    let mut out = vec![MAGIC, 0, 2, 0x20];
    out.extend(entry.to_le_bytes());
    out.extend([0xEE, 0, 0, 0]);
    out.extend(kind.number.to_le_bytes());
    out.extend([0; 10]);
    let (mut count, mut sum) = (0u8, 0xEFu8);
    let mut add = |out: &mut Vec<u8>, at: u32, bytes: &[u8]| {
        let mut bytes = bytes.to_vec();
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        out.extend(at.to_le_bytes());
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(&bytes);
        sum = bytes.iter().fold(sum, |s, b| s ^ b);
        count += 1;
    };
    for (at, bytes) in &mapped {
        // Between them goes what is loaded into memory, or nothing at all.
        loop {
            let left = (*at as usize).wrapping_sub(out.len() + 8) % page;
            if left == 0 {
                break;
            }
            if left < 8 {
                add(&mut out, 0, &vec![0; left + page - 8]);
                continue;
            }
            let room = left - 8;
            match loaded.first_mut() {
                Some((to, rest)) if room >= 4 => {
                    let part: Vec<u8> = rest.drain(..room.min(rest.len())).collect();
                    add(&mut out, *to, &part);
                    *to += part.len() as u32;
                    if rest.is_empty() {
                        loaded.remove(0);
                    }
                }
                _ => add(&mut out, 0, &vec![0; room]),
            }
        }
        add(&mut out, *at, bytes);
    }
    for (at, bytes) in &loaded {
        add(&mut out, *at, bytes);
    }
    out[1] = count;
    out.resize((out.len() + 1).next_multiple_of(16) - 1, 0);
    out.push(sum);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KIND: Kind = Kind {
        number: 13,
        ram: (0x4080_0000, 0x4088_0000),
        low: (0x5000_0000, 0x5000_4000),
        flash: (0x4200_0000, 0x4300_0000),
        bootloader: include_bytes!("../../data/esp32c6.bootloader.gz"),
    };

    #[test]
    fn an_elf_file_becomes_what_the_flash_holds() {
        let mut told = TOLD.to_le_bytes().to_vec();
        told.resize(300, 7);
        let pieces = vec![
            (0x4080_0000, vec![1; 70_000]),
            (0x4200_0020, vec![2; 101]),
            (0x4201_0020, told.clone()),
        ];
        let f = Firmware { pieces, machine: Some(RISC), entry: 0x4080_0010, ..Firmware::default() };
        let app = app_of(&f, &KIND).unwrap();
        // Walks over its pieces as the bootloader does.
        let (mut at, mut seen, mut memory) = (24, Vec::new(), Vec::<u8>::new());
        for _ in 0..app[1] {
            let (to, long) = (word(&app, at).unwrap(), word(&app, at + 4).unwrap() as usize);
            at += 8;
            if (KIND.flash.0..KIND.flash.1).contains(&to) {
                assert_eq!(at % PAGE, to as usize % PAGE);
                seen.push(to);
            } else if to != 0 {
                assert_eq!(to as usize, 0x4080_0000 + memory.len());
                memory.extend(&app[at..at + long]);
            }
            at += long;
        }
        assert_eq!(seen, [0x4201_0020, 0x4200_0020]);
        assert_eq!(app[32..332], told);
        assert_eq!(memory, vec![1; 70_000]);
        assert_eq!(app.len() % 16, 0);
        let flash = image(&f, &KIND, 4 << 20).unwrap();
        assert_eq!(flash[PAGE..], app);
        assert_eq!(flash[3] >> 4, 2);
        assert_eq!(first_app(&flash), Some(PAGE));
    }

    #[test]
    fn a_program_for_another_chip_says_so() {
        let mut bytes = vec![0; 64];
        (bytes[0], bytes[12]) = (MAGIC, 9);
        let f = Firmware { pieces: vec![(0, bytes)], is_plain: true, ..Firmware::default() };
        let said = image(&f, &KIND, 4 << 20).unwrap_err();
        assert_eq!(said, "This program is for an ESP32-S3, and here is an ESP32-C6.");
    }
}
