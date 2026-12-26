//! Tracks that get narrower where a pad is smaller than they are, or where there is no room for
//! them at a pad.
//!
//! The narrow part, the neck, goes from the pad to the nearest place where the track has room
//! with its full width. From there on it is laid like any other track. So a track with necks is
//! made of up to three tracks, but moves with the mouse as one.

use crate::chain::Chain;
use crate::dir::{Dir, Turn};
use crate::item::{Item, Kinds, Net, Thing};
use crate::lay::Lay;
use crate::line::Line;
use crate::maze::{Fineness, Maze, Port};
use crate::seg::{between, cross, distance, dot, halved, seg};
use crate::settings::{Mode, Sizes};
use crate::world::{ItemId, NodeId, Search, World};
use ecad_geom::{Nm, Pt, Rect};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Widths are tried in steps of this.
const STEP: Nm = 10_000;
/// The largest side of a grid, in steps.
const MOST: Nm = 120;
/// The grid is not finer than this part of the width.
const FINE: Nm = 4;
/// How far to look for a place with room, beside what the width and the pad need.
const AROUND: Nm = 1_500_000;

/// The narrow part of a track or pair.
#[derive(Clone, Debug)]
pub struct Neck {
    /// One for each line, from the pad to where it gets its full width.
    pub ways: Vec<Chain>,
    pub sizes: Sizes,
    /// So many times worse it is than a wide track of the same length.
    weight: i64,
}

/// Puts together what `find` gives for each of these kinds of things that are in the way, the
/// ways that need no pushing first. None if the full width needs no neck.
pub fn gather(
    kinds: &[Kinds],
    mut find: impl FnMut(Kinds) -> Option<Vec<Neck>>,
) -> Option<Vec<Neck>> {
    let mut all: Vec<Neck> = Vec::new();
    for &kinds in kinds {
        for neck in find(kinds)? {
            if all.iter().all(|other| other.ways != neck.ways) {
                all.push(neck);
            }
        }
    }
    let widest = all.iter().map(|n| n.sizes.width).max().unwrap_or(0);
    for neck in &mut all {
        neck.weight = i64::from(1 + widest / neck.sizes.width.max(1));
    }
    Some(all)
}

/// What a neck goes around: what can't be pushed away, or everything.
pub fn in_the_way(mode: Mode) -> &'static [Kinds] {
    match mode {
        Mode::MarkObstacles => &[],
        Mode::WalkAround => &[Kinds::ANY],
        Mode::Shove => &[Kinds::ANY, Kinds::SOLID],
    }
}

impl Neck {
    pub fn new(ways: Vec<Chain>, sizes: Sizes) -> Neck {
        Neck { ways, sizes: chosen(sizes), weight: 2 }
    }

    /// The place where the full width starts, in the middle of a pair.
    pub fn end(&self) -> Pt {
        match &self.ways[..] {
            [p, n] => halved(p.last() + n.last()),
            all => all[0].last(),
        }
    }

    /// The way on from there.
    pub fn dir(&self) -> Dir {
        Dir::along(&self.ways[0].last_side())
    }

    pub fn length(&self) -> i64 {
        self.ways.iter().map(Chain::length).max().unwrap_or(0)
    }

    pub fn reversed(&self) -> Vec<Chain> {
        self.ways.iter().map(Chain::reversed).collect()
    }

    /// How bad it is for a track to a place, as a length. The way to the place is not in it.
    fn detour(&self, to: Pt) -> i64 {
        let ahead = between(self.end(), to);
        let is_back = dot(ahead, between(Pt::default(), self.dir().vector())) < 0;
        let far = distance(self.end(), to) as i64;
        self.weight * self.length() + if is_back { self.length() + far / 2 } else { 0 }
    }

    fn cost(&self, to: Pt) -> i64 {
        self.detour(to) + distance(self.end(), to) as i64
    }

    /// The same for a track with a neck at both ends.
    fn cost_between(&self, other: &Neck) -> i64 {
        self.cost(other.end()) + other.detour(self.end())
    }

