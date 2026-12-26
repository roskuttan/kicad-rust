//! What a net itself has in the maps, so that ways for many nets can be searched at the same time
//! while all are counted.

use crate::grid::{BLOCKED, FREE, Maps, Rough, SQUARE, Span, USE_BITS};

const NONE: usize = usize::MAX;

/// The cells where the copper of a net is counted, of the maps that matter to it.
#[derive(Default)]
pub struct Own {
    /// For each map of tracks, where its bits start.
    tracks: Vec<usize>,
    vias: [usize; 2],
    bits: Vec<u64>,
    /// Bits that are set, as the first and the one after the last.
    marked: Vec<(usize, usize)>,
    /// For squares of the wide and the thin map and those of the usual and the small via, how many
    /// other nets are in the way.
    rough: [Vec<Rough>; 4],
    /// One bit for each square, of tracks and of vias, that is not the same as for all nets.
    special: [Vec<u64>; 2],
    changed: Vec<(usize, u32)>,
}

impl Own {
    /// Notes the cells of a net that were counted with `spans`. `planes` are the maps of its planes.
    pub fn mark(&mut self, maps: &Maps, net: u32, class: usize, planes: impl Iterator<Item = usize>, spans: &[Span]) {
        self.clear();
        let grid = &maps.grid;
        let (wide, neck) = maps.of_net[net as usize];
        let (wide, neck, vias) = (wide as usize, neck as usize, maps.via_of[class].map(|v| v as usize));
        self.tracks.clear();
        self.tracks.resize(maps.tracks.len(), NONE);
        let mut end = 0;
        for k in [wide, neck].into_iter().chain(planes) {
            if self.tracks[k] == NONE {
                self.tracks[k] = end;
                end += grid.sheet * grid.layers;
            }
        }
        for (k, start) in self.vias.iter_mut().enumerate() {
            if k == 0 || vias[1] != vias[0] {
                *start = end;
                end += grid.sheet;
            }
        }
        if vias[1] == vias[0] {
            self.vias[1] = self.vias[0];
        }
        if self.bits.len() < end.div_ceil(64) {
            self.bits.resize(end.div_ceil(64), 0);
        }
        let all = maps.tracks.len() * grid.layers;
        let mut squares: Vec<(usize, u32)> = Vec::new();
        for s in spans {
            let (map, row) = (s.map as usize, s.row as usize);
            let (start, layer) = match () {
                _ if map >= all && vias.contains(&(map - all)) => (self.vias[vias.iter().position(|&v| v == map - all).unwrap_or(0)], 0),
                _ if map < all && self.tracks[map / grid.layers] != NONE => (self.tracks[map / grid.layers], map % grid.layers),
                _ => continue,
            };
            let start = start + (layer * grid.rows + row) * grid.columns;
            let (from, to) = (start + s.from as usize, start + s.to as usize);
            fill(&mut self.bits, from, to, true);
            self.marked.push((from, to));
            let line = ((layer * grid.square_rows + row / SQUARE) * grid.square_columns) as u32;
            let across = line + (s.from as usize / SQUARE) as u32..=line + ((s.to as usize - 1) / SQUARE) as u32;
            if map >= all {
                for k in (0..2).filter(|&k| vias[k] == map - all) {
                    squares.extend(across.clone().map(|i| (2 + k, i)));
                }
            } else {
                let k = map / grid.layers;
                squares.extend(across.clone().filter(|_| k == wide).map(|i| (0, i)));
                squares.extend(across.filter(|_| k == neck).map(|i| (1, i)));
            }
        }
        for &(map, i) in &maps.squares_of[net as usize] {
            let map = map as usize;
            squares.extend((0..2).filter(|&k| map == maps.tracks.len() + vias[k]).map(|k| (2 + k, i)));
            squares.extend([(0, wide), (1, neck)].iter().filter(|s| s.1 == map).map(|s| (s.0, i)));
        }
        squares.sort_unstable();
        squares.dedup();
        for (list, size) in self.rough.iter_mut().zip([grid.layers, grid.layers, 1, 1]) {
            let size = size * grid.square_rows * grid.square_columns;
            if list.len() != size {
                list.clear();
                list.resize(size, Rough::SAME);
            }
        }
        for (bits, size) in self.special.iter_mut().zip([grid.layers, 1]) {
            let size = (size * grid.square_rows * grid.square_columns).div_ceil(64);
            if bits.len() != size {
                bits.clear();
                bits.resize(size, 0);
            }
        }
        for &(slot, i) in &squares {
            let (cells, start) = match slot {
                0 => (&maps.tracks[wide].cells, self.tracks[wide]),
                1 => (&maps.tracks[neck].cells, self.tracks[neck]),
                k => (&maps.vias[vias[k - 2]].cells, self.vias[k - 2]),
            };
            let others = |cell: usize| {
                let owner = cells[cell] & BLOCKED;
                (owner == FREE || owner == net).then(|| self.others(cells[cell], start + cell))
            };
            self.rough[slot][i as usize] = grid.rough(i as usize, others);
            self.special[slot / 2][i as usize / 64] |= 1 << (i % 64);
        }
        self.changed = squares;
    }

    pub fn clear(&mut self) {
        for (from, to) in self.marked.drain(..) {
            fill(&mut self.bits, from, to, false);
        }
        for (slot, i) in self.changed.drain(..) {
            self.rough[slot][i as usize] = Rough::SAME;
            self.special[slot / 2][i as usize / 64] = 0;
        }
    }

    /// Where the bits of a map of tracks start.
    pub fn of_tracks(&self, map: usize) -> usize {
        self.tracks[map]
    }

    pub fn of_vias(&self, is_small: bool) -> usize {
        self.vias[is_small as usize]
    }

    /// How many other nets are in the way in a cell, given its bit.
    #[inline]
    pub fn others(&self, cell: u32, bit: usize) -> u32 {
        let all = cell >> USE_BITS;
        if all == 0 { 0 } else { all - (self.bits[bit / 64] >> (bit % 64) & 1) as u32 }
    }

    /// Whether a square of tracks or of vias is not the same as for all nets.
    #[inline]
    pub fn is_special(&self, of_vias: bool, i: usize) -> bool {
        self.special[of_vias as usize][i / 64] >> (i % 64) & 1 == 1
    }

    /// What others have in a square: of the wide tracks, the thin ones, the usual or small vias.
    #[inline]
    pub fn in_square(&self, slot: usize, i: usize, of_all: &[Rough]) -> Rough {
        let own = self.rough[slot][i];
        if own == Rough::SAME { of_all[i] } else { own }
    }
}

fn fill(bits: &mut [u64], from: usize, to: usize, on: bool) {
    let mut set = |word: usize, mask: u64| if on { bits[word] |= mask } else { bits[word] &= !mask };
    let (first, last) = (from / 64, to / 64);
    let (low, high) = (u64::MAX << (from % 64), !(u64::MAX << (to % 64)));
    if first == last {
        set(first, low & high);
        return;
    }
    set(first, low);
    (first + 1..last).for_each(|w| set(w, u64::MAX));
    if high != 0 {
        set(last, high);
    }
}
