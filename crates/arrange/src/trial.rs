//! Routes finished layouts, as only that shows which one is really the best. The estimate that the
//! search goes by cannot tell layouts apart that are a few vias from each other.

use crate::{Form, Options, Proposal, arrange, old_tracks};
use ecad_autoroute::wishes::Wishes;
use ecad_autoroute::{Outcome, route_as_wished, route_soon};
use ecad_board::{Board, EditError};
use ecad_compute::{Compute, Watch};
use ecad_congest::Weights;
use ecad_roles::Roles;
use ecad_rules::Rules;
use ecad_shape::Places;
use ecad_tune::{Ask, tune};
use rayon::prelude::*;

/// A layout and the tracks that the router found for it.
#[derive(Clone, Debug)]
pub struct Trial {
    pub proposal: Proposal,
    pub routed: Outcome,
    /// The board with the parts in their places, without the tracks.
    placed: Board,
    /// How many connections are not as long as the rules want them, also after shapes were laid for them.
    uneven: usize,
}

impl Trial {
    /// What is left to people: open connections and parts without room.
    pub fn left(&self) -> usize {
        self.proposal.no_room.len() + self.routed.open.len()
    }

    /// Whether all is connected and has the lengths that the rules ask for.
    pub fn is_good(&self) -> bool {
        self.left() == 0 && self.uneven == 0
    }

    /// Everything else that tells good layouts from bad ones, in millimetres of track: tracks, vias,
    /// fast signals and parts that should be near each other.
    fn cost(&self) -> f64 {
        let (r, copper) = (&self.proposal.report, &self.routed.copper);
        let tracks = copper.length() + Weights::default().via * copper.vias.len() as f64;
        tracks + r.extra + r.pulls
    }

    /// The board with the parts in their places.
    pub fn placed(&self) -> &Board {
        &self.placed
    }

    /// The board with the parts in their places and the tracks between them. Areas of copper are to
    /// be filled again after this.
    pub fn finished(&self) -> Result<Board, EditError> {
        Ok(with_lengths(&self.placed, &self.routed)?.0)
    }
}

/// A board with its tracks, and how many of them are not as long as they should be. If the router laid all
/// of them, those get the lengths that the rules ask for.
fn with_lengths(placed: &Board, routed: &Outcome) -> Result<(Board, usize), EditError> {
    let mut board = placed.clone();
    routed.copper.add_to(&mut board)?;
    if !placed.tracks.is_empty() || !routed.open.is_empty() {
        return Ok((board, 0));
    }
    let done = tune(&mut board, &Ask::Rules, &ecad_tune::Options::default())?;
    Ok((board, done.all.iter().filter(|t| !t.is_good()).count()))
}

/// So often new layouts are searched while the best one leaves something open.
const ROUNDS: u64 = 4;
/// And so often a smaller board is tried.
const SMALLER_ROUNDS: u64 = 8;
/// With more parts than this, a layout and its tracks take minutes. Chance evens out over so many
/// parts, so that one layout is about as good as the best of several.
const MANY: usize = 400;

/// Boards of up to so many parts are made smaller while everything still gets connected.
const SHRINKS: usize = 200;
/// Each time by this, as long as it is worth it: people pay for the area and not for tracks, so these and
/// vias may grow twice as much as the area shrinks.
const SMALLER: f64 = 0.86;
/// How large the next try is, compared with the best board so far, after so many tries in vain. Large
/// steps come first. Whether a try works out depends much on chance.
const MISSES: [f64; 4] = [0.75, SMALLER, SMALLER, 0.93];

/// The area of a new board, and nothing for one that is given.
fn area(p: &Proposal) -> f64 {
    p.outline.map_or(0.0, |o| o.area())
}

/// Places and routes a board: searches layouts as [`arrange`] does, routes them, and searches others
/// as long as none of them gets all connections. Gives the best ones with their tracks. If `watch` is
/// stopped, this gives what is good so far, which is nothing while the first layouts are searched.
pub fn place_and_route(
    board: &Board, roles: &Roles, options: &Options, compute: &Compute, watch: &Watch,
) -> Result<Vec<Trial>, EditError> {
    place_and_route_with(board, roles, options, compute, watch, &|_| Ok(()))
}

/// Something that is done to a board between placing and routing, such as adding areas on ground.
pub type Prepare<'a> = &'a (dyn Fn(&mut Board) -> Result<(), EditError> + Sync);

