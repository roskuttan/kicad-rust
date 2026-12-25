//! Lays a new track from a point to the mouse.
//!
//! The line has two parts. The tail is settled and stays as the mouse moves on. The head goes
//! from its end to the mouse and is laid anew for each move.

use crate::chain::Chain;
use crate::dir::{CornerMode, Dir, Turn, is_one_of};
use crate::item::{Item, Kinds, Layers, Net};
use crate::lay::Lay;
use crate::line::{Line, LineVia};
use crate::maze::Port;
use crate::neck::{Legs, Neck, Room, gather, in_the_way, sharpness};
use crate::optimize::{Effort, Optimizer};
use crate::seg::{Line as _, distance};
use crate::settings::{Mode, Settings, Sizes, Tidying};
use crate::shove::{Outcome, Policy, Shove};
use crate::trail::Trail;
use crate::walk::{CLOCKWISE, COUNTERCLOCKWISE, Status, Walk};
use crate::world::{ItemId, NodeId, ROOT, Search, World};
use ecad_geom::{Nm, Pt, Rect};
use ecad_shape::Shape;

/// Corners a line must not have where its head goes over into its tail.
const SHARP: u8 = Turn::Acute as u8 | Turn::Back as u8 | Turn::Unknown as u8;

/// Where the user has clicked.
#[derive(Clone, Copy, Debug)]
struct Fixed {
    at: Pt,
    layer: i16,
    with_via: bool,
    dir: Dir,
    node: NodeId,
}

#[derive(Clone, Debug)]
pub struct Placer {
    pub settings: Settings,
    sizes: Sizes,
    net: Net,
    layer: i16,
    head: Line,
    tail: Line,
    dir: Dir,
    first_dir: Dir,
    /// Where the head starts.
    from: Pt,
    /// Where the line starts that has not been fixed yet, and where it ends.
    start: Pt,
    end: Pt,
    last_to: Option<Pt>,
    /// Nothing is pushed yet on this branch.
    base: NodeId,
    node: NodeId,
    /// The branch with the finished line.
    last: Option<NodeId>,
    shove: Shove,
    trail: Trail,
    fixed: Vec<Fixed>,
    fixed_to: Pt,
    start_item: Option<ItemId>,
    first_item: Option<ItemId>,
    first_start: Pt,
    target: Option<ItemId>,
    with_via: bool,
    one_side: bool,
    is_done: bool,
    is_chained: bool,
    has_placed: bool,
}

fn first_dir(chain: &Chain) -> Dir {
    match chain.arc_at(0) {
        Some(arc) => Dir::between(arc.arc.start, arc.arc.end),
        None => Dir::along(&chain.side(0)),
    }
}

fn last_dir(chain: &Chain) -> Dir {
    let i = chain.sides() - 1;
    match chain.arc_at(i).filter(|_| chain.is_arc_side(i)) {
        Some(arc) => Dir::between(arc.arc.start, arc.arc.end),
        None => Dir::along(&chain.side(i)),
    }
}

impl Placer {
    pub fn new(
        world: &mut World,
        settings: Settings,
        sizes: Sizes,
        at: Pt,
        start_item: Option<ItemId>,
        layer: i16,
    ) -> Placer {
        let item = start_item.map(|id| world.item(id));
        let net = item.map_or(Net::NEW, |i| i.net);
        let source = item.filter(|i| i.is_track()).and_then(|i| i.parent);
        let line = Line {
            net,
            source,
            width: sizes.width,
            layers: Layers::one(layer),
            rank: -1,
            ..Line::default()
        };
        world.square_hulls = !settings.turns_by_45();
        world.kill_children(ROOT);
        let base = world.branch(ROOT);
        if let Some(id) = start_item.filter(|&id| world.kind(id) == Kinds::SEGMENT) {
            world.split_track(base, id, at);
        }
        let dir = settings.first_dir();
        let mut trail = Trail::default();
        trail.add(at);
        trail.set_tolerance(sizes.width);
        trail.set_dirs(dir, Dir::NONE);
        trail.ignore_mouse(!settings.auto_posture);
        let shove = Shove::new(world.branch(base));
        let node = if settings.mode == Mode::Shove { shove.current() } else { base };
        Placer {
            sizes,
            net,
            layer,
            head: line.clone(),
            tail: line,
            dir,
            first_dir: dir,
            from: at,
            start: at,
            end: at,
            last_to: None,
            base,
            node: base,
            last: None,
            shove,
            trail,
            fixed: vec![Fixed { at, layer, with_via: false, dir, node }],
            fixed_to: at,
            start_item,
            first_item: start_item,
            first_start: at,
            target: None,
            with_via: false,
            one_side: false,
            is_done: false,
            is_chained: false,
            has_placed: false,
            settings,
        }
    }

