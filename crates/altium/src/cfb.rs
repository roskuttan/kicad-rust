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
    d.as_chunks().0.iter().map(|c| u32::from_le_bytes(*c))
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
            directory.as_chunks::<DIRECTORY_ENTRY>().0.iter().filter_map(|e| entry(e)).collect();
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

/// What is written into the directory of a file.
struct Item {
    name: String,
    kind: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: usize,
}

const NONE: u32 = 0xffff_ffff;
const END: u32 = 0xffff_fffe;
const TABLE: u32 = 0xffff_fffd;
const SECTOR: usize = 512;
const SMALL_SECTOR: usize = 64;
const SMALLEST: usize = 4096;

/// Puts data into sectors after those that are there. Gives the first one.
fn put(sectors: &mut Vec<u8>, table: &mut Vec<u32>, size: usize, data: &[u8]) -> u32 {
    if data.is_empty() {
        return END;
    }
    let start = table.len() as u32;
    let count = data.len().div_ceil(size) as u32;
    table.extend((1..=count).map(|i| if i == count { END } else { start + i }));
    sectors.extend(data);
    sectors.resize(table.len() * size, 0);
    start
}

impl Compound {
    /// A file with these streams, each by its folders and name joined with `/`.
    pub fn new(streams: impl IntoIterator<Item = (String, Vec<u8>)>) -> Compound {
        let mut streams: Vec<Stream> =
            streams.into_iter().map(|(path, data)| Stream { path, data }).collect();
        streams.sort_by(|a, b| a.path.cmp(&b.path));
        Compound { streams }
    }

    /// The bytes of the file. `None` if it would be larger than about 7 MB, which only files for
    /// tests never are.
    pub fn write(&self) -> Option<Vec<u8>> {
        let (mut body, mut table) = (Vec::new(), Vec::new());
        let (mut small, mut small_table) = (Vec::new(), Vec::new());
        let item = |name: &str, kind| Item {
            name: name.to_owned(),
            kind,
            left: NONE,
            right: NONE,
            child: NONE,
            start: 0,
            size: 0,
        };
        let mut items = vec![item("Root Entry", 5)];
        self.folder("", 0, &mut items, &mut |data| match data.len() < SMALLEST {
            true => put(&mut small, &mut small_table, SMALL_SECTOR, data),
            false => put(&mut body, &mut table, SECTOR, data),
        });
        items[0].start = put(&mut body, &mut table, SECTOR, &small);
        items[0].size = small.len();
        let bytes = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
        small_table.resize(small_table.len().next_multiple_of(SECTOR / 4), NONE);
        let small_at = put(&mut body, &mut table, SECTOR, &bytes(&small_table));
        let mut directory: Vec<u8> = items.iter().flat_map(Item::bytes).collect();
        directory.resize(directory.len().next_multiple_of(SECTOR), 0);
        let directory_at = put(&mut body, &mut table, SECTOR, &directory);

        // The table of sectors has its own sectors in it.
        let first = table.len();
        let mut count = 0;
        while count * (SECTOR / 4) < first + count {
            count += 1;
        }
        if count > 109 {
            return None;
        }
        table.resize(first + count, TABLE);
        table.resize(count * (SECTOR / 4), NONE);
        body.extend(bytes(&table));

        let mut head = vec![0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
        head.resize(24, 0);
        // Version 3, lowest byte first, sectors of 2^9 and 2^6 bytes.
        for v in [0x3eu16, 3, 0xfffe, 9, 6] {
            head.extend(v.to_le_bytes());
        }
        head.resize(44, 0);
        let small_sectors = (small_table.len() / (SECTOR / 4)) as u32;
        let small_at = if small_sectors == 0 { END } else { small_at };
        let words =
            [count as u32, directory_at, 0, SMALLEST as u32, small_at, small_sectors, END, 0];
        head.extend(bytes(&words));
        head.extend(bytes(&(0..count).map(|i| (first + i) as u32).collect::<Vec<_>>()));
        head.resize(SECTOR, 0xff);
        head.extend(body);
        Some(head)
    }

    /// Adds what is in a folder to the directory, and its streams to the file.
    fn folder(
        &self,
        path: &str,
        at: usize,
        items: &mut Vec<Item>,
        put: &mut impl FnMut(&[u8]) -> u32,
    ) {
        let mut names = self.list(path);
        // The order that the format asks for, so that others find them.
        names.sort_by_key(|n| (n.encode_utf16().count(), n.to_uppercase()));
        let first = items.len();
        let full = |name: &str| match path {
            "" => name.to_owned(),
            _ => format!("{path}/{name}"),
        };
        for name in &names {
            let data = self.streams.iter().find(|s| s.path == full(name)).map(|s| &s.data);
            items.push(Item {
                name: (*name).to_owned(),
                kind: if data.is_some() { 2 } else { 1 },
                left: NONE,
                right: NONE,
                child: NONE,
                start: data.map_or(0, |d| put(d)),
                size: data.map_or(0, Vec::len),
            });
        }
        items[at].child = tree(items, first, names.len());
        for (i, name) in names.iter().enumerate() {
            if items[first + i].kind == 1 {
                self.folder(&full(name), first + i, items, put);
            }
        }
    }
}

/// Makes a tree of sorted entries. Gives its top.
fn tree(items: &mut [Item], first: usize, count: usize) -> u32 {
    if count == 0 {
        return NONE;
    }
    let middle = first + count / 2;
    items[middle].left = tree(items, first, count / 2);
    items[middle].right = tree(items, middle + 1, count - count / 2 - 1);
    middle as u32
}

impl Item {
    fn bytes(&self) -> Vec<u8> {
        let mut name: Vec<u16> = self.name.encode_utf16().take(31).collect();
        name.push(0);
        let mut out: Vec<u8> = name.iter().flat_map(|u| u.to_le_bytes()).collect();
        out.resize(64, 0);
        out.extend((name.len() as u16 * 2).to_le_bytes());
        out.extend([self.kind, 1]);
        for v in [self.left, self.right, self.child] {
            out.extend(v.to_le_bytes());
        }
        out.resize(116, 0);
        out.extend(self.start.to_le_bytes());
        out.extend((self.size as u64).to_le_bytes());
        out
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
    fn what_is_written_is_read() {
        let stream = |i: usize| (format!("Folder {}/{i}", i % 7), vec![i as u8; i * 97]);
        let mut all: Vec<_> = (0..200).map(stream).collect();
        all.push(("Top".to_owned(), b"text".to_vec()));
        let file = Compound::new(all.clone());
        let read = Compound::read(&file.write().unwrap()).unwrap();
        assert_eq!(read.streams().len(), all.len());
        for (path, data) in &all {
            assert_eq!(read.stream(path), Some(data.as_slice()), "{path}");
        }
        assert!(Compound::new([]).write().is_some());
    }

    #[test]
    fn a_loop_in_the_table_ends() {
        assert_eq!(chain(&[1, 2, 0], 0), [0, 1, 2]);
        assert_eq!(chain(&[1, 0xffff_fffe], 0), [0, 1]);
    }
}