    /// Whether the two lines of a pair can run from one to the other without crossing.
    fn suits(&self, other: &Neck) -> bool {
        let is_left = |neck: &Neck| {
            let [p, n] = &neck.ways[..] else { return None };
            let dir = between(Pt::default(), neck.dir().vector());
            Some(cross(dir, between(n.last(), p.last())) > 0)
        };
        // Both look outwards.
        is_left(self).is_none_or(|left| is_left(other) != Some(left))
    }
}

/// The widths to try for a neck, the widest first. `side` is that of the pad.
pub fn widths(full: Nm, side: Option<Nm>, least: Nm) -> Vec<Nm> {
    let first = side.map_or(full, |side| side.min(full)).max(least);
    let mut all = vec![first];
    for part in [0.75, 0.5, 0.35, 0.25] {
        let width = (f64::from(first) * part) as Nm / STEP * STEP;
        if width > least {
            all.push(width);
        }
    }
    all.push(least);
    all.retain(|&w| w > 0 && w < full);
    all.dedup();
    all
}

/// Looks for the necks of a single track.
pub struct Room<'a> {
    pub world: &'a World<'a>,
    pub node: NodeId,
    /// Has the net, the layer and the full width.
    pub line: Line,
    /// What it can't push away.
    pub kinds: Kinds,
}

impl Room<'_> {
    /// The pads of the net at a place that are narrower than the track.
    fn side_at(&self, at: Pt) -> Option<Nm> {
        let here = self.world.at_point(self.node, at).into_iter().map(|id| self.world.item(id));
        let own = here.filter(|i| i.net == self.line.net && i.layers.has(self.line.layer()));
        own.filter_map(|i| i.side).min()
    }

    /// The necks from a place, the best first. None if the track needs none. There may be no way.
    pub fn necks(&self, at: Pt, sizes: Sizes) -> Option<Vec<Neck>> {
        let full = self.line.width;
        // The full width stays off the pads that are too small for it.
        let is_small = |t: &Thing| t.item.side.is_some_and(|side| side < full);
        let counts = |_: ItemId, t: &Thing| match t.net() == self.line.net {
            true => is_small(t),
            false => t.kind().any_of(self.kinds),
        };
        let touches = |a: &Thing, b: &Thing| (a.net() == b.net()).then_some(0);
        let wide = Search {
            filter: Some(&counts),
            clearance: Some(&touches),
            other_nets_only: false,
            override_exempt: true,
            ..Search::default()
        };
        let is_free = |width: Nm, search: &Search| {
            let spot = Item::segment(seg(at, at), width, self.line.net, self.line.layer());
            let search = Search { limit: Some(1), ..*search };
            self.world.hits(self.node, &(&spot).into(), &search).is_empty()
        };
        if is_free(full, &wide) {
            return None;
        }
        let least = self.world.rules.least_width(self.line.net, at, self.line.layer()).max(1);
        let side = self.side_at(at);
        let narrow = Search { limit: None, ..Search::any(self.kinds) };
        let margin = full + side.unwrap_or(full) + AROUND;
        for width in widths(full, side, least) {
            if !is_free(width, &narrow) {
                continue;
            }
            let line = Line { width, ..self.line.clone() };
            let fineness = Fineness { finest: width / FINE, most: MOST, margin, run: width / 2 };
            let grid = |search, line| {
                let places = std::iter::once(at);
                Maze::new(self.world, self.node, search, line, places, fineness)
            };
            let (thin, thick) = (grid(narrow, &line), grid(wide, &self.line));
            // Straight ways are looked at more exactly than the grid can. They fit between pads
            // that leave no more room than the rules ask for.
            let straight = |dir: Dir| {
                let end = thick.first_room(at, dir, full / 2)?;
                let way: Chain = [at, end].into_iter().collect();
                let is_free = way.sides() > 0
                    && self.world.line_hit(self.node, &line.along(way.clone()), &narrow).is_none();
                is_free.then_some(way)
            };
            let mut ways: Vec<Chain> = Dir::all().filter_map(straight).collect();
            let from = Port { at, dir: Dir::NONE, cost: 0 };
            for path in thin.exits(&[from], &thick, full / 2) {
                let dir = |way: &Chain| Dir::along(&way.last_side());
                if path.chain.sides() > 0 && ways.iter().all(|w| dir(w) != dir(&path.chain)) {
                    ways.push(path.chain);
                }
            }
            if !ways.is_empty() {
                let sizes = Sizes { width, ..sizes };
                return Some(ways.into_iter().map(|w| Neck::new(vec![w], sizes)).collect());
            }
        }
        Some(Vec::new())
    }
}

