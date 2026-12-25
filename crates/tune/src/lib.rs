//! Makes the tracks of a whole board as long as they should be.
//!
//! [`wants`] finds out how long each connection should be: from the rules of the board, from the
//! pairs on it, or from nets that a person names. [`tune`] then lays shapes for all that are too
//! short. The connections with the least room come first, and those that did not get enough come
//! earlier the next time.

mod plan;
mod wants;

pub use wants::{Ask, Want, wants};

use ecad_board::{Board, EditError, NetId};
use ecad_connect::settle_nets;
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_route::{Purpose, Reason, SavedShape, Tuning};
use ecad_rules::Rules;
use ecad_sexpr::NodeId;
use ecad_shape::Places;
use plan::Planner;
use std::collections::{HashMap, HashSet};

/// How to do it.
#[derive(Clone, Debug)]
pub struct Options {
    pub tuning: Tuning,
    /// Pushes other tracks aside where there is not enough room.
    pub push: bool,
    /// Takes all shapes off first, also those that are good.
    pub again: bool,
    /// How often a better order is looked for.
    pub rounds: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options { tuning: Tuning::default(), push: true, again: false, rounds: 6 }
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
struct Known {
    rules: Rules,
    intent: Intent,
}

impl Known {
    fn of(board: &Board) -> Known {
        let rules = Rules::load(board, &Places::new(board));
        let intent = Intent::of(board, &Roles::of(board), &rules);
        Known { rules, intent }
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
    let planner = Planner::new(board, &known, &wants, options);
    let plan = planner.best();
    let mut shapes = Vec::new();
    if let Some(changes) = &plan.changes {
        match taken_off {
            0 => board.edit(LABEL, |e| changes.apply(e))?,
            _ => board.edit_along(LABEL, |e| changes.apply(e))?,
        };
        // The board has to know the new tracks first.
        board.edit_along(LABEL, |e| {
            for laid in &plan.laid {
                let want = &wants[laid.want];
                let wanted = match laid.purpose {
                    Purpose::Skew => [0, 0, want.best - want.least],
                    _ => [want.least, want.best, want.most],
                };
                let reason = Reason { purpose: laid.purpose, wanted, is_enough: laid.is_enough };
                shapes.extend(laid.shaped.save(e, &laid.tuning, &reason)?);
            }
            Ok(())
        })?;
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
        let before = first.get(i).filter(|w| w.key() == want.key()).map_or(want.length, |w| w.length);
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
    let shapes: Vec<NodeId> =
        SavedShape::all(board).into_iter().filter(is_on).map(|s| s.node).collect();
    let mut count = 0;
    for node in shapes {
        // Places change with each edit.
        let shape = SavedShape::all(board).into_iter().find(|s| s.node == node);
        let Some(shape) = shape else { continue };
        let new = match count {
            0 => board.edit(LABEL, |e| shape.take_off(e))?,
            _ => board.edit_along(LABEL, |e| shape.take_off(e))?,
        };
        count += usize::from(!new.is_empty());
    }
    Ok(count)
}
