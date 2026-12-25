//! Lays both lines of a differential pair at once, from two pads, vias or tracks to the mouse.
//!
//! Other than a single track, a pair is laid anew from its start for each move.

use crate::chain::Chain;
use crate::dir::{Dir, is_one_of};
use crate::gates::{Ends, Fit, Gates, SMOOTH};
use crate::item::{Item, Kinds, Layers, Net, Thing};
use crate::lay::Lay;
use crate::line::Line;
use crate::neck::{Legs, Neck, gather, in_the_way, widths};
use crate::pair::{Dims, N, P, Pair};
use crate::pair_tidy::tidy;
use crate::seg::{Line as _, distance, distance_sq, halved};
use crate::settings::{Mode, Settings, Sizes};
use crate::shove::{Outcome, Policy, Shove};
use crate::walk::{SHORTEST, Status, Walk};
use crate::wide::{Goal, Wide};
use crate::world::{ItemId, NodeId, ROOT, Search, World};
use ecad_geom::{Nm, Pt, Rect};
use ecad_shape::Shape;

/// How far the gap may be off where the lines count as coupled.
const SLACK: Nm = 1000;

/// Lines may come this much closer than the gap, because outlines are rounded.
const ROUNDING: Nm = 20;

/// Where a pair starts, and the tracks there if they have to be cut.
/// At the end of a neck there are none.
#[derive(Clone, Debug)]
pub struct Start {
    pub ends: Ends,
    pub ids: Vec<ItemId>,
}

/// What a move goes to.
enum Aim<'a> {
    /// The mouse, and what is there.
    Mouse(Option<ItemId>),
    /// The end of a neck.
    Neck(&'a Neck),
}

/// How things were before a click.
#[derive(Clone, Debug)]
struct Fixed {
    from: Ends,
    layer: i16,
    is_diagonal: bool,
    is_chained: bool,
    base: NodeId,
}

/// Where a pair can start and go to.
#[derive(Clone, Debug)]
struct Plan {
    starts: Gates,
    /// None if any place around `to` will do.
    goals: Option<Gates>,
    to: Pt,
}

#[derive(Clone, Debug)]
pub struct PairPlacer {
    settings: Settings,
    sizes: Sizes,
    nets: [Net; 2],
    /// What has been found for the last move.
    trace: Pair,
    has_trace: bool,
    /// Nothing is in the way of the trace.
    is_free: bool,
    /// The own tracks and vias are in the way too.
    keeps_off_own: bool,
    /// The last trace that was free, and what it ended at.
    good: Option<(Pair, Option<Start>)>,
    /// How far it gets, if it does not get there.
    part: Option<Pair>,
    plan: Option<Plan>,
    from: Ends,
    /// What the pair ends at, if it got there.
    target: Option<Start>,
    end: Pt,
    is_diagonal: bool,
    next_diagonal: bool,
    /// Nothing is pushed yet on this branch.
    base: NodeId,
    node: NodeId,
    /// The branch with what belongs to the last move.
    last: Option<NodeId>,
    shove: Shove,
    fixed: Vec<Fixed>,
    with_via: bool,
    is_done: bool,
    is_chained: bool,
}

impl PairPlacer {
    pub fn new(
        world: &mut World,
        settings: Settings,
        sizes: Sizes,
        at: Pt,
        start: Start,
        layer: i16,
    ) -> PairPlacer {
        // Pairs always turn by 45 degrees.
        world.square_hulls = settings.like_kicad && !settings.turns_by_45();
        world.kill_children(ROOT);
        let base = world.branch(ROOT);
        let Start { ends, ids } = start;
        if ends.is_midway {
            for (id, p) in ids.into_iter().zip(ends.at) {
                world.split_track(base, id, p);
            }
        }
        let nets = ends.items.each_ref().map(|i| i.net);
        let sources = ends.items.each_ref().map(|i| i.parent.or(i.source).filter(|_| i.is_track()));
        PairPlacer {
            settings,
            sizes,
            nets,
            trace: Pair { nets, sources, layer, ..Pair::default() },
            has_trace: false,
            is_free: false,
            keeps_off_own: false,
            good: None,
            part: None,
            plan: None,
            from: ends,
            target: None,
            end: at,
            is_diagonal: false,
            next_diagonal: false,
            base,
            node: base,
            last: None,
            shove: new_shove(base, nets),
            fixed: Vec::new(),
            with_via: false,
            is_done: false,
            is_chained: false,
        }
    }

