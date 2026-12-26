//! Pushes tracks and vias out of the way of the line that is being routed or dragged.
//!
//! What gets pushed may be in the way of something else, so the pushed lines go on a stack and
//! are looked at next, until nothing is left to push. Every push happens on a new branch of the
//! board. When the line goes back, the branches that are no longer needed are thrown away and
//! everything springs back.

use crate::carry::taps;
use crate::chain::Chain;
use crate::cluster::Grouping;
use crate::dir::{CornerMode, Dir};
use crate::hash::{FastMap, FastSet};
use crate::hull::track_hull;
use crate::item::{Item, Kinds, Layers, Net, Thing};
use crate::line::{Line, LineVia, walk_around};
use crate::optimize::{Effort, Optimizer};
use crate::settings::{Settings, Tidying};
use crate::world::{Along, ItemId, NodeId, Obstacle, Search, World};
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::{length, resized};
use ecad_shape::{Shape, push_off_line};
use std::collections::HashSet;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Done,
    Failed,
    /// It can't be pushed, so go around it.
    GoAround,
}

/// What may happen to a line.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Policy {
    pub ignore: bool,
    pub keep_shape: bool,
    /// Both ends may move on.
    pub free_ends: bool,
    /// The fixed end is the last point.
    pub reversed: bool,
}

/// Where a via is. It gets a new number each time it is pushed, but can be found again by this.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ViaSpot {
    pub pos: Pt,
    pub layers: Layers,
    pub net: Net,
}

impl ViaSpot {
    pub fn of(via: &Item) -> ViaSpot {
        ViaSpot { pos: via.pos, layers: via.layers, net: via.net }
    }

    pub fn find(&self, world: &World, node: NodeId) -> Option<ItemId> {
        let joint = world.joint(node, self.pos, self.layers.start, self.net)?;
        let is_it = |&&id: &&ItemId| {
            world.kind(id) == Kinds::VIA && world.item(id).layers.touch(self.layers)
        };
        joint.links.iter().find(is_it).copied()
    }
}

/// How a line looked before anything was pushed, and how it looks now.
#[derive(Clone, Debug, Default)]
struct History {
    before: Option<Line>,
    after: Option<Line>,
    old_via: Option<ViaSpot>,
    new_via: Option<ViaSpot>,
    policy: Policy,
    is_head: bool,
}

/// A line or via that pushes the others.
#[derive(Clone, Debug, Default)]
struct Head {
    line: Option<Line>,
    /// Where the via is now, and where it was before the last push.
    via: Option<ViaSpot>,
    last_via: Option<ViaSpot>,
    via_uid: u64,
    via_to: Pt,
    policy: Policy,
    changed: Option<Line>,
    is_changed: bool,
}

/// Something new on the board that others have to make way for.
#[derive(Clone, Debug)]
pub enum Newcomer {
    /// Can't be moved.
    Solid(ItemId),
    /// A line that is on the board already, or only a via.
    Line(Line),
}

/// The board after a successful push.
#[derive(Clone, Debug)]
struct Stage {
    node: NodeId,
    vias: Vec<Option<ViaSpot>>,
    area: Option<Rect>,
    is_locked: bool,
}

/// A thing in the way, and how wide the tracks are that a via carries.
#[derive(Clone, Copy, Debug)]
struct Hit {
    item: ItemId,
    fanout: Nm,
}

/// What pushes a via.
enum Pusher<'a> {
    Line(&'a Line),
    Thing(ItemId),
}

#[derive(Clone, Debug)]
pub struct Shove {
    root: NodeId,
    current: NodeId,
    stages: Vec<Stage>,
    stack: Vec<Line>,
    /// Lines to be tidied up in the end.
    queue: Vec<Line>,
    heads: Vec<Head>,
    histories: Vec<History>,
    /// By the numbers that tracks and vias keep for life.
    by_uid: FastMap<u64, usize>,
    default_policy: Policy,
    /// Never spring back from here.
    stop_at: Option<NodeId>,
    area: Option<Rect>,
    are_heads_changed: bool,
    /// Don't merge sides after pushing.
    pub keep_corners: bool,
    /// The part of the board on the screen. Lines out of sight are not tidied up.
    pub view: Option<Rect>,
    /// Push lines this far apart, whatever the rules say.
    pub clearance: Option<Nm>,
    /// Nothing with these nets is ever in the way of each other.
    pub skipped: Vec<Net>,
    /// Lines make way for something that was put on the board, not for a line that is laid.
    makes_room: bool,
    /// Where that has changed something.
    room_area: Option<Rect>,
    /// Give up then, even within a step. One around many hulls can take seconds.
    until: Option<Instant>,
    pub steps: usize,
}

const HEAD_RANK: i32 = 100_000;

fn join(area: &mut Option<Rect>, more: Option<Rect>) {
    if let Some(more) = more {
        *area = Some(area.map_or(more, |a| a.union(more)));
    }
}

fn holds(line: &Line, id: ItemId) -> bool {
    line.links.contains(&id)
}

fn circle_of(shape: &Shape) -> (Pt, Nm) {
    match shape {
        Shape::Circle { center, radius } => (*center, *radius),
        _ => (Pt::default(), 0),
    }
}

/// Whether a point is between the old and the new way of a line.
fn is_between(p: Pt, old: &Chain, new: &Chain) -> bool {
    let ring = old.points().iter().copied().chain(new.points().iter().rev().skip(1).copied());
    let ring: Vec<Pt> = ring.collect();
    let mut state = 0;
    let mut pass = |a: Pt, b: Pt| -> bool {
        if b.y == p.y && (b.x == p.x || (a.y == p.y && (b.x > p.x) == (a.x < p.x))) {
            state = -1;
            return false;
        }
        if (a.y < p.y) == (b.y < p.y) {
            return true;
        }
        if a.x >= p.x && b.x > p.x {
            state = 1 - state;
        } else if a.x >= p.x || b.x > p.x {
            let part = |u: Nm, v: Nm| (u as f64 - p.x as f64) * (v as f64 - p.y as f64);
            let d = part(a.x, b.y) - part(b.x, a.y);
            if d == 0.0 {
                state = -1;
                return false;
            }
            if (d > 0.0) == (b.y > a.y) {
                state = 1 - state;
            }
        }
        true
    };
    // The two lines are walked separately: a point on the first one ends only that walk.
    let mut last = ring[0];
    for part in [&ring[1..old.len().max(1)], &ring[old.len().max(1)..]] {
        for &q in part {
            if !pass(last, q) {
                break;
            }
            last = q;
        }
    }
    pass(last, ring[0]);
    state > 0
}

impl Shove {
    pub fn new(root: NodeId) -> Shove {
        Shove {
            root,
            current: root,
            stages: Vec::new(),
            stack: Vec::new(),
            queue: Vec::new(),
            heads: Vec::new(),
            histories: Vec::new(),
            by_uid: FastMap::default(),
            default_policy: Policy::default(),
            stop_at: None,
            area: None,
            are_heads_changed: false,
            keep_corners: false,
            view: None,
            clearance: None,
            skipped: Vec::new(),
            makes_room: false,
            room_area: None,
            until: None,
            steps: 0,
        }
    }

