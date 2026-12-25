//! A whole file: its head, its texts and its blocks.

use super::blocks::*;
use super::reader::{Broken, Read, Reader, Version, Version::*};
use ecad_geom::Pt;
use std::collections::{HashMap, HashSet};

/// The first one of a chain, and the key after its last one.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Chain {
    pub first: Key,
    pub end: Key,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Board,
    Footprint,
    Module,
    Other(u32),
}

#[derive(Clone, Debug)]
pub struct Head {
    pub version: Version,
    /// Whether we have seen files with its number.
    pub known: bool,
    pub role: Role,
    /// How the program calls itself.
    pub program: String,
    pub objects: usize,
    pub nets: Chain,
    pub stacks: Chain,
    pub areas: Chain,
    pub shapes: Chain,
    pub graphics: Chain,
    pub footprints: Chain,
    pub texts: Chain,
    pub constraints: Chain,
    pub films: Chain,
    pub tables: Chain,
    pub marks: Chain,
    pub definitions: Chain,
    /// Nanometres per unit.
    pub unit: f64,
    /// For each class of drawings the names of its layers.
    pub layers: Vec<Key>,
    strings: usize,
    end_of_27: usize,
}

/// No board is a metre large, in nanometres. Damaged files have such numbers.
const LARGEST: f64 = 1e9;

/// Where the texts begin.
const STRINGS: usize = 0x1200;

impl Head {
    fn read(data: &[u8]) -> Read<Head> {
        let magic = data.first_chunk().map(|b| u32::from_le_bytes(*b)).ok_or(Broken)?;
        let (version, known) = Version::of(magic).ok_or(Broken)?;
        let r = &mut Reader::new(data, version);
        r.skip(2)?;
        let role = match r.word()? {
            1 => Role::Board,
            2 => Role::Footprint,
            7 => Role::Module,
            n => Role::Other(n),
        };
        r.skip(2)?;
        let objects = r.word()? as usize;
        r.skip(2)?;
        let (mut end_of_27, mut strings) = (0, 0);
        if r.has(V180) {
            r.skip(2)?;
            end_of_27 = r.word()? as usize;
            r.skip(2)?;
            strings = r.word()? as usize;
            r.skip(1 + 9)?;
        } else {
            r.skip(7)?;
        }
        let mut chains = Vec::new();
        for _ in 0..if r.has(V180) { 24 } else { 23 } {
            let end = r.word()?;
            chains.push(Chain { first: r.word()?, end });
        }
        r.skip(1)?;
        r.skip_since(V181, 8)?;
        let program = r.text(60)?;
        r.skip(2)?;
        r.skip(if r.has(V180) { 9 } else { 17 })?;
        let unit = match r.byte()? {
            1 => 25_400.0,
            2 => 25_400_000.0,
            3 => 1_000_000.0,
            4 => 10_000_000.0,
            5 => 1_000.0,
            _ => return Err(Broken),
        };
        r.bytes(3)?;
        r.skip(1)?;
        if !r.has(V180) {
            r.skip(1)?;
            end_of_27 = r.word()? as usize;
        }
        r.skip(1)?;
        if !r.has(V180) {
            strings = r.word()? as usize;
        }
        r.skip(50 + 3)?;
        let parts = r.word()?;
        if parts == 0 {
            return Err(Broken);
        }
        r.skip(if r.has(V181) { 102 } else { 110 })?;
        let mut layers = Vec::new();
        for _ in 0..28 {
            r.skip(1)?;
            layers.push(r.word()?);
        }
        Ok(Head {
            version,
            known,
            role,
            program,
            objects,
            marks: chains[2],
            shapes: chains[3],
            graphics: chains[4],
            nets: chains[5],
            stacks: chains[6],
            areas: chains[7],
            footprints: chains[9],
            texts: chains[10],
            constraints: chains[12],
            films: chains[14],
            tables: chains[15],
            definitions: chains[19],
            unit: unit / f64::from(parts),
            layers,
            strings,
            end_of_27,
        })
    }
}

/// Whether a file that begins like this is one of Allegro.
pub fn is_one(head: &[u8]) -> bool {
    magic(head).is_some_and(|m| Version::of(m).is_some())
}

/// Whether it comes from before version 16, whose files are of another kind.
pub fn is_too_old(head: &[u8]) -> bool {
    magic(head).is_some_and(|m| Version::of(m).is_none())
}

/// The number that tells the version, if the words next to it are those that all files have.
fn magic(head: &[u8]) -> Option<u32> {
    let word = |i: usize| head.get(i * 4..)?.first_chunk().map(|b| u32::from_le_bytes(*b));
    let is_one = word(1) == Some(3)
        && word(3) == Some(3)
        && head.get(24..28).is_some_and(|b| b == [0x0a, 0x0d, 0x0a, 0]);
    word(0).filter(|_| is_one)
}

#[derive(Debug)]
pub struct File {
    pub head: Head,
    pub blocks: Vec<Block>,
    keys: Vec<Key>,
    by_key: HashMap<Key, u32>,
    strings: HashMap<u32, String>,
    /// How many places could not be read, and how many bytes that were.
    pub gaps: (usize, usize),
}

