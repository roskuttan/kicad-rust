//! The 3D models of KiCad's library in one small file, so that boards have their parts without
//! KiCad being there.
//!
//! The originals are exact surfaces in 3 GB of STEP files. Here they are triangles, as
//! [`ecad_solid`] makes them, and each different body is there only once: all pins of a part are
//! the same one, and so are those of its larger brothers.
//!
//! ```text
//! "ECADMODELS1\n"  length of the index (u32)  number of blocks (u32)  their lengths (u32 each)
//! index  block  block ...
//! ```
//!
//! Index and blocks are compressed by themselves with zstd. The index tells of what bodies a model
//! is made, and the blocks have the bodies. A block holds the numbers of one kind for all of its
//! bodies before those of the next kind, which makes it smaller.

mod shape;

use ecad_solid::{Material, Piece, Solid};
use shape::{Cut, Placed, STEPS, Shape, Shapes, cut, turned, unfold};
use std::io::{Error, ErrorKind, Read, Result};
use std::sync::OnceLock;

const MAGIC: &[u8] = b"ECADMODELS1\n";
/// A block ends with the body that makes it at least this long.
const BLOCK: usize = 1 << 20;
/// A damaged file must not fill the memory.
const LONGEST: u64 = 1 << 28;

/// The models that are part of the program.
static BUILT_IN: &[u8] = include_bytes!("../data/models.pack");

/// A file of models.
pub struct Models {
    bytes: &'static [u8],
    /// Where each block is, and its first shape.
    blocks: Vec<(usize, usize, usize)>,
    /// How many shapes there are.
    count: usize,
    materials: Vec<Material>,
    models: Vec<Model>,
}

struct Model {
    name: String,
    /// Where it is in `parts`.
    parts: Vec<(usize, Placed)>,
}

/// The models that are part of the program.
pub fn built_in() -> &'static Models {
    static MODELS: OnceLock<Models> = OnceLock::new();
    MODELS.get_or_init(|| Models::open(BUILT_IN).expect("the program's own models are whole"))
}

fn broken() -> Error {
    Error::new(ErrorKind::InvalidData, "the file of models is damaged")
}

fn unpack(bytes: &[u8]) -> Result<Vec<u8>> {
    let reader = ruzstd::decoding::StreamingDecoder::new(bytes).map_err(|_| broken())?;
    let mut out = Vec::new();
    reader.take(LONGEST).read_to_end(&mut out)?;
    Ok(out)
}