    pub fn current(&self) -> NodeId {
        self.current
    }

    pub fn clear_heads(&mut self) {
        self.heads.clear();
    }

    pub fn add_head(&mut self, world: &World, line: &Line, policy: Policy) {
        self.set_policy(world, line, policy);
        let line = Line { links: Vec::new(), ..line.clone() };
        self.heads.push(Head { line: Some(line), policy, ..Head::default() });
    }

    pub fn add_via_head(&mut self, via: ViaSpot, to: Pt) {
        let head = Head { via: Some(via), last_via: Some(via), via_to: to, ..Head::default() };
        self.heads.push(head);
    }

    pub fn are_heads_changed(&self) -> bool {
        self.are_heads_changed
    }

    pub fn is_head_changed(&self, i: usize) -> bool {
        self.heads[i].is_changed
    }

    pub fn changed_head(&self, i: usize) -> Option<&Line> {
        self.heads[i].changed.as_ref()
    }

    pub fn head_via(&self, i: usize) -> Option<ViaSpot> {
        self.heads[i].via
    }

    pub fn set_policy(&mut self, world: &World, line: &Line, policy: Policy) {
        let i = self.touch_history(world, line);
        self.histories[i].policy = policy;
    }

    // Springing back

    pub fn add_locked_stage(&mut self, node: NodeId) {
        self.stages.push(Stage { node, vias: Vec::new(), area: None, is_locked: true });
    }

    pub fn unlock_stage(&mut self, node: NodeId) {
        if let Some(stage) = self.stages.iter_mut().find(|s| s.node == node) {
            stage.is_locked = false;
        }
    }

    pub fn stop_at(&mut self, node: Option<NodeId>) {
        self.stop_at = node;
    }

    /// Forgets everything from a stage on.
    pub fn go_back_before(&mut self, world: &mut World, node: NodeId) -> bool {
        let Some(at) = self.stages.iter().position(|s| s.node == node) else { return false };
        world.kill_children(node);
        self.stages.truncate(at);
        self.current = self.stages.last().map_or(self.root, |s| s.node);
        true
    }

    pub fn go_back_to_lock(&mut self) -> bool {
        while self.stages.len() > 1 && self.stages.last().is_some_and(|s| !s.is_locked) {
            self.stages.pop();
        }
        let Some(last) = self.stages.last() else { return false };
        self.current = last.node;
        last.is_locked
    }

    /// Throws away the stages that are not needed to make room for the heads.
    fn spring_back(&mut self, world: &mut World, heads: &[HeadShape]) -> NodeId {
        while self.stages.len() > 1 {
            let Some(stage) = self.stages.last() else { break };
            let node = stage.node;
            let any = Search::any(Kinds::ANY);
            let is_blocked = |head: &HeadShape| match head {
                HeadShape::Line(line) => world.is_blocked(node, line),
                HeadShape::Via(via) => !world.hits(node, &(&**via).into(), &any).is_empty(),
            };
            if self.stop_at == Some(node) || stage.is_locked || heads.iter().any(is_blocked) {
                break;
            }
            self.forget_histories(world, node);
            world.kill(node);
            self.stages.pop();
        }
        let Some(stage) = self.stages.last() else { return self.root };
        for (head, via) in self.heads.iter_mut().zip(&stage.vias) {
            if via.is_some() {
                (head.via, head.last_via) = (*via, *via);
                head.is_changed = true;
            }
        }
        stage.node
    }

    fn keep_stage(&mut self) {
        let mut area = self.stages.last().and_then(|s| s.area);
        join(&mut area, self.area);
        let vias = self.heads.iter().map(|h| h.via).collect();
        self.stages.push(Stage { node: self.current, vias, area, is_locked: false });
    }

    // Histories

    fn find_history(&self, world: &World, links: &[ItemId]) -> Option<usize> {
        let known = links.iter().filter(|&&l| world.exists(l));
        known.filter_map(|&l| self.by_uid.get(&world.item(l).uid)).next().copied()
    }

    fn new_history(&mut self, before: Option<Line>) -> usize {
        self.histories.push(History { before, ..History::default() });
        self.histories.len() - 1
    }

    fn touch_history(&mut self, world: &World, line: &Line) -> usize {
        self.find_history(world, &line.links).unwrap_or_else(|| {
            let new = self.new_history(Some(line.clone()));
            self.remember(world, &line.links, new);
            new
        })
    }

    fn touch_via_history(&mut self, via: &Item) -> usize {
        if let Some(&i) = self.by_uid.get(&via.uid) {
            return i;
        }
        let new = self.new_history(None);
        self.by_uid.insert(via.uid, new);
        new
    }

    fn remember(&mut self, world: &World, links: &[ItemId], history: usize) {
        for &link in links {
            self.by_uid.insert(world.item(link).uid, history);
        }
    }

    fn forget_histories(&mut self, world: &World, node: NodeId) {
        for id in world.changes(node).1.into_iter().filter(|id| !id.is_hole()) {
            self.by_uid.remove(&world.item(id).uid);
        }
    }

    // Changing the board

    fn replace_via(&mut self, world: &mut World, old: ItemId, new: Item) -> ItemId {
        let from = world.item(old);
        if from.pos != new.pos {
            let area = Thing::from(from).bounds().union(Thing::from(&new).bounds());
            join(&mut self.area, Some(area));
        }
        let history = self.touch_via_history(from);
        self.histories[history].new_via = Some(ViaSpot::of(&new));
        self.by_uid.insert(new.uid, history);
        world.replace(self.current, old, new)
    }

    fn replace_line(
        &mut self,
        world: &mut World,
        old: &mut Line,
        new: &mut Line,
        allow_same: bool,
    ) -> usize {
        join(&mut self.area, old.changed_area(new));
        self.swap_line(world, old, new, allow_same)
    }

    fn swap_line(
        &mut self,
        world: &mut World,
        old: &mut Line,
        new: &mut Line,
        allow_same: bool,
    ) -> usize {
        if old.via.is_some()
            && let Some(i) = old.links.iter().position(|&l| world.kind(l) == Kinds::VIA)
        {
            old.links.remove(i);
        }
        let history = self.find_history(world, &old.links).unwrap_or_else(|| {
            let history = self.new_history(Some(old.clone()));
            self.remember(world, &old.links, history);
            history
        });
        world.replace_line(self.current, old, new, allow_same);
        self.remember(world, &new.links, history);
        self.histories[history].after = Some(new.clone());
        history
    }

    // The stack

    fn push(&mut self, world: &World, line: Line) -> Outcome {
        if !line.is_linked() && line.chain.sides() != 0 {
            return Outcome::Failed;
        }
        self.unqueue(world, &line);
        self.queue.push(line.clone());
        self.stack.push(line);
        Outcome::Done
    }