    fn dims(&self) -> Dims {
        Dims {
            width: self.sizes.width,
            gap: self.sizes.gap,
            via_gap: self.sizes.via_gap,
            via_diameter: self.sizes.via_diameter,
            min_clearance: 0,
            slack: None,
        }
    }

    fn new_via(&self, at: Pt, net: Net) -> Item {
        let s = &self.sizes;
        Item::via(at, s.via_layers, s.via_diameter, s.via_drill, net, s.via_kind)
    }

    /// Starts over from the last click.
    fn restart(&mut self, world: &mut World) {
        world.kill_children(self.base);
        self.node = self.base;
        self.last = None;
        self.target = None;
        let view = self.shove.view;
        self.shove = new_shove(self.base, self.nets);
        self.shove.view = view;
        self.is_diagonal = self.next_diagonal;
        self.has_trace = false;
        self.is_free = false;
        (self.good, self.plan) = (None, None);
        self.trace.chains = Default::default();
        self.trace.vias = None;
    }

    // Finding a way

    /// Moves a point away from what is too close for the pair to end there.
    fn make_room(&self, world: &World, at: Pt) -> Pt {
        const MOST: usize = 40;
        let kinds = match self.settings.mode {
            Mode::MarkObstacles => return at,
            Mode::WalkAround => Kinds::ANY,
            Mode::Shove => Kinds::SOLID,
        };
        // A disc that both lines or both vias fit in.
        let mut head = self.new_via(at, Net::NONE);
        if self.with_via {
            head.set_diameter(0, self.sizes.via_gap + 2 * self.sizes.via_diameter);
        } else {
            head.layers = Layers::one(self.trace.layer);
            head.flashed = head.layers.bits();
            head.set_diameter(0, self.sizes.gap + 2 * self.sizes.width);
        }
        let line = self.trace.line(P).as_item();
        let line = Thing::from(&line);
        let is_other = |_: ItemId, t: &Thing| !self.nets.contains(&t.net());
        let search = Search { filter: Some(&is_other), kinds, ..Search::default() };
        let exact = Search { with_epsilon: false, ..Search::default() };
        let mut done: Vec<ItemId> = Vec::new();
        let mut force = Pt::default();
        let long = |v: Pt| distance_sq(v, Pt::default());
        while done.len() < MOST {
            let hits = world.hits_hole_first(self.node, &(&head).into(), &search);
            let Some(hit) = hits.first().filter(|h| !done.contains(&h.item)) else { break };
            let thing = world.thing(hit.item);
            let clearance = world.clearance(&thing, &line, &exact);
            let mut is_close = false;
            for layer in Thing::from(&head).common_shape_layers(&thing) {
                let Shape::Circle { center, radius } = head.shape_on(layer) else { continue };
                if let Some(push) = thing.shape(layer).push_off(*center, *radius, clearance) {
                    is_close = true;
                    if long(push) > long(force) {
                        force = push;
                    }
                }
            }
            if is_close {
                head.move_to(head.pos + force);
            }
            done.push(hit.item);
        }
        if self.settings.like_kicad { at + force } else { head.pos }
    }