impl Models {
    pub fn open(bytes: &'static [u8]) -> Result<Models> {
        let number = |i: usize| -> Result<usize> {
            let at = MAGIC.len() + 4 * i;
            let four = bytes.get(at..at + 4).ok_or_else(broken)?;
            Ok(u32::from_le_bytes([four[0], four[1], four[2], four[3]]) as usize)
        };
        if !bytes.starts_with(MAGIC) {
            return Err(broken());
        }
        let count = number(1)?;
        let mut at = MAGIC.len() + 4 * (count + 2);
        let mut next = |length: usize| {
            let from = at;
            at = from.checked_add(length).filter(|to| *to <= bytes.len()).ok_or_else(broken)?;
            Ok((from, at))
        };
        let (from, to) = next(number(0)?)?;
        let places = (0..count).map(|i| next(number(i + 2)?)).collect::<Result<Vec<_>>>()?;
        let index = unpack(&bytes[from..to])?;
        let mut index = Numbers(&index);
        let mut first = 0;
        let mut blocks = Vec::new();
        for (from, to) in places {
            blocks.push((from, to, first));
            first += index.number()? as usize;
        }
        let mut materials = Vec::new();
        for _ in 0..index.number()? {
            let mut part = || -> Result<f32> {
                let bytes = index.bytes(4)?;
                Ok(f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
            };
            let (color, opacity) = ([part()?, part()?, part()?], part()?);
            materials.push(Material::of(color, opacity));
        }
        let mut models = Vec::new();
        for _ in 0..index.number()? {
            let length = index.number()? as usize;
            let name = String::from_utf8(index.bytes(length)?.to_vec()).map_err(|_| broken())?;
            let mut parts = Vec::new();
            for _ in 0..index.number()? {
                let material = index.number()? as usize;
                let shape = index.number()? as usize;
                let turn = index.bytes(1)?[0];
                let at = [index.signed()?, index.signed()?, index.signed()?];
                if material >= materials.len() || shape >= first {
                    return Err(broken());
                }
                parts.push((material, Placed { shape, turn, at }));
            }
            models.push(Model { name, parts });
        }
        Ok(Models { bytes, blocks, count: first, materials, models })
    }

    /// The names of all models, such as `Package_SO.3dshapes/SOIC-8_3.9x4.9mm_P1.27mm`.
    pub fn names(&self) -> impl ExactSizeIterator<Item = &str> {
        self.models.iter().map(|m| m.name.as_str())
    }

    /// The model of this number, in the order of the names.
    pub fn read(&self, model: usize) -> Result<Solid> {
        let model = self.models.get(model).ok_or_else(broken)?;
        let mut wanted: Vec<usize> = model.parts.iter().map(|(_, p)| p.shape).collect();
        wanted.sort_unstable();
        wanted.dedup();
        let mut shapes = Vec::with_capacity(wanted.len());
        for (i, &(from, to, first)) in self.blocks.iter().enumerate() {
            let end = self.blocks.get(i + 1).map_or(self.count, |b| b.2);
            let here = &wanted[wanted.partition_point(|s| *s < first)..];
            let here = &here[..here.partition_point(|s| *s < end)];
            if !here.is_empty() {
                let numbers: Vec<usize> = here.iter().map(|s| s - first).collect();
                shapes.extend(read_block(&unpack(&self.bytes[from..to])?, &numbers)?);
            }
        }
        let mut solid = Solid::default();
        for (material, placed) in &model.parts {
            let material = self.materials[*material];
            let shape = &shapes[wanted.partition_point(|s| *s < placed.shape)];
            let i = solid.pieces.iter().position(|p| p.material == material).unwrap_or_else(|| {
                solid.pieces.push(Piece { material, ..Piece::default() });
                solid.pieces.len() - 1
            });
            put(shape, placed, &mut solid.pieces[i]);
        }
        Ok(solid)
    }
}

/// Adds a shape to a piece.
fn put(shape: &Shape, placed: &Placed, piece: &mut Piece) {
    let first = piece.points.len() as u32;
    let point = |p: &[u32; 3]| {
        let at: [f64; 3] = std::array::from_fn(|i| (p[i] as f64 + placed.at[i] as f64) / STEPS);
        turned(at.map(|c| c as f32), placed.turn)
    };
    piece.points.extend(shape.points.iter().map(point));
    piece.normals.extend(shape.normals.iter().map(|n| turned(unfold(*n), placed.turn)));
    piece.triangles.extend(shape.triangles.iter().map(|t| t.map(|i| i + first)));
}

/// Reads numbers from the front.
struct Numbers<'a>(&'a [u8]);

impl<'a> Numbers<'a> {
    fn bytes(&mut self, length: usize) -> Result<&'a [u8]> {
        let (now, later) = self.0.split_at_checked(length).ok_or_else(broken)?;
        self.0 = later;
        Ok(now)
    }

    fn number(&mut self) -> Result<u32> {
        let mut out = 0;
        for shift in (0..32).step_by(7) {
            let byte = self.bytes(1)?[0];
            out |= ((byte & 127) as u32) << shift;
            if byte < 128 {
                return Ok(out);
            }
        }
        Err(broken())
    }

    fn signed(&mut self) -> Result<i32> {
        let n = self.number()?;
        Ok((n >> 1) as i32 ^ -((n & 1) as i32))
    }
}