/// The same, but each board is changed with `prepare` once its parts are placed.
pub fn place_and_route_with(
    board: &Board, roles: &Roles, options: &Options, compute: &Compute, watch: &Watch, prepare: Prepare,
) -> Result<Vec<Trial>, EditError> {
    let count = board.footprints.len();
    let mut all: Vec<Trial> = Vec::new();
    let wanted = options.room;
    let mut room = options.room;
    // The area of a smaller board to try, and how often that went wrong since the last success.
    let (mut less, mut misses, mut failed) = (None, 0, Vec::new());
    for round in 0..if count > MANY { 1 } else { ROUNDS + SMALLER_ROUNDS } {
        let count = if count > MANY { 1 } else { options.count };
        let options = Options { seed: options.seed.wrapping_add(round), count, room, area: less.or(options.area), ..options.clone() };
        watch.begin(if less.is_some() { "trying a smaller board" } else { "placing the parts" });
        let search = || arrange(board, roles.clone(), &options, &|_| !watch.is_stopped());
        let layouts = compute.pool.install(search);
        if layouts.is_empty() {
            break;
        }
        let is_new = layouts.iter().all(|l| l.outline.is_some());
        let is_complete = |all: &[Trial]| all.first().is_some_and(Trial::is_good);
        if is_complete(&all) {
            // This is a try with a smaller board. Routing it takes the most time, so the estimate has
            // to be good first.
            let expected = |p: &Proposal| (p.report.wires + p.report.pulls).sqrt() * area(p);
            let least = |all: &mut dyn Iterator<Item = f64>| all.fold(f64::INFINITY, f64::min);
            let (old, new) = (least(&mut all.iter().map(|t| expected(&t.proposal))), least(&mut layouts.iter().map(expected)));
            // Something else than the parts may decide how large it is.
            let is_smaller = layouts.iter().any(|l| area(l) <= 0.97 * area(&all[0].proposal));
            let mut found = match is_smaller && new <= old {
                true => try_soon(board, layouts, compute, watch, prepare)?,
                false => Vec::new(),
            };
            let worth = |t: &Trial| t.cost().sqrt() * area(&t.proposal);
            if is_complete(&found) && worth(&found[0]) <= worth(&all[0]) {
                found.retain(Trial::is_good);
                all = found;
                misses = misses.min(1);
            } else {
                misses += 1;
                failed.extend(less);
            }
        } else {
            all.extend(try_soon(board, layouts, compute, watch, prepare)?);
            best_first(&mut all);
        }
        if watch.is_stopped() {
            break;
        }
        match is_complete(&all) {
            // A board that is to stay cool keeps its room.
            true if is_new && options.warmth <= 1.0 && board.footprints.len() <= SHRINKS && room <= wanted => {
                let next = |part: &f64| area(&all[0].proposal) * part;
                // What was too small twice need not be tried again.
                let is_open = |m: &usize| failed.iter().filter(|&&f| f >= next(&MISSES[*m])).count() < 2;
                let Some(m) = (misses..MISSES.len()).find(is_open) else { break };
                (less, misses) = (Some(next(&MISSES[m])), m);
            }
            true => break,
            false if round + 1 >= ROUNDS => break,
            // Another layout may do for lengths, before a larger board.
            false if all.first().is_some_and(|t| t.left() == 0) && round == 0 => {}
            false => room += 0.3,
        }
    }
    take_time(&mut all, compute, watch)?;
    all.truncate(options.count.max(1));
    Ok(all)
}

/// Boards are not tried closer to the smallest one than this.
const CLOSE: f64 = 1.06;
/// Widths compared with heights that are tried for boards that have to be small.
const ASPECTS: [f64; 3] = [1.4, 1.0, 2.2];
/// The search is repeated so often that each one may take less time.
const EFFORT: f64 = 0.5;
/// So much larger the next board is if the first one is too small, and so often that is tried.
const LARGER: f64 = 1.3;
const FIRST_TRIES: usize = 6;

