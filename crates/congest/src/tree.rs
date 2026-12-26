//! The shortest tree of straight connections between the pins of a net.

use crate::Pin;

/// The length of a track that only runs straight and diagonally, in micrometres.
#[inline]
pub fn length(dx: i32, dy: i32) -> i32 {
    let (dx, dy) = (dx.abs(), dy.abs());
    let (long, short) = (dx.max(dy), dx.min(dy));
    // 0.4142 is the root of 2, less 1. The small part keeps the product in range.
    long + short / 1024 * 424 + short % 1024 * 424 / 1024
}

/// Trees of so many pins are not built anew when a few pins move. In them, connections of the same
/// length are told apart by their pins, so that there is only one shortest tree, whatever the way to
/// it was.
pub const LARGE: usize = 24;

/// A connection: its length and then its two pins, so that comparing it compares the length first.
type Link = u64;

/// So many pins fit into a [`Link`].
const MOST: usize = 1 << 16;

fn ends(l: Link) -> (usize, usize) {
    ((l >> 16) as usize % MOST, l as usize % MOST)
}

/// Room for the work, so that it is not asked for again each time.
#[derive(Clone, Debug, Default)]
pub struct Builder {
    large: Large,
    x: Vec<i32>,
    y: Vec<i32>,
    /// How far each pin is from the tree. -1 when it is part of it.
    far: Vec<i32>,
    near: Vec<u32>,
}

impl Builder {
    /// Finds for each pin the one it is connected to on the way to the first pin.
    pub fn build<'a>(&mut self, pins: impl Iterator<Item = &'a Pin>, parents: &mut [u32]) {
        self.x.clear();
        self.y.clear();
        for p in pins {
            self.x.push(p.at.x / 1000);
            self.y.push(p.at.y / 1000);
        }
        let n = self.x.len();
        parents[0] = 0;
        if (LARGE..MOST).contains(&n) {
            self.large.build(&self.x, &self.y, parents);
            return;
        }
        if n == 2 {
            parents[1] = 0;
            return;
        }
        self.far.clear();
        self.far.resize(n, i32::MAX);
        self.near.clear();
        self.near.resize(n, 0);
        let mut last = 0;
        self.far[0] = -1;
        for _ in 1..n {
            let (x, y) = (self.x[last], self.y[last]);
            let places = self.x.iter().zip(&self.y);
            for ((far, near), (&px, &py)) in self.far.iter_mut().zip(&mut self.near).zip(places) {
                let d = length(px - x, py - y);
                let closer = d < *far;
                *far = if closer { d } else { *far };
                *near = if closer { last as u32 } else { *near };
            }
            let (mut best, mut next) = (i32::MAX, 0);
            for (i, &far) in self.far.iter().enumerate() {
                if far >= 0 && far < best {
                    (best, next) = (far, i);
                }
            }
            parents[next] = self.near[next];
            self.far[next] = -1;
            last = next;
        }
    }

    /// The same after a few of the pins moved, from what the tree was before. `moved` holds their
    /// places.
    pub fn update<'a>(&mut self, pins: impl Iterator<Item = &'a Pin>, moved: &[u32], old: &[u32], parents: &mut [u32]) {
        let n = old.len();
        if !(LARGE..MOST).contains(&n) || moved.len() * 6 > n || old[1] == u32::MAX {
            return self.build(pins, parents);
        }
        self.x.clear();
        self.y.clear();
        for p in pins {
            self.x.push(p.at.x / 1000);
            self.y.push(p.at.y / 1000);
        }
        self.large.update(&self.x, &self.y, moved, old, parents);
    }
}

/// For nets with many pins.
#[derive(Clone, Debug, Default)]
struct Large {
    links: Vec<Link>,
    far: Vec<Link>,
    /// The part of the tree that each pin is in, or `OUT` if it is in none.
    label: Vec<u32>,
    /// Where the neighbours of each pin start in `beside`.
    starts: Vec<u32>,
    beside: Vec<u32>,
    order: Vec<u32>,
    up: Vec<u32>,
}

const OUT: u32 = u32::MAX;

impl Large {
    fn link(x: &[i32], y: &[i32], a: usize, b: usize) -> Link {
        let far = length(x[a] - x[b], y[a] - y[b]) as u64;
        far << 32 | (a.min(b) as u64) << 16 | a.max(b) as u64
    }

    fn build(&mut self, x: &[i32], y: &[i32], parents: &mut [u32]) {
        let n = x.len();
        self.far.clear();
        self.far.resize(n, Link::MAX);
        self.links.clear();
        let mut last = 0;
        self.label.clear();
        self.label.resize(n, OUT);
        for _ in 1..n {
            self.label[last] = 0;
            let (mut best, mut next) = (Link::MAX, 0);
            for i in (0..n).filter(|&i| self.label[i] == OUT) {
                self.far[i] = self.far[i].min(Large::link(x, y, last, i));
                if self.far[i] < best {
                    (best, next) = (self.far[i], i);
                }
            }
            self.links.push(best);
            last = next;
        }
        self.label[last] = 0;
        self.walk(0);
        parents.copy_from_slice(&self.up);
    }

    fn update(&mut self, x: &[i32], y: &[i32], moved: &[u32], old: &[u32], parents: &mut [u32]) {
        let n = x.len();
        self.label.clear();
        self.label.resize(n, 0);
        moved.iter().for_each(|&m| self.label[m as usize] = OUT);
        // What is left without the pins that moved belongs to the shortest tree of the others.
        self.links.clear();
        for i in 1..n {
            let p = old[i] as usize;
            if self.label[i] != OUT && self.label[p] != OUT {
                self.links.push(Large::link(x, y, i, p));
            }
        }
        self.join_parts(x, y, n - moved.len());
        for &m in moved {
            self.insert(x, y, m as usize);
        }
        self.walk(0);
        parents.copy_from_slice(&self.up);
    }