    pub fn has_placed(&self) -> bool {
        self.has_placed || self.fixed.len() > 1
    }

    /// The line that is being laid.
    pub fn trace(&self) -> Line {
        let mut chain = self.tail.chain.clone();
        chain.append(&self.head.chain);
        if chain.len() > 2 {
            chain.simplify(0);
        }
        Line { chain, ..self.head.clone() }
    }

    fn clear_line(&mut self) {
        for line in [&mut self.head, &mut self.tail] {
            line.chain.clear();
            line.remove_via();
            line.layers = Layers::one(self.layer);
        }
    }

    fn new_via(&self, at: Pt) -> Item {
        let s = &self.sizes;
        Item::via(at, s.via_layers, s.via_diameter, s.via_drill, self.net, s.via_kind)
    }

    fn effort(&self) -> Effort {
        let s = &self.settings;
        Effort {
            merge: s.tidying != Tidying::Low,
            smart_pads: s.smart_pads && s.turns_by_45() && !self.trail.is_chosen(),
            corners: s.corners,
            ..Effort::default()
        }
    }

    fn merge(&self, world: &World, line: &mut Line) -> bool {
        let effort = Effort { merge: true, corners: self.settings.corners, ..Effort::default() };
        Optimizer::new(world, self.node, effort).run(line)
    }

    // From one step to the next

    /// Drops what is left behind where the line crosses itself.
    fn cut_loop(&mut self) -> bool {
        let (head, tail) = (&mut self.head.chain, &mut self.tail.chain);
        if tail.len() < 2 || head.len() < 2 {
            return false;
        }
        if tail.first() == head.first() {
            self.dir = self.first_dir;
            tail.clear();
            return true;
        }
        let crossings = tail.crossings(head);
        let Some(first) = crossings.iter().min_by_key(|c| c.ours) else { return false };
        if first.at == head.first() || first.at == tail.last() {
            return false;
        }
        if first.ours < 2 {
            self.dir = self.first_dir;
            tail.clear();
            head.clear();
        } else {
            self.dir = Dir::along(&tail.side(first.ours - 1));
            tail.remove_range(first.ours, tail.len() - 1);
        }
        true
    }

    /// Takes a side off the tail if the head turns back sharply.
    fn pull_back(&mut self) -> bool {
        let (head, tail) = (&self.head.chain, &mut self.tail.chain);
        if head.len() < 2 || tail.is_empty() {
            return false;
        }
        if tail.len() == 1 {
            tail.clear();
            return true;
        }
        let last = last_dir(tail);
        if !matches!(first_dir(head).turn(last), Turn::Right | Turn::Acute) {
            return false;
        }
        self.dir = last;
        tail.remove_shape(tail.len() - 1);
        if tail.sides() == 0 {
            self.dir = self.first_dir;
        }
        true
    }

    /// Finds a corner of the tail from where the head can go to the end directly.
    fn shorten_tail(&mut self, world: &World, to: Pt) {
        let tail = &self.tail.chain;
        if self.head.chain.sides() < 1 || tail.sides() < 2 {
            return;
        }
        let mut best = None;
        for i in (0..tail.sides()).rev() {
            let side = tail.side(i);
            let dir = Dir::along(&side);
            let way = dir.trace(side.a, to, false, CornerMode::Mitered45);
            if way.sides() < 1 {
                continue;
            }
            let is_same = Dir::along(&way.side(0)) == dir;
            if world.is_blocked(self.node, &self.tail.along(way)) {
                break;
            }
            if is_same {
                best = Some((i, dir));
            }
        }
        if let Some((i, dir)) = best {
            self.dir = dir;
            self.tail.chain.remove_range(i + 1, self.tail.chain.len() - 1);
            self.head.chain.clear();
        }
    }