/// How well a track goes on at a corner, the best being 0.
pub fn sharpness(turn: Turn) -> u8 {
    match turn {
        Turn::Straight | Turn::Obtuse | Turn::Unknown => 0,
        Turn::Right => 1,
        Turn::Acute => 2,
        Turn::Back => 3,
    }
}

/// What can be laid with necks.
pub trait Legs: Lay + Clone {
    /// The necks from where it starts now, for these full sizes. None if it needs none.
    fn necks(&self, world: &World, sizes: Sizes) -> Option<Vec<Neck>>;

    /// The same from something that it is to end at.
    fn necks_at(&self, world: &World, to: Pt, at: ItemId, sizes: Sizes) -> Option<Vec<Neck>>;

    /// Lays along these ways, one for each line. Up to the last corner it is fixed then. False if
    /// something is in the way.
    fn follow(&mut self, world: &mut World, ways: &[Chain], target: Option<(Pt, ItemId)>) -> bool;

    /// Goes to the end of a neck. `other` tries it another way. Tells how sharp the corner between
    /// the two is, or None if it does not get there.
    fn go_to_neck(&mut self, world: &mut World, neck: &Neck, other: bool) -> Option<u8>;

    /// So many times [`Legs::way_between`] may find a way. A pair takes all corners that it needs
    /// by itself.
    fn attempts(&self) -> usize {
        0
    }

    /// The best way with all corners it takes from one of these places to one of those, and which
    /// two it connects.
    fn way_between(
        &self,
        _world: &World,
        _from: &[Port],
        _into: &[Port],
        _to: Pt,
        _attempt: usize,
    ) -> Option<(usize, usize, Vec<Chain>)> {
        None
    }

    /// Forgets the last move, but not what is fixed.
    fn rest(&mut self, world: &mut World);

    /// Takes over how another one has got to the mouse.
    fn take_way(&mut self, other: &Self);
}

/// The state of a track where nothing has moved since it was fixed, so one can go back to it.
#[derive(Clone, Debug)]
struct Saved<L> {
    lay: L,
    /// All branches from this one on are newer.
    since: usize,
}

impl<L: Legs> Saved<L> {
    fn new(world: &mut World, lay: &L) -> Saved<L> {
        let mut lay = lay.clone();
        lay.rest(world);
        Saved { lay, since: world.next_node() }
    }

    fn back(&self, world: &mut World) -> L {
        world.kill_since(self.since);
        self.lay.clone()
    }
}

/// The necks at a place, or None if it needs none.
type Found = Option<Arc<[Neck]>>;

/// How the track starts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Start {
    /// With its full width.
    Full,
    /// It is narrow all the way.
    Narrow(Sizes),
    /// With one of the necks.
    Neck(usize),
}

/// Lays a track or pair with necks. A click fixes all of its parts, and taking the click back
/// takes all of them back.
#[derive(Clone, Debug)]
pub struct Necked<L> {
    /// How it was after the last click.
    base: Saved<L>,
    /// The same with the neck where it starts, and how that is.
    begun: Saved<L>,
    start: Option<Start>,
    /// As it is shown.
    lay: L,
    /// How it was on the way to the mouse, before it got a neck at what is there.
    before_end: Option<L>,
    /// How it was before each click.
    clicks: Vec<Saved<L>>,
    /// With the full width.
    sizes: Sizes,
    /// Whether to make necks at all.
    narrows: bool,
    /// The necks from where it starts, once they are needed.
    starts: Option<Arc<[Neck]>>,
    /// Those that something is in the way of.
    blocked: Vec<usize>,
    /// Those of the last target. None if it needs none.
    ends: Option<(Pt, ItemId, Found)>,
    /// How sharp the corner is when it goes from this start to this one of them, one way or the
    /// other. None if it does not get there.
    tried: Vec<(Start, usize, bool, Option<u8>)>,
    with_via: bool,
    /// The user has chosen how it starts, so it keeps its neck.
    is_flipped: bool,
}