/// Small numbers take one byte.
fn write(out: &mut Vec<u8>, mut n: u32) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn write_signed(out: &mut Vec<u8>, n: i32) {
    write(out, ((n << 1) ^ (n >> 31)) as u32);
}

/// The kinds of numbers in a block: how many there are, across, down, up, normals, triangles.
const KINDS: usize = 6;

#[derive(Default)]
struct Block {
    shapes: u32,
    kinds: [Vec<u8>; KINDS],
}

impl Block {
    fn add(&mut self, shape: &Shape) {
        self.shapes += 1;
        let [counts, x, y, z, normals, triangles] = &mut self.kinds;
        write(counts, shape.points.len() as u32);
        write(counts, shape.triangles.len() as u32);
        // Points lie near the last one.
        for (i, out) in [x, y, z].into_iter().enumerate() {
            let mut last = 0;
            for p in &shape.points {
                write_signed(out, p[i] as i32 - last);
                last = p[i] as i32;
            }
        }
        for i in 0..2 {
            let mut last = 0u8;
            for n in &shape.normals {
                normals.push(n[i].wrapping_sub(last));
                last = n[i];
            }
        }
        // Mostly the corner is new or was used a moment ago.
        let mut next = 0;
        for &i in shape.triangles.iter().flatten() {
            write(triangles, next - i);
            next += (i == next) as u32;
        }
    }

    fn length(&self) -> usize {
        self.kinds.iter().map(Vec::len).sum()
    }

    fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.kinds.iter().for_each(|k| write(&mut out, k.len() as u32));
        self.kinds.iter().for_each(|k| out.extend(k));
        out
    }
}

/// These shapes of a block, by rising numbers.
fn read_block(bytes: &[u8], wanted: &[usize]) -> Result<Vec<Shape>> {
    let mut all = Numbers(bytes);
    let mut lengths = [0; KINDS];
    for l in &mut lengths {
        *l = all.number()? as usize;
    }
    let mut kinds = [const { Numbers(&[]) }; KINDS];
    for (kind, length) in kinds.iter_mut().zip(lengths) {
        *kind = Numbers(all.bytes(length)?);
    }
    let [mut counts, x, y, z, mut normals, mut triangles] = kinds;
    let mut axes = [x, y, z];
    let mut out = Vec::with_capacity(wanted.len());
    for i in 0..=wanted.last().copied().unwrap_or(0) {
        let (points, count) = (counts.number()? as usize, counts.number()? as usize);
        // Each takes at least a byte, so this ends before the memory does.
        if points > axes[0].0.len() || count > triangles.0.len() {
            return Err(broken());
        }
        let mut shape = Shape {
            points: vec![[0; 3]; points],
            normals: vec![[0; 2]; points],
            triangles: vec![[0; 3]; count],
        };
        for (axis, numbers) in axes.iter_mut().enumerate() {
            let mut last = 0i32;
            for p in &mut shape.points {
                last = last.wrapping_add(numbers.signed()?);
                p[axis] = last as u32;
            }
        }
        for side in 0..2 {
            let mut last = 0u8;
            for (n, byte) in shape.normals.iter_mut().zip(normals.bytes(points)?) {
                last = last.wrapping_add(*byte);
                n[side] = last;
            }
        }
        let mut next = 0u32;
        for corner in shape.triangles.iter_mut().flatten() {
            let back = triangles.number()?;
            *corner =
                next.checked_sub(back).filter(|c| (*c as usize) < points).ok_or_else(broken)?;
            next += (back == 0) as u32;
        }
        if wanted.binary_search(&i).is_ok() {
            out.push(shape);
        }
    }
    Ok(out)
}

/// Puts models together to a file.
#[derive(Default)]
pub struct Packer {
    shapes: Shapes,
    materials: Vec<Material>,
    models: Vec<Model>,
}