    /// Makes the head part of the tail if it is long enough.
    fn settle_head(&mut self) {
        let (head, tail) = (&mut self.head.chain, &mut self.tail.chain);
        head.simplify(0);
        tail.simplify(0);
        if head.shapes() < 3
            || (tail.shapes() > 0 && head.first() != tail.last())
            || crate::line::count_corners(head, SHARP) != 0
            || (tail.shapes() > 0 && is_one_of(first_dir(head).turn(last_dir(tail)), SHARP))
        {
            return;
        }
        tail.append(head);
        tail.simplify(0);
        self.dir = last_dir(tail);
        head.clear();
    }

    /// Straightens the line where the head meets the tail.
    fn smooth_joint(&mut self, world: &World) -> bool {
        const LOOK_BACK: usize = 4;
        let mut line = self.trace();
        let fanout = Effort { fanout: true, corners: self.settings.corners, ..Effort::default() };
        if !self.trail.is_chosen() && Optimizer::new(world, self.node, fanout).run(&mut line) {
            if line.chain.sides() < 1 {
                return false;
            }
            self.dir = Dir::along(&line.chain.side(0));
            self.head = line;
            self.tail.chain.clear();
            return true;
        }
        let (head, tail) = (&self.head.chain, &self.tail.chain);
        if tail.shapes() < 3 {
            return false;
        }
        let start = tail.len() - tail.len().min(LOOK_BACK);
        let mut chain = tail.tail(start);
        if !head.is_empty() {
            chain.append(&head.slice(0, 2.min(head.len() - 1)));
        }
        let mut new = self.tail.along(chain);
        if !self.merge(world, &mut new) {
            return false;
        }
        self.head.chain.clear();
        let tail = &mut self.tail.chain;
        tail.replace(start, tail.len() - 1, &new.chain);
        tail.simplify(0);
        self.dir = Dir::along(&new.chain.last_side());
        true
    }

    // Finding a way

    /// A line without regard to obstacles. The via at its end is moved to where there is room.
    fn plain_line(&mut self, world: &World, to: Pt, mode: Mode) -> (Line, bool) {
        let guess = self.trail.dir_to(to);
        let settings = &self.settings;
        let corners = if self.one_side { CornerMode::Mitered45 } else { settings.corners };
        if self.trail.is_chosen() && self.tail.chain.sides() == 1 && self.head.chain.sides() > 0 {
            let same = first_dir(&self.tail.chain) == first_dir(&self.head.chain);
            if same || self.head.chain.sides() == 1 {
                self.from = self.tail.chain.first();
                self.tail.clear();
            }
        }
        let mut chain = match () {
            _ if self.from == to => Chain::default(),
            _ if settings.free_angle && settings.mode == Mode::MarkObstacles => {
                Chain::from([self.from, to])
            }
            _ => {
                let dir = if self.tail.chain.is_empty() { guess } else { self.dir };
                dir.trace(self.from, to, false, corners)
            }
        };
        if chain.sides() > 1 && self.one_side {
            let end = chain.side(0).project(chain.last());
            chain.pop();
            chain.set_point(1, end);
        }
        let mut line = Line { chain, layers: Layers::one(self.layer), ..self.head.clone() };
        line.remove_via();
        if !self.with_via {
            return (line, true);
        }
        let mut via = self.new_via(to);
        if mode == Mode::MarkObstacles {
            line.append_via(&via);
            return (line, true);
        }
        let kinds = if mode == Mode::WalkAround { Kinds::ANY } else { Kinds::SOLID };
        let leads = [Some(to - self.from), Some(to - self.last_to.unwrap_or(self.from))];
        for lead in leads.into_iter().flatten() {
            if let Some(force) = world.make_room(self.node, &via, lead, kinds, settings.via_steps) {
                line = line.along(guess.trace(self.from, to + force, false, corners));
                via.move_to(to + force);
                line.append_via(&via);
                return (line, true);
            }
        }
        (line, false)
    }

    /// The part of a way up to the point nearest to the mouse.
    fn up_to_mouse(&self, world: &World, way: &Chain, mouse: Pt, longest: f64) -> Option<Chain> {
        let mut points = Vec::with_capacity(2 * way.len());
        let mut last = way.points().last().copied()?;
        let mut sum: Nm = 0;
        for s in way.iter() {
            points.push(s.a);
            let nearest = s.nearest(mouse);
            if nearest != s.a && nearest != s.b {
                points.push(nearest);
            }
            sum = sum.wrapping_add(s.length());
            if sum as f64 > longest {
                last = s.b;
                break;
            }
        }
        points.push(last);
        let cut = |p: Pt| {
            let mut way = way.clone();
            let end = way.split(p, false)?;
            let way = way.slice(0, end);
            (!world.is_blocked(self.node, &self.head.along(way.clone()))).then_some(way)
        };
        let nearest = points.iter().copied().min_by_key(|&p| distance(mouse, p))?;
        cut(nearest).or_else(|| {
            let mut best: Option<Chain> = None;
            for way in points.iter().filter_map(|&p| cut(p)) {
                if way.length() >= best.as_ref().map_or(0, Chain::length) {
                    best = Some(way);
                }
            }
            best
        })
    }