#[cfg(test)]
impl File {
    /// A file with these things and texts, whose lengths are in micrometres.
    pub fn made(role: Role, strings: &[(Key, &str)], blocks: Vec<(Key, Block)>) -> File {
        let none = Chain::default();
        let head = Head {
            version: V174,
            known: true,
            role,
            program: String::new(),
            objects: blocks.len(),
            nets: none,
            stacks: none,
            areas: none,
            shapes: none,
            graphics: none,
            footprints: none,
            texts: none,
            constraints: none,
            films: none,
            tables: none,
            marks: none,
            definitions: none,
            unit: 1_000.0,
            layers: vec![0; 28],
            strings: 0,
            end_of_27: 0,
        };
        let strings = strings.iter().map(|(k, s)| (*k, (*s).to_owned())).collect();
        let mut file = File {
            head,
            blocks: Vec::new(),
            keys: Vec::new(),
            by_key: HashMap::new(),
            strings,
            gaps: (0, 0),
        };
        blocks.into_iter().for_each(|(key, b)| file.add(key, b));
        file
    }
}

impl File {
    pub fn read(data: &[u8]) -> Option<File> {
        if !is_one(data) {
            return None;
        }
        let head = Head::read(data).ok()?;
        let mut r = Reader::new(data, head.version);
        r.at = STRINGS;
        let mut strings = HashMap::new();
        for _ in 0..head.strings {
            let (Ok(id), Ok(text)) = (r.word(), r.open_text()) else { return None };
            strings.insert(id, text);
        }
        let mut file = File {
            head,
            blocks: Vec::new(),
            keys: Vec::new(),
            by_key: HashMap::new(),
            strings,
            gaps: (0, 0),
        };
        file.read_blocks(&mut r);
        file.name_layers();
        Some(file)
    }

    fn read_blocks(&mut self, r: &mut Reader) {
        loop {
            let at = r.at;
            match r.byte() {
                Err(_) => return,
                // The rest is empty, or something that we took for longer than it is.
                Ok(0) => {
                    let Some(next) = r.next_filled() else { return };
                    r.at = next;
                    if !self.find_next(r) {
                        return;
                    }
                }
                Ok(kind) => match read(r, kind, self.head.end_of_27) {
                    Ok((key, block)) => self.add(key, block),
                    Err(Broken) => {
                        r.at = at + 4;
                        if !self.find_next(r) {
                            return;
                        }
                    }
                },
            }
        }
    }

    fn add(&mut self, key: Key, block: Block) {
        if key != 0 {
            self.by_key.insert(key, self.blocks.len() as u32);
        }
        self.blocks.push(block);
        self.keys.push(key);
    }

    /// Goes to the next place from where on some blocks in a row can be read.
    fn find_next(&mut self, r: &mut Reader) -> bool {
        /// So many make sure that it is no accident.
        const ROW: usize = 6;
        let start = r.at;
        self.gaps.0 += 1;
        while r.left() >= 4 {
            let mut test = r.clone();
            let good = (0..ROW).all(|_| match test.byte() {
                Ok(0x27) | Err(_) => false,
                Ok(kind) => match read(&mut test, kind, 0) {
                    Ok((key, _)) => key == 0 || !self.by_key.contains_key(&key),
                    Err(_) => false,
                },
            });
            if good {
                self.gaps.1 += r.at - start;
                return true;
            }
            r.at += 4;
        }
        self.gaps.1 += r.at - start;
        false
    }

    /// Newer files have keys in place of the names of layers.
    fn name_layers(&mut self) {
        if self.head.version < V165 {
            return;
        }
        for b in &mut self.blocks {
            let Block::LayerNames(all) = b else { continue };
            for l in all {
                let key = l.name.parse().unwrap_or(0);
                l.name = self.strings.get(&key).cloned().unwrap_or_default();
            }
        }
    }

    pub fn get(&self, key: Key) -> Option<&Block> {
        self.by_key.get(&key).map(|i| &self.blocks[*i as usize])
    }

    pub fn string(&self, key: Key) -> &str {
        self.strings.get(&key).map_or("", String::as_str)
    }

    /// All things with their keys, in the order of the file.
    pub fn all(&self) -> impl Iterator<Item = (Key, &Block)> {
        self.keys.iter().copied().zip(&self.blocks)
    }

    /// The things of a chain, up to one that is not there.
    pub fn chain(&self, chain: Chain) -> impl Iterator<Item = (Key, &Block)> {
        self.walk(chain, Block::next)
    }

    /// A chain that ends where nothing follows: its owner ends it.
    pub fn from(&self, first: Key, owner: Key) -> impl Iterator<Item = (Key, &Block)> {
        self.walk(Chain { first, end: owner }, Block::next)
    }

    pub fn walk(
        &self,
        chain: Chain,
        next: impl Fn(&Block) -> Key,
    ) -> impl Iterator<Item = (Key, &Block)> {
        let mut key = chain.first;
        let mut seen = HashSet::new();
        std::iter::from_fn(move || {
            if key == 0 || key == chain.end || !seen.insert(key) {
                return None;
            }
            let own = (key, self.get(key)?);
            key = next(own.1);
            Some(own)
        })
    }