    fn pop(&mut self, world: &World) {
        if let Some(line) = self.stack.pop() {
            self.unqueue(world, &line);
        }
    }

    fn unqueue(&mut self, world: &World, line: &Line) {
        let is_track = |&&l: &&ItemId| world.kind(l) != Kinds::VIA;
        let tracks: Vec<ItemId> = line.links.iter().filter(is_track).copied().collect();
        self.queue.retain(|q| !tracks.iter().any(|&t| holds(q, t)));
    }

    /// Takes the lines with this track or via off the stack.
    fn unwind(&mut self, world: &World, id: ItemId) {
        let is_via = world.kind(id) == Kinds::VIA;
        self.stack.retain_mut(|line| {
            if !holds(line, id) {
                return true;
            }
            if line.via.is_none() || is_via {
                return false;
            }
            // The via at its end still has to be looked at.
            let via = line.links.iter().rfind(|&&l| world.kind(l) == Kinds::VIA).copied();
            if let Some(via) = via {
                line.links = vec![via];
                line.chain.clear();
                line.via = Some(LineVia::Placed(via));
            }
            true
        });
        if !is_via {
            self.queue.retain(|line| !holds(line, id));
        }
    }

    fn unwind_line(&mut self, world: &World, line: &Line) {
        for &id in &line.links {
            self.unwind(world, id);
        }
    }

    // Lines

    /// The line that a track belongs to, up to where it is held.
    fn line_of(&self, world: &World, track: ItemId) -> (Line, usize) {
        let along = Along { stop_at_locks: true, ..Along::default() };
        world.line_with(self.current, track, &along)
    }

    /// The same, but corners on straight parts are removed from the board first.
    fn clean_line_of(&mut self, world: &mut World, track: ItemId) -> Line {
        let (mut line, _) = self.line_of(world, track);
        let chain = line.chain.clone().tidied();
        if chain.len() == line.chain.len() {
            return line;
        }
        let mut clean = Line { chain, links: Vec::new(), ..line.clone() };
        self.replace_line(world, &mut line, &mut clean, true);
        clean
    }

    /// The distance to keep, also from holes.
    fn gap(&self, world: &World, a: &Thing, b: &Thing) -> Nm {
        if let Some(clearance) = self.clearance {
            return clearance;
        }
        let search = Search { with_epsilon: false, ..Search::default() };
        let gap = |a: &Thing, b: &Thing| world.clearance(a, b, &search);
        let mut most = gap(a, b);
        if let Some(hole) = own_hole(a) {
            most = most.max(gap(&hole, b));
        }
        if let Some(hole) = own_hole(b) {
            most = most.max(gap(a, &hole));
        }
        most
    }

    /// The outline that a line has to keep out of to be clear of a via and of its hole.
    fn via_hull(&self, world: &World, via: &Item, line: &Line, layer: i16) -> Chain {
        let whole = line.as_item();
        let other = Thing::from(&whole);
        let mut clearance = self.gap(world, &via.into(), &other);
        if let Some(hole) = Thing::hole_of(via) {
            let from_hole = self.gap(world, &hole, &other) + via.drill() / 2;
            let half = via.diameter(line.layer()) / 2;
            if from_hole > clearance + half {
                clearance = from_hole - half;
            }
        }
        Thing::from(via).hull(clearance, line.width, layer)
    }

    /// Whether a line was pushed forwards, away from where the pushing line comes from.
    fn is_pushed_ahead(&self, world: &World, by: &Line, old: &Line, new: &Line) -> bool {
        let from = match (by.chain.points(), world.via_of(by)) {
            ([], Some(via)) => via.pos,
            ([], None) => return true,
            ([first, .., last], _) => {
                let history = self.find_history(world, &by.links);
                let is_reversed = history.is_some_and(|h| self.histories[h].policy.reversed);
                if is_reversed { *last } else { *first }
            }
            ([only], _) => *only,
        };
        !is_between(from, &old.chain, &new.chain)
    }

    fn push_from_via(&self, world: &World, by: &Line, old: &Line, new: &mut Line) -> bool {
        let Some(via) = world.via_of(by) else { return false };
        let hull = self.via_hull(world, via, old, by.layer());
        let (Some(cw), Some(ccw)) =
            (walk_around(&old.chain, &hull, true), walk_around(&old.chain, &hull, false))
        else {
            return false;
        };
        new.chain = cw;
        if !self.is_pushed_ahead(world, by, old, new) {
            new.chain = ccw;
        }
        new.chain.len() >= 2
            && new.chain.last() == old.chain.last()
            && new.chain.first() == old.chain.first()
            && !world.lines_meet(new, by)
    }

    fn push_from_hulls(
        &self,
        world: &World,
        by: &Line,
        old: &Line,
        new: &mut Line,
        hulls: &[Chain],
        (free_start, free_end): (bool, bool),
    ) -> bool {
        for attempt in 0..4 {
            let backwards = attempt >= 2;
            let clockwise = attempt % 2 == 1;
            let order = |i: usize| if backwards { &hulls[hulls.len() - 1 - i] } else { &hulls[i] };
            let mut line = old.clone();
            if (free_start || free_end) && line.chain.sides() >= 1 {
                let exit = |p: Pt| nearest_exit((0..hulls.len()).map(order), p);
                let (start, end) = (exit(line.chain.first()), exit(line.chain.last()));
                if let Some(p) = end.filter(|_| free_end) {
                    line.chain.push(p);
                }
                if let Some(p) = start.filter(|_| free_start) {
                    line.chain.insert(0, p);
                }
            }
            let before = line.chain.clone();
            let walked = (0..hulls.len()).all(|i| {
                if self.until.is_some_and(|until| Instant::now() > until) {
                    return false;
                }
                match walk_around(&line.chain, order(i), clockwise) {
                    Some(chain) => line.chain = chain.tidied(),
                    None => return false,
                }
                true
            });
            if !walked {
                continue;
            }
            let (p, q) = (line.chain.points(), before.points());
            let differs = p.iter().zip(q).any(|(a, b)| a != b)
                && p.iter().rev().zip(q.iter().rev()).any(|(a, b)| a != b);
            if (!differs && !line.chain.same_way(&before))
                || line.chain.last() != before.last()
                || line.chain.first() != before.first()
            {
                continue;
            }
            if !self.is_pushed_ahead(world, by, old, &line) {
                new.chain = line.chain;
                continue;
            }
            if line.chain.self_crossing().is_some() || world.lines_meet(&line, by) {
                continue;
            }
            new.chain = line.chain;
            return true;
        }
        false
    }