    /// Joins the parts of a tree with the shortest connections between them.
    fn join_parts(&mut self, x: &[i32], y: &[i32], count: usize) {
        if self.links.len() + 1 == count {
            return;
        }
        let n = x.len();
        // The parts, each with its pins one after the other.
        self.index(n);
        let mut parts: Vec<Vec<u32>> = Vec::new();
        let mut seen: Vec<u32> = vec![OUT; n];
        for i in 0..n {
            if self.label[i] == OUT || seen[i] != OUT {
                continue;
            }
            let part = parts.len() as u32;
            let mut own = vec![i as u32];
            seen[i] = part;
            let mut k = 0;
            while k < own.len() {
                let at = own[k] as usize;
                k += 1;
                for &b in &self.beside[self.starts[at] as usize..self.starts[at + 1] as usize] {
                    if seen[b as usize] == OUT {
                        seen[b as usize] = part;
                        own.push(b);
                    }
                }
            }
            parts.push(own);
        }
        // The shortest connection out of any part belongs to the tree, and small parts have few pins.
        for _ in 1..parts.len() {
            let is_part = |p: &(usize, &Vec<u32>)| !p.1.is_empty();
            let Some((small, _)) = parts.iter().enumerate().filter(is_part).min_by_key(|p| p.1.len()) else { return };
            let own = std::mem::take(&mut parts[small]);
            let mut best = Link::MAX;
            for &a in &own {
                for (b, &part) in seen.iter().enumerate() {
                    if part != OUT && part != small as u32 {
                        best = best.min(Large::link(x, y, a as usize, b));
                    }
                }
            }
            self.links.push(best);
            let (a, b) = ends(best);
            let other = if seen[a] == small as u32 { seen[b] } else { seen[a] };
            own.iter().for_each(|&i| seen[i as usize] = other);
            parts[other as usize].extend(own);
        }
    }

    /// Adds a pin to the tree. Each connection of the tree and each one to the new pin would close a
    /// ring, of which the longest goes.
    fn insert(&mut self, x: &[i32], y: &[i32], pin: usize) {
        let root = self.label.iter().position(|&l| l != OUT).unwrap_or(0);
        self.walk(root);
        self.far.clear();
        self.far.resize(x.len(), Link::MAX);
        for &i in &self.order {
            self.far[i as usize] = Large::link(x, y, i as usize, pin);
        }
        self.links.clear();
        for &i in self.order[1..].iter().rev() {
            let (i, up) = (i as usize, self.up[i as usize] as usize);
            let own = Large::link(x, y, i, up);
            self.links.push(self.far[i].min(own));
            self.far[up] = self.far[up].min(self.far[i].max(own));
        }
        self.links.push(self.far[root]);
        self.label[pin] = 0;
    }

    /// Lists the neighbours of each pin.
    fn index(&mut self, n: usize) {
        self.starts.clear();
        self.starts.resize(n + 2, 0);
        for &l in &self.links {
            let (a, b) = ends(l);
            self.starts[a + 2] += 1;
            self.starts[b + 2] += 1;
        }
        for i in 2..n + 2 {
            self.starts[i] += self.starts[i - 1];
        }
        self.beside.clear();
        self.beside.resize(self.links.len() * 2, 0);
        for &l in &self.links {
            let (a, b) = ends(l);
            for (from, to) in [(a, b), (b, a)] {
                self.beside[self.starts[from + 1] as usize] = to as u32;
                self.starts[from + 1] += 1;
            }
        }
    }

    /// Goes through the tree from one pin, and notes the order and the way back.
    fn walk(&mut self, root: usize) {
        let n = self.label.len();
        self.index(n);
        self.up.clear();
        self.up.resize(n, OUT);
        self.up[root] = root as u32;
        self.order.clear();
        self.order.push(root as u32);
        let mut k = 0;
        while k < self.order.len() {
            let at = self.order[k] as usize;
            k += 1;
            for &b in &self.beside[self.starts[at] as usize..self.starts[at + 1] as usize] {
                if self.up[b as usize] == OUT {
                    self.up[b as usize] = at as u32;
                    self.order.push(b);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    #[test]
    fn moving_pins_finds_the_same_tree_as_building_it_anew() {
        let mut seed = 7u64;
        let mut dice = |end: i32| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) % end as u64) as i32
        };
        for n in [LARGE, 40, 150] {
            // Few different places, so that many connections are equally long.
            let mut place = || pt(dice(12) * 1_000_000, dice(12) * 1_000_000);
            let pin = |at| Pin { net: Some(0), at, half: (0, 0), layers: 1 };
            let mut pins: Vec<Pin> = (0..n).map(|_| pin(place())).collect();
            let (mut a, mut b) = (Builder::default(), Builder::default());
            let mut tree = vec![0; n];
            a.build(pins.iter(), &mut tree);
            for round in 0..300 {
                let moved: Vec<u32> = (0..1 + round % 4).map(|k| (round * 7 + k * 5) as u32 % n as u32).collect();
                moved.iter().for_each(|&m| pins[m as usize] = pin(place()));
                let (mut new, mut fresh) = (vec![0; n], vec![0; n]);
                a.update(pins.iter(), &moved, &tree, &mut new);
                b.build(pins.iter(), &mut fresh);
                assert_eq!(new, fresh, "{n} pins, round {round}");
                tree = new;
            }
        }
    }
}