    /// Goes around things of some kinds. Also tells whether there was room for the via.
    fn walk(&mut self, world: &World, to: Pt, kinds: Kinds, mode: Mode) -> Option<Line> {
        let mut walk =
            Walk::new(world, self.node, self.settings.walk_steps, &[CLOCKWISE, COUNTERCLOCKWISE]);
        walk.kinds = kinds;
        walk.with_same_net = true;
        let mut full = self.head.clone();
        let mut goal = to;
        let mut end = None;
        let mut has_room = false;
        for _ in 0..if self.with_via { 2 } else { 1 } {
            let (plain, ok) = self.plain_line(world, goal, mode);
            has_room = ok;
            let mut first = self.tail.clone();
            first.chain.append(&plain.chain);
            first.chain.simplify(0);
            end = plain.via;
            let limit = first.chain.length() as f64 * self.settings.hug_limit;
            let [mut cw, mut ccw, _] = walk.route(&first);
            let length = |status: Status, line: &Line| match status {
                Status::Stuck => i32::MAX as i64,
                _ => line.chain.length(),
            };
            let mut lengths = [length(cw.status, &cw.line), length(ccw.status, &ccw.line)];
            for (way, length) in [&mut cw, &mut ccw].into_iter().zip(&mut lengths) {
                if way.status == Status::Done {
                    self.merge_way(world, &mut way.line);
                    *length = way.line.chain.length();
                }
            }
            let best = match (cw.status == Status::Done, ccw.status == Status::Done) {
                (_, true) if lengths[1] < lengths[0] => Some(&ccw.line),
                (true, _) => Some(&cw.line),
                _ => None,
            };
            let shortest = lengths[0].min(lengths[1]) as f64;
            let chain = match best.filter(|_| shortest < 2.0 * limit) {
                Some(line) => line.chain.clone(),
                None => {
                    let [cw, ccw] = [&cw, &ccw].map(|way| {
                        let way = Some(way).filter(|w| w.status != Status::Stuck)?;
                        let chain = self.up_to_mouse(world, &way.line.chain, to, limit)?;
                        Some((distance(to, chain.last()), chain))
                    });
                    match (cw, ccw) {
                        (Some(cw), Some(ccw)) => {
                            if cw.0 < ccw.0 {
                                cw.1
                            } else {
                                ccw.1
                            }
                        }
                        (cw, ccw) => cw.or(ccw)?.1,
                    }
                }
            };
            goal = chain.last();
            full.chain = chain;
        }
        if let Some(LineVia::New(mut via)) = end {
            via.move_to(full.chain.last());
            full.append_via(&via);
        }
        (full.via.is_none() || has_room).then_some(full)
    }

    fn merge_way(&self, world: &World, line: &mut Line) {
        self.merge(world, line);
        let (head, tail) = self.split(line);
        line.chain = tail.chain;
        line.chain.append(&head.chain);
    }

    /// Divides a line into what it has in common with the tail, and the rest.
    fn split(&self, line: &Line) -> (Line, Line) {
        let mut tail = self.tail.clone();
        tail.remove_via();
        let old = &self.tail.chain;
        let mut chain = line.chain.clone();
        if chain.len() < 2 || old.len() < 2 {
            tail.chain.clear();
            return (line.clone(), tail);
        }
        if chain.has_on_edge(old.last(), 0) {
            chain.split(old.last(), false);
        }
        let lost = old.points().iter().position(|&p| chain.find(p).is_none());
        let at = lost.unwrap_or(old.len() - 1).min(chain.len() - 1);
        let head = Line { chain: chain.tail(at), ..tail.clone() };
        tail.chain = if at == 0 { Chain::default() } else { chain.slice(0, at) };
        (head, tail)
    }

