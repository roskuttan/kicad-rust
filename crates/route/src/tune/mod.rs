//! Makes tracks longer, for signals that have to arrive at the same time.
//!
//! The room beside each straight part is measured first, all at once (`room.rs`). Then the
//! smallest shape is put there that gives exactly the length that is missing (`fit.rs`), and drawn
//! (`wave.rs`).

mod field;
mod fit;
mod room;
mod saved;
mod wave;

use crate::chain::Chain;
use crate::drag::Moved;
use crate::item::{Kinds, Net};
use crate::line::Line;
use crate::places::CopperLayers;
use crate::seg::distance;
use crate::settings::{Mode, Settings};
use crate::shove::{Outcome, Policy, Shove};
use crate::world::{ItemId, NodeId, Obstacle, ROOT, Search, World};
use ecad_board::{Layer, NetId};
use ecad_geom::{Nm, Pt};
use ecad_poly::Segment;
use field::{Field, Wanted};
use fit::{EXACT, Fit, Limits};
use room::{Base, Room};
use std::collections::{HashMap, HashSet};
use wave::Turns;

pub use fit::Near;
pub use room::Side;
pub use saved::{Purpose, Reason, SavedShape};

/// How the right angles of a shape are cut.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Corners {
    #[default]
    Round,
    Chamfered,
}

/// The shape that makes a track longer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Pattern {
    /// Legs across the track, or teeth if only a little is missing.
    #[default]
    Auto,
    /// Many legs across the track.
    Accordion,
    /// A few long legs along the track.
    Trombone,
    /// Low teeth with sides at 45 degrees.
    Sawtooth,
}

/// How a track gets longer. What is None depends on the width of the track.
#[derive(Clone, PartialEq, Debug)]
pub struct Tuning {
    pub pattern: Pattern,
    /// Between the middles of two legs.
    pub space: Option<Nm>,
    /// How far a shape may go from the track.
    pub height: Option<Nm>,
    /// Legs across the track are at least this high.
    pub least: Nm,
    pub corners: Corners,
    /// How round the corners are, from 0 to 1.
    pub roundness: f64,
    /// Only on this side.
    pub side: Option<Side>,
    /// All shapes together should take no more of the track than this, even if they have to go
    /// further from it. For a line that has to run beside another one.
    pub span: Option<Nm>,
    pub near: Near,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            pattern: Pattern::default(),
            space: None,
            height: None,
            least: 100_000,
            corners: Corners::default(),
            roundness: 0.8,
            side: None,
            span: None,
            near: Near::default(),
        }
    }
}

/// What is to become longer.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Task {
    /// Tracks of one net. Those that follow them on the same layer count too.
    pub tracks: Vec<ItemId>,
    /// Those of the other line of a pair, if both get longer.
    pub partner: Vec<ItemId>,
    /// By how much. None is as much as there is room for.
    pub add: Option<Nm>,
    /// Only between these two points of the first track.
    pub within: Option<[Pt; 2]>,
    /// Where no shape goes: along those that are there already.
    pub keep: Vec<Segment>,
}

/// A shape that was laid.
#[derive(Clone, PartialEq, Debug)]
pub struct Shaped {
    pub pattern: Pattern,
    /// The corners of each of its lines, and where arcs start and end. The first and the last are
    /// on the straight line that was there before.
    pub points: Vec<Vec<Pt>>,
    pub net: NetId,
    pub layer: Layer,
    pub gain: Nm,
    pub height: Nm,
    pub space: Nm,
    /// Between the lines of a pair.
    pub gap: Option<Nm>,
}

impl Shaped {
    /// How much of the track it takes.
    pub fn span(&self) -> f64 {
        let ends = self.points.first().and_then(|p| Some((p.first()?, p.last()?)));
        ends.map_or(0.0, |(a, b)| a.distance(*b))
    }
}

#[derive(Clone, Debug)]
struct Laid {
    field: usize,
    chains: Vec<Chain>,
    shaped: Shaped,
}