    /// Lays the pair without regard to what is in the way. False if there is no way at all.
    fn lay(&mut self, world: &World, to: Pt, aim: &Aim) -> bool {
        let dims = self.dims();
        let rule = |ends: &Ends| {
            let [p, n] = ends.items.each_ref().map(Thing::from);
            world.rules.clearance(&p, &n, true)
        };
        let mut least = rule(&self.from).max(0);
        let mut starts = Gates::new(dims);
        starts.add_ends(&self.from, self.is_diagonal);
        self.target = None;
        let mut goals = Gates::new(dims);
        let mut to = to;
        let mut is_middle = false;
        let target = match aim {
            // KiCad puts vias into the pads of a target, which nobody wants.
            Aim::Mouse(target) => target.filter(|_| self.settings.like_kicad || !self.with_via),
            Aim::Neck(neck) => {
                let ends = self.ends_of(neck);
                least = least.max(rule(&ends));
                goals.add_ends(&ends, self.is_diagonal);
                self.target = Some(Start { ends, ids: Vec::new() });
                None
            }
        };
        let target = target.and_then(|t| world.shown(self.node, t, to));
        let is_other_end = |ends: &Ends| {
            let is_start = ends.at == self.from.at && !self.settings.like_kicad;
            ends.items[P].net == self.nets[P] && !is_start
        };
        let found = target.and_then(|t| world.ends_at(self.node, to, t));
        if let Some((ends, ids)) = found.filter(|(ends, _)| is_other_end(ends)) {
            let [p, n] = ends.dirs();
            if self.with_via && p == n {
                to = ends.middle();
                is_middle = true;
            } else {
                least = least.max(rule(&ends));
                goals.add_ends(&ends, self.is_diagonal);
                self.target = Some(Start { ends, ids: ids.to_vec() });
            }
        }
        if self.target.is_none() {
            let at = self.make_room(world, to);
            let ahead = self.from.heading().project(at);
            // Near the way straight ahead the pair keeps to it.
            let is_ahead = distance(ahead, at) <= dims.pitch() / 2;
            to = if is_ahead && !is_middle { ahead } else { at };
            goals.add_cursor(to, self.with_via);
        }
        self.trace.dims = dims;
        let dims = Dims { min_clearance: least, slack: Some(SLACK), ..dims };
        let fits = starts.fits(&goals, self.with_via, &dims);
        let goals = (self.target.is_some() || self.with_via).then_some(goals);
        self.plan = Some(Plan { starts, goals, to });
        if !self.settings.like_kicad {
            self.trace.dims = dims;
        }
        let Some(fit) = self.best(&fits) else {
            return self.has_trace && self.settings.like_kicad;
        };
        self.has_trace = true;
        self.trace.dims = dims;
        self.trace.chains = fit.chains.clone();
        self.trace.vias = self.with_via.then(|| {
            let via = |i: usize| self.new_via(fit.chains[i].last(), self.nets[i]);
            Box::new([via(P), via(N)])
        });
        if self.settings.like_kicad
            && self.from.items[P].is_via()
            && let Some(vias) = &self.trace.vias
        {
            // KiCad mixes up the vias where the pair starts with those where it ends.
            self.from.items = (**vias).clone();
        }
        true
    }

