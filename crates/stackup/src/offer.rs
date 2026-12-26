//! The layer stacks that a board could have, and what speaks for and against each.

use crate::builds::Build;
use crate::needs::{FAST_LINE, Needs};
use crate::order::{Goal, Purpose, best, planned};
use ecad_board::{Board, Layer};
use ecad_geom::{MM, Nm};
use ecad_intent::Bus;
use ecad_roles::Roles;
use ecad_signal::{Lines, Place};
use std::cmp::Ordering;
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
    /// Tracks have an impedance to meet, so the maker has to keep to the heights.
    pub is_controlled: bool,
}

#[derive(Clone, Debug)]
pub struct Offer {
    /// From few to many layers.
    pub choices: Vec<Choice>,
    /// The place of the one to take.
    pub best: usize,
    pub needs: Needs,
    /// Parts that nothing is known about, as they have no footprint yet. More layers may be right
    /// with them.
    pub missing: Vec<String>,
    thickness: f64,
}

/// The most layers that there are builds for.
pub const MOST: usize = 18;

impl Offer {
    pub fn best(&self) -> &Choice {
        &self.choices[self.best]
    }

    /// The one with so many copper layers, also if there are more than anybody would propose.
    /// Copper layers come in pairs, up to [`MOST`].
    pub fn with(&self, layers: usize) -> Choice {
        let layers = layers.next_multiple_of(2).clamp(2, MOST);
        let known = self.choices.iter().find(|c| c.layers() == layers).cloned();
        let more = || Some(judged(&self.needs, choose(&self.needs, layers, self.thickness)?, self.best()));
        known.or_else(more).unwrap_or_else(|| self.best().clone())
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

    /// Whether tracks lie on tracks, with no plane between.
    fn is_crowded(&self) -> bool {
        self.layers() > 2 && self.order.windows(2).any(|w| w == [Purpose::Tracks; 2])
    }

    /// From a track on the front to the plane below it, in millimetres.
    fn height(&self) -> f64 {
        let below = (1..self.order.len()).find(|&i| self.order.len() < 4 || self.order[i] != Purpose::Tracks);
        below.map_or(THICKNESS, |i| self.build.distance(0, i))
    }
}

/// What a board could be made of. All parts have to be on it already; their places don't matter.
pub fn offer(board: &Board, roles: &Roles) -> Offer {
    offer_for(Needs::of(board, roles), f64::from(board.thickness) / f64::from(MM))
}

/// What a maker builds a board of when nobody asks for anything else. The layers stay what they are.
/// `None` if there is no such build.
pub fn usual(board: &Board) -> Option<Choice> {
    let order: Vec<Purpose> = planned(board).into_iter().map(|p| p.1).collect();
    let builds = Build::with(order.len(), f64::from(board.thickness) / f64::from(MM));
    let build = builds.into_iter().find(|b| b.is_usual)?;
    let why = format!("{} builds {} layers as {} if nobody asks", build.maker, order.len(), build.name);
    Some(Choice { order, build, why, loses: Vec::new(), is_controlled: true })
}

/// Like [`offer`], for needs that are known, and boards of a thickness in millimetres.
pub fn offer_for(needs: Needs, thickness: f64) -> Offer {
    let thickness = if thickness > 0.1 { thickness } else { THICKNESS };
    let wanted = needs.layers().min(MOST);
    let numbers = (2..=(wanted + 2).clamp(6, MOST)).step_by(2);
    let choices: Vec<Choice> = numbers.filter_map(|n| choose(&needs, n, thickness)).collect();
    let best = choices.iter().position(|c| c.layers() >= wanted).unwrap_or(choices.len() - 1);
    let ideal = choices[best].clone();
    let choices = choices.into_iter().map(|c| judged(&needs, c, &ideal)).collect();
    Offer { choices, best, needs, missing: Vec::new(), thickness }
}

/// Says what speaks for and against a choice.
fn judged(needs: &Needs, mut choice: Choice, ideal: &Choice) -> Choice {
    choice.why = match choice.layers().cmp(&ideal.layers()) {
        Ordering::Equal => reason(needs, choice.layers()),
        Ordering::Greater => brings(needs, &choice, ideal),
        Ordering::Less => {
            choice.loses = loses(needs, &choice, ideal);
            let end = if choice.loses.is_empty() { "and about as good" } else { "but some things get worse" };
            format!("cheaper, {end}")
        }
    };
    choice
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
            let (why, loses, is_controlled) = (String::new(), Vec::new(), needs.has_ohms());
            found = Some((Choice { order, build, why, loses, is_controlled }, cost));
        }
    }
    found.map(|f| f.0)
}