    fn walk_around(&mut self, world: &World, to: Pt) -> Option<(Line, Line)> {
        let line = self.walk(world, to, Kinds::ANY, Mode::WalkAround)?;
        if world.is_blocked(self.node, &line) {
            return None;
        }
        let (mut head, tail) = self.split(&line);
        if line.via.is_some() {
            head.append_via(&self.new_via(head.chain.points().last().copied().unwrap_or(to)));
        }
        Optimizer::new(world, self.node, self.effort()).run(&mut head);
        Some((head, tail))
    }

    fn push(&mut self, world: &mut World, to: Pt) -> Option<(Line, Line)> {
        let mut line = self.walk(world, to, Kinds::SOLID, Mode::Shove)?;
        self.node = self.shove.current();
        self.shove.stop_at(self.target.and_then(|t| world.owner(t)));
        if line.via.is_some() {
            line.append_via(&self.new_via(line.chain.points().last().copied().unwrap_or(to)));
        }
        self.shove.clear_heads();
        self.shove.add_head(world, &line, Policy::default());
        let outcome = self.shove.run(world, &self.settings);
        self.node = self.shove.current();
        if outcome != Outcome::Done {
            return self.walk_around(world, to);
        }
        if self.shove.are_heads_changed()
            && let Some(changed) = self.shove.changed_head(0)
        {
            line = changed.clone();
        }
        let (mut head, tail) = self.split(&line);
        if let Some(via) = world.via_of(&line) {
            head.append_via(via);
        }
        Optimizer::new(world, self.node, self.effort()).run(&mut head);
        Some((head, tail))
    }

    fn mark_obstacles(&mut self, world: &World, to: Pt) -> (Line, Line) {
        (self.head, _) = self.plain_line(world, to, Mode::MarkObstacles);
        if let Some(hit) = world.nearest_hit(self.node, &self.head, &Search::default()) {
            let whole = self.head.as_item();
            let search = Search { with_epsilon: false, ..Search::default() };
            let clearance = world.clearance(&world.thing(hit.item), &(&whole).into(), &search);
            let hull = world.hull(hit.item, clearance, self.head.width, self.layer);
            let nearest = match self.settings.turns_by_45() {
                true => hull.nearest(to, true),
                false => {
                    let r = hull.bounds();
                    Pt { x: to.x.clamp(r.min.x, r.max.x), y: to.y.clamp(r.min.y, r.max.y) }
                }
            };
            if distance(nearest, to) < self.head.width / 2 {
                (self.head, _) = self.plain_line(world, nearest, Mode::MarkObstacles);
            }
        }
        (self.head.clone(), self.tail.clone())
    }

    fn set_from(&mut self) {
        self.from = self.tail.chain.points().last().copied().unwrap_or(self.start);
    }

    fn step(&mut self, world: &mut World, to: Pt) {
        let mut goes_back = false;
        // It may take one more round after the line was cut. KiCad has no limit here.
        const MOST: usize = 1000;
        let mut failed = true;
        for _ in 0..MOST {
            let before = (self.head.clone(), self.tail.clone());
            if !goes_back && self.settings.follow_mouse {
                self.shorten_tail(world, to);
            }
            goes_back = false;
            self.set_from();
            let way = match self.settings.mode {
                Mode::MarkObstacles => Some(self.mark_obstacles(world, to)),
                Mode::WalkAround => self.walk_around(world, to),
                Mode::Shove => self.push(world, to),
            };
            let Some((head, tail)) = way else {
                (self.head, self.tail) = before;
                if self.tail.chain.is_empty() {
                    self.tail.chain.push_always(self.from);
                    self.tail.chain.push_always(self.from);
                }
                self.set_from();
                failed = true;
                break;
            };
            self.set_from();
            (self.head, self.tail) = (head, tail);
            failed = false;
            if self.cut_loop() {
                goes_back = true;
            } else if self.pull_back() {
                self.head.clear();
                goes_back = true;
            }
            if !goes_back {
                break;
            }
        }
        if !failed && self.settings.follow_mouse && !self.smooth_joint(world) {
            self.settle_head();
        }
        self.last_to = Some(to);
    }
}

impl Placer {
    /// How sharp the corner is where a track goes on in some direction.
    fn sharpness_to(&self, dir: Dir) -> u8 {
        let trace = self.trace().chain;
        if trace.sides() == 0 { 0 } else { sharpness(last_dir(&trace).turn(dir)) }
    }