impl<L: Legs> Necked<L> {
    pub fn new(world: &mut World, lay: L, narrows: bool) -> Necked<L> {
        let base = Saved::new(world, &lay);
        Necked {
            begun: base.clone(),
            start: Some(Start::Full),
            before_end: None,
            clicks: Vec::new(),
            sizes: lay.sizes(),
            narrows,
            starts: None,
            blocked: Vec::new(),
            ends: None,
            tried: Vec::new(),
            with_via: false,
            is_flipped: false,
            base,
            lay,
        }
    }

    /// Starts over from the last click with the next move.
    fn forget(&mut self, world: &mut World) {
        self.lay = self.base.back(world);
        self.before_end = None;
        self.is_flipped = false;
        self.look_again();
    }

    /// The necks have to be found anew.
    fn look_again(&mut self) {
        (self.start, self.starts, self.ends) = (None, None, None);
        self.blocked.clear();
        self.tried.clear();
    }

    /// Takes the neck at the end away, but keeps the way there.
    fn drop_end(&mut self, world: &mut World) {
        if let Some(before) = self.before_end.take() {
            self.go_back_to(world, &before);
        }
    }

    fn go_back_to(&mut self, world: &mut World, before: &L) {
        self.lay = self.begun.back(world);
        self.lay.take_way(before);
        self.lay.set_via(world, self.with_via);
    }

    fn starts(&mut self, world: &World) -> Arc<[Neck]> {
        let find = || match self.narrows {
            true => self.base.lay.necks(world, self.sizes).unwrap_or_default().into(),
            false => Arc::default(),
        };
        self.starts.get_or_insert_with(find).clone()
    }

    fn ends(&mut self, world: &World, to: Pt, target: Option<ItemId>) -> Found {
        let target = target.filter(|&t| self.narrows && !self.with_via && world.exists(t))?;
        if let Some((_, _, known)) = self.ends.as_ref().filter(|e| (e.0, e.1) == (to, target)) {
            return known.clone();
        }
        let found = self.base.lay.necks_at(world, to, target, self.sizes).map(Arc::from);
        self.ends = Some((to, target, found.clone()));
        self.tried.clear();
        found
    }

    /// Lays the start. False if something is in the way of the neck.
    fn begin(&mut self, world: &mut World, start: Start) -> bool {
        if self.start == Some(start) {
            return true;
        }
        if matches!(start, Start::Neck(i) if self.blocked.contains(&i)) {
            return false;
        }
        self.before_end = None;
        self.lay = self.base.back(world);
        let mut is_there = true;
        match start {
            Start::Full => self.lay.set_sizes(chosen(self.sizes), world),
            Start::Narrow(sizes) => self.lay.set_sizes(sizes, world),
            Start::Neck(i) => {
                let necks = self.starts(world);
                self.lay.set_sizes(necks[i].sizes, world);
                is_there = self.lay.follow(world, &necks[i].ways, None)
                    && keeps(&mut self.lay, world)
                    && self.lay.ends().0 == necks[i].end();
                if !is_there {
                    self.blocked.push(i);
                    self.lay = self.base.back(world);
                }
                self.lay.set_sizes(chosen(self.sizes), world);
            }
        }
        self.begun = Saved::new(world, &self.lay);
        self.lay = self.begun.lay.clone();
        self.lay.set_via(world, self.with_via);
        self.start = Some(if is_there { start } else { Start::Full });
        is_there
    }