/// What gets better with more layers than the best has.
fn brings(needs: &Needs, choice: &Choice, ideal: &Choice) -> String {
    let (height, near) = (ideal.height(), choice.height());
    let first = if height > 2.0 * near {
        let times = height / near;
        format!(
            "it brings ground {near:.2} mm below the tracks instead of {height:.1}, so they radiate \
             about {times:.0} times less"
        )
    } else {
        "nothing on this board needs it".to_owned()
    };
    let full = [ideal, choice].map(|c| 100.0 * needs.room.filled(c.layers()));
    let room = if full[0] < 1.5 * full[1].max(4.0) {
        String::new()
    } else {
        format!("; tracks fill {:.0} % of their room instead of {:.0} %", full[1], full[0])
    };
    format!("costs more; {first}{room}")
}

fn reason(needs: &Needs, layers: usize) -> String {
    let mut all: Vec<&str> =
        needs.all.iter().filter(|n| n.layers >= layers).map(|n| n.why.as_str()).collect();
    all.truncate(2);
    if !all.is_empty() {
        return all.join(", and ");
    }
    let n = needs.room.signals + needs.room.supplies;
    format!("all {n} connections fit, and nothing on this board needs more")
}

/// What gets worse with fewer layers than the best has.
fn loses(needs: &Needs, choice: &Choice, ideal: &Choice) -> Vec<String> {
    let mut out = Vec::new();
    let (height, near) = (choice.height(), ideal.height());
    if needs.is_fast && height > 2.0 * near {
        out.push(format!(
            "The ground is {height:.1} mm below the tracks instead of {near:.2}, so they radiate about {:.0} times as much",
            height / near
        ));
    }
    let (lines, ideal_lines) = (choice.lines(), ideal.lines());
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
    let fast = needs.buses.iter().filter(|b| b.needs().edge <= FAST_LINE);
    let example = fast.copied().find_map(|bus| {
        let (here, there) = (width(choice, &lines, bus)?, width(ideal, &ideal_lines, bus)??);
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
    let room = &needs.room;
    if !room.is_enough(choice.layers()) {
        let [least, now] = [room.least_area(choice.layers()), room.area].map(|a| a / 100.0);
        out.push(if room.is_drawn {
            format!("Some connections will stay open, unless the board becomes about {least:.0} instead of {now:.0} cm²")
        } else {
            format!("The board has to become about {least:.0} instead of {now:.0} cm²")
        });
    } else if let Some(need) = is_open.max_by_key(|n| n.tracks) {
        out.push(format!("Some connections may stay open: {tracks} layers have tracks, but it takes {}", need.tracks));
    }
    if needs.is_fast && choice.is_crowded() && !ideal.is_crowded() {
        out.push("Two layers with tracks lie on each other with no plane between, so signals disturb each other".to_owned());
    }
    let has_supply = |c: &Choice| c.order.contains(&Purpose::Supply);
    if needs.is_hungry && !has_supply(choice) {
        out.push("Large chips get their supply through thin tracks instead of whole layers".to_owned());
    } else if has_supply(ideal) && !has_supply(choice) {
        out.push("The supplies share the layers of the tracks".to_owned());
    }
    out
}