    fn necks_from(&self, world: &World, at: Pt, sizes: Sizes) -> Option<Vec<Neck>> {
        let layers = Layers::one(self.layer);
        let line = Line { width: sizes.width, layers, ..self.head.clone() };
        let line = line.along(Chain::default());
        let room = |kinds| Room { world, node: self.node, line: line.clone(), kinds };
        self.net.is_some().then_some(())?;
        gather(in_the_way(self.settings.mode), |kinds| room(kinds).necks(at, sizes))
    }
}

impl Legs for Placer {
    fn necks(&self, world: &World, sizes: Sizes) -> Option<Vec<Neck>> {
        self.necks_from(world, self.start, sizes)
    }

    fn necks_at(&self, world: &World, to: Pt, at: ItemId, sizes: Sizes) -> Option<Vec<Neck>> {
        let item = world.item(at);
        let is_own = item.net == self.net && item.layers.has(self.layer) && !item.is_track();
        is_own.then(|| self.necks_from(world, to, sizes))?
    }

    fn follow(&mut self, world: &mut World, ways: &[Chain], target: Option<(Pt, ItemId)>) -> bool {
        self.goes_along(world, &ways[0], ways[0].last(), target.map(|t| t.1))
    }

    fn go_to_neck(&mut self, world: &mut World, neck: &Neck, other: bool) -> Option<u8> {
        let to = neck.end();
        if other {
            self.flip(world);
        }
        self.go_to(world, to, None);
        (self.end == to).then(|| self.sharpness_to(neck.dir().opposite()))
    }

    fn attempts(&self) -> usize {
        self.attempts()
    }

    fn way_between(
        &self,
        world: &World,
        from: &[Port],
        into: &[Port],
        to: Pt,
        attempt: usize,
    ) -> Option<(usize, usize, Vec<Chain>)> {
        let (start, end, way) = self.way_between(world, from, into, to, attempt)?;
        Some((start, end, vec![way]))
    }

    fn rest(&mut self, world: &mut World) {
        if let Some(last) = self.last.take().filter(|&l| world.is_alive(l)) {
            world.kill(last);
        }
    }

    fn take_way(&mut self, other: &Placer) {
        self.head.clone_from(&other.head);
        self.tail.clone_from(&other.tail);
        self.trail.clone_from(&other.trail);
        (self.dir, self.from, self.last_to) = (other.dir, other.from, other.last_to);
    }
}

impl Lay for Placer {
    fn lead(&mut self, world: &mut World, to: Pt, target: Option<ItemId>) -> bool {
        self.find_way(world, to, target)
    }

    fn go_to(&mut self, world: &mut World, to: Pt, target: Option<ItemId>) -> bool {
        let target = target.filter(|&t| world.exists(t));
        let target_depth = target.and_then(|t| world.depth_of(t));
        self.rest(world);
        self.target = target;
        self.step(world, to);
        let line = if self.head.chain.is_empty() { &self.tail } else { &self.head };
        let is_there = line.chain.points().last() == Some(&to);
        if self.with_via && to == self.from && self.head.via.is_none() {
            let via = self.new_via(to);
            self.head.append_via(&via);
        }
        let mut current = self.trace();
        let mut end = current.chain.points().last().copied().unwrap_or(self.from);
        let has_sides = current.chain.sides() > 0;
        // Where the line runs along the track it ends on, it stops at its beginning.
        if let Some(target) = target.filter(|&t| is_there && has_sides && world.exists(t))
            && world.kind(target) == Kinds::SEGMENT
        {
            let track = world.item(target).ends();
            let last = current.chain.last_side();
            if last.in_line(&track) && track.overlaps(&last) {
                end = track.nearest(last.a);
                current.chain.set_point(current.chain.len() - 1, end);
                let line = if self.head.chain.is_empty() { &mut self.tail } else { &mut self.head };
                line.chain.set_point(line.chain.len() - 1, end);
            }
        }
        self.end = end;
        let last = world.branch(self.node);
        self.last = Some(last);
        let is_known = target_depth.is_some_and(|d| world.depth(self.node) >= d);
        if let Some(target) =
            target.filter(|&t| is_there && is_known && has_sides && world.exists(t))
        {
            let item = world.item(target);
            if item.net == self.net && item.kind == Kinds::SEGMENT {
                world.split_track(last, target, end);
            }
            if self.settings.remove_loops {
                world.remove_loops(last, &current);
            }
        }
        self.trail.add(to);
        true
    }