    fn best<'f>(&self, fits: &'f [Fit]) -> Option<&'f Fit> {
        /// So many times better coupled is better, whatever the first direction.
        const MUCH: f64 = 10.0;
        let dirs = self.from.dirs();
        let goes_on = |fit: &Fit| {
            let is_smooth = |i: usize| {
                let chain = &fit.chains[i];
                let first = if chain.sides() > 0 { Dir::along(&chain.side(0)) } else { Dir::NONE };
                is_one_of(dirs[i].turn(first), SMOOTH)
            };
            !dirs.iter().all(|d| d.is_some()) || (is_smooth(P) && is_smooth(N))
        };
        // One for each way to start.
        let best_of = |is_strict: bool| {
            let mut best: [Option<&Fit>; 2] = [None; 2];
            for fit in fits.iter().filter(|f| !is_strict || goes_on(f)) {
                let best = &mut best[fit.is_diagonal as usize];
                let coupled = fit.coupled as f64;
                let is_loose = |b: f64| b < 0.2 && coupled > b * 5.0;
                if best.is_none_or(|b| fit.score >= b.score || is_loose(b.coupled as f64)) {
                    *best = Some(fit);
                }
            }
            Some(best).filter(|b| b.iter().any(Option::is_some))
        };
        let [straight, diagonal] = best_of(true).or_else(|| best_of(false))?;
        if let (Some(s), Some(d)) = (straight, diagonal) {
            let (a, b) = (s.coupled as f64, d.coupled as f64);
            if a > MUCH * b {
                return straight;
            }
            if b > MUCH * a {
                return diagonal;
            }
        }
        if self.is_diagonal { diagonal.or(straight) } else { straight.or(diagonal) }
    }

    /// Leads one line around what is in the way and lets the other one follow, starting with one
    /// of them.
    fn walk_from(&self, world: &World, kinds: Kinds, first: usize) -> Option<Pair> {
        const ROUNDS: usize = 2;
        let is_other = |_: ItemId, t: &Thing| !self.nets.contains(&t.net());
        let search = Search { filter: Some(&is_other), ..Search::any(kinds) };
        let is_blocked = |line: &Line| world.line_hit(self.node, line, &search).is_some();
        let mut walk = Walk::new(world, self.node, self.settings.walk_steps, &[SHORTEST]);
        walk.kinds = kinds;
        walk.filter = Some(&is_other);
        let mut shove = Shove::new(self.node);
        shove.clearance = Some(self.trace.dims.gap - ROUNDING).filter(|&c| c >= 0);
        let mut pair = self.trace.clone();
        let mut i = first;
        for _ in 0..ROUNDS {
            if !is_blocked(&pair.line(i)) {
                i = 1 - i;
                if !is_blocked(&pair.line(i)) {
                    return Some(pair);
                }
            }
            let way = &walk.route(&pair.line(i))[SHORTEST];
            if way.status != Status::Done {
                return None;
            }
            let mut way = way.line.clone();
            let other = pair.line(1 - i);
            let mut pushed = other.clone();
            if !shove.push_line(world, &way, &other, &mut pushed) {
                return None;
            }
            way.chain.simplify(0);
            pushed.chain.simplify(0);
            let is_done = !is_blocked(&pushed);
            pair.chains[i] = way.chain;
            pair.chains[1 - i] = pushed.chain;
            i = 1 - i;
            if is_done {
                return Some(pair);
            }
        }
        None
    }

    /// Leads the pair around what is in the way. False if there is no way.
    fn walk(&mut self, world: &World, kinds: Kinds) -> bool {
        if self.settings.like_kicad {
            let ways = [N, P].into_iter().filter_map(|i| self.walk_from(world, kinds, i));
            let score = |pair: &Pair| 1 + pair.coupled_length() + 3 * pair.skew().abs();
            self.trace.chains = ways.min_by_key(score).map(|b| b.chains).unwrap_or_default();
            tidy(world, self.node, &mut self.trace);
            return true;
        }
        if self.is_clear(world, &self.trace, kinds) {
            tidy(world, self.node, &mut self.trace);
            return true;
        }
        let found = self.walk_wide(world, kinds);
        found.map(|pair| self.trace = pair).is_some()
    }

    /// Looks for ways of a pair as one wide line, around things of these kinds.
    fn with_wide<R>(
        &self,
        world: &World,
        kinds: Kinds,
        pair: &Pair,
        find: impl FnOnce(&Wide) -> R,
    ) -> R {
        let counts = |_: ItemId, t: &Thing| self.counts(t, kinds);
        let other = pair.line(N).as_item();
        let other = Thing::from(&other);
        let clearance = |a: &Thing, b: &Thing| {
            // The wide line has the net of the positive one, but the other line is in it too.
            let is_own = a.net() == b.net() && a.net() == self.nets[P];
            is_own.then(|| world.clearance(a, &other, &Search::default()))
        };
        find(&Wide { world, node: self.node, filter: &counts, clearance: &clearance, pair })
    }

    fn walk_wide(&mut self, world: &World, kinds: Kinds) -> Option<Pair> {
        let plan = self.plan.as_ref()?;
        let mut pair = self.trace.clone();
        pair.dims = Dims { slack: Some(SLACK), ..pair.dims };
        pair.vias =
            self.with_via.then(|| Box::new([P, N].map(|i| self.new_via(plan.to, self.nets[i]))));
        let mut starts = plan.starts.clone();
        starts.add_simple(self.from.at);
        let mut goals;
        let goal = match (&plan.goals, &self.target) {
            (Some(all), Some(target)) => {
                goals = all.clone();
                goals.add_simple(target.ends.at);
                Goal::Gates(&goals, &target.ends, plan.to)
            }
            _ if self.with_via => Goal::Vias(plan.to),
            _ => Goal::Point(plan.to),
        };
        let found =
            self.with_wide(world, kinds, &pair, |wide| wide.route(&starts, &self.from, &goal));
        self.part = found.part;
        found.whole
    }

    /// Whether a thing counts for the pair if it goes around these kinds. Pads of the other net
    /// always do, though not for KiCad. Its own tracks and vias may be loops that go away, so
    /// they only do after they turned out to stay.
    fn counts(&self, thing: &Thing, kinds: Kinds) -> bool {
        if self.nets.contains(&thing.net()) {
            let is_pad = thing.kind() == Kinds::SOLID && !self.settings.like_kicad;
            return (is_pad || self.keeps_off_own) && kinds != Kinds::NONE;
        }
        thing.kind().any_of(kinds)
    }

    /// Whether there is a pair with nothing in its way.
    fn is_clear(&self, world: &World, pair: &Pair, kinds: Kinds) -> bool {
        let counts = |_: ItemId, t: &Thing| self.counts(t, kinds);
        let search = Search { filter: Some(&counts), ..Search::any(Kinds::ANY) };
        let is_clear = |i| world.line_hit(self.node, &pair.line(i), &search).is_none();
        pair.has_both() && is_clear(P) && is_clear(N)
    }

    /// Whether one of the lines is too close to a track or via of the other net, after loops are
    /// removed.
    fn meets_own(&self, world: &World) -> bool {
        let is_own = |_: ItemId, t: &Thing| self.nets.contains(&t.net());
        let search = Search { filter: Some(&is_own), ..Search::any(Kinds::ANY) };
        let node = self.current();
        let meets = |i| world.line_hit(node, &self.trace.line(i), &search).is_some();
        self.trace.has_both() && (meets(P) || meets(N))
    }

    /// Pushes aside what can be pushed, and goes around the rest. If too little can be pushed,
    /// it goes around everything.
    fn push(&mut self, world: &mut World) -> bool {
        let before = self.trace.clone();
        if self.walk(world, Kinds::SOLID) && self.push_with(world) {
            return true;
        }
        if self.settings.like_kicad {
            return false;
        }
        self.trace = before;
        self.walk(world, Kinds::ANY)
    }

    /// Pushes everything out of the way of the trace.
    fn push_with(&mut self, world: &mut World) -> bool {
        let mut lines = [self.trace.line(P), self.trace.line(N)];
        self.shove.clear_heads();
        for line in &lines {
            self.shove.add_head(world, line, Policy::default());
        }
        let outcome = self.shove.run(world, &self.settings);
        self.node = self.shove.current();
        if outcome != Outcome::Done {
            return false;
        }
        for (i, line) in lines.iter_mut().enumerate() {
            if self.shove.is_head_changed(i)
                && let Some(changed) = self.shove.changed_head(i)
            {
                *line = changed.clone();
            }
        }
        let is_free = lines.iter().all(|line| !world.is_blocked(self.node, line));
        self.trace.chains = lines.map(|l| l.chain);
        is_free
    }

    fn route(&mut self, world: &mut World, to: Pt, aim: &Aim) -> bool {
        self.part = None;
        if self.settings.mode == Mode::Shove {
            self.node = self.shove.current();
        }
        if !self.lay(world, to, aim) {
            if self.settings.like_kicad {
                return false;
            }
            self.trace.chains = Default::default();
        }
        match self.settings.mode {
            Mode::MarkObstacles => {
                if !self.settings.like_kicad
                    && !self.trace.has_both()
                    && let Some(pair) = self.walk_wide(world, Kinds::NONE)
                {
                    self.trace = pair;
                }
                self.is_clear(world, &self.trace, Kinds::ANY)
            }
            Mode::WalkAround => self.walk(world, Kinds::ANY),
            Mode::Shove => self.push(world),
        }
    }

    /// Goes as far as possible, or back to the last pair that was free if that one gets nearer.
    /// That is better than none, because people then see how far it gets, and can go on from
    /// there.
    fn go_back(&mut self, world: &mut World, to: Pt) -> bool {
        let is_same = |good: &(Pair, _)| good.0.vias.is_some() == self.with_via;
        let left = |(pair, _): &(Pair, _)| {
            pair.chains.iter().map(|c| distance(c.last(), to) as i64).sum::<i64>()
        };
        let good = self.good.clone().filter(is_same);
        let part = self.part.take().map(|part| (part, None));
        let Some(nearest) = part.into_iter().chain(good).min_by_key(left) else { return false };
        // Without the vias it only shows how far it gets.
        let is_usable = is_same(&nearest);
        (self.trace, self.target) = nearest;
        is_usable && (self.settings.mode != Mode::Shove || self.push_with(world))
    }

    /// Finds a way to a point and removes the loops it makes.
    fn go(&mut self, world: &mut World, to: Pt, aim: &Aim) -> bool {
        self.rest(world);
        let is_there = self.route(world, to, aim);
        self.is_free = is_there;
        let has_none = !is_there || !self.trace.has_both();
        if has_none && self.settings.mode != Mode::MarkObstacles && !self.settings.like_kicad {
            self.is_free = self.go_back(world, to);
        }
        self.clean_up(world);
        is_there
    }

    /// Makes the branch that belongs to the move, without the loops that the pair makes.
    fn clean_up(&mut self, world: &mut World) {
        let last = world.branch(self.node);
        self.last = Some(last);
        if let Some(target) = self.target.as_ref().filter(|_| self.trace.has_both()) {
            for (&id, chain) in target.ids.iter().zip(&self.trace.chains) {
                if world.exists(id) && world.item(id).is_track() {
                    world.split_track(last, id, chain.last());
                }
            }
            if self.settings.remove_loops {
                world.remove_loops(last, &self.trace.line(P));
                world.remove_loops(last, &self.trace.line(N));
            }
        }
    }

    /// Goes there, and stays off its own tracks if they turn out to stay.
    fn go_for(&mut self, world: &mut World, to: Pt, aim: &Aim) -> bool {
        self.end = to;
        self.keeps_off_own = false;
        let mut is_there = self.go(world, to, aim);
        let avoids = self.settings.mode != Mode::MarkObstacles && !self.settings.like_kicad;
        if avoids && self.is_free && self.meets_own(world) {
            self.keeps_off_own = true;
            is_there = self.go(world, to, aim);
            if self.is_free && self.meets_own(world) {
                is_there = false;
                self.is_free = false;
            }
        }
        if is_there && self.trace.has_both() {
            self.good = Some((self.trace.clone(), self.target.clone()));
        }
        is_there
    }

    // Necks

    /// The end of a neck as something to go to.
    fn ends_of(&self, neck: &Neck) -> Ends {
        let item = |i: usize| {
            let side = neck.ways[i].last_side();
            Item::segment(side, neck.sizes.width, self.nets[i], self.trace.layer)
        };
        let at = [P, N].map(|i| neck.ways[i].last());
        Ends { items: [item(P), item(N)], at, is_midway: false }
    }

    /// The necks from two pads, vias or tracks.
    fn necks_from(&self, world: &World, from: &Ends, sizes: Sizes) -> Option<Vec<Neck>> {
        gather(in_the_way(self.settings.mode), |kinds| self.necks_around(world, from, sizes, kinds))
    }

    fn necks_around(
        &self,
        world: &World,
        from: &Ends,
        sizes: Sizes,
        kinds: Kinds,
    ) -> Option<Vec<Neck>> {
        let pitch = sizes.width + sizes.gap;
        let sides = from.items.iter().filter(|i| i.layers.has(self.trace.layer));
        let side = sides.filter_map(|i| i.side).min();
        let gates = |width: Nm| {
            let slack = Some(SLACK);
            let dims = Dims { width, gap: pitch - width, slack, ..self.dims() };
            let mut gates = Gates::new(dims);
            gates.add_ends(from, self.is_diagonal);
            gates.add_simple(from.at);
            if side.is_some() {
                gates.add_past(from);
            }
            gates
        };
        let is_wide = side.is_none_or(|side| side >= sizes.width);
        let mut pair = Pair { vias: None, ..self.trace.clone() };
        let full = gates(sizes.width);
        pair.dims = full.dims;
        if is_wide && self.with_wide(world, kinds, &pair, |wide| wide.has_way_out(&full, from)) {
            return None;
        }
        let layer = self.trace.layer;
        let least = self.nets.map(|net| world.rules.least_width(net, from.middle(), layer));
        for width in widths(sizes.width, side, least[P].max(least[N]).max(1)) {
            let gates = gates(width);
            pair.dims = gates.dims;
            let find = |wide: &Wide| wide.necks(&gates, from, sizes.width);
            let found = self.with_wide(world, kinds, &pair, find);
            if !found.is_empty() {
                let sizes = Sizes { width, gap: pitch - width, ..sizes };
                let ways = found.into_iter().map(|pair| pair.chains.to_vec());
                return Some(ways.map(|ways| Neck::new(ways, sizes)).collect());
            }
        }
        Some(Vec::new())
    }
}