    /// Finds a way for a line that keeps out of the way of another one.
    pub fn push_line(&self, world: &World, by: &Line, obstacle: &Line, new: &mut Line) -> bool {
        const MORE: Nm = 1000;
        let ends_at_via = |p: Pt| {
            let joint = world.joint_of_line(self.current, p, obstacle);
            joint.is_some_and(|j| world.via_at(j).is_some())
        };
        let (start_fixed, end_fixed) = match obstacle.chain.points() {
            [first, .., last] => (ends_at_via(*first), ends_at_via(*last)),
            _ => (false, false),
        };
        new.links.clear();
        let own_via = world.via_of(obstacle);
        let mut old = obstacle.clone();
        old.remove_via();
        let via = world.via_of(by);
        if via.is_some() && (!by.layers.touch(old.layers) || by.chain.sides() == 0) {
            return self.push_from_via(world, by, &old, new);
        }
        let clearance = self.gap(world, &(&by.as_item()).into(), &(&old.as_item()).into());
        for attempt in 0..3 {
            let mut hulls: Vec<Chain> = Vec::with_capacity(by.chain.sides() + 1);
            for (i, side) in by.chain.iter().enumerate() {
                // Arcs were cut into straight pieces, which are not exactly on the arc.
                let inexact = if by.chain.is_arc_side(i) { ARC_ERROR } else { 0 };
                let clearance = clearance + inexact + attempt * MORE;
                hulls.push(track_hull(&side, by.width, clearance, old.width));
            }
            if let Some(via) = via {
                hulls.push(self.via_hull(world, via, &old, old.layer()));
            }
            let free = (attempt >= 2 && !start_fixed, attempt >= 2 && !end_fixed);
            if self.push_from_hulls(world, by, &old, new, &hulls, free) {
                if let Some(via) = own_via {
                    new.append_via(via);
                }
                return true;
            }
        }
        false
    }

    // What to do about something in the way

    fn meet_track(&mut self, world: &mut World, line: &Line, track: ItemId) -> Outcome {
        let mut old = self.clean_line_of(world, track);
        if world.has_locked(&old) {
            return Outcome::GoAround;
        }
        let mut new = old.clone();
        if !self.push_line(world, line, &old, &mut new) {
            return Outcome::Failed;
        }
        new.rank = world.rank(line) - 1;
        new.chain.tidy();
        self.unwind_line(world, &old);
        self.replace_line(world, &mut old, &mut new, false);
        self.push(world, new)
    }

    fn meet_arc(&mut self, world: &mut World, line: &Line, track: ItemId) -> Outcome {
        let (mut old, _) = self.line_of(world, track);
        if world.has_locked(&old) {
            return Outcome::GoAround;
        }
        let mut new = old.clone();
        let is_pushed = self.push_line(world, line, &old, &mut new);
        let before = old.chain.length() as f64;
        if before != 0.0 && new.chain.length() as f64 / before > 2.0 {
            return Outcome::GoAround;
        }
        if !is_pushed {
            return Outcome::Done;
        }
        new.rank = world.rank(line) - 1;
        self.replace_line(world, &mut old, &mut new, false);
        self.push(world, new)
    }

    fn meet_line(&mut self, world: &mut World, by: &Line, old: &mut Line, rank: i32) -> Outcome {
        let mut new = old.clone();
        if !self.push_line(world, by, old, &mut new) {
            return Outcome::Failed;
        }
        self.replace_line(world, old, &mut new, false);
        world.set_rank(&mut new, rank);
        self.push(world, new)
    }

    fn meet_solid(
        &mut self,
        world: &mut World,
        line: &mut Line,
        hit: Hit,
        settings: &Settings,
    ) -> Outcome {
        if let Some(end) = world.via_of(line) {
            let Some(joint) = world.joint_of_line(self.current, end.pos, line) else {
                return Outcome::Failed;
            };
            if let Some(via) = world.via_at(joint) {
                let solid = world.thing(hit.item);
                if world.things_meet(&world.thing(via), &solid, solid.layers().start) {
                    let rank = solid.rank() - 1;
                    return self.meet_via(
                        world,
                        Pusher::Thing(hit.item),
                        Hit { item: via, ..hit },
                        rank,
                        settings,
                    );
                }
            }
        }
        let by = Grouping {
            layer: line.layer(),
            clearance: Some(0),
            growth: Some(10.0),
            ..Grouping::default()
        };
        let cluster = world.cluster(self.current, hit.item, &by);
        let mut only: FastSet<ItemId> = FastSet::default();
        for id in cluster.items {
            only.insert(id);
            if world.item(id).hole.is_some() && !id.is_hole() {
                only.insert(id.hole());
            }
        }
        let rank = world.rank(line);
        for attempt in 0..2 {
            let is_lower = attempt == 1 || settings.jump_over;
            let rank = if is_lower { rank - 1 } else { rank + 10_000 };
            let Some(mut new) = self.walk(world, line, &only, settings) else { continue };
            let Some(last) = self.stack.first() else { continue };
            // If the line is the first one itself, there is nothing that it could get in the way of.
            let is_first = self.makes_room && last.links == line.links;
            if !is_first
                && world.lines_meet(last, &new) 
                && !self.push_line(world, &new, last, &mut last.clone())
            {
                continue;
            }
            self.replace_line(world, line, &mut new, false);
            world.set_rank(&mut new, rank);
            self.pop(world);
            return self.push(world, new);
        }
        Outcome::Failed
    }

    fn walk(
        &self,
        world: &World,
        line: &Line,
        only: &FastSet<ItemId>,
        settings: &Settings,
    ) -> Option<Line> {
        use crate::walk::{SHORTEST, Status, Walk};
        let mut walk = Walk::new(world, self.current, settings.walk_steps, &[SHORTEST]);
        walk.only = Some(only);
        walk.until = self.until;
        if !settings.like_kicad {
            walk.largest_group = 200;
        }
        let [_, _, way] = walk.route(line);
        let mut line = way.line;
        line.links.clear();
        line.marker = 0;
        line.chain.tidy();
        (way.status == Status::Done && !line.has_loops()).then_some(line)
    }

    /// Moves a via and takes the tracks along.
    fn move_via(
        &mut self,
        world: &mut World,
        id: ItemId,
        by: Pt,
        rank: i32,
        is_dragged: bool,
        settings: &Settings,
    ) -> Outcome {
        let via = world.item(id);
        let from = via.pos;
        if by == Pt::default() {
            return Outcome::Done;
        }
        let Some(joint) = world.joint_of(self.current, from, via) else { return Outcome::Failed };
        if !settings.shove_vias || via.is_locked() {
            return Outcome::GoAround;
        }
        if joint.locked {
            return Outcome::Failed;
        }
        let mut to = from + by;
        while world.joint_of(self.current, to, via).is_some() {
            to += resized(by, 2);
        }
        if !settings.like_kicad && !is_dragged && self.leaves_pad(world, via, to) {
            return Outcome::GoAround;
        }
        let mut lines: Vec<(Line, Line)> = Vec::new();
        for &link in joint.links.iter().filter(|&&l| world.kind(l).any_of(Kinds::TRACK)) {
            let (mut old, side) = self.line_of(world, link);
            if world.has_locked(&old) {
                return Outcome::GoAround;
            }
            if side == 0 {
                old.reverse();
            }
            let mut new = old.clone();
            new.links.clear();
            if let Some(corner) = new.chain.find(from) {
                new.drag_corner(to, corner, false, Dir::NONE);
            }
            new.chain.tidy();
            lines.push((old, new));
        }
        let mut moved = via.clone();
        moved.move_to(to);
        moved.drill_through();
        moved.rank = rank;
        if !is_dragged {
            self.unwind(world, id);
        }
        let id = self.replace_via(world, id, moved);
        if lines.is_empty() && self.push(world, Line::of_via(id)) == Outcome::Failed {
            return Outcome::Failed;
        }
        for (mut old, mut new) in lines {
            if !is_dragged {
                self.unwind_line(world, &old);
            }
            if new.chain.sides() == 0 {
                world.remove_line(self.current, &mut old);
                continue;
            }
            let history = self.replace_line(world, &mut old, &mut new, true);
            new.link_via(id, to);
            if !is_dragged {
                self.unwind_line(world, &new);
            }
            world.set_rank(&mut new, rank);
            self.histories[history].after = Some(new.clone());
            if self.push(world, new) == Outcome::Failed {
                return Outcome::Failed;
            }
        }
        Outcome::Done
    }