/// Makes tracks longer and shows them.
#[derive(Clone, Debug)]
pub struct Tuner {
    settings: Settings,
    layers: CopperLayers,
    tuning: Tuning,
    task: Task,
    lines: Vec<Line>,
    /// What the lines are made of.
    own: HashSet<ItemId>,
    fields: Vec<Field>,
    laid: Vec<Laid>,
    node: NodeId,
    moved: Vec<Moved>,
    stage: Stage,
}

/// What is allowed at a time. The calmest comes first, the rest only where that is not enough.
#[derive(Clone, Copy, Debug)]
struct Stage {
    /// The gap between two legs, in widths or gaps of the pair. Legs that are close to each other
    /// are not as long for a signal as they look.
    apart: f64,
    /// Whether other patterns may do what the first one has no room for.
    is_mixed: bool,
}

const STAGES: [Stage; 4] = [
    Stage { apart: 4.0, is_mixed: false },
    Stage { apart: 2.0, is_mixed: false },
    Stage { apart: 2.0, is_mixed: true },
    Stage { apart: 1.0, is_mixed: true },
];

/// So many distances between legs a shape may go from the track, the first one that is enough.
const HEIGHTS: [f64; 3] = [4.0, 8.0, 16.0];

impl Tuner {
    pub fn new(
        world: &World,
        layers: CopperLayers,
        settings: Settings,
        tuning: Tuning,
        task: Task,
    ) -> Option<Tuner> {
        let mut own = HashSet::new();
        let mut lines_of = |tracks: &[ItemId]| {
            let mut lines = Vec::new();
            for &id in tracks {
                if world.item(id).is_track() && !own.contains(&id) {
                    let line = world.line(ROOT, id);
                    own.extend(line.links.iter().copied());
                    if !world.has_locked(&line) {
                        lines.push(line);
                    }
                }
            }
            lines
        };
        let mut lines = lines_of(&task.tracks);
        let count = lines.len();
        lines.extend(lines_of(&task.partner));
        let fields = match task.partner.is_empty() {
            true => field::single(&lines),
            false => field::paired(&lines, count),
        };
        let laid = Vec::new();
        let moved = Vec::new();
        let tuner = Tuner {
            settings,
            layers,
            tuning,
            task,
            lines,
            own,
            fields,
            laid,
            node: ROOT,
            moved,
            stage: STAGES[0],
        };
        (!tuner.lines.is_empty()).then_some(tuner)
    }

    pub fn set_within(&mut self, within: Option<[Pt; 2]>) {
        self.task.within = within;
    }

    pub fn set_add(&mut self, add: Option<Nm>) {
        self.task.add = add;
    }

    pub fn set_tuning(&mut self, tuning: Tuning) {
        self.tuning = tuning;
    }

    pub fn node(&self) -> NodeId {
        self.node
    }

    pub fn nets(&self) -> Vec<Net> {
        let mut nets: Vec<Net> = Vec::new();
        for line in &self.lines {
            if !nets.contains(&line.net) {
                nets.push(line.net);
            }
        }
        nets
    }

    pub fn moved(&self) -> &[Moved] {
        &self.moved
    }

    pub fn layer(&self) -> Option<i16> {
        self.lines.first().map(Line::layer)
    }

