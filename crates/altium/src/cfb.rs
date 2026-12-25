//! Compound files, the small file system Altium keeps its documents in.

use std::collections::HashSet;

const FREE: u32 = 0xffff_fffa;
/// Streams below this size share sectors.
const DIRECTORY_ENTRY: usize = 128;

/// All streams of a file. Damaged ones are as long as what is left of them.
#[derive(Clone, Debug, Default)]
pub struct Compound {
    streams: Vec<Stream>,
}

#[derive(Clone, Debug)]
pub struct Stream {
    /// Folders and name, joined with `/`.
    pub path: String,
    pub data: Vec<u8>,
}

struct Entry {
    name: String,
    kind: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
}

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

fn words(d: &[u8]) -> impl Iterator<Item = u32> + '_ {
    d.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
}

/// The sectors of a stream in order. A loop in the table ends it.
fn chain(table: &[u32], start: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut at = start;
    while at < FREE && seen.insert(at) {
        out.push(at);
        match table.get(at as usize) {
            Some(next) => at = *next,
            None => break,
        }
    }
    out
}

impl Compound {
    pub fn is_one(data: &[u8]) -> bool {
        data.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1])
    }

    pub fn read(data: &[u8]) -> Option<Compound> {
        if !Compound::is_one(data) {
            return None;
        }
        let shift = u16_at(data, 30)?;
        let small_shift = u16_at(data, 32)?;
        if !(7..=16).contains(&shift) || !(4..=shift).contains(&small_shift) {
            return None;
        }
        let (size, small_size) = (1usize << shift, 1usize << small_shift);
        let sector = |n: u32| {
            let from = (n as usize + 1).saturating_mul(size).min(data.len());
            &data[from..(from + size).min(data.len())]
        };
        // Where the table of sectors is: first in the header, then in sectors of its own.
        let mut tables: Vec<u32> = words(&data[76..512.min(data.len())]).collect();
        let mut next = u32_at(data, 68)?;
        let mut seen = HashSet::new();
        while next < FREE && seen.insert(next) {
            let mut list: Vec<u32> = words(sector(next)).collect();
            next = if list.len() * 4 == size { list.pop()? } else { FREE };
            tables.extend(list);
        }
        let table: Vec<u32> =
            tables.iter().filter(|t| **t < FREE).flat_map(|t| words(sector(*t))).collect();
        let read = |start: u32| -> Vec<u8> {
            chain(&table, start).iter().flat_map(|s| sector(*s).iter().copied()).collect()
        };

        let directory = read(u32_at(data, 48)?);
        let entries: Vec<Entry> =
            directory.chunks_exact(DIRECTORY_ENTRY).filter_map(entry).collect();
        let root = entries.first()?;
        let smallest = u32_at(data, 56)? as u64;
        let small_table: Vec<u32> = words(&read(u32_at(data, 60)?)).collect();
        let small = read(root.start);

        let mut out = Compound::default();
        let mut todo = vec![(root.child, String::new())];
        let mut seen = HashSet::new();
        while let Some((at, folder)) = todo.pop() {
            let Some(e) = entries.get(at as usize) else { continue };
            if !seen.insert(at) {
                continue;
            }
            todo.extend([(e.left, folder.clone()), (e.right, folder.clone())]);
            let path =
                if folder.is_empty() { e.name.clone() } else { format!("{folder}/{}", e.name) };
            match e.kind {
                1 => todo.push((e.child, path)),
                2 => {
                    let mut data = if e.size < smallest {
                        let part = |s: &u32| {
                            let from = (*s as usize).saturating_mul(small_size).min(small.len());
                            small[from..(from + small_size).min(small.len())].iter().copied()
                        };
                        chain(&small_table, e.start).iter().flat_map(part).collect()
                    } else {
                        read(e.start)
                    };
                    data.truncate(e.size.min(usize::MAX as u64) as usize);
                    out.streams.push(Stream { path, data });
                }
                _ => {}
            }
        }
        out.streams.sort_by(|a, b| a.path.cmp(&b.path));
        Some(out)
    }

    /// Upper and lower case do not matter, as Altium has it.
    pub fn stream(&self, path: &str) -> Option<&[u8]> {
        let found = self.streams.iter().find(|s| s.path == path);
        let found =
            found.or_else(|| self.streams.iter().find(|s| s.path.eq_ignore_ascii_case(path)));
        found.map(|s| s.data.as_slice())
    }

    pub fn streams(&self) -> &[Stream] {
        &self.streams
    }

    /// Names of what is directly in a folder, or in the file for "".
    pub fn list(&self, folder: &str) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .streams
            .iter()
            .filter_map(|s| {
                let rest = if folder.is_empty() {
                    s.path.as_str()
                } else {
                    s.path.strip_prefix(folder)?.strip_prefix('/')?
                };
                rest.split('/').next()
            })
            .collect();
        names.dedup();
        names
    }
}

fn entry(d: &[u8]) -> Option<Entry> {
    let length = (u16_at(d, 64)? as usize).min(64) / 2;
    let name: Vec<u16> = (0..length.saturating_sub(1)).filter_map(|i| u16_at(d, i * 2)).collect();
    Some(Entry {
        name: String::from_utf16_lossy(&name),
        kind: d[66],
        left: u32_at(d, 68)?,
        right: u32_at(d, 72)?,
        child: u32_at(d, 76)?,
        start: u32_at(d, 116)?,
        // The upper half is rubbish in files with small sectors.
        size: u32_at(d, 120)? as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_files_do_not_hang_or_panic() {
        let mut data = vec![0u8; 4096];
        data[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
        data[30] = 9;
        data[32] = 6;
        assert!(Compound::read(&data).is_none_or(|c| c.streams().is_empty()));
        for i in 0..data.len() {
            let mut broken = data.clone();
            broken[i] = 0xff;
            let _ = Compound::read(&broken);
        }
        assert!(Compound::read(b"nothing").is_none());
    }

    #[test]
    fn a_loop_in_the_table_ends() {
        assert_eq!(chain(&[1, 2, 0], 0), [0, 1, 2]);
        assert_eq!(chain(&[1, 0xffff_fffe], 0), [0, 1]);
    }
}