fn new_shove(node: NodeId, nets: [Net; 2]) -> Shove {
    let mut shove = Shove::new(node);
    shove.skipped = nets;
    shove
}

impl Legs for PairPlacer {
    fn necks(&self, world: &World, sizes: Sizes) -> Option<Vec<Neck>> {
        self.necks_from(world, &self.from, sizes)
    }

    fn necks_at(&self, world: &World, to: Pt, at: ItemId, sizes: Sizes) -> Option<Vec<Neck>> {
        let at = world.shown(self.node, at, to)?;
        let (ends, _) = world.ends_at(self.node, to, at)?;
        let is_other = ends.items[P].net == self.nets[P] && ends.at != self.from.at;
        self.necks_from(world, Some(&ends).filter(|_| is_other)?, sizes)
    }

    fn follow(&mut self, world: &mut World, ways: &[Chain], target: Option<(Pt, ItemId)>) -> bool {
        self.rest(world);
        if self.settings.mode == Mode::Shove {
            self.node = self.shove.current();
        }
        let target = target.and_then(|(to, t)| Some((to, world.shown(self.node, t, to)?)));
        let target = target.and_then(|(to, t)| world.ends_at(self.node, to, t));
        self.target = target.map(|(ends, ids)| Start { ends, ids: ids.to_vec() });
        self.trace.dims = Dims { slack: Some(SLACK), ..self.dims() };
        self.trace.chains = [P, N].map(|i| ways[i].clone());
        self.trace.vias = None;
        self.has_trace = true;
        self.end = halved(ways[P].last() + ways[N].last());
        self.is_free = match self.settings.mode {
            Mode::MarkObstacles => true,
            Mode::WalkAround => self.is_clear(world, &self.trace, Kinds::ANY),
            Mode::Shove => self.push_with(world),
        };
        let stays = [P, N].iter().all(|&i| self.trace.chains[i].last() == ways[i].last());
        self.clean_up(world);
        self.is_free && stays
    }

