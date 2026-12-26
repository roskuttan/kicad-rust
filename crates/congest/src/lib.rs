//! A quick estimate of how well the parts of a board can be connected where they stand: how much
//! track and how many vias it takes, and where there is more track than room.
//!
//! Nothing is routed. Each net becomes a tree of straight connections, and each connection takes
//! room in all cells of a coarse grid that it may pass. [`Estimate::try_move`] only works on the
//! nets of the pins that move, so placement can ask millions of times. All sums are whole numbers:
//! taking a move back restores the estimate exactly, and the same input gives the same answer.

mod grid;
mod tree;

pub use grid::Grid;

use ecad_geom::{Nm, Pt, Rect};
use grid::Load;

/// What there is to connect.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    /// The board's edge and its cutouts, in any order. A point is on the board when it is inside
    /// an odd number of them.
    pub outline: Vec<Vec<Pt>>,
    /// Copper layers that tracks can use.
    pub layers: u32,
    pub nets: Vec<Net>,
    pub pins: Vec<Pin>,
    /// Where tracks cannot go and that does not move.
    pub blocks: Vec<Block>,
}

#[derive(Clone, Copy, Debug)]
pub struct Net {
    /// Track width plus clearance.
    pub pitch: Nm,
    /// It has a plane or a fill, so its pins need a via at most, and no track.
    pub plane: bool,
    /// How much more a millimetre of it counts than one of other nets, in percent.
    pub extra: u32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pin {
    /// Its place in [`Layout::nets`].
    pub net: Option<u32>,
    pub at: Pt,
    /// Half the width and height of the pad, as it lies on the board.
    pub half: (Nm, Nm),
    /// One bit for each layer with copper of this pin.
    pub layers: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub area: Rect,
    pub layers: u32,
}

/// Where a pin goes. A part that turns also changes the shape of its pads, and one that is flipped
/// their layers.
#[derive(Clone, Copy, Debug)]
pub struct Move {
    pub pin: u32,
    pub at: Pt,
    pub half: (Nm, Nm),
    pub layers: u32,
}

/// How the parts of the estimate make one number.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Weights {
    /// Millimetres of track that a via is worth.
    pub via: f64,
    /// Millimetres of track that one millimetre without room is worth.
    pub overflow: f64,
}

