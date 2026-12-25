//! Which pins, pieces of planes and wires of a net are connected.

use crate::plane::Islands;
use crate::route::{Router, Wire};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// For numbers of nodes, which are spread well by one multiplication.
#[derive(Default)]
pub struct Spread(u64);

impl Hasher for Spread {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|&b| self.write_u32(b as u32));
    }

    fn write_u32(&mut self, n: u32) {
        self.0 = (self.0 ^ n as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(26);
    }
}

pub type ByNode<T> = HashMap<u32, T, BuildHasherDefault<Spread>>;

/// The parts of a net. They are numbered: first the pins, then the pieces of planes, then the wires,
/// to which more can be added.
pub struct Joined<'a> {
    router: &'a Router<'a>,
    islands: Option<&'a Islands>,
    /// The smallest number that something belongs to, or one on the way to it.
    leaders: Vec<u32>,
    first_island: usize,
    /// The first wire at each node.
    at: ByNode<u32>,
    /// The nodes where pins can be entered.
    ports: Vec<(u32, u32)>,
    /// Where vias are by now, if not at their points of the grid.
    pub moved: Option<&'a ByNode<u32>>,
}

impl<'a> Joined<'a> {
    pub fn new(router: &'a Router<'a>, pins: &[u32], islands: Option<&'a Islands>) -> Joined<'a> {
        let count = pins.len() + islands.map_or(0, |i| i.sizes.len());
        let ports = |(i, &p): (usize, &u32)| router.entries[p as usize].ports.iter().map(move |q| (q.node, i as u32));
        let mut ports: Vec<(u32, u32)> = pins.iter().enumerate().flat_map(ports).collect();
        ports.sort_unstable();
        let leaders = (0..count as u32).collect();
        let mut own = Joined { router, islands, leaders, first_island: pins.len(), at: ByNode::default(), ports, moved: None };
        let mut by_group = HashMap::new();
        for (i, &p) in pins.iter().enumerate() {
            let first = *by_group.entry(router.task.pins[p as usize].group).or_insert(i);
            own.join(first, i);
        }
        let Some(islands) = islands else { return own };
        for k in 0..own.ports.len() {
            let (node, pin) = own.ports[k];
            if let Some(island) = own.island_at(node) {
                own.join(pin as usize, island);
            }
        }
        for (pin, island) in &islands.joined {
            if let Ok(i) = pins.binary_search(pin) {
                own.join(i, own.first_island + *island as usize);
            }
        }
        own
    }

    fn island_at(&self, node: u32) -> Option<usize> {
        let grid = &self.router.maps.grid;
        let (layer, cell) = (node as usize / grid.sheet, node % grid.sheet as u32);
        let cell = self.moved.and_then(|m| m.get(&cell)).copied().unwrap_or(cell);
        let island = self.islands?.at_cell(grid, layer * grid.sheet + cell as usize)?;
        Some(self.first_island + island as usize)
    }

    /// How many things there are.
    pub fn count(&self) -> usize {
        self.leaders.len()
    }

    /// The smallest number of all that is connected with something.
    pub fn of(&mut self, i: usize) -> usize {
        let mut i = i as u32;
        while self.leaders[i as usize] != i {
            let next = self.leaders[self.leaders[i as usize] as usize];
            self.leaders[i as usize] = next;
            i = next;
        }
        i as usize
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.of(a), self.of(b));
        self.leaders[a.max(b)] = a.min(b) as u32;
    }

    pub fn add(&mut self, wire: &Wire) {
        let me = self.leaders.len();
        self.leaders.push(me as u32);
        let (sheet, layers) = (self.router.maps.grid.sheet, self.router.maps.grid.layers);
        wire.nodes.iter().for_each(|&n| self.touch(me, n));
        for s in wire.nodes.windows(2).filter(|s| s[0] as usize / sheet != s[1] as usize / sheet) {
            (0..layers).for_each(|l| self.touch(me, (l * sheet + s[0] as usize % sheet) as u32));
        }
    }

    fn touch(&mut self, me: usize, node: u32) {
        let first = *self.at.entry(node).or_insert(me as u32) as usize;
        if first != me {
            // It has all the others there already.
            self.join(first, me);
            return;
        }
        if let Some(island) = self.island_at(node) {
            self.join(me, island);
        }
        let from = self.ports.partition_point(|p| p.0 < node);
        for k in from..self.ports.len() {
            if self.ports[k].0 != node {
                break;
            }
            self.join(self.ports[k].1 as usize, me);
        }
    }
}