    /// The shapes that were laid.
    pub fn shaped(&self) -> impl Iterator<Item = &Shaped> + '_ {
        self.laid.iter().map(|l| &l.shaped)
    }

    /// How much longer the line got, or each line of a pair.
    pub fn gain(&self) -> Nm {
        self.shaped().map(|s| s.gain).sum()
    }

    /// Whether everything that was wanted is there.
    pub fn is_enough(&self) -> bool {
        self.task.add.is_none_or(|add| (add - self.gain()).abs() <= SLACK)
    }

    /// Lays the shapes. False if there is not enough room for all of it. Then it gets as long as
    /// it can.
    pub fn fill(&mut self, world: &mut World) -> bool {
        self.take_back(world);
        let can_push = self.settings.mode == Mode::Shove;
        let gain = |all: &[Laid]| all.iter().map(|l| l.shaped.gain).sum::<Nm>();
        self.laid.clear();
        let mut has_pushed = false;
        // The gap between legs is not ours to choose where it is given.
        let stages = if self.tuning.space.is_some() { &STAGES[2..3] } else { &STAGES[..] };
        for (i, &stage) in stages.iter().enumerate() {
            self.stage = stage;
            for pushes in [false, true] {
                if self.is_enough() || pushes && !can_push {
                    continue;
                }
                let new = self.plan(world, pushes);
                if gain(&new) <= gain(&self.laid) + if i > 0 { SLACK } else { 0 } {
                    continue;
                }
                let old = std::mem::replace(&mut self.laid, new);
                if !pushes {
                    self.take_back(world);
                    has_pushed = false;
                } else if self.push(world) {
                    has_pushed = true;
                } else {
                    self.laid = old;
                }
            }
        }
        if !has_pushed {
            self.put(world, ROOT);
        }
        self.is_enough()
    }

    fn take_back(&mut self, world: &mut World) {
        self.node = ROOT;
        world.kill_children(ROOT);
    }

    /// Finds shapes for all that is wanted. One pattern does it all, if one can.
    fn plan(&self, world: &World, pushes: bool) -> Vec<Laid> {
        let add = self.task.add.map_or(f64::INFINITY, f64::from);
        if add <= EXACT {
            return Vec::new();
        }
        let gain = |all: &[Laid]| all.iter().map(|l| f64::from(l.shaped.gain)).sum::<f64>();
        let mut best: Vec<Laid> = Vec::new();
        let span = |all: &[Laid]| all.iter().map(|l| l.shaped.span()).sum::<f64>();
        let most = self.tuning.span.map_or(f64::INFINITY, f64::from);
        let is_enough = |laid: &[Laid]| (gain(laid) - add).abs() <= f64::from(SLACK);
        let mut patterns = self.patterns();
        if !self.stage.is_mixed && self.tuning.span.is_none() {
            patterns.truncate(1);
        }
        for &pattern in &patterns {
            let laid = self.attempt(world, pattern, pushes, Vec::new(), add);
            let is_better = match (is_enough(&laid), is_enough(&best)) {
                (true, true) => span(&laid) < span(&best),
                (true, false) => true,
                (false, true) => false,
                (false, false) => gain(&laid) > gain(&best),
            };
            if is_better {
                best = laid;
            }
            if is_enough(&best) && span(&best) <= most || add.is_infinite() && !best.is_empty() {
                return best;
            }
        }
        if is_enough(&best) {
            return best;
        }
        // The others do what is left over.
        for &pattern in &patterns {
            let left = add - gain(&best);
            if left > f64::from(SLACK) {
                best = self.attempt(world, pattern, pushes, best, left);
            }
        }
        best
    }

    fn patterns(&self) -> Vec<Pattern> {
        use Pattern::{Accordion, Auto, Sawtooth, Trombone};
        match self.tuning.pattern {
            Auto | Accordion => vec![Accordion, Sawtooth],
            Trombone => vec![Trombone, Accordion, Sawtooth],
            Sawtooth => vec![Sawtooth, Accordion],
        }
    }

    /// Lays shapes of one pattern, with those that are there already, until it is enough.
    fn attempt(
        &self,
        world: &World,
        pattern: Pattern,
        pushes: bool,
        mut laid: Vec<Laid>,
        mut add: f64,
    ) -> Vec<Laid> {
        let mut out_of_use: Vec<usize> = laid.iter().map(|l| l.field).collect();
        // Distances that turned out to be larger than expected.
        let mut learned: HashMap<ItemId, Nm> = HashMap::new();
        while add > EXACT {
            let sides: Vec<Segment> =
                laid.iter().flat_map(|l| &l.chains).flat_map(|c| c.iter()).collect();
            let rooms: Vec<(usize, Room, Vec<Limits>)> = (0..self.fields.len())
                .filter(|f| !out_of_use.contains(f))
                .filter_map(|f| self.room(world, f, pattern, pushes, &sides, &learned))
                .collect();
            let used: f64 = laid.iter().map(|l| l.shaped.span()).sum();
            let span = self.tuning.span.map(|s| f64::from(s) - used);
            let Some((f, fit, space)) = best_fit(&rooms, pattern, add, span) else { break };
            let turns = rooms.iter().find(|r| r.0 == f).map(|r| r.2[0].turns);
            let Some(turns) = turns else { break };
            let new = self.draw(f, &fit, pattern, space, &turns);
            let close = self.too_close(world, &new, pushes);
            if close.as_ref().is_none_or(|c| !c.is_empty()) {
                let mut is_news = false;
                for hit in close.into_iter().flatten() {
                    let known = learned.entry(hit.item).or_insert(-1);
                    is_news |= hit.clearance > *known;
                    *known = hit.clearance.max(*known);
                }
                if !is_news {
                    out_of_use.push(f);
                }
                continue;
            }
            out_of_use.push(f);
            add -= f64::from(new.shaped.gain);
            laid.push(new);
        }
        laid
    }

    /// The room beside a field, and what the shape there has to keep to, from low to high.
    fn room(
        &self,
        world: &World,
        f: usize,
        pattern: Pattern,
        pushes: bool,
        laid: &[Segment],
        learned: &HashMap<ItemId, Nm>,
    ) -> Option<(usize, Room, Vec<Limits>)> {
        let (field, tuning) = (&self.fields[f], &self.tuning);
        let width = f64::from(self.lines[field.parts[0].0].width);
        let (body, gap) = (field.body(&self.lines), field.gap(&self.lines));
        let least = body + width;
        let space =
            tuning.space.map_or(body + self.stage.apart * width.max(gap.unwrap_or(0.0)), f64::from);
        let space = space.max(least);
        let turns = Turns::new(tuning.corners, tuning.roundness, space, field.off(), width);
        let most = tuning.height.map(f64::from);
        let heights: Vec<f64> = match (pattern, most) {
            (Pattern::Sawtooth, _) => {
                let one = gap.unwrap_or(width);
                [1.0, 2.0, 3.0]
                    .iter()
                    .map(|n| n * one)
                    .filter(|&h| most.is_none_or(|m| h <= m))
                    .collect()
            }
            (_, Some(most)) => vec![most],
            _ if tuning.span.is_some() => HEIGHTS.iter().map(|n| n / 4.0 * space).collect(),
            _ => HEIGHTS.iter().map(|n| n * space).collect(),
        };
        let heights = if heights.is_empty() { vec![most?] } else { heights };
        let highest = heights.iter().copied().fold(0.0, f64::max);
        let (flat, step) = (3.0 * width, field::step_for(space));
        let wanted = Wanted {
            lines: &self.lines,
            own: &self.own,
            laid,
            learned,
            apart: (space - body) as Nm,
            step: if pattern == Pattern::Sawtooth { step.min(width / 2.0) } else { step },
            height: highest,
            pushes,
        };
        if Base::new(&field.base).length < space {
            return None;
        }
        let mut room = wanted.room(world, ROOT, field);
        self.keep_within(field, &mut room)?;
        let end = turns.radius + wave::shortest(width);
        room.keep_only(end, room.base.length - end);
        self.task.keep.iter().for_each(|side| room.close_along(side));
        let limits = |&height: &f64| Limits {
            space,
            least: f64::from(tuning.least).max(2.0 * turns.radius + wave::shortest(width)),
            height,
            turns,
            flat,
            side: tuning.side,
            near: tuning.near,
        };
        Some((f, room, heights.iter().map(limits).collect()))
    }

    /// Closes a room outside of the stretch that the user wants. None if nothing is left.
    fn keep_within(&self, field: &Field, room: &mut Room) -> Option<()> {
        let Some(within) = self.task.within else { return Some(()) };
        let (line, side) = field.parts[0];
        if line != 0 {
            return None;
        }
        let chain = &self.lines[line].chain;
        let place = |p: Pt| {
            let side = chain.nearest_side(p);
            (side, chain.side(side).nearest(p))
        };
        let [mut a, mut b] = within.map(place);
        let along = |p: &(usize, Pt)| (p.0, distance(chain.side(p.0).a, p.1));
        if along(&a) > along(&b) {
            std::mem::swap(&mut a, &mut b);
        }
        if side < a.0 || side > b.0 {
            return None;
        }
        let place = |p: Pt| room.base.place(p.vec()).x;
        let ends = chain.side(side);
        let from = place(if side == a.0 { a.1 } else { ends.a });
        let to = place(if side == b.0 { b.1 } else { ends.b });
        room.keep_only(from.min(to), from.max(to));
        Some(())
    }

    fn draw(&self, f: usize, fit: &Fit, pattern: Pattern, space: f64, turns: &Turns) -> Laid {
        let field = &self.fields[f];
        let base = Base::new(&field.base);
        let line = &self.lines[field.parts[0].0];
        let draw = |&off: &f64| wave::draw(&base, &fit.way, off, turns, line.width);
        let chains: Vec<Chain> = field.offs.iter().map(draw).collect();
        let corners = |c: &Chain| {
            // The ends of the straight part are left out.
            let own = 1..c.len() - 1;
            own.filter(|&i| !c.on_arc(i) || c.is_arc_start(i) || c.is_arc_end(i))
                .map(|i| c.points()[i])
                .collect()
        };
        let shaped = Shaped {
            pattern,
            points: chains.iter().map(corners).collect(),
            net: NetId(line.net.code().unwrap_or(0)),
            layer: self.layers.layer(line.layer()).unwrap_or(Layer::F_CU),
            gain: fit.gain.round() as Nm,
            height: fit.height.round() as Nm,
            space: space as Nm,
            gap: field.gap(&self.lines).map(|g| g.round() as Nm),
        };
        Laid { field: f, chains, shaped }
    }

    /// What is too close to a shape. Some rules depend on the place, and only now it is known.
    /// None if the shape can't be used at all.
    fn too_close(&self, world: &World, new: &Laid, pushes: bool) -> Option<Vec<Obstacle>> {
        let kinds = if pushes { Kinds::SOLID } else { Kinds::ANY };
        let hits = |line: usize, side, limit, but: &[ItemId]| {
            let is_other = |id: ItemId, _: &crate::item::Thing| {
                !self.own.contains(&id.whole()) && !but.contains(&id)
            };
            let search = Search { filter: Some(&is_other), limit, ..Search::any(kinds) };
            world.hits(ROOT, &(&self.lines[line].track(side)).into(), &search)
        };
        let mut found = Vec::new();
        for (&(line, s), chain) in self.fields[new.field].parts.iter().zip(&new.chains) {
            if chain.self_crossing().is_some() {
                return None;
            }
            // What was too close to the track as it was, such as the next pad, is not our doing.
            // But a part of the track can need more room than all of it: some rules hold for
            // tracks that touch an area.
            let old = self.lines[line].chain.side(s);
            let was_close: Vec<ItemId> =
                hits(line, old, None, &[]).iter().map(|o| o.item).collect();
            let is_old = |p: Pt| old.distance_to(p) <= 1;
            for side in chain.iter() {
                let but = if is_old(side.a) && is_old(side.b) { &was_close[..] } else { &[] };
                found.extend(hits(line, side, Some(1), but));
            }
        }
        Some(found)
    }

    /// The lines that got longer, before and after.
    fn changed(&self) -> Vec<(Line, Line)> {
        let mut out = Vec::new();
        for (i, old) in self.lines.iter().enumerate() {
            // By side, and by the place on that side.
            let mut parts: Vec<(usize, Nm, Chain)> = Vec::new();
            for laid in &self.laid {
                for (&(line, side), chain) in self.fields[laid.field].parts.iter().zip(&laid.chains)
                {
                    if line != i {
                        continue;
                    }
                    let start = old.chain.side(side).a;
                    let ends = [chain.first(), chain.last()].map(|p| distance(start, p));
                    let chain = if ends[0] > ends[1] { chain.reversed() } else { chain.clone() };
                    parts.push((side, ends[0].min(ends[1]), chain));
                }
            }
            if parts.is_empty() {
                continue;
            }
            parts.sort_by_key(|p| (p.0, p.1));
            let mut chain = old.chain.clone();
            // From the last side on, so that the numbers of the others stay the same.
            for group in parts.chunk_by(|a, b| a.0 == b.0).rev() {
                let side = old.chain.side(group[0].0);
                let mut with = Chain::from([side.a]);
                group.iter().for_each(|p| with.append(&p.2));
                with.push(side.b);
                chain.replace(group[0].0, group[0].0 + 1, &with);
            }
            chain.tidy();
            out.push((old.clone(), Line { links: Vec::new(), ..old.along(chain) }));
        }
        out
    }

    /// Puts the result into a branch of its own.
    fn put(&mut self, world: &mut World, from: NodeId) {
        let changed = self.changed();
        self.node = world.branch(from);
        self.moved.clear();
        for (mut old, mut new) in changed {
            world.remove_line(self.node, &mut old);
            self.moved.push(Moved::Line(new.clone()));
            world.add_line(self.node, &mut new, false);
        }
    }

    /// The same, pushing aside what is in the way. False if that does not work.
    fn push(&mut self, world: &mut World) -> bool {
        self.take_back(world);
        let changed = self.changed();
        let base = world.branch(ROOT);
        for (old, _) in &changed {
            world.remove_line(base, &mut old.clone());
        }
        let mut shove = Shove::new(base);
        for (_, new) in &changed {
            shove.add_head(world, new, Policy::default());
        }
        let is_done = shove.run(world, &self.settings) == Outcome::Done
            && !(0..changed.len()).any(|i| shove.is_head_changed(i));
        if !is_done {
            world.kill(base);
            return false;
        }
        let node = world.branch(shove.current());
        if changed.iter().any(|(_, new)| world.is_blocked(node, new)) {
            world.kill(base);
            return false;
        }
        self.moved.clear();
        for (_, mut new) in changed {
            self.moved.push(Moved::Line(new.clone()));
            world.add_line(node, &mut new, false);
        }
        self.node = node;
        true
    }
}