/// The smallest new board on which everything gets a place and all connections. The first one is
/// [`Options::room`] times as large as the parts. Then boards are made smaller until one fails, and those
/// between are tried. With `below`, only boards smaller than so many square millimetres count, and there
/// is nothing if the first of them fails.
pub fn smallest(
    board: &Board, roles: &Roles, options: &Options, below: Option<f64>, compute: &Compute, watch: &Watch, prepare: Prepare,
) -> Result<Option<Trial>, EditError> {
    let mut best: Option<Trial> = None;
    // The largest area that was not enough, and the one to try next.
    let (mut short, mut next) = (0.0, below.map(|b| 0.96 * b));
    // What was tried last and came out too large, as sides are rounded up.
    let mut rounded = f64::INFINITY;
    for round in 0..12 {
        watch.begin("looking for the smallest board");
        let aspects: &[f64] = if options.form == Form::Round { &ASPECTS[..1] } else { &ASPECTS };
        let one = |(i, &aspect): (usize, &f64)| {
            let seed = options.seed.wrapping_add(round * 16 + i as u64);
            let effort = options.effort * EFFORT;
            let options = Options { area: next, aspect, seed, effort, tight: true, count: 1, ..options.clone() };
            arrange(board, roles.clone(), &options, &|_| !watch.is_stopped())
        };
        let layouts = || aspects.par_iter().enumerate().flat_map_iter(one).collect::<Vec<Proposal>>();
        let mut layouts = compute.pool.install(layouts);
        if watch.is_stopped() || layouts.is_empty() {
            break;
        }
        // Holes and connectors may ask for more board than was wanted.
        let tried = layouts.iter().map(area).fold(f64::INFINITY, f64::min);
        let most = best.as_ref().map(|b| 0.99 * area(&b.proposal)).or(below).unwrap_or(f64::INFINITY);
        let is_only_large = tried > most && layouts.iter().any(|l| l.no_room.is_empty() && l.outline.is_some());
        if is_only_large && tried < 0.999 * rounded && let Some(area) = next {
            (rounded, next) = (tried, Some(area * most / tried * 0.97));
            continue;
        }
        rounded = f64::INFINITY;
        // Without room for the parts, tracks tell nothing.
        layouts.retain(|l| l.no_room.is_empty() && l.outline.is_some() && area(l) <= most);
        let mut found = match layouts.is_empty() {
            true => Vec::new(),
            false => try_soon(board, layouts, compute, watch, prepare)?,
        };
        found.retain(Trial::is_good);
        found.sort_by(|a, b| area(&a.proposal).total_cmp(&area(&b.proposal)));
        match found.into_iter().next() {
            Some(t) => best = Some(t),
            None if below.is_some() && best.is_none() => break,
            None => short = next.unwrap_or(tried).max(short),
        }
        next = match best.as_ref().map(|b| area(&b.proposal)) {
            None if round as usize >= FIRST_TRIES => break,
            None => Some(short * LARGER),
            Some(enough) if enough < short * CLOSE => break,
            Some(enough) => Some((enough * SMALLER * SMALLER).max((enough * short).sqrt())),
        };
    }
    Ok(best)
}

/// Routes some layouts for a board at once and gives them back with their tracks, the best one first.
/// If `watch` is stopped, they are compared by what is routed so far.
pub fn try_out(board: &Board, layouts: Vec<Proposal>, compute: &Compute, watch: &Watch) -> Result<Vec<Trial>, EditError> {
    try_out_with(board, layouts, compute, watch, &|_| Ok(()))
}

/// The same, but each board is changed with `prepare` once its parts are placed.
pub fn try_out_with(
    board: &Board, layouts: Vec<Proposal>, compute: &Compute, watch: &Watch, prepare: Prepare,
) -> Result<Vec<Trial>, EditError> {
    let mut all = try_soon(board, layouts, compute, watch, prepare)?;
    take_time(&mut all, compute, watch)?;
    Ok(all)
}

fn try_soon(
    board: &Board, layouts: Vec<Proposal>, compute: &Compute, watch: &Watch, prepare: Prepare,
) -> Result<Vec<Trial>, EditError> {
    watch.begin("laying tracks");
    let one = |proposal: Proposal| {
        let mut placed = board.clone();
        let old = old_tracks(&placed, &proposal);
        placed.edit("Place parts", |e| {
            e.delete(&old)?;
            proposal.apply(e)
        })?;
        prepare(&mut placed)?;
        let rules = Rules::load(&placed, &Places::new(&placed));
        let routed = route_soon(&placed, &rules, &only_ways(&placed), compute, &watch.part());
        let uneven = with_lengths(&placed, &routed)?.1;
        Ok(Trial { proposal, routed, placed, uneven })
    };
    let all: Result<Vec<Trial>, EditError> = compute.pool.install(|| layouts.into_par_iter().map(one).collect());
    let mut all = all?;
    best_first(&mut all);
    Ok(all)
}

/// Vias between ground areas tell nothing about a layout. They come at the end.
fn only_ways(placed: &Board) -> Wishes {
    Wishes { no_ground_vias: true, ..Wishes::of(placed).0 }
}

/// Gives the best layouts all the time that routing takes, if none is complete. Boards with wide gaps
/// were only looked at for a short time before, as most layouts have no way for some of their nets.
fn take_time(all: &mut [Trial], compute: &Compute, watch: &Watch) -> Result<(), EditError> {
    /// So many of them.
    const MORE: usize = 2;
    if all.first().is_none_or(|t| t.routed.open.is_empty()) || watch.is_stopped() {
        return Ok(());
    }
    let again = |t: &mut Trial| -> Result<(), EditError> {
        let rules = Rules::load(&t.placed, &Places::new(&t.placed));
        t.routed = route_as_wished(&t.placed, &rules, &only_ways(&t.placed), compute, &watch.part());
        t.uneven = with_lengths(&t.placed, &t.routed)?.1;
        Ok(())
    };
    let short = all.iter_mut().filter(|t| t.routed.is_cut_short).take(MORE);
    let short: Vec<&mut Trial> = short.collect();
    compute.pool.install(|| short.into_par_iter().try_for_each(again))?;
    best_first(all);
    Ok(())
}

fn best_first(all: &mut [Trial]) {
    all.sort_by(|a, b| a.left().cmp(&b.left()).then(a.uneven.cmp(&b.uneven)).then(a.cost().total_cmp(&b.cost())));
}
