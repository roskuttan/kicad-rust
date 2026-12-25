//! What is where on the grid, and ways for wires through it. A way never touches the wires or
//! ends of others, so nothing gets connected that was not. It can cross them, for a price.

use crate::model::{Cell, STEP, WAYS};
use crate::picture::What;
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

/// What makes a wire hard to read. One step costs 2.
const LENGTH: i32 = 2;
pub const BEND: i32 = 8;
pub const CROSSING: i32 = 14;
/// Three ways at one place.
pub const FORK: i32 = 6;
/// Four ways at one place, which look like a crossing.
pub const CROSS_FORK: i32 = 24;
/// Leaving a pin another way than it points.
pub const SIDEWAYS: i32 = 16;
/// For each step through a text, a pin or a body.
pub const ON_TEXT: i32 = 14;
pub const ON_PIN: i32 = 30;
pub const ON_BODY: i32 = 50;

/// How far a way may lead around at first.
const AROUND: i32 = 12;

/// The wire of another net, or an end that no wire may touch.
const NOBODY: u16 = 0;
const BLOCKED: u16 = u16::MAX;

/// The wires of one net: for each place, a bit for each way in which a wire leaves it.
pub type Tree = HashMap<Cell, u8, Quick>;

pub type Quick = std::hash::BuildHasherDefault<Mix>;

/// Mixes the two numbers of a place, which is all that is ever hashed here.
#[derive(Default, Clone, Copy)]
pub struct Mix(u64);