    fn go_to_neck(&mut self, world: &mut World, neck: &Neck, other: bool) -> Option<u8> {
        let is_there = !other && self.go_for(world, neck.end(), &Aim::Neck(neck));
        (is_there && self.is_free).then_some(0)
    }

    fn lead_to_neck(&mut self, world: &mut World, neck: &Neck) -> Option<u8> {
        self.go_to_neck(world, neck, false)
    }

    fn rest(&mut self, world: &mut World) {
        if let Some(last) = self.last.take().filter(|&l| world.is_alive(l)) {
            world.kill(last);
        }
    }

    fn take_way(&mut self, other: &PairPlacer) {
        self.good.clone_from(&other.good);
        self.is_diagonal = other.is_diagonal;
    }
}

impl Lay for PairPlacer {
    fn go_to(&mut self, world: &mut World, to: Pt, target: Option<ItemId>) -> bool {
        self.go_for(world, to, &Aim::Mouse(target))
    }

    fn fix(&mut self, world: &mut World, _target: Option<ItemId>, finish: bool) -> bool {
        let Some(last) = self.last else { return false };
        if !(self.is_free || self.settings.may_violate()) || !self.trace.has_both() {
            return false;
        }
        let first = &self.trace.chains[P];
        if first.sides() > 1 {
            self.next_diagonal = !Dir::along(&first.side(first.sides() - 2)).is_diagonal();
        }
        let is_end = self.target.as_ref().is_some_and(|t| !t.ids.is_empty()) || finish;
        let with_vias = self.trace.vias.is_some();
        if !is_end
            && !with_vias
            && !self.settings.fix_all
            && self.trace.chains.iter().all(|c| c.sides() > 1)
        {
            self.trace.chains.iter_mut().for_each(|c| {
                c.pop();
            });
        }
        if let Some(vias) = &self.trace.vias {
            for via in vias.iter() {
                let mut via = via.clone();
                via.new_uid();
                world.add(last, via);
            }
        }
        let mut lines = [self.trace.line(P), self.trace.line(N)];
        lines.iter_mut().for_each(|line| world.add_line(last, line, false));
        let before = Fixed {
            from: self.from.clone(),
            layer: self.trace.layer,
            is_diagonal: self.is_diagonal,
            is_chained: self.is_chained,
            base: self.base,
        };
        self.fixed.push(before);
        self.from = Ends {
            at: lines.each_ref().map(|l| l.chain.last()),
            items: match self.trace.vias.take() {
                Some(vias) => *vias,
                None => lines.map(|l| world.item(l.links[l.links.len() - 1]).clone()),
            },
            is_midway: false,
        };
        self.is_chained = !with_vias;
        self.with_via = false;
        self.base = last;
        if is_end {
            self.is_done = true;
            self.trace.chains = Default::default();
            return true;
        }
        self.restart(world);
        false
    }