    /// Whether a via is on a pad, which connects it, and would not be there any more.
    fn leaves_pad(&self, world: &World, via: &Item, to: Pt) -> bool {
        world.at_point(self.current, via.pos).into_iter().any(|id| {
            let item = world.item(id);
            let is_pad = !id.is_hole() && item.kind == Kinds::SOLID && item.net == via.net;
            is_pad && !item.shape_on(item.layers.start).contains(to)
        })
    }

    fn meet_via(
        &mut self,
        world: &mut World,
        by: Pusher,
        hit: Hit,
        rank: i32,
        settings: &Settings,
    ) -> Outcome {
        let via = world.item(hit.item);
        let force = match by {
            Pusher::Line(line) => self.force_of_line(world, line, via, hit.fanout),
            Pusher::Thing(id) => {
                let other = world.thing(id);
                let gap = self.gap(world, &other, &via.into());
                let (center, radius) = circle_of(via.shape_on(-1));
                let is_solid = other.kind() == Kinds::SOLID;
                let force = other.shape(-1).push_off(center, radius, gap);
                force.filter(|_| is_solid).unwrap_or_default()
            }
        };
        self.move_via(world, hit.item, force, rank, false, settings)
    }

    fn force_of_line(&self, world: &World, line: &Line, via: &Item, fanout: Nm) -> Pt {
        let gap = self.gap(world, &(&line.as_item()).into(), &via.into());
        let layer = line.layer();
        let mut wide = via.clone();
        if fanout > 0 && fanout > via.diameter(layer) {
            wide.set_diameter(layer, fanout);
        }
        if let Some(end) = world.via_of(line) {
            let gap = self.gap(world, &end.into(), &(&wide).into());
            let layers = Thing::from(end).common_shape_layers(&(&wide).into());
            let forces = layers.into_iter().filter_map(|l| {
                let (center, radius) = circle_of(wide.shape_on(l));
                end.shape_on(l).push_off(center, radius, gap)
            });
            let force = forces.reduce(|a, b| if size(b) > size(a) { b } else { a });
            if let Some(force) = force {
                return force;
            }
        }
        let (center, radius) = circle_of(wide.shape_on(layer));
        let sides: Vec<_> = line.chain.iter().collect();
        push_off_line(&sides, center, radius, gap + line.width / 2).unwrap_or_default()
    }

    /// Goes around a via that must not be pushed by this line.
    fn give_way_to_via(
        &mut self,
        world: &mut World,
        line: &mut Line,
        hit: Hit,
        settings: &Settings,
    ) -> Outcome {
        let via = world.item(hit.item).clone();
        let end = world.via_of(line).cloned();
        if let Some(end) = &end {
            let (a, b) = (Thing::from(end), Thing::from(&via));
            let gap = self.gap(world, &a, &b);
            let mut layers = a.common_shape_layers(&b).into_iter();
            if layers.any(|l| a.shape(l).touches(b.shape(l), gap)) {
                let rank = world.rank(line) - 1;
                return self.meet_via(world, Pusher::Line(line), hit, rank, settings);
            }
        }
        let mut current = Line { links: Vec::new(), ..line.clone() };
        let mut new = current.clone();
        current.remove_via();
        self.unwind_line(world, line);
        let joint = world.joint_of(self.current, via.pos, &via);
        let links = joint.map(|j| j.links.clone()).unwrap_or_default();
        let is_near = |&&l: &&ItemId| {
            world.kind(l).any_of(Kinds::TRACK) && world.item(l).layers.touch(line.layers)
        };
        let tracks: Vec<ItemId> = links.iter().filter(is_near).copied().collect();
        for &track in &tracks {
            let (mut by, _) = self.line_of(world, track);
            by.append_via(&via);
            if !self.push_line(world, &by, &current, &mut new) {
                return Outcome::Failed;
            }
            current.chain = new.chain.clone();
        }
        if tracks.is_empty() {
            let mut by = Line { links: Vec::new(), ..line.clone() };
            by.chain.clear();
            by.append_via(&via);
            if !self.push_line(world, &by, line, &mut new) {
                return Outcome::Failed;
            }
        }
        if let Some(end) = &end {
            new.append_via(end);
        }
        let rank = world.rank(line);
        self.unwind_line(world, line);
        self.replace_line(world, line, &mut new, false);
        if self.push(world, new.clone()) == Outcome::Failed {
            return Outcome::Failed;
        }
        world.set_rank(&mut new, rank);
        Outcome::Done
    }

    /// Finds out whether a via should be pushed instead of the wide track that ends there.
    fn look_at_vias(&self, world: &World, line: &Line, id: ItemId) -> Hit {
        let hit = Hit { item: id, fanout: 0 };
        if id.is_hole() {
            return hit;
        }
        let item = world.item(id);
        let layer = line.layer();
        if item.is_via() {
            let Some(joint) = world.joint_of(self.current, item.pos, item) else { return hit };
            let tracks = joint.links.iter().map(|&l| world.item(l)).filter(|i| i.is_track());
            let widest = tracks.map(Item::width).max().unwrap_or(0);
            let is_wide = widest > 0 && widest >= item.diameter(layer);
            return Hit { fanout: if is_wide { widest + 1 } else { 0 }, ..hit };
        }
        if item.kind != Kinds::SEGMENT {
            return hit;
        }
        let own_layer = item.layers.start;
        let search = Search { with_epsilon: false, ..Search::default() };
        let ends = item.ends();
        for p in [ends.a, ends.b] {
            let joint = world.joint_of(self.current, p, item);
            let Some(via) = joint.and_then(|j| world.via_at(j)) else { continue };
            if world.item(via).diameter(own_layer) > item.width() {
                continue;
            }
            let mut wide = world.item(via).clone();
            wide.set_diameter(own_layer, item.width());
            if world.line_meets(line, &(&wide).into(), &search) {
                return Hit { item: via, fanout: item.width() + 1 };
            }
        }
        hit
    }