    /// Starts with the neck that suits the way to a place.
    fn begin_for(&mut self, world: &mut World, to: Pt) {
        const BETTER: i64 = 4;
        let necks = self.starts(world);
        let mut order: Vec<(i64, usize)> =
            necks.iter().enumerate().map(|(i, n)| (n.cost(to), i)).collect();
        order.sort_unstable();
        if let Some(Start::Neck(now)) = self.start {
            // It does not jump from one to the other when they are about as good.
            let margin = necks[now].length() / BETTER;
            if self.is_flipped || order[0].0 + margin >= necks[now].cost(to) {
                return;
            }
        }
        let is_there = order.into_iter().any(|(_, i)| self.begin(world, Start::Neck(i)));
        if !is_there {
            self.begin(world, Start::Full);
        }
    }

    /// Goes to a target through one of its necks. False if there is no way.
    fn enter(&mut self, world: &mut World, to: (Pt, ItemId), ends: &[Neck]) -> bool {
        /// So many pairs of a neck at the start and one at the end are tried.
        const TRIES: usize = 4;
        /// If it takes longer than this, it is hopeless.
        const PATIENCE: Duration = Duration::from_millis(150);
        /// Smooth ways first, then any.
        const SHARP: [u8; 2] = [0, 3];
        let begun = Instant::now();
        let from = self.base.lay.ends().0;
        let starts = self.starts(world);
        let mut order: Vec<(i64, Start, usize)> = match starts.is_empty() {
            true => {
                ends.iter().enumerate().map(|(i, end)| (end.cost(from), Start::Full, i)).collect()
            }
            false => {
                let starts = starts.iter().enumerate();
                let all = starts.flat_map(|(i, start)| {
                    let ends = ends.iter().enumerate().filter(|(_, end)| start.suits(end));
                    ends.map(move |(e, end)| (start.cost_between(end), Start::Neck(i), e))
                });
                all.filter(|a| !self.is_flipped || self.start == Some(a.1)).collect()
            }
        };
        order.sort_by_key(|o| o.0);
        for most in SHARP {
            let mut tries = 0;
            for &(_, start, end) in &order {
                if tries == TRIES || !self.begin(world, start) {
                    continue;
                }
                tries += 1;
                let (neck, before) = (&ends[end], self.lay.clone());
                for other in [false, true] {
                    let known = self.tried.iter().find(|t| (t.0, t.1, t.2) == (start, end, other));
                    let is_hopeless = match known {
                        Some(known) => known.3.is_none_or(|sharp| sharp > most),
                        None => begun.elapsed() > PATIENCE,
                    };
                    if is_hopeless {
                        continue;
                    }
                    let sharp = self.go_to_neck(world, neck, other);
                    self.tried.push((start, end, other, sharp));
                    if sharp.is_some_and(|sharp| sharp <= most) && self.end_with(world, neck, to) {
                        self.before_end = Some(before);
                        return true;
                    }
                    self.go_back_to(world, &before);
                }
            }
        }
        false
    }

    /// Goes to the end of a neck and fixes the track there. Tells how sharp the corner is then.
    fn go_to_neck(&mut self, world: &mut World, neck: &Neck, other: bool) -> Option<u8> {
        let sharp = self.lay.go_to_neck(world, neck, other)?;
        let end = neck.end();
        let is_kept =
            self.lay.ends().0 == end || keeps(&mut self.lay, world) && self.lay.ends().0 == end;
        is_kept.then_some(sharp)
    }

    /// Lays a neck from where the track is to its target. False if something is in the way.
    fn end_with(&mut self, world: &mut World, neck: &Neck, to: (Pt, ItemId)) -> bool {
        self.lay.set_sizes(neck.sizes, world);
        self.lay.follow(world, &neck.reversed(), Some(to))
    }