    fn fix(&mut self, world: &mut World, target: Option<ItemId>, finish: bool) -> bool {
        let Some(last) = self.last else { return false };
        let mut line = self.trace();
        let target = target.filter(|&t| world.exists(t));
        let mut target_net = target.map(|t| world.item(t).net);
        if self.settings.mode == Mode::MarkObstacles
            && let Some(net) = target_net
        {
            let has_code = |net: Net| net.code().is_some_and(|c| c > 0);
            if !has_code(self.net) {
                self.net = net;
                line.net = net;
            } else if !has_code(net) {
                target_net = Some(self.net);
            }
        }
        if !self.settings.may_violate() {
            let is_pushing = self.settings.mode == Mode::Shove;
            let node = if is_pushing { self.shove.current() } else { self.base };
            let hit =
                world.line_hit(node, &line, &Search { oldest: true, ..Search::any(Kinds::ANY) });
            if hit.is_some_and(|h| !is_pushing || world.kind(h.item) == Kinds::SOLID) {
                return false;
            }
        }
        let new_via = world.via_of(&line).map(|via| {
            let mut via = via.clone();
            via.new_uid();
            via
        });
        let chain = &line.chain;
        let sides = chain.sides();
        if sides == 0 {
            let added = world.changes(last).1;
            let track = added.last().filter(|&&id| world.kind(id) == Kinds::SEGMENT);
            if let Some(&track) = track {
                world.simplify_line(last, track);
            }
            let Some(via) = new_via else { return false };
            world.add(last, via);
            self.shove.add_locked_stage(last);
            self.is_done = true;
            self.has_placed = true;
            return true;
        }
        let end = chain.last();
        let before_end = if chain.len() > 2 { chain.last_but(1) } else { end };
        let is_target_net = target_net == Some(self.net) && self.net.is_some();
        let is_end = is_target_net || finish;
        let fix_all = self.settings.fix_all || !chain.arcs().is_empty();
        let dir_side = if !fix_all && sides > 1 { sides - 2 } else { sides - 1 };
        let dir = Dir::along(&chain.side(dir_side));
        let count = if is_end || self.with_via || fix_all { sides } else { (sides - 1).max(1) };
        let mut latest = None;
        // KiCad forgets the straight side after an arc, unless it is the last one.
        let is_forgotten = |i: usize| {
            i > 0
                && chain.is_arc_side(i - 1)
                && chain.on_arc(i)
                && !chain.is_arc_side(i)
                && (i + 1 < count || chain.on_arc(count))
        };
        for i in (0..count).filter(|&i| !self.settings.like_kicad || !is_forgotten(i)) {
            let side = chain.side(i);
            let mut item = line.track(side);
            if chain.is_arc_side(i) {
                let Some(arc) = chain.arc_at(i).filter(|_| i == 0 || chain.is_arc_start(i)) else {
                    continue;
                };
                let shape = Shape::arc(arc.arc, line.width);
                item = Item { kind: Kinds::ARC, shape, ..item };
            }
            item.net = self.net;
            (item.marker, item.rank) = (0, -1);
            latest = world.add_track(last, item);
        }
        if let Some(via) = new_via {
            world.add(last, via);
        }
        if let Some(latest) = latest {
            world.simplify_line(last, latest);
        }
        self.has_placed = true;
        if is_end {
            if self.settings.remove_loops {
                for (item, at) in [(target, end), (self.first_item, self.first_start)] {
                    if let Some(item) = item {
                        world.remove_loose_ends(last, item, at);
                    }
                }
            }
            self.shove.add_locked_stage(last);
            self.is_done = true;
            return true;
        }
        self.first_dir = dir;
        if self.tail.chain.sides() == 0 {
            self.dir = dir;
        }
        self.start = if self.with_via || fix_all { end } else { before_end };
        self.fixed.push(Fixed {
            at: self.fixed_to,
            layer: self.layer,
            with_via: self.with_via,
            dir: self.dir,
            node: self.node,
        });
        self.fixed_to = self.start;
        self.start_item = None;
        self.with_via = false;
        self.is_chained = line.via.is_none();
        self.from = self.start;
        self.dir = self.first_dir;
        self.clear_line();
        self.node = last;
        self.last = Some(world.branch(last));
        self.shove.add_locked_stage(last);
        let last_dir = if line.via.is_some() { Dir::NONE } else { dir };
        self.trail.clear();
        self.trail.set_tolerance(self.head.width);
        self.trail.add(self.start);
        self.trail.set_dirs(last_dir, last_dir);
        false
    }