    fn undo(&mut self, world: &mut World) -> Option<Pt> {
        let before = self.fixed.pop()?;
        let start = self.from.middle();
        self.from = before.from;
        self.trace.layer = before.layer;
        self.next_diagonal = before.is_diagonal;
        self.is_chained = before.is_chained;
        self.base = before.base;
        self.with_via = false;
        self.restart(world);
        Some(start)
    }

    fn finish(&mut self, _world: &mut World) -> Option<NodeId> {
        self.last = None;
        (!self.fixed.is_empty()).then_some(self.base)
    }

    fn set_layer(&mut self, world: &mut World, layer: i16) -> bool {
        let can_start = |i: &Item| !i.is_track() && i.layers.has(layer);
        if self.is_chained || !self.from.items.iter().all(can_start) {
            return false;
        }
        self.trace.layer = layer;
        self.restart(world);
        true
    }

    fn set_via(&mut self, _world: &mut World, with_via: bool) {
        self.with_via = with_via;
    }

    fn flip(&mut self, _world: &mut World) {
        self.is_diagonal = !self.is_diagonal;
    }

    fn set_sizes(&mut self, sizes: Sizes, _world: &World) {
        // Goes on with the width that it has.
        let is_kept = !sizes.is_width_chosen && !self.fixed.is_empty();
        let width = if is_kept { self.sizes.width } else { sizes.width };
        self.sizes = Sizes { width, ..sizes };
    }

    fn set_view(&mut self, view: Option<Rect>) {
        self.shove.view = view;
    }

    fn sizes(&self) -> Sizes {
        self.sizes
    }

    fn layer(&self) -> i16 {
        self.trace.layer
    }

    fn nets(&self) -> Vec<Net> {
        self.nets.to_vec()
    }

    fn ends(&self) -> (Pt, Pt) {
        (self.from.middle(), self.end)
    }

    fn all_ends(&self) -> Vec<(Pt, Pt)> {
        let ends = |i| {
            let from = self.from.at[i];
            (from, self.trace.line(i).chain.points().last().copied().unwrap_or(from))
        };
        vec![ends(P), ends(N)]
    }

    fn lines(&self) -> Vec<Line> {
        vec![self.trace.line(P), self.trace.line(N)]
    }

    fn node(&self) -> NodeId {
        self.last.unwrap_or(self.node)
    }

    fn current(&self) -> NodeId {
        self.node
    }

    fn is_ok(&self) -> bool {
        self.is_free || self.settings.may_violate() || !self.trace.has_both()
    }

    fn is_placing_via(&self) -> bool {
        self.with_via
    }

    fn is_done(&self) -> bool {
        self.is_done
    }
}