/// Less than this does not count, for lengths in whole nanometres.
const SLACK: Nm = 200;

/// The best shape for one of the rooms. The lowest height is taken that gives enough, in one room
/// or in all of them together, and that takes no more of the track than `span`.
fn best_fit(
    rooms: &[(usize, Room, Vec<Limits>)],
    pattern: Pattern,
    add: f64,
    span: Option<f64>,
) -> Option<(usize, Fit, f64)> {
    let fit = |room: &Room, limits: &Limits, add: f64| match pattern {
        Pattern::Trombone => fit::fit_trombone(room, limits, add),
        Pattern::Sawtooth => fit::fit_sawtooth(room, limits, add),
        Pattern::Auto | Pattern::Accordion => fit::fit_accordion(room, limits, add),
    };
    let levels = rooms.iter().map(|r| r.2.len()).max()?;
    let (mut last, mut wide) = (None, None);
    for level in 0..levels {
        let limits = |r: &(usize, Room, Vec<Limits>)| r.2[level.min(r.2.len() - 1)];
        let mut best: Option<(usize, Fit, f64)> = None;
        let (mut sum, mut spans) = (0.0, 0.0);
        for r in rooms {
            let limits = limits(r);
            let Some(fit) = fit(&r.1, &limits, add).filter(|f| f.gain > 0.0) else { continue };
            sum += fit.gain;
            spans += fit.span();
            if best.as_ref().is_none_or(|b| fit.beats(&b.1, add)) {
                best = Some((r.0, fit, limits.space));
            }
        }
        let own = best.as_ref().filter(|b| b.1.is_enough(add)).map(|b| b.1.span());
        if sum < add - EXACT {
            last = best.or(last);
        } else if span.is_none_or(|span| own.unwrap_or(spans) <= span) {
            return best;
        } else {
            wide = best;
        }
    }
    wide.or(last)
}
