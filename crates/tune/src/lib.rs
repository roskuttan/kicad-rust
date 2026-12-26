//! Makes the tracks of a whole board as long as they should be.
//!
//! [`wants`] finds out how long each connection should be: from the rules of the board, from the
//! pairs on it, or from nets that a person names. [`tune`] then lays shapes for all that are too
//! short. The connections with the least room come first, and those that did not get enough come
//! earlier the next time.
//!
//! A [`Bench`] does the same for one connection at a time, where a person points.

mod bench;
mod plan;
mod wants;

pub use bench::{Bench, Goal, Seen};
pub use plan::Aim;
pub use wants::{Ask, Want, wants};

use ecad_board::{Board, EditError, NetId};
use ecad_connect::settle_nets;
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_route::{Changes, Reason, SavedShape, Shaped, Tuning};
use ecad_rules::Rules;
use ecad_sexpr::NodeId;
use ecad_shape::Places;
use plan::Planner;
use std::collections::{HashMap, HashSet};

/// How to do it.
#[derive(Clone, Debug)]
pub struct Options {
    pub tuning: Tuning,
    /// Takes all shapes off first, also those that are good.
    pub again: bool,
    /// How often a better order is looked for.
    pub rounds: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options { tuning: Tuning::default(), again: false, rounds: 6 }
    }
}

/// What became of a connection.
#[derive(Clone, PartialEq, Debug)]
pub struct Told {
    pub want: Want,
    /// How long it is now, measured on the finished board.
    pub length: i64,
    /// How many shapes were laid for it.
    pub shapes: usize,
}

impl Told {
    pub fn is_good(&self) -> bool {
        self.want.allows(self.length)
    }
}

/// What [`tune`] did.
#[derive(Clone, Debug, Default)]
pub struct Done {
    pub all: Vec<Told>,
    /// The new shapes.
    pub shapes: Vec<NodeId>,
    /// How many shapes were taken off.
    pub taken_off: usize,
}

/// What is known about a board besides itself.
pub struct Known {
    rules: Rules,
    intent: Intent,
}

impl Known {
    pub fn of(board: &Board) -> Known {
        let rules = Rules::load(board, &Places::new(board));
        let intent = Intent::of(board, &Roles::of(board), &rules);
        Known { rules, intent }
    }

    pub fn places<'a>(&'a self, board: &'a Board) -> Places<'a> {
        Places::with_rules(board, &self.rules)
    }
}

/// A shape that has a place, but is not on the board yet.
#[derive(Clone, PartialEq, Debug)]
pub struct Shape {
    pub shaped: Shaped,
    pub tuning: Tuning,
    pub reason: Reason,
}

/// New shapes, and what else changes for them.
#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub changes: Changes,
    pub shapes: Vec<Shape>,
}

impl Found {
    /// Puts it all on the board, as one step to undo or as a part of the last one. It has to be
    /// the board that the shapes were made for. Gives the shapes.
    pub fn store(
        &self,
        board: &mut Board,
        label: &str,
        along: bool,
    ) -> Result<Vec<NodeId>, EditError> {
        match along {
            true => board.edit_along(label, |e| self.changes.apply(e))?,
            false => board.edit(label, |e| self.changes.apply(e))?,
        };
        // The board has to know the new tracks first.
        board.edit_along(label, |e| {
            let mut new = Vec::new();
            for Shape { shaped, tuning, reason } in &self.shapes {
                new.extend(shaped.save(e, tuning, reason)?);
            }
            Ok(new)
        })
    }
}

/// Makes the connections as long as `ask` says. It is one step to undo.
pub fn tune(board: &mut Board, ask: &Ask, options: &Options) -> Result<Done, EditError> {
    settle_nets(board);
    let known = Known::of(board);
    let first = wants::find(board, &known, ask);
    let taken_off = take_off(board, &first, options.again)?;
    let wants = if taken_off > 0 {
        settle_nets(board);
        wants::find(board, &known, ask)
    } else {
        first.clone()
    };
    let planner = Planner::new(board, &known, wants, options.tuning.clone(), options.rounds);
    let plan = planner.best();
    let wants = planner.wants;
    let mut shapes = Vec::new();
    if let Some(found) = plan.found(&wants) {
        shapes = found.store(board, LABEL, taken_off > 0)?;
        settle_nets(board);
    }
    // Measured anew, not added up.
    let now = wants::find(board, &known, ask);
    let mut lengths: HashMap<(&str, &[NetId], bool), Vec<i64>> = HashMap::new();
    for want in now.iter().rev() {
        lengths.entry(want.key()).or_default().push(want.length);
    }
    let mut all = Vec::with_capacity(wants.len());
    for (i, want) in wants.iter().enumerate() {
        let length = lengths.get_mut(&want.key()).and_then(Vec::pop).unwrap_or(want.length);
        let before =
            first.get(i).filter(|w| w.key() == want.key()).map_or(want.length, |w| w.length);
        let shapes = plan.laid.iter().filter(|l| l.serves(i)).count();
        all.push(Told { want: Want { length: before, ..want.clone() }, length, shapes });
    }
    Ok(Done { all, shapes, taken_off })
}

const LABEL: &str = "Match lengths";

/// Takes the shapes off all connections that are not as long as they should be, or off all.
fn take_off(board: &mut Board, wants: &[Want], all: bool) -> Result<usize, EditError> {
    let is_wanted = |w: &&Want| all || !w.is_good() && !w.is_open;
    let own: HashSet<NodeId> =
        wants.iter().filter(is_wanted).flat_map(|w| w.items.iter().copied()).collect();
    let is_on = |s: &SavedShape| s.tracks.iter().any(|&t| own.contains(&board.tracks[t].node));
    let shapes: Vec<SavedShape> = SavedShape::all(board).into_iter().filter(is_on).collect();
    if shapes.is_empty() {
        return Ok(0);
    }
    board.edit(LABEL, |e| {
        let mut count = 0;
        for shape in &shapes {
            count += usize::from(!shape.take_off(e)?.is_empty());
        }
        Ok(count)
    })
}
