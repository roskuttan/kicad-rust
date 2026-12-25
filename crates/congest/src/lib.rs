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
    changes: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct NetState {
    /// Where its pins are in `Estimate::order`, and its connections in `Estimate::edges`.
    start: u32,
    count: u32,
    sum: Totals,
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
    /// The connections of each net, as places among the net's pins.
    edges: Vec<(u32, u32)>,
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
    round: u32,
}

/// What it takes to undo the last moves.
#[derive(Clone, Debug, Default)]
struct Journal {
    pins: Vec<(u32, Pin)>,
    nets: Vec<(u32, NetState)>,
    edges: Vec<(u32, u32)>,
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
            edges: vec![(0, 0); order.len()],
            marks: vec![0; states.len()],
            states,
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
        };
        for i in 0..e.pins.len() {
            e.load.pad(&e.grid, &e.pins[i], 1);
        }
        for net in 0..e.nets.len() {
            e.connect(net);
        }
        e.keep();
        e
    }

    pub fn score(&self) -> Score {
        let length = self.sum.length as f64 / 1000.0;
        let overflow = self.load.over() as f64 / self.pitch as f64 / 1000.0;
        let crossings = self.load.crossings();
        let changes = self.sum.changes as u32;
        let vias = changes as f64 + VIAS_PER_CROSSING * crossings;
        let total = length + self.weights.via * vias + self.weights.overflow * overflow;
        Score { length, overflow, crossings, changes, vias, total }
    }

    /// Moves pins and says what the board is like then. Follow with [`Estimate::keep`] or
    /// [`Estimate::undo`]. Several tries in a row count as one.
    pub fn try_move(&mut self, moves: &[Move]) -> Score {
        self.round += 1;
        self.touched.clear();
        for m in moves {
            let old = self.pins[m.pin as usize];
            self.journal.pins.push((m.pin, old));
            self.load.pad(&self.grid, &old, -1);
            let new = Pin { at: m.at, half: m.half, layers: m.layers, ..old };
            self.load.pad(&self.grid, &new, 1);
            if let Some(net) = old.net
                && self.marks[net as usize] != self.round
            {
                self.marks[net as usize] = self.round;
                self.touched.push(net);
            }
        }
        // The old connections go while their pins are still where they were.
        for i in 0..self.touched.len() {
            self.disconnect(self.touched[i] as usize);
        }
        for m in moves {
            let pin = &mut self.pins[m.pin as usize];
            *pin = Pin { at: m.at, half: m.half, layers: m.layers, ..*pin };
        }
        for i in 0..self.touched.len() {
            self.connect(self.touched[i] as usize);
        }
        self.score()
    }

    /// Makes the moves since the last call final.
    pub fn keep(&mut self) {
        self.journal.pins.clear();
        self.journal.nets.clear();
        self.journal.edges.clear();
        self.load.keep();
    }

    /// Takes back the moves since the last call of [`Estimate::keep`].
    pub fn undo(&mut self) {
        while let Some((pin, old)) = self.journal.pins.pop() {
            self.pins[pin as usize] = old;
        }
        while let Some((net, old)) = self.journal.nets.pop() {
            let now = self.states[net as usize].sum;
            self.sum.length += old.sum.length - now.length;
            self.sum.changes += old.sum.changes - now.changes;
            self.states[net as usize] = old;
            let from = self.journal.edges.len() - old.count as usize;
            let place = old.start as usize..(old.start + old.count) as usize;
            self.edges[place].copy_from_slice(&self.journal.edges[from..]);
            self.journal.edges.truncate(from);
        }
        self.load.undo();
    }

    /// The expected length of a net's tracks.
    pub fn net_length(&self, net: u32) -> Nm {
        (self.states[net as usize].sum.length * 1000).min(Nm::MAX as i64) as Nm
    }

    /// The connections of a net, as places in [`Layout::pins`].
    pub fn connections(&self, net: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
        let s = self.states[net as usize];
        let pin = move |i: u32| self.order[(s.start + i) as usize];
        let count = if self.nets[net as usize].plane { 0 } else { s.count.saturating_sub(1) };
        let edges = &self.edges[s.start as usize..(s.start + count) as usize];
        edges.iter().map(move |&(a, b)| (pin(a), pin(b)))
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

    fn members(&self, net: usize) -> std::ops::Range<usize> {
        let s = &self.states[net];
        s.start as usize..(s.start + s.count) as usize
    }

    fn connect(&mut self, net: usize) {
        let members = self.members(net);
        let pins = &self.pins;
        let on = self.order[members.clone()].iter().map(|&p| &pins[p as usize]);
        let mut sum = Totals::default();
        if self.nets[net].plane {
            // A pin on one layer goes down to the plane next to it.
            sum.changes = on.filter(|p| p.layers.count_ones() == 1).count() as i64;
        } else if members.len() > 1 {
            self.tree.build(on, &mut self.edges[members.clone()]);
            for k in members.start..members.end - 1 {
                let (a, b) = self.ends(members.start, k);
                sum.length += self.load.track(&self.grid, a.at, b.at, self.nets[net].pitch, 1);
                sum.changes += (a.layers & b.layers == 0) as i64;
            }
        }
        self.states[net].sum = sum;
        self.sum.length += sum.length;
        self.sum.changes += sum.changes;
    }

    fn disconnect(&mut self, net: usize) {
        let members = self.members(net);
        let state = self.states[net];
        self.journal.nets.push((net as u32, state));
        self.journal.edges.extend_from_slice(&self.edges[members.clone()]);
        if !self.nets[net].plane && members.len() > 1 {
            for k in members.start..members.end - 1 {
                let (a, b) = self.ends(members.start, k);
                self.load.track(&self.grid, a.at, b.at, self.nets[net].pitch, -1);
            }
        }
        self.sum.length -= state.sum.length;
        self.sum.changes -= state.sum.changes;
    }

    fn ends(&self, start: usize, edge: usize) -> (Pin, Pin) {
        let (a, b) = self.edges[edge];
        let pin = |i: u32| self.pins[self.order[start + i as usize] as usize];
        (pin(a), pin(b))
    }
}

#[cfg(test)]
mod tests;
