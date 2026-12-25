//! What a net itself has in the maps, so that ways for many nets can be searched at the same time
//! while all are counted.

use crate::grid::{BLOCKED, FREE, MOST_COUNTED, Maps, SQUARE, Span, USE_BITS};

const NONE: usize = usize::MAX;
/// In [`Own::rough`]: the same as for any other net.
const SAME: u8 = 254;
/// No point of the square can be used.
pub const SHUT: u8 = 255;

/// The cells where the copper of a net is counted, of the maps that matter to it.
#[derive(Default)]
pub struct Own {
    /// For each map of tracks, where its bits start.
    tracks: Vec<usize>,
    vias: usize,
    bits: Vec<u64>,
    /// Bits that are set, as the first and the one after the last.
    marked: Vec<(usize, usize)>,
    /// For squares of the wide, the thin and the via map, how many other nets are in the way.
    rough: [Vec<u8>; 3],
    changed: Vec<(usize, u32)>,
}

impl Own {
    /// Notes the cells of a net that were counted with `spans`. `planes` are the maps of its planes.
    pub fn mark(&mut self, maps: &Maps, net: u32, class: usize, planes: impl Iterator<Item = usize>, spans: &[Span]) {
        self.clear();
        let grid = &maps.grid;
        let (wide, neck) = maps.of_net[net as usize];
        let (wide, neck, via) = (wide as usize, neck as usize, maps.via_of[class] as usize);
        self.tracks.clear();
        self.tracks.resize(maps.tracks.len(), NONE);
        let mut end = 0;
        for k in [wide, neck].into_iter().chain(planes) {
            if self.tracks[k] == NONE {
                self.tracks[k] = end;
                end += grid.sheet * grid.layers;
            }
        }
        self.vias = end;
        end += grid.sheet;
        if self.bits.len() < end.div_ceil(64) {
            self.bits.resize(end.div_ceil(64), 0);
        }
        let all = maps.tracks.len() * grid.layers;
        let mut squares: Vec<(usize, u32)> = Vec::new();
        for s in spans {
            let (map, row) = (s.map as usize, s.row as usize);
            let (start, layer) = match () {
                _ if map >= all && map - all == via => (self.vias, 0),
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
                squares.extend(across.map(|i| (2, i)));
            } else {
                let k = map / grid.layers;
                squares.extend(across.clone().filter(|_| k == wide).map(|i| (0, i)));
                squares.extend(across.filter(|_| k == neck).map(|i| (1, i)));
            }
        }
        for &(map, i) in &maps.squares_of[net as usize] {
            let map = map as usize;
            if map == maps.tracks.len() + via {
                squares.push((2, i));
            }
            squares.extend([(0, wide), (1, neck)].iter().filter(|s| s.1 == map).map(|s| (s.0, i)));
        }
        squares.sort_unstable();
        squares.dedup();
        for (list, size) in self.rough.iter_mut().zip([grid.layers, grid.layers, 1]) {
            let size = size * grid.square_rows * grid.square_columns;
            if list.len() != size {
                list.clear();
                list.resize(size, SAME);
            }
        }
        for &(slot, i) in &squares {
            let (cells, start) = match slot {
                0 => (&maps.tracks[wide].cells, self.tracks[wide]),
                1 => (&maps.tracks[neck].cells, self.tracks[neck]),
                _ => (&maps.vias[via].cells, self.vias),
            };
            let mut least = SHUT;
            grid.in_square(i as usize, |cell| {
                let owner = cells[cell] & BLOCKED;
                if owner == FREE || owner == net {
                    least = least.min(self.others(cells[cell], start + cell).min(MOST_COUNTED) as u8);
                }
            });
            self.rough[slot][i as usize] = least;
        }
        self.changed = squares;
    }

    pub fn clear(&mut self) {
        for (from, to) in self.marked.drain(..) {
            fill(&mut self.bits, from, to, false);
        }
        for (slot, i) in self.changed.drain(..) {
            self.rough[slot][i as usize] = SAME;
        }
    }

    /// Where the bits of a map of tracks start.
    pub fn of_tracks(&self, map: usize) -> usize {
        self.tracks[map]
    }

    pub fn of_vias(&self) -> usize {
        self.vias
    }

    /// How many other nets are in the way in a cell, given its bit.
    #[inline]
    pub fn others(&self, cell: u32, bit: usize) -> u32 {
        let all = cell >> USE_BITS;
        if all == 0 { 0 } else { all - (self.bits[bit / 64] >> (bit % 64) & 1) as u32 }
    }

    /// The least of the others in a square: of the wide tracks, the thin ones or the vias.
    #[inline]
    pub fn in_square(&self, slot: usize, i: usize, of_all: &[u8]) -> u8 {
        match self.rough[slot][i] {
            SAME => of_all[i],
            own => own,
        }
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
