//! The layer stacks that a board could have, and what speaks for and against each.

use crate::builds::Build;
use crate::needs::Needs;
use crate::order::{Goal, Purpose, best};
use ecad_board::{Board, Layer};
use ecad_geom::{MM, Nm};
use ecad_intent::Bus;
use ecad_roles::Roles;
use ecad_signal::{Lines, Place};
use std::ops::RangeInclusive;

/// Most boards, and those of all makers' cheapest offers.
const THICKNESS: f64 = 1.6;
/// What a build costs that the maker only takes on request, compared with [`crate::cost`].
const UNUSUAL: f64 = 1.0;
/// So many supplies get a layer of their own at most, on boards with fewer than ten layers and
/// with more.
const SUPPLIES: [usize; 2] = [1, 2];
/// How far away the ground beside a track is.
const BESIDE: Nm = 200_000;
/// Between the tracks of a pair.
const PAIR_GAP: Nm = 150_000;
/// The impedance of slower signals is hardly seen on tracks as long as a board, in picoseconds.
const FAST: f64 = 800.0;
const WIDTHS: RangeInclusive<Nm> = 60_000..=5_000_000;

/// One way to build the board.
#[derive(Clone, PartialEq, Debug)]
pub struct Choice {
    /// What each copper layer is for, from the front to the back.
    pub order: Vec<Purpose>,
    pub build: Build,
    /// Why it is right or not, in one line.
    pub why: String,
    /// What gets worse than with the best one. Empty if nothing does.
    pub loses: Vec<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Offer {
    /// From few to many layers.
    pub choices: Vec<Choice>,
    /// The place of the one to take.
    pub best: usize,
}

impl Offer {
    pub fn best(&self) -> &Choice {
        &self.choices[self.best]
    }

    /// The one with so many copper layers.
    pub fn with(&self, layers: usize) -> Option<&Choice> {
        self.choices.iter().find(|c| c.order.len() == layers)
    }
}

impl Choice {
    pub fn layers(&self) -> usize {
        self.order.len()
    }

    /// The copper layers from the front to the back.
    pub fn copper(&self) -> Vec<Layer> {
        let last = self.order.len() - 1;
        let inner = (1..last as u32).filter_map(Layer::inner);
        [Layer::F_CU].into_iter().chain(inner).chain([Layer::B_CU]).collect()
    }

    pub fn lines(&self) -> Lines {
        Lines::new(self.build.stack(&self.copper()))
    }

    /// The planes around a track on a layer, counted from the front.
    pub fn place(&self, layer: usize) -> Place {
        let copper = self.copper();
        // Without planes, the ground poured on the other side takes their place.
        let is_plane = |&i: &usize| self.order.len() < 4 || self.order[i] != Purpose::Tracks;
        Place {
            layer: copper[layer],
            front: (0..layer).rev().find(is_plane).map(|i| copper[i]),
            back: (layer + 1..copper.len()).find(is_plane).map(|i| copper[i]),
            beside: (self.order.len() < 4).then_some(BESIDE),
        }
    }