    pub fn length(&self, n: f64) -> i32 {
        (n * self.head.unit).round().clamp(-LARGEST, LARGEST) as i32
    }

    /// Places have y upwards.
    pub fn place(&self, [x, y]: Point) -> Pt {
        Pt { x: self.length(x.into()), y: self.length(-f64::from(y)) }
    }

    /// The same without rounding.
    pub fn place_exact(&self, [x, y]: [f64; 2]) -> (f64, f64) {
        [x, -y].map(|v| (v * self.head.unit).clamp(-LARGEST, LARGEST)).into()
    }

    /// The names of the layers that a class of drawings has.
    pub fn layer_names(&self, class: u8) -> &[LayerName] {
        let key = self.head.layers.get(usize::from(class)).copied().unwrap_or(0);
        match self.get(key) {
            Some(Block::LayerNames(all)) => all,
            _ => &[],
        }
    }

    /// The groups that things are in.
    pub fn groups(&self) -> HashMap<Key, Vec<Key>> {
        let mut out: HashMap<Key, Vec<Key>> = HashMap::new();
        for b in &self.blocks {
            let Block::Member(m) = b else { continue };
            // What is in several groups has one membership after the other.
            let mut of = m.of;
            for _ in 0..64 {
                match self.get(of) {
                    Some(Block::Member(next)) => of = next.of,
                    _ => break,
                }
            }
            let own = out.entry(of).or_default();
            if !own.contains(&m.group) {
                own.push(m.group);
            }
        }
        out
    }

    pub fn fields(&self, first: Key, owner: Key) -> impl Iterator<Item = &Field> {
        self.from(first, owner).filter_map(|(_, b)| match b {
            Block::Field(f) => Some(f),
            _ => None,
        })
    }

    /// The value of a field with some code.
    pub fn field(&self, first: Key, owner: Key, code: u16) -> Option<&Value> {
        self.fields(first, owner).find(|f| f.code == code).map(|f| &f.value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of version 17.4 with two nets and a text, whose lengths are in thousandths of a
    /// millimetre.
    fn small() -> Vec<u8> {
        let mut words = vec![0u32; 1152];
        words[..4].copy_from_slice(&[0x0014_0900, 3, 1, 3]);
        words[5] = 3;
        words[6] = u32::from_le_bytes([0x0a, 0x0d, 0x0a, 0]);
        // The chain of the nets, by the key after its end and that of the first.
        words[15 + 5 * 2] = 90;
        words[15 + 5 * 2 + 1] = 10;
        words[62] = u32::from_le_bytes(*b"made");
        words[96] = 3;
        words[101] = 2;
        words[155] = 1_000;
        let mut data: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!(data.len(), STRINGS);
        for (key, text) in [(1u32, "GND\0"), (2, "+5V\0")] {
            data.extend(key.to_le_bytes());
            data.extend(text.as_bytes());
        }
        for (key, next, name) in [(10u32, 11, 1), (11, 90, 2)] {
            data.extend([0x1b, 0, 0, 0]);
            data.extend([key, next, name].iter().flat_map(|w| w.to_le_bytes()));
            data.extend([0; 11 * 4]);
        }
        data.extend([0x31, 0, 0, 0]);
        data.extend([12u32, 0, 0, 0, 5 << 16, 0].iter().flat_map(|w| w.to_le_bytes()));
        data.extend(b"hello\0\0\0");
        data
    }

    #[test]
    fn head_texts_and_blocks() {
        let file = File::read(&small()).expect("a file");
        assert_eq!((file.head.role, file.head.known), (Role::Board, true));
        assert_eq!((file.head.unit, file.head.program.as_str()), (1_000.0, "made"));
        let names: Vec<&str> = file
            .chain(file.head.nets)
            .map(|(_, b)| if let Block::Net(n) = b { file.string(n.name) } else { "?" })
            .collect();
        assert_eq!(names, ["GND", "+5V"]);
        assert!(matches!(file.get(12), Some(Block::Letters(l)) if l == "hello"));
        assert_eq!(file.gaps, (0, 0));
        assert_eq!(file.place([1_000, 2_000]), Pt { x: 1_000_000, y: -2_000_000 });
    }

    #[test]
    fn damaged_files() {
        let data = small();
        for end in 0..data.len() {
            File::read(&data[..end]);
        }
        for i in (0..data.len()).filter(|i| *i < 700 || *i >= STRINGS) {
            for value in [0xff, 0x80, 1] {
                let mut data = data.clone();
                data[i] ^= value;
                if let Some(file) = File::read(&data) {
                    crate::allegro::convert(&file);
                }
            }
        }
    }

    #[test]
    fn numbers_of_versions() {
        let mut data = small();
        assert!(is_one(&data) && !is_too_old(&data));
        data[..4].copy_from_slice(&0x0012_0600u32.to_le_bytes());
        assert!(!is_one(&data) && is_too_old(&data));
        assert!(!is_one(b"") && !is_too_old(b"<?xml version=\"1.0\"?> and so on, for long enough"));
    }
}