    fn undo(&mut self, world: &mut World) -> Option<Pt> {
        let fixed = *self.fixed.last()?;
        if self.fixed.len() > 1 {
            self.fixed.pop();
        }
        let start = self.head.chain.points().first().copied();
        self.start_item = None;
        self.from = fixed.at;
        self.fixed_to = fixed.at;
        self.start = fixed.at;
        self.dir = fixed.dir;
        self.with_via = fixed.with_via;
        self.layer = fixed.layer;
        self.node = fixed.node;
        self.clear_line();
        self.trail.clear();
        self.trail.set_dirs(self.first_dir, self.dir);
        self.trail.add(self.from);
        self.shove.go_back_before(world, self.node);
        self.shove.unlock_stage(self.node);
        if self.settings.mode == Mode::Shove {
            self.node = self.shove.current();
            world.kill_children(self.node);
        } else if let Some(last) = self.last.filter(|&l| world.is_alive(l)) {
            world.kill(last);
        }
        self.last = Some(world.branch(self.node));
        start
    }

    fn finish(&mut self, world: &mut World) -> Option<NodeId> {
        let mut node = self.last.filter(|_| self.is_done).unwrap_or(self.node);
        if self.settings.mode == Mode::Shove {
            self.shove.go_back_to_lock();
            node = self.shove.current();
            world.kill_children(node);
        }
        self.last = None;
        self.has_placed().then_some(node)
    }

    fn set_layer(&mut self, world: &mut World, layer: i16) -> bool {
        if self.is_done {
            self.layer = layer;
            return true;
        }
        let can_start = self.start_item.is_none_or(|id| {
            world.exists(id)
                && world.kind(id).any_of(Kinds::VIA.or(Kinds::SOLID))
                && world.item(id).layers.has(layer)
        });
        if self.is_chained || !can_start {
            return false;
        }
        self.layer = layer;
        self.from = self.start;
        self.dir = self.first_dir;
        self.trail.clear();
        self.clear_line();
        if self.settings.like_kicad {
            self.go_to(world, self.end, None);
        }
        true
    }

    fn set_via(&mut self, _world: &mut World, with_via: bool) {
        self.with_via = with_via;
        if !with_via {
            self.head.remove_via();
        }
    }

    fn flip(&mut self, _world: &mut World) {
        let trace = self.trace();
        if !self.trail.is_chosen() && trace.chain.sides() > 0 {
            self.trail.set_dirs(Dir::along(&trace.chain.side(0)), Dir::NONE);
        }
        self.trail.flip();
    }

    fn set_one_side(&mut self, on: bool) {
        self.one_side = on;
    }

    fn set_sizes(&mut self, sizes: Sizes, world: &World) {
        self.sizes = sizes;
        if self.is_done {
            return;
        }
        let goes_on =
            self.start_item.is_some_and(|i| world.exists(i) && world.kind(i) == Kinds::SEGMENT);
        if sizes.is_width_chosen || (!self.has_placed() && !goes_on) {
            self.head.width = sizes.width;
            self.tail.width = sizes.width;
        }
        if let Some(LineVia::New(via)) = &mut self.head.via {
            via.set_diameter(0, sizes.via_diameter);
            via.set_drill(sizes.via_drill);
        }
    }

    fn set_view(&mut self, view: Option<Rect>) {
        self.shove.view = view;
    }

    fn sizes(&self) -> Sizes {
        Sizes { width: self.head.width, ..self.sizes }
    }

    fn layer(&self) -> i16 {
        self.layer
    }

    fn ends(&self) -> (Pt, Pt) {
        (self.start, self.end)
    }

    fn node(&self) -> NodeId {
        self.last.unwrap_or(self.node)
    }

    fn current(&self) -> NodeId {
        self.node
    }

    fn is_placing_via(&self) -> bool {
        self.with_via
    }

    fn is_done(&self) -> bool {
        self.is_done
    }

    fn nets(&self) -> Vec<Net> {
        vec![self.net]
    }

    fn lines(&self) -> Vec<Line> {
        vec![self.trace()]
    }
}