    /// Is led to a place past all that is in the way. The search finds out by itself which necks
    /// are best for that.
    fn lead_between(
        &mut self,
        world: &mut World,
        to: Pt,
        target: Option<ItemId>,
        ends: &[Neck],
    ) -> bool {
        const CLOSED: i64 = i64::MAX;
        let starts = self.starts(world);
        let port = |neck: &Neck| Port {
            at: neck.end(),
            dir: neck.dir(),
            cost: neck.weight * neck.length(),
        };
        let plain = |at: Pt| vec![Port { at, dir: Dir::NONE, cost: 0 }];
        let mut from = match starts.is_empty() {
            true => plain(self.base.lay.ends().0),
            false => starts.iter().map(port).collect(),
        };
        let mut into = match ends.is_empty() {
            true => plain(to),
            false => ends.iter().map(port).collect(),
        };
        self.begin(world, Start::Full);
        for attempt in 0..self.base.lay.attempts() {
            // Necks that something is in the way of are left out the next time.
            loop {
                self.blocked.iter().for_each(|&i| from[i].cost = CLOSED);
                self.lay = self.begun.back(world);
                let found = self.base.lay.way_between(world, &from, &into, to, attempt);
                let Some((start, end, ways)) = found else { break };
                let start = if starts.is_empty() { Start::Full } else { Start::Neck(start) };
                if !self.begin(world, start) {
                    continue;
                }
                self.lay = self.begun.back(world);
                let before = self.lay.clone();
                let is_there = match (ends.get(end), target) {
                    (Some(neck), Some(target)) => {
                        let is_there = self.lay.follow(world, &ways, None)
                            && keeps(&mut self.lay, world)
                            && self.lay.ends().0 == neck.end();
                        if is_there && !self.end_with(world, neck, (to, target)) {
                            into[end].cost = CLOSED;
                            continue;
                        }
                        self.before_end = is_there.then_some(before);
                        is_there
                    }
                    _ => {
                        self.lay.set_via(world, self.with_via);
                        self.lay.follow(world, &ways, target.map(|t| (to, t)))
                    }
                };
                if is_there {
                    return true;
                }
                break;
            }
        }
        self.start = None;
        false
    }

    /// Goes to a place without a neck there.
    fn go(&mut self, world: &mut World, to: Pt, target: Option<ItemId>, leads: bool) -> bool {
        match leads {
            true => self.lay.lead(world, to, target),
            false => self.lay.go_to(world, to, target),
        }
    }

    /// Goes to a place, or is led there past all that is in the way.
    fn run(&mut self, world: &mut World, to: Pt, target: Option<ItemId>, leads: bool) -> bool {
        self.drop_end(world);
        let starts = self.starts(world);
        let ends = self.ends(world, to, target);
        if starts.is_empty() && ends.is_none() {
            self.begin(world, Start::Full);
            return self.go(world, to, target, leads);
        }
        let ends = ends.unwrap_or_default();
        // Where there is no way for the two necks and something between them, it stays narrow.
        let from = self.base.lay.ends().0;
        let shortest = |necks: &[Neck]| necks.iter().map(Neck::length).min().unwrap_or(0);
        let between = if ends.is_empty() { 0 } else { self.sizes.width as i64 };
        let sizes = starts.iter().chain(&*ends).map(|n| n.sizes).min_by_key(|s| s.width);
        if let Some(sizes) = sizes
            && distance(from, to) as i64 <= shortest(&starts) + shortest(&ends) + between
        {
            self.begin(world, Start::Narrow(sizes));
            return self.go(world, to, target, leads);
        }
        if let Some(target) = target
            && !ends.is_empty()
            && self.enter(world, (to, target), &ends)
        {
            return true;
        }
        if leads && ends.is_empty() {
            self.begin_best(world, to);
            if self.go(world, to, target, false) && self.lay.ends().1 == to {
                return true;
            }
        }
        if leads && self.lead_between(world, to, target, &ends) {
            return true;
        }
        self.begin_best(world, to);
        self.go(world, to, target, leads)
    }

    fn begin_best(&mut self, world: &mut World, to: Pt) {
        if self.starts(world).is_empty() {
            self.begin(world, Start::Full);
        } else {
            self.begin_for(world, to);
        }
    }
}

/// These sizes count also where a track goes on.
fn chosen(sizes: Sizes) -> Sizes {
    Sizes { is_width_chosen: true, ..sizes }
}

/// Fixes what is laid. False if that is not possible.
fn keeps<L: Lay>(lay: &mut L, world: &mut World) -> bool {
    let before = lay.ends().0;
    lay.is_ok() && !lay.fix(world, None, false) && lay.ends().0 != before
}