impl Default for Weights {
    fn default() -> Weights {
        Weights { via: 3.0, overflow: 10.0 }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Score {
    /// Millimetres of track.
    pub length: f64,
    /// Millimetres of track for which there is no room.
    pub overflow: f64,
    /// How often tracks would cross if there were only one layer.
    pub crossings: f64,
    /// Vias that pins need because they are on other layers than the rest of their net.
    pub changes: u32,
    /// All expected vias.
    pub vias: f64,
    /// What tracks of nets that should be short count more, in millimetres.
    pub extra: f64,
    /// Everything as millimetres of track. Less is better.
    pub total: f64,
}

/// Part of the crossings that end up as a via. Tracks avoid most of them by going around or by
/// another order.
const VIAS_PER_CROSSING: f64 = 0.35;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Totals {
    /// In micrometres.
    length: i64,
    extra: i64,
    changes: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct NetState {
    /// Where its pins are in `Estimate::order` and `Estimate::parents`.
    start: u32,
    count: u32,
    /// In micrometres.
    length: i64,
}

/// The estimate for a layout, kept up to date while pins move.
#[derive(Clone, Debug)]
pub struct Estimate {
    pub weights: Weights,
    nets: Vec<Net>,
    states: Vec<NetState>,
    pins: Vec<Pin>,
    /// The pins, net by net.
    order: Vec<u32>,
    /// What each of them is connected to on the way to the net's first pin, as a place among the
    /// net's pins.
    parents: Vec<u32>,
    /// The pins as they were before the changes of this try.
    before: Vec<Pin>,
    grid: Grid,
    load: Load,
    sum: Totals,
    /// A typical track with its clearance, to turn missing room into missing track.
    pitch: i64,
    journal: Journal,
    tree: tree::Builder,
    touched: Vec<u32>,
    /// The round in which each net was last touched.
    marks: Vec<u32>,
    /// The round in which each pin last moved.
    moved: Vec<u32>,
    round: u32,
    new: Vec<u32>,
    /// The places of moved pins in their net.
    places: Vec<u32>,
}

/// What it takes to undo the last moves.
#[derive(Clone, Debug, Default)]
struct Journal {
    pins: Vec<(u32, Pin)>,
    nets: Vec<(u32, NetState)>,
    parents: Vec<u32>,
    sum: Option<Totals>,
}

impl Estimate {
    pub fn new(layout: &Layout) -> Estimate {
        let mut counts = vec![0u32; layout.nets.len()];
        for net in layout.pins.iter().filter_map(|p| p.net) {
            counts[net as usize] += 1;
        }
        let mut start = 0;
        let state = |&count: &u32| {
            start += count;
            NetState { start: start - count, count, ..NetState::default() }
        };
        let states: Vec<NetState> = counts.iter().map(state).collect();
        let mut order = vec![0; start as usize];
        let mut next: Vec<u32> = states.iter().map(|s| s.start).collect();
        for (i, pin) in layout.pins.iter().enumerate() {
            if let Some(net) = pin.net {
                order[next[net as usize] as usize] = i as u32;
                next[net as usize] += 1;
            }
        }
        let grid = Grid::new(layout);
        let load = Load::new(&grid);
        let mut pitches: Vec<Nm> = layout.nets.iter().map(|n| n.pitch).collect();
        pitches.sort_unstable();
        let pitch = pitches.get(pitches.len() / 2).copied().unwrap_or(300_000);
        let mut e = Estimate {
            weights: Weights::default(),
            nets: layout.nets.clone(),
            parents: vec![u32::MAX; order.len()],
            marks: vec![0; states.len()],
            states,
            moved: vec![0; layout.pins.len()],
            before: layout.pins.clone(),
            pins: layout.pins.clone(),
            order,
            grid,
            load,
            sum: Totals::default(),
            pitch: (pitch as i64 / 1000).max(1),
            journal: Journal::default(),
            tree: tree::Builder::default(),
            touched: Vec::new(),
            round: 0,
            new: Vec::new(),
            places: Vec::new(),
        };
        for i in 0..e.pins.len() {
            e.load.pad(&e.grid, &e.pins[i], 1);
        }
        for net in 0..e.nets.len() {
            e.connect(net);
        }
        let down = e.pins.iter().map(|p| e.goes_down(p));
        e.sum.changes += down.sum::<i64>();
        e.keep();
        e
    }

    pub fn score(&self) -> Score {
        let length = self.sum.length as f64 / 1000.0;
        let overflow = self.load.over() as f64 / self.pitch as f64 / 1000.0;
        let crossings = self.load.crossings();
        let changes = self.sum.changes as u32;
        let vias = changes as f64 + VIAS_PER_CROSSING * crossings;
        let extra = self.sum.extra as f64 / 1000.0;
        let total = length + extra + self.weights.via * vias + self.weights.overflow * overflow;
        Score { length, overflow, crossings, changes, vias, extra, total }
    }

    /// Moves pins and says what the board is like then. Follow with [`Estimate::keep`] or
    /// [`Estimate::undo`]. Several tries in a row count as one.
    pub fn try_move(&mut self, moves: &[Move]) -> Score {
        self.round += 1;
        self.touched.clear();
        self.journal.sum.get_or_insert(self.sum);
        for m in moves {
            let old = self.pins[m.pin as usize];
            let new = Pin { at: m.at, half: m.half, layers: m.layers, ..old };
            if new == old {
                continue;
            }
            self.journal.pins.push((m.pin, old));
            self.load.pad(&self.grid, &old, -1);
            self.load.pad(&self.grid, &new, 1);
            self.pins[m.pin as usize] = new;
            self.moved[m.pin as usize] = self.round;
            let Some(net) = old.net else { continue };
            if self.nets[net as usize].plane {
                self.sum.changes += self.goes_down(&new) - self.goes_down(&old);
            } else if self.marks[net as usize] != self.round {
                self.marks[net as usize] = self.round;
                self.touched.push(net);
            }
        }
        for i in 0..self.touched.len() {
            self.connect(self.touched[i] as usize);
        }
        for m in moves {
            self.before[m.pin as usize] = self.pins[m.pin as usize];
        }
        self.score()
    }

    /// Makes the moves since the last call final.
    pub fn keep(&mut self) {
        self.journal.pins.clear();
        self.journal.nets.clear();
        self.journal.parents.clear();
        self.journal.sum = None;
        self.load.keep();
    }

    /// Takes back the moves since the last call of [`Estimate::keep`].
    pub fn undo(&mut self) {
        while let Some((pin, old)) = self.journal.pins.pop() {
            self.pins[pin as usize] = old;
            self.before[pin as usize] = old;
        }
        while let Some((net, old)) = self.journal.nets.pop() {
            self.states[net as usize] = old;
            let from = self.journal.parents.len() - old.count as usize;
            let place = old.start as usize..(old.start + old.count) as usize;
            self.parents[place].copy_from_slice(&self.journal.parents[from..]);
            self.journal.parents.truncate(from);
        }
        self.sum = self.journal.sum.take().unwrap_or(self.sum);
        self.load.undo();
    }

    /// The expected length of a net's tracks.
    pub fn net_length(&self, net: u32) -> Nm {
        (self.states[net as usize].length * 1000).min(Nm::MAX as i64) as Nm
    }

    /// The connections of a net, as places in [`Layout::pins`].
    pub fn connections(&self, net: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
        let s = self.states[net as usize];
        let pin = move |i: u32| self.order[(s.start + i) as usize];
        let count = if self.nets[net as usize].plane { 0 } else { s.count };
        (1..count).map(move |i| (pin(self.parents[(s.start + i) as usize]), pin(i)))
    }

    pub fn pin(&self, pin: u32) -> &Pin {
        &self.pins[pin as usize]
    }

    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    /// Millimetres of track that do not fit into a cell of the grid.
    pub fn overflow(&self, column: usize, row: usize) -> f64 {
        self.load.over_in(self.grid.cell(column, row)) as f64 / self.pitch as f64 / 1000.0
    }

    /// How much of a cell's room is taken: 0 is empty, 1 is full, above 1 it does not fit.
    pub fn density(&self, column: usize, row: usize) -> f64 {
        self.load.density(self.grid.cell(column, row))
    }

    /// A pin on one layer goes down to the plane next to it.
    fn goes_down(&self, p: &Pin) -> i64 {
        let plane = p.net.is_some_and(|n| self.nets[n as usize].plane);
        i64::from(plane && p.layers.count_ones() == 1)
    }

    /// Finds the connections of a net anew, and changes only those that are not as before.
    fn connect(&mut self, net: usize) {
        let state = self.states[net];
        let (start, count) = (state.start as usize, state.count as usize);
        if self.nets[net].plane || count < 2 {
            return;
        }
        self.journal.nets.push((net as u32, state));
        self.journal.parents.extend_from_slice(&self.parents[start..start + count]);
        let order = &self.order[start..start + count];
        self.new.resize(count, 0);
        let pins = order.iter().map(|&p| &self.pins[p as usize]);
        if count < tree::LARGE {
            self.tree.build(pins, &mut self.new);
        } else {
            let is_moved = |&i: &u32| self.moved[order[i as usize] as usize] == self.round;
            self.places.clear();
            self.places.extend((0..count as u32).filter(is_moved));
            self.tree.update(pins, &self.places, &self.parents[start..start + count], &mut self.new);
        }
        let (pitch, extra) = (self.nets[net].pitch, i64::from(self.nets[net].extra));
        let (mut length, mut changes) = (0, 0);
        for i in 1..count {
            let (old, new, own) = (self.parents[start + i], self.new[i], order[i] as usize);
            let moved = |place: u32| self.moved[order[place as usize] as usize] == self.round;
            if old == new && !moved(old) && !moved(i as u32) {
                continue;
            }
            if old != u32::MAX {
                let (a, b) = (&self.before[order[old as usize] as usize], &self.before[own]);
                length -= self.load.track(&self.grid, a.at, b.at, pitch, -1);
                changes -= i64::from(a.layers & b.layers == 0);
            }
            let (a, b) = (&self.pins[order[new as usize] as usize], &self.pins[own]);
            length += self.load.track(&self.grid, a.at, b.at, pitch, 1);
            changes += i64::from(a.layers & b.layers == 0);
        }
        self.parents[start..start + count].copy_from_slice(&self.new);
        self.states[net].length += length;
        self.sum.length += length;
        // From the whole length, so that the sum does not depend on the way there.
        self.sum.extra += (state.length + length) * extra / 100 - state.length * extra / 100;
        self.sum.changes += changes;
    }
}

#[cfg(test)]
mod tests;