    /// Takes the via at the end of a line along if something is in its way.
    fn take_via(&self, world: &World, line: &mut Line) {
        if line.chain.is_empty() || line.via.is_some() {
            return;
        }
        let end = line.chain.last();
        let joint = world.joint_of_line(self.current, end, line);
        let Some(via) = joint.and_then(|j| world.via_at(j)) else { return };
        let any = Search::any(Kinds::ANY);
        if !world.hits(self.current, &world.thing(via), &any).is_empty() {
            line.link_via(via, end);
        }
    }

    fn nearest(&self, world: &World, line: &Line, settings: &Settings) -> Option<Obstacle> {
        // KiCad also pushes others onto the pads of these nets.
        let skips = settings.like_kicad || self.skipped.contains(&line.net);
        let filter = |id: ItemId, thing: &Thing| {
            if skips && thing.net().is_some() && self.skipped.contains(&thing.net()) {
                return false;
            }
            let is_linked = !id.is_hole() && world.kind(id) != Kinds::SOLID;
            let history = is_linked.then(|| self.by_uid.get(&world.item(id).uid)).flatten();
            !history.map_or(self.default_policy, |&h| self.histories[h].policy).ignore
        };
        // KiCad does not see arcs here.
        let tracks = if settings.like_kicad { Kinds::SEGMENT } else { Kinds::TRACK };
        // Things that can't move come first.
        [Kinds::SOLID, Kinds::VIA, tracks, Kinds::HOLE].into_iter().find_map(|kinds| {
            let search = Search { kinds, filter: Some(&filter), ..Search::default() };
            world.nearest_hit(self.current, line, &search)
        })
    }

    fn step(&mut self, world: &mut World, settings: &Settings) -> Outcome {
        let Some(mut line) = self.stack.last().cloned() else { return Outcome::Done };
        let Some(obstacle) = self.nearest(world, &line, settings) else {
            self.stack.pop();
            return Outcome::Done;
        };
        let hit = self.look_at_vias(world, &line, obstacle.item);
        let kind = world.kind(hit.item);
        if kind.any_of(Kinds::TRACK) {
            self.unwind(world, hit.item);
        }
        let own = world.thing(hit.item).rank();
        let rank = world.rank(&line);
        if kind != Kinds::SOLID && own >= 0 && own > rank {
            return self.give_way(world, line, hit, own, settings);
        }
        let outcome = match kind {
            Kinds::SEGMENT => self.meet_track(world, &line, hit.item),
            Kinds::ARC => self.meet_arc(world, &line, hit.item),
            Kinds::VIA => self.meet_via(world, Pusher::Line(&line), hit, rank - 1, settings),
            _ => Outcome::GoAround,
        };
        match outcome {
            Outcome::GoAround => self.meet_solid(world, &mut line, hit, settings),
            _ => outcome,
        }
    }

    /// The thing in the way has a higher rank, so it pushes the line.
    fn give_way(
        &mut self,
        world: &mut World,
        mut line: Line,
        hit: Hit,
        rank: i32,
        settings: &Settings,
    ) -> Outcome {
        let meets_via = |world: &World, line: &Line, layer: i16| {
            let end = world.via_of(line);
            end.is_some_and(|v| world.things_meet(&world.thing(hit.item), &v.into(), layer))
        };
        if world.kind(hit.item) == Kinds::VIA {
            self.take_via(world, &mut line);
            let layer = world.item(hit.item).layers.start;
            return if meets_via(world, &line, layer) {
                self.meet_via(world, Pusher::Line(&line), hit, rank + 1, settings)
            } else {
                self.give_way_to_via(world, &mut line, hit, settings)
            };
        }
        let (by, _) = self.line_of(world, hit.item);
        self.pop(world);
        let rank = world.rank(&by);
        let outcome = if world.kind(hit.item) == Kinds::ARC {
            self.meet_line(world, &by, &mut line, rank - 1)
        } else {
            self.unwind_line(world, &by);
            self.take_via(world, &mut line);
            if meets_via(world, &line, line.layer()) {
                let end = world.via_of(&line).map(ViaSpot::of);
                match end.and_then(|end| end.find(world, self.current)) {
                    Some(item) => {
                        let hit = Hit { item, ..hit };
                        self.meet_via(world, Pusher::Line(&by), hit, rank + 1, settings)
                    }
                    None => Outcome::Failed,
                }
            } else {
                self.meet_line(world, &by, &mut line, rank + 1)
            }
        };
        match self.push(world, by) {
            Outcome::Failed => Outcome::Failed,
            _ => outcome,
        }
    }

    fn settle(&mut self, world: &mut World, settings: &Settings) -> Outcome {
        self.area = None;
        let until = Instant::now() + settings.shove_time;
        self.until = Some(until);
        let mut outcome = Outcome::Done;
        let mut steps = 0;
        while !self.stack.is_empty() {
            outcome = self.step(world, settings);
            steps += 1;
            self.steps += 1;
            if outcome == Outcome::Failed || steps >= settings.shove_steps || Instant::now() > until
            {
                return Outcome::Failed;
            }
        }
        outcome
    }

    /// Straightens the lines that were pushed.
    fn tidy_up(&mut self, world: &mut World, settings: &Settings) {
        let mut area = self.stages.last().and_then(|s| s.area);
        join(&mut area, self.area);
        let widest = self.queue.iter().map(|l| l.width).max().unwrap_or(0);
        let area = area.map(|a| {
            let a = a.grown(widest);
            self.view.map_or(a, |view| overlap(&a, &view))
        });
        let is_low = settings.tidying == Tidying::Low;
        let turns_by_45 = matches!(settings.corners, CornerMode::Mitered45 | CornerMode::Rounded45);
        let effort = Effort {
            merge: !is_low && !self.keep_corners,
            merge_obtuse: is_low,
            smart_pads: settings.smart_pads && turns_by_45,
            corners: settings.corners,
            ..Effort::default()
        };
        for _ in 0..if is_low { 1 } else { 2 } {
            self.queue.reverse();
            for i in 0..self.queue.len() {
                let mut line = self.queue[i].clone();
                if let Some(h) = self.find_history(world, &line.links) {
                    let history = &self.histories[h];
                    if history.policy.keep_shape || history.is_head {
                        continue;
                    }
                }
                let mut new = line.clone();
                let mut optimizer = Optimizer::new(world, self.current, effort);
                optimizer.area = area;
                if optimizer.run(&mut new) {
                    self.swap_line(world, &mut line, &mut new, true);
                    self.queue[i] = new;
                }
            }
        }
    }

    /// Finds out where the heads ended up.
    fn read_heads(&mut self, world: &World) {
        for i in 0..self.heads.len() {
            let head = &self.heads[i];
            let history = match &head.line {
                Some(line) => self.find_history(world, &line.links),
                None => self.by_uid.get(&head.via_uid).copied(),
            };
            let Some(history) = history.map(|h| &self.histories[h]) else { continue };
            let head = &mut self.heads[i];
            if head.line.is_none() {
                head.is_changed |= history.new_via.is_some();
                head.via = history.new_via.or(history.old_via);
            } else if let Some(new) = &history.after {
                let before = history.before.as_ref();
                head.is_changed = before.is_none_or(|b| !new.chain.same_way(&b.chain));
                head.changed = Some(new.clone());
            }
            self.are_heads_changed |= head.is_changed;
        }
    }