impl<L: Legs> Lay for Necked<L> {
    fn go_to(&mut self, world: &mut World, to: Pt, target: Option<ItemId>) -> bool {
        self.run(world, to, target, false)
    }

    fn lead(&mut self, world: &mut World, to: Pt, target: Option<ItemId>) -> bool {
        self.run(world, to, target, true)
    }

    fn fix(&mut self, world: &mut World, target: Option<ItemId>, finish: bool) -> bool {
        let before = self.lay.ends().0;
        if self.lay.fix(world, target, finish) {
            return true;
        }
        if self.lay.ends().0 == before {
            return false;
        }
        self.lay.set_sizes(chosen(self.sizes), world);
        let base = Saved::new(world, &self.lay);
        self.clicks.push(std::mem::replace(&mut self.base, base));
        self.with_via = false;
        self.forget(world);
        false
    }

    fn undo(&mut self, world: &mut World) -> Option<Pt> {
        let at = self.base.lay.ends().0;
        self.base = self.clicks.pop()?;
        self.with_via = false;
        self.forget(world);
        Some(at)
    }

    fn finish(&mut self, world: &mut World) -> Option<NodeId> {
        if !self.lay.is_done() {
            self.lay = self.base.back(world);
        }
        self.lay.finish(world)
    }

    fn set_layer(&mut self, world: &mut World, layer: i16) -> bool {
        if self.is_done() {
            return self.lay.set_layer(world, layer);
        }
        let mut lay = self.base.back(world);
        let is_set = lay.set_layer(world, layer);
        if is_set {
            self.base = Saved::new(world, &lay);
        }
        self.forget(world);
        is_set
    }

    fn set_via(&mut self, world: &mut World, with_via: bool) {
        self.drop_end(world);
        self.with_via = with_via;
        self.lay.set_via(world, with_via);
    }

    fn flip(&mut self, world: &mut World) {
        self.drop_end(world);
        self.lay.flip(world);
        self.is_flipped = true;
    }

    fn set_one_side(&mut self, on: bool) {
        for lay in [&mut self.base.lay, &mut self.begun.lay, &mut self.lay] {
            lay.set_one_side(on);
        }
    }

    fn set_sizes(&mut self, sizes: Sizes, world: &World) {
        if self.is_done() {
            return;
        }
        self.base.lay.set_sizes(sizes, world);
        // It may go on with the width of the track before.
        let sizes = Sizes { width: self.base.lay.sizes().width, ..sizes };
        if sizes != self.sizes {
            self.sizes = sizes;
            self.look_again();
        }
    }

    fn set_view(&mut self, view: Option<Rect>) {
        for lay in [&mut self.base.lay, &mut self.begun.lay, &mut self.lay] {
            lay.set_view(view);
        }
    }

    fn sizes(&self) -> Sizes {
        self.sizes
    }

    fn layer(&self) -> i16 {
        self.lay.layer()
    }

    fn nets(&self) -> Vec<Net> {
        self.lay.nets()
    }

    fn is_pair(&self) -> bool {
        self.lay.is_pair()
    }

    fn ends(&self) -> (Pt, Pt) {
        (if self.is_done() { self.lay.ends().0 } else { self.base.lay.ends().0 }, self.lay.ends().1)
    }

    fn all_ends(&self) -> Vec<(Pt, Pt)> {
        let from = self.base.lay.all_ends().into_iter().map(|e| e.0);
        from.zip(self.lay.all_ends()).map(|(from, now)| (from, now.1)).collect()
    }

    fn lines(&self) -> Vec<Line> {
        self.lay.lines()
    }

    fn node(&self) -> NodeId {
        self.lay.node()
    }

    fn current(&self) -> NodeId {
        self.lay.current()
    }

    fn is_ok(&self) -> bool {
        self.lay.is_ok()
    }

    fn is_placing_via(&self) -> bool {
        self.with_via
    }

    fn is_done(&self) -> bool {
        self.lay.is_done()
    }
}