/// A model that is ready to be added. Making it takes time, and can be done on many threads.
pub struct Ready {
    name: String,
    pieces: Vec<(Material, Vec<Cut>)>,
}

impl Ready {
    pub fn new(name: &str, solid: &Solid) -> Ready {
        let pieces = solid.pieces.iter().map(|p| (p.material, cut(p))).collect();
        Ready { name: name.to_owned(), pieces }
    }
}

impl Packer {
    pub fn add(&mut self, model: Ready) {
        let mut parts = Vec::new();
        for (material, cuts) in model.pieces {
            let known = self.materials.iter().position(|m| *m == material);
            let number = known.unwrap_or_else(|| {
                self.materials.push(material);
                self.materials.len() - 1
            });
            parts.extend(cuts.into_iter().map(|c| (number, self.shapes.add(c))));
        }
        self.models.push(Model { name: model.name, parts });
    }

    /// The file, compressed by this function, which has to give a zstd frame.
    pub fn write(&self, mut compress: impl FnMut(&[u8]) -> Vec<u8>) -> Vec<u8> {
        let mut blocks: Vec<Block> = Vec::new();
        for shape in &self.shapes.all {
            if blocks.last().is_none_or(|b| b.length() >= BLOCK) {
                blocks.push(Block::default());
            }
            if let Some(block) = blocks.last_mut() {
                block.add(shape);
            }
        }
        let mut index = Vec::new();
        blocks.iter().for_each(|b| write(&mut index, b.shapes));
        write(&mut index, self.materials.len() as u32);
        for m in &self.materials {
            let [r, g, b] = m.color;
            [r, g, b, m.opacity].iter().for_each(|c| index.extend(c.to_le_bytes()));
        }
        write(&mut index, self.models.len() as u32);
        for model in &self.models {
            write(&mut index, model.name.len() as u32);
            index.extend(model.name.as_bytes());
            write(&mut index, model.parts.len() as u32);
            for (material, placed) in &model.parts {
                write(&mut index, *material as u32);
                write(&mut index, placed.shape as u32);
                index.push(placed.turn);
                placed.at.iter().for_each(|a| write_signed(&mut index, *a));
            }
        }
        let index = compress(&index);
        let blocks: Vec<Vec<u8>> = blocks.iter().map(|b| compress(&b.write())).collect();
        let mut out = MAGIC.to_vec();
        let mut number = |n: usize| out.extend((n as u32).to_le_bytes());
        number(index.len());
        number(blocks.len());
        blocks.iter().for_each(|b| number(b.len()));
        out.extend(index);
        out.extend(blocks.concat());
        out
    }
}

/// How far a stored point is from its original at most, in millimetres.
pub const EXACT: f64 = 1.3 / STEPS;

#[cfg(test)]
mod tests {
    use super::*;
    use shape::fold;

    #[test]
    fn directions_are_kept() {
        for x in -4..=4 {
            for y in -4..=4 {
                for z in -4..=4 {
                    let n = [x, y, z].map(|c| c as f32);
                    let length = n.iter().map(|c| c * c).sum::<f32>().sqrt();
                    if length > 0.0 {
                        let n = n.map(|c| c / length);
                        let dot: f32 = unfold(fold(n)).iter().zip(n).map(|(a, b)| a * b).sum();
                        assert!(dot > 0.9995, "{n:?}");
                    }
                }
            }
        }
        for n in [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
            assert!(unfold(fold(n)).iter().zip(n).all(|(a, b)| (a - b).abs() < 1e-6));
        }
    }

    #[test]
    fn numbers_are_kept() {
        let mut out = Vec::new();
        let all = [0, 1, -1, 63, 64, -64, -65, 1 << 20, i32::MAX, i32::MIN];
        all.iter().for_each(|n| write_signed(&mut out, *n));
        let mut numbers = Numbers(&out);
        assert!(all.iter().all(|n| numbers.signed().unwrap() == *n));
        assert!(numbers.signed().is_err());
    }
}