    /// Takes the heads off the board. They are only put on it to be pushed themselves.
    fn remove_heads(&mut self, world: &mut World) {
        for id in world.changes(self.current).1.into_iter().filter(|id| !id.is_hole()) {
            let history = self.by_uid.get(&world.item(id).uid);
            if history.is_some_and(|&h| self.histories[h].is_head) {
                world.remove(self.current, id);
            }
        }
    }

    fn put_head(&mut self, world: &mut World, i: usize) -> Outcome {
        let head = &self.heads[i];
        let policy = head.policy;
        let Some(mut own) = head.line.clone() else { return Outcome::Failed };
        let node = self.current;
        world.add_line(node, &mut own, true);
        if own.chain.sides() == 0 && own.via.is_none() {
            return Outcome::Failed;
        }
        if !policy.free_ends {
            let points = own.chain.points();
            let start = points.first();
            let end = points.last().filter(|_| own.via.is_none());
            for &p in [start, end].into_iter().flatten() {
                world.lock_joint(node, p, own.layers, own.net, true);
            }
        }
        for &link in &own.links {
            world.item_mut(link).rank = HEAD_RANK;
        }
        let mut history = self.touch_history(world, &own);
        if let Some(via) = world.via_of(&own) {
            let via = Item { rank: HEAD_RANK, ..via.clone() };
            let pos = via.pos;
            let id = world.add(node, via);
            own.link_via(id, pos);
            history = self.touch_history(world, &own);
        }
        self.remember(world, &own.links, history);
        let entry = &mut self.histories[history];
        entry.is_head = true;
        entry.before = Some(own.clone());
        entry.policy = policy;
        self.heads[i].line = Some(own.clone());
        own.rank = HEAD_RANK;
        self.push(world, own)
    }

    fn put_via_head(&mut self, world: &mut World, i: usize, settings: &Settings) -> Outcome {
        let head = &self.heads[i];
        let to = head.via_to;
        let via = head.via.and_then(|v| v.find(world, self.current));
        let Some(id) = via else { return Outcome::Failed };
        let via = world.item(id);
        let history = self.touch_via_history(via);
        self.histories[history].old_via = Some(ViaSpot::of(via));
        self.heads[i].via_uid = via.uid;
        self.move_via(world, id, to - via.pos, 0, true, settings)
    }

    // Making room for things that were put on the board

    /// Lets the tracks and vias that are too close to something new make way for it, one after
    /// the other. Gives the first one that can't. Ends of lines stay where they are.
    ///
    pub fn make_room(
        &mut self,
        world: &mut World,
        new: &Newcomer,
        settings: &Settings,
        until: Instant,
        may_stay: &Allowed,
    ) -> Option<ItemId> {
        const MOST: usize = 200;
        self.makes_room = true;
        for _ in 0..MOST {
            let now = Instant::now();
            if now >= until {
                return None;
            }
            let settings =
                &Settings { shove_time: settings.shove_time.min(until - now), ..settings.clone() };
            match new {
                Newcomer::Solid(solid) => {
                    let id = self.in_way_of(world, *solid, may_stay)?;
                    let is_via = world.item(id).is_via();
                    let done = self.attempt(world, settings, |shove, world| {
                        if is_via {
                            let hit = Hit { item: id, fanout: 0 };
                            let by = Pusher::Thing(*solid);
                            return shove.meet_via(world, by, hit, HEAD_RANK / 2, settings);
                        }
                        let mut line = shove.clean_line_of(world, id);
                        if world.has_locked(&line) {
                            return Outcome::Failed;
                        }
                        world.set_rank(&mut line, HEAD_RANK / 2);
                        shove.push(world, line)
                    });
                    if !done {
                        return Some(id);
                    }
                }
                Newcomer::Line(line) => {
                    if !world.is_blocked(self.current, line) {
                        return None;
                    }
                    self.attempt(world, settings, |shove, world| {
                        match shove.push_all_from(world, line, settings) {
                            // It must not have been pushed itself.
                            Outcome::Done if !line.is_on(world, shove.current) => Outcome::Failed,
                            outcome => outcome,
                        }
                    });
                    return self.in_way_of_line(world, line, may_stay);
                }
            }
        }
        None
    }

    /// Puts a line on the board and lets all others make way for it. False if they can't, and then
    /// it is not there. It may have been bent a little around what can't move.
    pub fn lay(&mut self, world: &mut World, line: &Line, settings: &Settings) -> bool {
        self.makes_room = true;
        self.attempt(world, settings, |shove, world| {
            let mut line = line.clone();
            world.add_line(shove.current, &mut line, false);
            shove.push_all_from(world, &line, settings)
        })
    }

    fn push_all_from(&mut self, world: &mut World, line: &Line, settings: &Settings) -> Outcome {
        let node = self.current;
        if let [first, .., last] = *line.chain.points() {
            for p in [first, last] {
                world.lock_joint(node, p, line.layers, line.net, true);
            }
        }
        let history = self.touch_history(world, line);
        self.histories[history].policy.keep_shape = true;
        let mut line = line.clone();
        world.set_rank(&mut line, HEAD_RANK);
        match self.push(world, line) {
            Outcome::Done => self.settle(world, settings),
            outcome => outcome,
        }
    }

    /// The first track or via that is too close to something new and can be moved.
    pub fn in_way(&self, world: &World, new: &Newcomer, may_stay: &Allowed) -> Option<ItemId> {
        match new {
            Newcomer::Solid(id) => self.in_way_of(world, *id, may_stay),
            Newcomer::Line(line) => self.in_way_of_line(world, line, may_stay),
        }
    }

    fn in_way_of(
        &self,
        world: &World,
        solid: ItemId,
        may_stay: &Allowed,
    ) -> Option<ItemId> {
        let filter = |id: ItemId, _: &Thing| {
            let item = world.item(id);
            (may_stay.asks_locked || !item.is_locked())
                && !item.traits.is_virtual
                && !may_stay.stuck.contains(&item.uid)
        };
        let gap = may_stay.gap(world);
        let search = Search { filter: Some(&filter), clearance: Some(&gap), ..Search::any(Kinds::ANY) };
        let kinds = [Kinds::VIA, Kinds::TRACK, Kinds::HOLE];
        let own = [Some(world.thing(solid)), Thing::hole_of(world.item(solid))];
        own.iter().flatten().find_map(|thing| {
            kinds.into_iter().find_map(|kinds| {
                let hits = world.hits(self.current, thing, &Search { kinds, ..search });
                let whole = hits.into_iter().map(|h| h.item.whole());
                whole.into_iter().find(|&id| world.kind(id) != Kinds::SOLID)
            })
        })
    }