impl std::hash::Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }

    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|b| self.write_i32((*b).into()));
    }

    fn write_i32(&mut self, v: i32) {
        self.0 = (self.0.rotate_left(24) ^ u64::from(v as u32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

pub type Cells = HashSet<Cell, Quick>;
/// The ends of a net, and the way out of each.
pub type Outs = HashMap<Cell, Option<usize>, Quick>;

/// How hard a net is to read.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Cost {
    pub length: i32,
    /// Bends and forks.
    pub shape: i32,
    /// What is really wrong: crossings, and wires through texts and parts.
    pub faults: i32,
}

impl Cost {
    pub fn all(self) -> i32 {
        self.length + self.shape + self.faults
    }

    /// Everything a better place could change.
    pub fn trouble(self) -> i32 {
        self.shape + self.faults
    }
}

impl std::ops::AddAssign for Cost {
    fn add_assign(&mut self, o: Cost) {
        self.length += o.length;
        self.shape += o.shape;
        self.faults += o.faults;
    }
}

pub struct Grid {
    pub origin: Pt,
    pub size: Cell,
    /// By direction, level and upright, the wire from each place to the next.
    wires: [Vec<u16>; 2],
    /// Which net bends, forks or ends here.
    nodes: Vec<u16>,
    /// The same for the ends on groups, which move with those. Several can be at one place.
    ends: Vec<u16>,
    end_count: Vec<u8>,
    /// What texts and bodies add to the price of the step to the next place.
    price: [Vec<i32>; 2],
    /// The rule areas that each step is in, one bit for each.
    areas: [Vec<u32>; 2],
    /// Those that the wires of a joint have to be in, and may be in.
    pub allowed: Vec<u32>,
    /// For searching: the lowest price so far and where it came from, by place and way.
    best: Vec<i32>,
    from: Vec<u32>,
    touched: Vec<u32>,
    /// Whether to look for ways on the whole page if there is none nearby.
    pub wide: bool,
}

/// An end of a net, and the way out of its part.
pub type Target = (Cell, Option<usize>);

pub fn price_of(what: What) -> i32 {
    match what {
        What::Body => ON_BODY,
        What::Pin => ON_PIN,
        _ => ON_TEXT,
    }
}

/// The part of an area that a wire must not go through. Around it, a bit of touching is not seen.
pub fn core(what: What, r: Rect) -> Rect {
    let hair = MM / 4;
    match what {
        What::Body => r.grown(-hair),
        // The end of a pin is where wires begin.
        What::Pin if r.size().0 > r.size().1 => {
            Rect { min: r.min + pt(hair, 0), max: r.max - pt(hair, 0) }
        }
        What::Pin => Rect { min: r.min + pt(0, hair), max: r.max - pt(0, hair) },
        _ => r.grown(-hair / 2),
    }
}

impl Grid {
    pub fn new(origin: Pt, size: Cell) -> Grid {
        let n = (size.x * size.y) as usize;
        Grid {
            origin,
            size,
            wires: [vec![NOBODY; n], vec![NOBODY; n]],
            nodes: vec![NOBODY; n],
            ends: vec![NOBODY; n],
            end_count: vec![0; n],
            price: [vec![0; n], vec![0; n]],
            areas: [vec![0; n], vec![0; n]],
            allowed: Vec::new(),
            best: vec![i32::MAX; n * 4],
            from: vec![u32::MAX; n * 4],
            touched: Vec::new(),
            wide: false,
        }
    }

    pub fn has(&self, c: Cell) -> bool {
        (0..self.size.x).contains(&c.x) && (0..self.size.y).contains(&c.y)
    }

    fn at(&self, c: Cell) -> usize {
        (c.y * self.size.x + c.x) as usize
    }

    fn cell(&self, i: usize) -> Cell {
        Cell { x: i as i32 % self.size.x, y: i as i32 / self.size.x }
    }

    /// The direction and the place of the step from `c` in one of the four ways.
    fn edge(&self, c: Cell, way: usize) -> Option<(usize, usize)> {
        let to = c.step(way);
        if !self.has(c) || !self.has(to) {
            return None;
        }
        Some((way % 2, self.at(if way < 2 { c } else { to })))
    }

    /// Calls `f` with every step that goes through an area.
    fn steps_in(&self, r: &Rect, mut f: impl FnMut(usize, usize)) {
        if r.is_empty() {
            return;
        }
        let up = |v: Nm, o: Nm| (v - o).div_euclid(STEP) + 1;
        let below = |v: Nm, o: Nm| (v - o - 1).div_euclid(STEP);
        // Places strictly inside, and steps that reach inside.
        let (x0, x1) = (up(r.min.x, self.origin.x), below(r.max.x, self.origin.x));
        let (y0, y1) = (up(r.min.y, self.origin.y), below(r.max.y, self.origin.y));
        let (w, h) = (self.size.x, self.size.y);
        for y in y0.max(0)..=y1.min(h - 1) {
            for x in (x0 - 1).max(0)..=x1.min(w - 2) {
                f(0, (y * w + x) as usize);
            }
        }
        for y in (y0 - 1).max(0)..=y1.min(h - 2) {
            for x in x0.max(0)..=x1.min(w - 1) {
                f(1, (y * w + x) as usize);
            }
        }
    }

    pub fn put_room(&mut self, what: What, area: Rect, sign: i32) {
        let mut all = Vec::new();
        self.steps_in(&core(what, area), |k, i| all.push((k, i)));
        for (k, i) in all {
            self.price[k][i] += sign * price_of(what);
        }
    }

    /// Marks an area whose rules hold for everything in it.
    pub fn put_rule_area(&mut self, k: usize, area: Rect) {
        let mut all = Vec::new();
        self.steps_in(&area.grown(1), |k, i| all.push((k, i)));
        for (d, i) in all {
            self.areas[d][i] |= 1 << (k % 32);
        }
    }

    /// The rule areas that wires are in.
    pub fn areas_of(&self, tree: &Tree) -> u32 {
        let mut all = 0;
        for (&c, &ways) in tree {
            for w in (0..2).filter(|w| ways & (1 << w) != 0) {
                all |= self.edge(c, w).map_or(0, |(k, e)| self.areas[k][e]);
            }
        }
        all
    }

    /// The price of the wires of others in an area.
    pub fn wires_in(&self, what: What, area: Rect, own: &[usize]) -> i32 {
        let mut n = 0;
        self.steps_in(&core(what, area), |k, i| {
            let w = self.wires[k][i];
            n += i32::from(w != NOBODY && !(w != BLOCKED && own.contains(&(w as usize - 1))));
        });
        n * price_of(what)
    }

    pub fn put_end(&mut self, c: Cell, joint: Option<usize>) {
        let i = self.at(c);
        self.ends[i] = joint.map_or(BLOCKED, |j| j as u16 + 1);
        self.end_count[i] += 1;
    }

    pub fn lift_end(&mut self, c: Cell) {
        let i = self.at(c);
        self.end_count[i] -= 1;
        if self.end_count[i] == 0 {
            self.ends[i] = NOBODY;
        }
    }

    /// Whether an end can be put here without touching something else.
    pub fn is_free(&self, c: Cell, joint: Option<usize>) -> bool {
        if !self.has(c) {
            return false;
        }
        let i = self.at(c);
        let own = joint.map(|j| j as u16 + 1);
        let fits = |v: u16| v == NOBODY || Some(v) == own;
        // Ends without a wire must not lie on each other either.
        let ends = self.end_count[i] == 0 || (own.is_some() && Some(self.ends[i]) == own);
        ends && fits(self.nodes[i])
            && (0..4).all(|w| self.edge(c, w).is_none_or(|(k, e)| fits(self.wires[k][e])))
    }

    pub fn put_line(&mut self, [a, b]: [Cell; 2]) {
        let way = if a.y == b.y {
            if a.x < b.x { 0 } else { 2 }
        } else if a.y < b.y {
            1
        } else {
            3
        };
        let mut c = a;
        while c != b {
            if let Some((k, e)) = self.edge(c, way) {
                self.wires[k][e] = BLOCKED;
            }
            c = c.step(way);
        }
        for p in [a, b] {
            if self.has(p) {
                let i = self.at(p);
                self.nodes[i] = BLOCKED;
            }
        }
    }

    pub fn put_tree(&mut self, tree: &Tree, joint: usize) {
        self.mark(tree, NOBODY, joint as u16 + 1);
    }

    pub fn lift_tree(&mut self, tree: &Tree, joint: usize) {
        self.mark(tree, joint as u16 + 1, NOBODY);
    }

    fn mark(&mut self, tree: &Tree, old: u16, new: u16) {
        for (&c, &ways) in tree {
            for w in (0..2).filter(|w| ways & (1 << w) != 0) {
                if let Some((k, e)) = self.edge(c, w)
                    && self.wires[k][e] == old
                {
                    self.wires[k][e] = new;
                }
            }
            if ways != 0b0101 && ways != 0b1010 {
                let i = self.at(c);
                if self.nodes[i] == old {
                    self.nodes[i] = new;
                }
            }
        }
    }

    /// Whether the wire of another net passes here across this way.
    fn crossed(&self, c: Cell, way: usize, own: u16) -> bool {
        [way + 1, way + 3].iter().any(|w| {
            self.edge(c, w % 4)
                .is_some_and(|(k, e)| self.wires[k][e] != NOBODY && self.wires[k][e] != own)
        })
    }

    fn is_blocked(&self, c: Cell, own: u16) -> bool {
        let i = self.at(c);
        let other = |v: u16| v != NOBODY && v != own;
        other(self.nodes[i]) || other(self.ends[i])
    }

    /// Whether a tree touches nothing else, as when it was moved.
    pub fn fits(&self, tree: &Tree, joint: usize) -> bool {
        let own = joint as u16 + 1;
        if self.areas_of(tree) != self.allowed.get(joint).copied().unwrap_or(0) {
            return false;
        }
        tree.iter().all(|(&c, &ways)| {
            if !self.has(c) || self.is_blocked(c, own) {
                return false;
            }
            let straight = ways == 0b0101 || ways == 0b1010;
            let way = if ways & 1 != 0 { 0 } else { 1 };
            let free = (0..4).filter(|w| ways & (1 << w) != 0).all(|w| {
                self.edge(c, w)
                    .is_some_and(|(k, e)| self.wires[k][e] == NOBODY || self.wires[k][e] == own)
            });
            free && (straight || !(self.crossed(c, way, own) || self.crossed(c, way + 1, own)))
        })
    }

    /// How hard a net is to read as it is drawn.
    pub fn cost(&self, tree: &Tree, targets: &[Target], joint: usize) -> Cost {
        let own = joint as u16 + 1;
        let mut sum = Cost::default();
        for (&c, &ways) in tree {
            for w in (0..2).filter(|w| ways & (1 << w) != 0) {
                if let Some((k, e)) = self.edge(c, w) {
                    sum.length += LENGTH;
                    sum.faults += self.price[k][e];
                }
            }
            match ways.count_ones() {
                2 if ways == 0b0101 || ways == 0b1010 => {
                    let way = if ways & 1 != 0 { 0 } else { 1 };
                    if self.crossed(c, way, own) {
                        sum.faults += CROSSING;
                    }
                }
                2 => sum.shape += BEND,
                3 => sum.shape += FORK,
                4 => sum.faults += CROSS_FORK,
                _ => {}
            }
        }
        for (c, out) in targets {
            let ways = tree.get(c).copied().unwrap_or(0);
            if let Some(out) = out
                && ways.count_ones() == 1
                && ways & (1 << out) == 0
            {
                sum.shape += SIDEWAYS;
            }
        }
        sum
    }

    /// Joins what is there of a net with all of its ends. `None` if there is no way.
    pub fn connect(&mut self, tree: &mut Tree, targets: &[Target], joint: usize) -> Option<()> {
        let outs: Outs = targets.iter().copied().collect();
        for (c, _) in targets {
            tree.entry(*c).or_default();
        }
        loop {
            let pieces = pieces(tree);
            if pieces.len() < 2 {
                break;
            }
            // The smallest one looks for the next.
            let start = pieces.iter().min_by_key(|p| (p.len(), p[0]))?;
            let way = self.search(tree, start, &outs, joint)?;
            for w in way.windows(2) {
                let k = (0..4).find(|&k| w[0].step(k) == w[1])?;
                *tree.entry(w[0]).or_default() |= 1 << k;
                *tree.entry(w[1]).or_default() |= 1 << ((k + 2) % 4);
            }
        }
        prune(tree, &outs);
        (self.areas_of(tree) == self.allowed.get(joint).copied().unwrap_or(0)).then_some(())
    }

    fn search(
        &mut self,
        tree: &Tree,
        start: &[Cell],
        outs: &Outs,
        joint: usize,
    ) -> Option<Vec<Cell>> {
        let own: Cells = start.iter().copied().collect();
        let goals: Vec<Cell> = tree.keys().filter(|c| !own.contains(c)).copied().collect();
        let bounds = |all: &mut dyn Iterator<Item = &Cell>| {
            all.fold(
                (Cell { x: i32::MAX, y: i32::MAX }, Cell { x: i32::MIN, y: i32::MIN }),
                |(a, b), c| {
                    (
                        Cell { x: a.x.min(c.x), y: a.y.min(c.y) },
                        Cell { x: b.x.max(c.x), y: b.y.max(c.y) },
                    )
                },
            )
        };
        let (a, b) = bounds(&mut own.iter().chain(&goals));
        let near = (a - Cell { x: AROUND, y: AROUND }, b + Cell { x: AROUND, y: AROUND });
        let whole = (Cell { x: 0, y: 0 }, self.size - Cell { x: 1, y: 1 });
        let goal_box = bounds(&mut goals.iter());
        for room in [near, whole].into_iter().take(1 + usize::from(self.wide)) {
            if let Some(way) = self.search_in(tree, start, outs, joint, room, goal_box) {
                return Some(way);
            }
        }
        None
    }

    fn search_in(
        &mut self,
        tree: &Tree,
        start: &[Cell],
        outs: &Outs,
        joint: usize,
        room: (Cell, Cell),
        goals: (Cell, Cell),
    ) -> Option<Vec<Cell>> {
        for i in self.touched.drain(..) {
            self.best[i as usize] = i32::MAX;
            self.from[i as usize] = u32::MAX;
        }
        let own = joint as u16 + 1;
        let allowed = self.allowed.get(joint).copied().unwrap_or(0);
        let own_cells: Cells = start.iter().copied().collect();
        // What it costs to add a wire at a place of the net, going this way.
        let joining = |c: Cell, way: usize| {
            let ways = tree.get(&c).copied().unwrap_or(0);
            match ways.count_ones() {
                0 => match outs.get(&c) {
                    Some(Some(out)) if *out != way => SIDEWAYS,
                    _ => 0,
                },
                1 if ways == 1 << ((way + 2) % 4) => 0,
                1 => BEND,
                2 => FORK,
                _ => CROSS_FORK,
            }
        };
        let left = |c: Cell| {
            let dx = (goals.0.x - c.x).max(c.x - goals.1.x).max(0);
            let dy = (goals.0.y - c.y).max(c.y - goals.1.y).max(0);
            (dx + dy) * LENGTH
        };
        let mut open = BinaryHeap::new();
        for &c in start {
            if !self.has(c) || self.is_blocked(c, own) {
                continue;
            }
            let ways = tree.get(&c).copied().unwrap_or(0);
            for way in (0..4).filter(|w| ways & (1 << w) == 0) {
                if self.crossed(c, way, own) || self.crossed(c, way + 1, own) {
                    continue;
                }
                let s = self.at(c) * 4 + way;
                let price = joining(c, way);
                self.best[s] = price;
                self.touched.push(s as u32);
                open.push(Reverse((price + left(c), s)));
            }
        }
        let mut end = None;
        while let Some(Reverse((guess, s))) = open.pop() {
            let (c, way) = (self.cell(s / 4), s % 4);
            let price = self.best[s];
            if guess > price + left(c) {
                continue;
            }
            // The last step into the net was paid when it was taken.
            if tree.contains_key(&c) && !own_cells.contains(&c) {
                end = Some(s);
                break;
            }
            let is_start = self.from[s] == u32::MAX;
            let across = !is_start && self.crossed(c, way, own);
            for next_way in 0..4 {
                if next_way == (way + 2) % 4 || (next_way != way && (is_start || across)) {
                    continue;
                }
                let to = c.step(next_way);
                let Some((k, e)) = self.edge(c, next_way) else { continue };
                let inside =
                    room.0.x <= to.x && to.x <= room.1.x && room.0.y <= to.y && to.y <= room.1.y;
                if !inside || own_cells.contains(&to) || self.is_blocked(to, own) {
                    continue;
                }
                if self.wires[k][e] != NOBODY && self.wires[k][e] != own
                    || self.areas[k][e] & !allowed != 0
                {
                    continue;
                }
                let mut new = price + LENGTH + self.price[k][e];
                if next_way != way {
                    new += BEND;
                }
                let crossing = self.crossed(to, next_way, own);
                if crossing {
                    new += CROSSING;
                }
                if tree.contains_key(&to) {
                    let back = (next_way + 2) % 4;
                    // On a wire of others, nothing can join.
                    if crossing || self.crossed(to, next_way + 1, own) {
                        continue;
                    }
                    new += joining(to, back);
                }
                let there = self.at(to) * 4 + next_way;
                if new < self.best[there] {
                    self.best[there] = new;
                    self.from[there] = s as u32;
                    self.touched.push(there as u32);
                    open.push(Reverse((new + left(to), there)));
                }
            }
        }
        let mut s = end?;
        let mut way = vec![self.cell(s / 4)];
        while self.from[s] != u32::MAX {
            s = self.from[s] as usize;
            way.push(self.cell(s / 4));
        }
        way.reverse();
        Some(way)
    }
}

/// The parts of a net that hang together, each sorted.
pub fn pieces(tree: &Tree) -> Vec<Vec<Cell>> {
    let mut seen: Cells = Cells::default();
    let mut all: Vec<Cell> = tree.keys().copied().collect();
    all.sort_unstable();
    let mut out = Vec::new();
    for c in all {
        if !seen.insert(c) {
            continue;
        }
        let mut piece = vec![c];
        let mut i = 0;
        while i < piece.len() {
            let c = piece[i];
            i += 1;
            for w in (0..4).filter(|w| tree[&c] & (1 << w) != 0) {
                let to = c.step(w);
                if tree.contains_key(&to) && seen.insert(to) {
                    piece.push(to);
                }
            }
        }
        piece.sort_unstable();
        out.push(piece);
    }
    out
}

/// Takes away wires that end nowhere.
pub fn prune(tree: &mut Tree, outs: &Outs) {
    let mut open: Vec<Cell> = tree.keys().copied().collect();
    while let Some(c) = open.pop() {
        let Some(&ways) = tree.get(&c) else { continue };
        if outs.contains_key(&c) || ways.count_ones() > 1 {
            continue;
        }
        tree.remove(&c);
        if ways != 0 {
            let w = ways.trailing_zeros() as usize;
            let to = c.step(w);
            if let Some(m) = tree.get_mut(&to) {
                *m &= !(1 << ((w + 2) % 4));
                open.push(to);
            }
        }
    }
}

/// Takes the wire at an end away, up to the next fork or end.
pub fn cut(tree: &mut Tree, at: Cell, others: &Cells) {
    let Some(ways) = tree.remove(&at) else { return };
    for w in (0..4).filter(|w| ways & (1 << w) != 0) {
        let (mut c, mut from) = (at.step(w), (w + 2) % 4);
        while let Some(m) = tree.get_mut(&c) {
            *m &= !(1 << from);
            if others.contains(&c) || m.count_ones() != 1 {
                break;
            }
            let next = m.trailing_zeros() as usize;
            tree.remove(&c);
            (c, from) = (c.step(next), (next + 2) % 4);
        }
    }
}

/// The straight lines of a net, broken where it forks and at its ends.
pub fn lines(tree: &Tree, ends: &Cells) -> Vec<[Cell; 2]> {
    let stops = |c: Cell| {
        let ways = tree.get(&c).copied().unwrap_or(0);
        ends.contains(&c) || (ways != 0b0101 && ways != 0b1010)
    };
    let mut out = Vec::new();
    for (&c, &ways) in tree.iter().filter(|(c, _)| stops(**c)) {
        for w in (0..2).filter(|w| ways & (1 << w) != 0) {
            let mut to = c.step(w);
            while !stops(to) {
                to = to.step(w);
            }
            out.push([c, to]);
        }
    }
    out.sort_unstable();
    out
}

/// The net that these lines make.
pub fn tree_of(lines: &[[Cell; 2]]) -> Tree {
    let mut tree = Tree::default();
    for &[a, b] in lines {
        let d = b - a;
        let Some(way) = WAYS.iter().position(|w| (w.x, w.y) == (d.x.signum(), d.y.signum())) else {
            continue;
        };
        let mut c = a;
        while c != b {
            *tree.entry(c).or_default() |= 1 << way;
            c = c.step(way);
            *tree.entry(c).or_default() |= 1 << ((way + 2) % 4);
        }
    }
    tree
}
