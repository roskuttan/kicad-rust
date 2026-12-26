//! Makes the tracks of a whole board as long as they should be.
//!
//! [`wants`] finds out how long each connection should be: from the rules of the board, from the
//! pairs on it, or from nets that a person names. [`tune`] then lays shapes for all that are too
//! short. The connections with the least room come first, and those that did not get enough come
//! earlier the next time. What is too long even when straight gets a shorter way first.
//!
//! A [`Bench`] does the same for one connection at a time, where a person points.

mod bench;
mod plan;
mod shorter;
mod wants;

pub use bench::{Bench, Goal, Seen};
pub use plan::Aim;
pub use wants::{Ask, Want, wants};

use ecad_board::{Board, EditError, Layer, NetId, Track};
use ecad_connect::{settle_nets, track_delay};
use ecad_intent::Intent;
use ecad_poly::Segment;
use ecad_roles::Roles;
use ecad_route::{Changes, Reason, SavedShape, Shaped, Tuning};
use ecad_rules::{Item, Kind, Rules};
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
    /// It got a shorter way.
    pub is_shorter: bool,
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
    /// How many connections got a shorter way.
    pub shorter: usize,
}

impl Done {
    pub fn has_changed(&self) -> bool {
        self.taken_off + self.shorter + self.shapes.len() > 0
    }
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

    /// How many attoseconds a signal takes for a nanometre on a layer.
    fn delay(&self, net: NetId, layer: Layer) -> f64 {
        let profile = self.rules.tuning_profile(net);
        profile.map_or(0.0, |p| track_delay(p, layer, 1_000_000_000) as f64 / 1e9)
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
    let taken_off = take_off(board, &known, &first, options.again)?;
    let mut wants = if taken_off > 0 {
        settle_nets(board);
        wants::find(board, &known, ask)
    } else {
        first.clone()
    };
    let mut shorter = Vec::new();
    if let Some((changes, which)) = shorter::shorten(board, &known, &wants) {
        match taken_off > 0 {
            true => board.edit_along(LABEL, |e| changes.apply(e))?,
            false => board.edit(LABEL, |e| changes.apply(e))?,
        };
        settle_nets(board);
        wants = wants::find(board, &known, ask);
        shorter = which;
    }
    let has_changed = taken_off > 0 || !shorter.is_empty();
    let planner = Planner::new(board, &known, wants, options.tuning.clone(), options.rounds);
    let plan = planner.best();
    let wants = planner.wants;
    let mut shapes = Vec::new();
    if let Some(found) = plan.found(&wants) {
        shapes = found.store(board, LABEL, has_changed)?;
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
        let is_shorter = shorter.contains(&i);
        all.push(Told { want: Want { length: before, ..want.clone() }, length, shapes, is_shorter });
    }
    Ok(Done { all, shapes, taken_off, shorter: shorter.len() })
}

const LABEL: &str = "Match lengths";

/// Takes the shapes off all connections that are not as long as they should be, or off all.
fn take_off(
    board: &mut Board,
    known: &Known,
    wants: &[Want],
    all: bool,
) -> Result<usize, EditError> {
    let shapes = apart(board, known, wants, all);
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

/// The shapes to take off. The legs of one may reach to where the straight track of another one
/// was, between its own legs. Such a shape has to go too, and is laid anew. If nothing says how
/// long that one should be, both stay.
fn apart(board: &Board, known: &Known, wants: &[Want], all: bool) -> Vec<SavedShape> {
    let nodes = |is_in: &dyn Fn(&Want) -> bool| -> HashSet<NodeId> {
        wants.iter().filter(|w| is_in(w)).flat_map(|w| w.items.iter().copied()).collect()
    };
    let own = nodes(&|w| all || !w.is_good() && !w.is_open);
    let open = nodes(&|w| !w.is_open);
    let on = |s: &SavedShape, set: &HashSet<NodeId>| {
        s.tracks.iter().any(|&t| set.contains(&board.tracks[t].node))
    };
    let shapes = SavedShape::all(board);
    let holder: HashMap<usize, usize> =
        shapes.iter().enumerate().flat_map(|(i, s)| s.tracks.iter().map(move |&t| (t, i))).collect();
    let places = known.places(board);
    let near = |i: usize| near(board, known, &places, &shapes[i]);
    let mut state: Vec<Option<bool>> = vec![None; shapes.len()];
    let mut queue: Vec<usize> = (0..shapes.len()).filter(|&i| on(&shapes[i], &own)).collect();
    while let Some(i) = queue.pop() {
        if state[i].is_some() {
            continue;
        }
        let others: Vec<Option<usize>> =
            near(i).into_iter().map(|t| holder.get(&t).copied()).filter(|&o| o != Some(i)).collect();
        let can_go = |o: &Option<usize>| {
            o.is_some_and(|o| state[o] != Some(false) && on(&shapes[o], &open))
        };
        let is_off = others.iter().all(can_go);
        state[i] = Some(is_off);
        if is_off {
            queue.extend(others.into_iter().flatten());
        }
    }
    let off = shapes.into_iter().zip(state).filter(|(_, state)| *state == Some(true));
    off.map(|(shape, _)| shape).collect()
}

/// The tracks of other nets that would be too close to a track once its shape is off.
fn near(board: &Board, known: &Known, places: &Places, shape: &SavedShape) -> Vec<usize> {
    let checker = known.rules.on(board, places);
    let nets: Vec<NetId> = shape.tracks.iter().map(|&t| board.tracks[t].net).collect();
    let Some(&first) = shape.tracks.first() else { return Vec::new() };
    let lines: Vec<Segment> = shape
        .bases
        .iter()
        .flat_map(|b| b.windows(2))
        .map(|p| Segment { a: p[0], b: p[1] })
        .collect();
    let worst = known.rules.worst(Kind::Clearance).unwrap_or(0);
    let is_near = |t: &Track| {
        let middle = t.arc().map_or(t.start, |a| a.mid);
        let parts = [Segment { a: t.start, b: middle }, Segment { a: middle, b: t.end }];
        let far = |l: &Segment| parts.iter().map(|p| p.distance_sq(l)).min();
        let Some(far) = lines.iter().filter_map(far).min() else { return false };
        let gap = (far as f64).sqrt() - f64::from(t.width / 2 + shape.width / 2);
        // Most tracks are far away, so the rules are only asked about a few.
        gap < f64::from(worst) && {
            let (a, b) = (Item::Track(&board.tracks[first]), Item::Track(t));
            let limit = checker.eval(Kind::Clearance, a, Some(b), Some(t.layer));
            limit.and_then(|l| l.range.min).is_some_and(|least| gap < f64::from(least))
        }
    };
    let others = board.tracks.iter().enumerate();
    let others = others.filter(|(_, t)| t.layer == shape.layer && !nets.contains(&t.net));
    others.filter(|(_, t)| is_near(t)).map(|(i, _)| i).collect()
}