    /// The same for a line, or for a via.
    fn in_way_of_line(
        &self,
        world: &World,
        line: &Line,
        may_stay: &Allowed,
    ) -> Option<ItemId> {
        let filter = |id: ItemId, _: &Thing| {
            let item = world.item(id);
            (may_stay.asks_locked || !item.is_locked())
                && !item.traits.is_virtual
                && item.kind != Kinds::SOLID
                && !may_stay.stuck.contains(&item.uid)
        };
        let gap = may_stay.gap(world);
        let search = Search { filter: Some(&filter), clearance: Some(&gap), ..Search::any(Kinds::ANY) };
        world.line_hit(self.current, line, &search).map(|h| h.item.whole())
    }

    /// Does something on a new branch, and takes it back if that gives false.
    pub fn try_out(
        &mut self,
        world: &mut World,
        what: impl FnOnce(&mut Shove, &mut World) -> bool,
    ) -> bool {
        let (parent, queue) = (self.current, self.queue.clone());
        self.current = world.branch(parent);
        let own = self.current;
        if what(self, world) {
            return true;
        }
        self.queue = queue;
        world.kill(own);
        self.current = parent;
        false
    }

    /// Does something on a new branch, and takes it back if it does not work out.
    fn attempt(
        &mut self,
        world: &mut World,
        settings: &Settings,
        start: impl FnOnce(&mut Shove, &mut World) -> Outcome,
    ) -> bool {
        let (parent, queue) = (self.current, self.queue.clone());
        self.stack.clear();
        self.current = world.branch(parent);
        world.clear_ranks(self.current);
        self.until = Some(Instant::now() + settings.shove_time);
        let mut outcome = start(self, world);
        if outcome == Outcome::Done {
            outcome = self.settle(world, settings);
        }
        if outcome == Outcome::Done {
            let area = self.area;
            join(&mut self.room_area, area);
            return true;
        }
        self.stack.clear();
        self.queue = queue;
        self.forget_histories(world, self.current);
        world.kill(self.current);
        self.current = parent;
        false
    }

    /// Straightens what was pushed since the start.
    pub fn tidy(&mut self, world: &mut World, settings: &Settings) {
        // Others may have been joined to them since, or have taken some of them away.
        let mut lines: Vec<Line> = Vec::new();
        for id in self.queue.iter().flat_map(|l| &l.links) {
            let is_there = world.is_on(self.current, *id) && world.item(*id).is_track();
            if !is_there || lines.iter().any(|l| l.links.contains(id)) {
                continue;
            }
            let line = world.line(self.current, *id);
            // What is joined to its middle has to stay so.
            let is_other = |id: ItemId| !line.links.contains(&id);
            let ends = [line.chain.first(), line.chain.last()];
            let taps = taps(world, self.current, &line, &is_other);
            if !world.has_locked(&line) && taps.iter().all(|p| ends.contains(p)) {
                lines.push(line);
            }
        }
        self.queue = lines;
        self.area = self.room_area;
        self.tidy_up(world, settings);
    }

    /// Makes room for the heads on a new branch, which becomes the current one. If that fails,
    /// the current branch is the last one that worked.
    pub fn run(&mut self, world: &mut World, settings: &Settings) -> Outcome {
        self.are_heads_changed = false;
        self.steps = 0;
        self.stack.clear();
        self.queue.clear();
        if self.stages.is_empty() && !settings.like_kicad {
            // Where all goes back to. In KiCad what the first step has pushed stays there.
            let vias = self.heads.iter().map(|h| h.via).collect();
            self.stages.push(Stage { node: self.root, vias, area: None, is_locked: false });
        }
        let shape = |head: &Head| match (&head.via, &head.line) {
            (Some(via), _) => {
                let id = via.find(world, self.current)?;
                Some(HeadShape::Via(Box::new(world.item(id).clone())))
            }
            (None, line) => line.clone().map(|l| HeadShape::Line(Box::new(l))),
        };
        let shapes: Vec<HeadShape> = self.heads.iter().filter_map(shape).collect();
        let parent = self.spring_back(world, &shapes);
        self.current = world.branch(parent);
        let mut outcome = Outcome::Done;
        for i in 0..self.heads.len() {
            world.clear_ranks(self.current);
            outcome = if self.heads[i].via.is_some() {
                self.put_via_head(world, i, settings)
            } else {
                self.put_head(world, i)
            };
            if outcome == Outcome::Done {
                outcome = self.settle(world, settings);
            }
            if outcome != Outcome::Done {
                break;
            }
        }
        if outcome == Outcome::Done {
            self.tidy_up(world, settings);
            self.read_heads(world);
            self.remove_heads(world);
            self.keep_stage();
            return outcome;
        }
        for head in self.heads.iter_mut().filter(|h| h.last_via.is_some()) {
            head.via = head.last_via;
            head.is_changed = true;
            self.are_heads_changed = true;
        }
        self.stack.clear();
        self.queue.clear();
        self.forget_histories(world, self.current);
        world.kill(self.current);
        self.current = parent;
        outcome
    }
}

fn own_hole<'a>(thing: &Thing<'a>) -> Option<Thing<'a>> {
    if thing.is_hole() { None } else { Thing::hole_of(thing.item) }
}

enum HeadShape {
    Line(Box<Line>),
    Via(Box<Item>),
}

/// What something new need not be kept away from.
#[derive(Default)]
pub struct Allowed {
    /// Things that can't make way.
    pub stuck: HashSet<u64>,
    /// Things that were too close to it right from the start. They only must not come closer.
    pub close: HashSet<u64>,
    /// Locked things count too, though they never make way.
    pub asks_locked: bool,
}

impl Allowed {
    fn gap<'a>(&'a self, world: &'a World) -> impl Fn(&Thing, &Thing) -> Option<Nm> + 'a {
        |a, b| world.old_gap(a, b, |uid| self.close.contains(&uid))
    }
}

/// How far straight pieces may be off the arc they stand for.
const ARC_ERROR: Nm = 5000;

fn size(p: Pt) -> i64 {
    crate::seg::distance_sq(p, Pt::default())
}

fn overlap(a: &Rect, b: &Rect) -> Rect {
    let min = Pt { x: a.min.x.max(b.min.x), y: a.min.y.max(b.min.y) };
    let max = Pt { x: a.max.x.min(b.max.x), y: a.max.y.min(b.max.y) };
    if min.x < max.x && min.y < max.y {
        Rect { min, max }
    } else {
        Rect { min: Pt::default(), max: Pt::default() }
    }
}

/// The nearest point on one of the outlines, if the point is in one of them or almost.
fn nearest_exit<'a>(hulls: impl Iterator<Item = &'a Chain>, from: Pt) -> Option<Pt> {
    const NEAR: Nm = 1000;
    let mut best = (NEAR, None);
    for hull in hulls {
        let p = hull.nearest(from, true);
        let distance = if hull.contains(from) { 0 } else { length(p - from) };
        if distance < best.0 {
            best = (distance, Some(p));
        }
    }
    best.1
}