    /// From a track on the front to the plane below it, in millimetres.
    fn height(&self) -> f64 {
        let below = (1..self.order.len()).find(|&i| self.order.len() < 4 || self.order[i] != Purpose::Tracks);
        below.map_or(THICKNESS, |i| self.build.distance(0, i))
    }
}

/// What a board could be made of. All parts have to be on it already; their places don't matter.
pub fn offer(board: &Board, roles: &Roles) -> Offer {
    offer_for(&Needs::of(board, roles), f64::from(board.thickness) / f64::from(MM))
}

/// The same for needs that are known, and boards of a thickness in millimetres.
pub fn offer_for(needs: &Needs, thickness: f64) -> Offer {
    let thickness = if thickness > 0.1 { thickness } else { THICKNESS };
    let wanted = needs.layers();
    let most = (wanted + 2).max(6);
    let mut choices: Vec<Choice> =
        (2..=most).step_by(2).filter_map(|n| choose(needs, n, thickness)).collect();
    let best = choices.iter().position(|c| c.layers() >= wanted).unwrap_or(choices.len() - 1);
    let (ideal, lines) = (choices[best].clone(), choices[best].lines());
    for (i, c) in choices.iter_mut().enumerate() {
        c.why = match i.cmp(&best) {
            std::cmp::Ordering::Equal => reason(needs, c.layers()),
            std::cmp::Ordering::Greater => "Costs more, and nothing on this board needs it".to_owned(),
            std::cmp::Ordering::Less => "Cheaper, but some things get worse".to_owned(),
        };
        if i < best {
            c.loses = loses(needs, c, &ideal, &lines);
        }
    }
    Offer { choices, best }
}

/// The best order and build with so many layers.
fn choose(needs: &Needs, layers: usize, thickness: f64) -> Option<Choice> {
    let goal = Goal {
        tracks: needs.tracks(layers),
        supplies: needs.supplies.min(SUPPLIES[usize::from(layers >= 10)]),
        is_hungry: needs.is_hungry,
        speed: if needs.is_fast { 1.0 } else { 0.3 },
    };
    let mut found: Option<(Choice, f64)> = None;
    for build in Build::with(layers, thickness) {
        let Some((order, cost)) = best(&build, &goal) else { continue };
        let cost = cost + if build.is_usual { 0.0 } else { UNUSUAL };
        if found.as_ref().is_none_or(|f| cost < f.1) {
            found = Some((Choice { order, build, why: String::new(), loses: Vec::new() }, cost));
        }
    }
    found.map(|f| f.0)
}

fn reason(needs: &Needs, layers: usize) -> String {
    let mut all: Vec<&str> =
        needs.all.iter().filter(|n| n.layers >= layers).map(|n| n.why.as_str()).collect();
    all.truncate(2);
    if all.is_empty() { "nothing on this board needs more".to_owned() } else { all.join(", and ") }
}

/// What gets worse with fewer layers than the best has.
fn loses(needs: &Needs, choice: &Choice, ideal: &Choice, ideal_lines: &Lines) -> Vec<String> {
    let mut out = Vec::new();
    let (height, near) = (choice.height(), ideal.height());
    if needs.is_fast && height > 2.0 * near {
        out.push(format!(
            "The ground is {height:.1} mm below the tracks instead of {near:.2}, so they radiate about {:.0} times as much",
            height / near
        ));
    }
    let lines = choice.lines();
    let width = |c: &Choice, lines: &Lines, bus: Bus| {
        let needs = bus.needs();
        let place = c.place(0);
        match (needs.pair, needs.single) {
            (Some(o), _) => Some(lines.pair_width_for(&place, o.ohms, PAIR_GAP, WIDTHS)),
            (_, Some(o)) => Some(lines.width_for(&place, o.ohms, WIDTHS)),
            _ => None,
        }
    };
    // One example is enough: they all suffer alike.
    let fast = needs.buses.iter().filter(|b| b.needs().edge <= FAST);
    let example = fast.copied().find_map(|bus| {
        let (here, there) = (width(choice, &lines, bus)?, width(ideal, ideal_lines, bus)??);
        let name = bus.needs().name;
        let there = there as f64 * 1e-6;
        match here.map(|h| h as f64 * 1e-6) {
            Some(here) if here < 1.8 * there => None,
            Some(here) => Some(format!("Tracks of {name} have to be {here:.2} mm wide instead of {there:.2}")),
            None => Some(format!("Tracks of {name} can't get the impedance they need")),
        }
    });
    out.extend(example);
    let tracks = choice.order.iter().filter(|p| **p == Purpose::Tracks).count();
    let is_open = needs.all.iter().filter(|n| n.tracks > tracks);
    if let Some(need) = is_open.max_by_key(|n| n.tracks) {
        out.push(format!("Some connections may stay open: {tracks} layers have tracks, but it takes {}", need.tracks));
    }
    let has_supply = |c: &Choice| c.order.contains(&Purpose::Supply);
    if needs.is_hungry && !has_supply(choice) {
        out.push("Large chips get their supply through thin tracks instead of whole layers".to_owned());
    } else if has_supply(ideal) && !has_supply(choice) {
        out.push("The supplies share the layers of the tracks".to_owned());
    }
    out
}
