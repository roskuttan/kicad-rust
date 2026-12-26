//! Drags several tracks and vias at once: both lines of a differential pair, or whatever is
//! selected. All of them move by the same distance and keep theirs from each other.

use crate::bent::Bent;
use crate::dir::{CornerMode, Dir};
use crate::drag::{Drag, Moved, hold_point};
use crate::item::{Item, Kinds, LOCKED, Net, Thing};
use crate::line::{Line, LineVia};
use crate::optimize::{Effort, Optimizer};
use crate::pair::{PARALLEL, facing};
use crate::ribbon::{Ribbon, Strand};
use crate::seg::{Line as _, between, distance, seg};
use crate::settings::{Mode, Settings};
use crate::shove::{Outcome, Policy, Shove};
use crate::slide::{Guide, Part, Style, ways};
use crate::walk::{SHORTEST, Status, Walk};
use crate::world::{Along, ItemId, NodeId, ROOT, Search, World};
use ecad_geom::{Nm, Pt, Rect, pt, round};
use ecad_poly::Segment;
use ecad_shape::Shape;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A line that is dragged, or that hangs on something that is.
#[derive(Clone, Debug)]
struct Held {
    /// As it is on the board.
    old: Line,
    bent: Bent,
    part: Part,
    style: Style,
    /// Where the line has to stay from here to its end, on both sides of what moves.
    pins: [Option<Pt>; 2],
    /// The number of the via that is at one of its ends and moves along.
    via: Option<usize>,
    /// Things that were too close to it right from the start.
    too_close: Vec<u64>,
    /// The line before this one that it runs beside, and how far away that is.
    beside: Option<(usize, Nm)>,
}

#[derive(Clone, Debug)]
pub struct Bundle {
    settings: Settings,
    /// The one that was grabbed comes first.
    lines: Vec<Held>,
    vias: Vec<Item>,
    /// Vias that no line has at its end, and what was too close to them from the start.
    single_vias: Vec<(usize, Vec<u64>)>,
    /// Lines that were too close to each other right from the start.
    were_close: Vec<(usize, usize)>,
    /// What the pointer has hold of.
    grab: Pt,
    /// The direction of everything that is held, if that is one. It only moves across that.
    across: Option<Pt>,
    /// All lines as one, if they run side by side.
    ribbon: Option<Ribbon>,
    is_track: bool,
    base: NodeId,
    last: Option<NodeId>,
    shove: Shove,
    /// How far it went the last time that there was a way.
    good: Pt,
    /// There was no way so far, seen from there.
    wall: Option<Pt>,
    /// There was no way right from the start, so just show what is in the way.
    marks_obstacles: bool,
    moved: Vec<Moved>,
    is_ok: bool,
    /// When to stop looking for a way.
    until: Option<Instant>,
}

const FORBIDDEN: f64 = 1e12;
/// A dragged thing that can't follow the pointer gets this many tries to get closer.
const TRIES: usize = 5;
/// A move of the pointer takes no longer than about this, whatever is in the way.
const PATIENCE: Duration = Duration::from_millis(80);

/// How far apart the middles of the lines of a pair can be to be dragged as one.
fn reach_of_pair(width: Nm) -> Nm {
    4 * width + 300_000
}

/// The part of a shift that is square to a direction.
fn square_to(by: Pt, dir: Pt) -> Pt {
    let v = dir.vec();
    let n = ecad_geom::Vec2::new(-v.y, v.x);
    let k = by.vec().dot(n) / n.dot(n);
    // Whole steps, so that a diagonal stays one.
    if dir.x.abs() <= 1 && dir.y.abs() <= 1 {
        let k = round(k);
        return pt(-dir.y * k, dir.x * k);
    }
    n.scaled(k).round()
}

fn heading(bent: &Bent, side: usize) -> Pt {
    let s = bent.side(side);
    let dir = Dir::along(&s);
    if crate::dir::is_on_grid(&s) { dir.vector() } else { s.b - s.a }
}

fn is_parallel(a: Pt, b: Pt) -> bool {
    let (a, b) = (a.vec(), b.vec());
    a.cross(b).abs() <= 1e-4 * a.length() * b.length()
}

/// How much of two lines runs side by side at a certain distance.
fn coupled(a: &[Pt], b: &[Pt], apart: Nm) -> f64 {
    const OFF: Nm = 1000;
    let mut sum = 0.0;
    for x in a.windows(2) {
        for y in b.windows(2) {
            if !is_parallel(x[1] - x[0], y[1] - y[0]) {
                continue;
            }
            let (x, y) = (seg(x[0], x[1]), seg(y[0], y[1]));
            if (x.line_distance(y.a) - apart).abs() <= OFF
                && let Some([part, _]) = facing(&x, &y)
            {
                sum += (part.b - part.a).vec().length();
            }
        }
    }
    sum
}

/// How far a point is from the edge of a box, in a direction.
pub fn way_out(bounds: &Rect, p: Pt, dir: Pt) -> Nm {
    let v = dir.vec().scaled(1.0 / dir.vec().length());
    let to = |low: Nm, high: Nm, at: Nm, v: f64| match v {
        v if v > 1e-6 => (high - at) as f64 / v,
        v if v < -1e-6 => (low - at) as f64 / v,
        _ => f64::INFINITY,
    };
    let x = to(bounds.min.x, bounds.max.x, p.x, v.x);
    round(x.min(to(bounds.min.y, bounds.max.y, p.y, v.y)).max(0.0))
}

impl Held {
    fn new(world: &World, track: ItemId) -> Held {
        let (old, _) = world.line_with(ROOT, track, &Along::default());
        let bent = Bent::of(&old.chain);
        Held {
            style: Style {
                width: old.width,
                is_square: false,
                stubs: [[0; 4]; 2],
                free: (0, bent.sides()),
                depth: 2,
            },
            old,
            bent,
            part: Part { sides: None, ends: [false; 2] },
            pins: [None; 2],
            via: None,
            too_close: Vec::new(),
            beside: None,
        }
    }

    /// The sides that a track is, or the two beside it if it is the arc of a corner.
    fn sides_of(&self, track: &Item) -> Option<(usize, usize)> {
        if let Shape::Arc(arc) = &track.shape
            && let Some(corner) = self.bent.corner_with(&arc.arc)
        {
            return Some((corner - 1, corner));
        }
        self.bent.side_with(&track.ends()).map(|s| (s, s))
    }

    fn hold(&mut self, (first, last): (usize, usize)) {
        let (a, b) = self.part.sides.unwrap_or((first, last));
        self.part.sides = Some((a.min(first), b.max(last)));
    }

    fn end(&self, i: usize) -> Pt {
        if i == 0 { self.old.chain.first() } else { self.old.chain.last() }
    }

    /// The direction in which the line leaves an end.
    fn way_from(&self, end: usize) -> Pt {
        match end {
            0 => heading(&self.bent, 0),
            _ => Pt::default() - heading(&self.bent, self.bent.sides() - 1),
        }
    }

    /// Whether the side at an end is held.
    fn holds_end(&self, i: usize) -> bool {
        self.part
            .sides
            .is_some_and(|(a, b)| if i == 0 { a == 0 } else { b + 1 == self.bent.sides() })
    }

    /// Fixes the line where it touches other things, so that it stays connected to them. Of what
    /// is held only the part next to the pointer moves then.
    fn pin(&mut self, taps: &[(usize, Pt)], grab: Pt) {
        let place = |side: usize, p: Pt| (side, distance(self.bent.points()[side], p));
        let taps = taps.iter().map(|&(side, p)| (place(side, p), p));
        let (sides, ends) = (self.part.sides, self.part.ends);
        let (lower, upper) = match (sides, ends) {
            (Some((first, last)), _) => {
                let near = (first..=last).map(|i| (i, self.bent.side(i).nearest(grab)));
                let Some((side, p)) = near.min_by_key(|n| distance(n.1, grab)) else { return };
                let at = place(side, p);
                let ends = [(first, 0), place(last, self.bent.points()[last + 1])];
                let is_before =
                    |t: &((usize, Nm), Pt)| t.0 <= ends[0] || t.0 <= at && t.0 < ends[1];
                let (before, after): (Vec<_>, Vec<_>) = taps.partition(is_before);
                (before.into_iter().max(), after.into_iter().min())
            }
            (None, [true, false]) => (None, taps.min()),
            (None, [false, true]) => (taps.max(), None),
            _ => return,
        };
        self.pins = [lower, upper].map(|pin| pin.map(|(_, p)| p));
        let points = |i: usize| self.bent.points()[i];
        // Those further on first, so that the numbers of the others stay the same.
        if let Some(((side, _), p)) = upper {
            let is_corner = p == points(side);
            let end = if is_corner { side } else { side + 1 };
            if !is_corner && p != points(side + 1) {
                self.bent.split(side, p);
            }
            self.style.free.1 = end;
            self.part.sides = self.part.sides.map(|(a, b)| (a, b.min(end - 1)));
            self.style.free.0 = self.style.free.0.min(end);
        } else {
            self.style.free.1 = self.bent.sides();
        }
        if let Some(((side, _), p)) = lower {
            let points = |i: usize| self.bent.points()[i];
            let (start, is_new) = match p {
                p if p == points(side) => (side, false),
                p if p == points(side + 1) => (side + 1, false),
                _ => (side + 1, true),
            };
            if is_new {
                self.bent.split(side, p);
                self.style.free.1 += 1;
            }
            let shift = |i: usize| if is_new && i > side { i + 1 } else { i };
            // The last one is split too if it is the same.
            let last = |i: usize| if is_new && i >= side { i + 1 } else { i };
            self.part.sides = self.part.sides.map(|(a, b)| (shift(a).max(start), last(b)));
            self.style.free.0 = start;
        }
    }

    /// The sides that run along held sides of another line.
    fn sides_along(&self, other: &Held, reach: Nm) -> Vec<(usize, f64)> {
        let Some((first, last)) = other.part.sides else { return Vec::new() };
        let along = |i: usize| {
            let side = self.bent.side(i);
            let shared = (first..=last).filter_map(|j| {
                let other = other.bent.side(j);
                if !is_parallel(side.b - side.a, other.b - other.a)
                    || side.distance_between(&other) > reach
                {
                    return None;
                }
                let [part, _] = facing(&side, &other)?;
                Some((part.b - part.a).vec().length())
            });
            shared.sum::<f64>()
        };
        (0..self.bent.sides()).map(|i| (i, along(i))).filter(|s| s.1 > 0.0).collect()
    }

    fn hold_along(&mut self, other: &Held, reach: Nm) -> bool {
        let before = self.part.sides;
        for (side, _) in self.sides_along(other, reach) {
            self.hold((side, side));
        }
        before != self.part.sides
    }

    /// How far away another line runs beside what is held of this one.
    fn apart(&self, other: &Held) -> Option<Nm> {
        let own = self.part.sides.unwrap_or((0, self.bent.sides().saturating_sub(1)));
        let sides = (own.0..=own.1).map(|i| self.bent.side(i));
        let near = sides.flat_map(|a| {
            let others = (0..other.bent.sides()).map(|j| other.bent.side(j));
            others.filter_map(move |b| {
                let is_beside = is_parallel(a.b - a.a, b.b - b.a) && facing(&a, &b).is_some();
                is_beside.then(|| a.line_distance(b.a))
            })
        });
        near.filter(|&d| d > PARALLEL).min()
    }

    fn line(&self, way: &[Pt]) -> Line {
        let chain = self.bent.along(way).chain(self.old.width);
        Line { chain, links: Vec::new(), via: None, ..self.old.clone() }
    }
}

impl Bundle {
    /// Takes hold of a track or a via, and of others. With `pairs` the other line of a
    /// differential pair comes along. None if there is nothing that this can drag, or only what
    /// can be dragged by itself.
    pub fn new(
        world: &mut World,
        settings: Settings,
        at: Pt,
        item: ItemId,
        others: &[ItemId],
        pairs: bool,
    ) -> Option<Bundle> {
        world.square_hulls = !settings.turns_by_45();
        world.kill_children(ROOT);
        let mut held: Vec<ItemId> = vec![item];
        for &id in others {
            if !held.contains(&id) {
                held.push(id);
            }
        }
        for &id in &held {
            world.item_mut(id).marker &= !LOCKED;
        }
        let is_track = world.item(item).is_track();
        let mut lines: Vec<Held> = Vec::new();
        let mut vias: Vec<ItemId> = Vec::new();
        for &id in &held {
            let found = world.item(id);
            if found.is_via() {
                if !vias.contains(&id) {
                    vias.push(id);
                }
            } else if found.is_track() {
                let line = line_of(world, &mut lines, id);
                let sides = lines[line].sides_of(found)?;
                lines[line].hold(sides);
            }
        }
        // A corner moves with both of its sides.
        let mut grab = world.item(item).pos;
        if is_track {
            let line = &mut lines[0];
            let (first, last) = line.part.sides?;
            let reach = line.old.width / 2;
            let corners = 1..line.bent.sides();
            let corner = corners.min_by_key(|&i| distance(line.bent.points()[i], at));
            let corner = corner.filter(|&i| i == first || i == last + 1);
            let is_near = |&i: &usize| last > first || distance(line.bent.points()[i], at) < reach;
            if held.len() == 1
                && let Some(corner) = corner.filter(is_near)
                && !line.bent.is_stiff(corner - 1)
                && !line.bent.is_stiff(corner)
            {
                line.hold((corner - 1, corner));
                grab = line.bent.points()[corner];
            } else {
                let sides = (first..=last).map(|i| line.bent.side(i).nearest(at));
                grab = sides.min_by_key(|&p| distance(p, at))?;
            }
        }
        let nets = [Some(world.item(item).net)];
        let is_one_net = held.iter().all(|&id| Some(world.item(id).net) == nets[0]);
        if pairs && is_one_net {
            add_partner(world, &mut lines, &mut vias);
        }
        if held.len() == 1 && lines.len() + vias.len() < 2 {
            return None;
        }

        let mut bundle = Bundle {
            across: None,
            ribbon: None,
            grab,
            is_track,
            lines,
            vias: Vec::new(),
            single_vias: Vec::new(),
            were_close: Vec::new(),
            base: ROOT,
            last: None,
            shove: Shove::new(ROOT),
            good: Pt::default(),
            wall: None,
            marks_obstacles: false,
            moved: Vec::new(),
            is_ok: false,
            until: None,
            settings,
        };
        bundle.find_ends(world, &mut vias);
        bundle.find_direction(vias.is_empty());
        bundle.take_off(world, &vias);
        Some(bundle)
    }

    /// Finds out which ends of lines move along, and adds the lines at vias that do.
    fn find_ends(&mut self, world: &World, vias: &mut Vec<ItemId>) {
        for &via in vias.iter() {
            let item = world.item(via);
            let Some(joint) = world.joint_of(ROOT, item.pos, item) else { continue };
            for &link in joint.links.iter().filter(|&&l| world.item(l).is_track()) {
                let line = line_of(world, &mut self.lines, link);
                let line = &mut self.lines[line];
                for i in 0..2 {
                    line.part.ends[i] |= line.end(i) == item.pos;
                }
            }
        }
        for line in &mut self.lines {
            let taps = taps(world, line, vias);
            line.pin(&taps, self.grab);
        }
        // An end that hangs on nothing else, or only on what moves, moves too.
        for i in 0..self.lines.len() {
            for end in 0..2 {
                let line = &self.lines[i];
                if line.part.ends[end] || !line.holds_end(end) {
                    continue;
                }
                let p = line.end(end);
                let moves = |&id: &ItemId| {
                    let item = world.item(id);
                    let is_mark = item.is_via() && item.traits.is_virtual;
                    let mut lines = self.lines.iter().filter(|l| l.old.links.contains(&id));
                    is_mark
                        || vias.contains(&id)
                        || lines.any(|l| (0..2).any(|e| l.end(e) == p && l.holds_end(e)))
                };
                let here = world.at_point(ROOT, p).into_iter().filter(|id| !id.is_hole());
                let here = here.filter(|&id| world.item(id).net == line.old.net);
                let here: Vec<ItemId> =
                    here.filter(|&id| world.item(id).layers.touch(line.old.layers)).collect();
                if !here.iter().all(moves) {
                    continue;
                }
                let marks = here.into_iter().filter(|&id| world.item(id).is_via());
                for mark in marks {
                    if !vias.contains(&mark) {
                        vias.push(mark);
                    }
                }
                self.lines[i].part.ends[end] = true;
            }
        }
        let is_square =
            matches!(self.settings.corners, CornerMode::Mitered90 | CornerMode::Rounded90);
        for line in &mut self.lines {
            let sides = line.bent.sides();
            let part = line.part.sides.unwrap_or(match line.part.ends {
                [true, false] => (0, 0),
                _ => (sides.saturating_sub(1), sides.saturating_sub(1)),
            });
            let stiff = |i: &usize| line.bent.is_stiff(*i);
            let before = (0..part.0).rfind(stiff).map_or(0, |i| i + 1);
            let after = (part.1 + 1..sides).find(stiff).unwrap_or(sides);
            let free = line.style.free;
            line.style.free = (before.max(free.0), after.min(free.1));
            line.style.is_square = is_square;
            for end in 0..2 {
                let [out, far] = stubs(world, line, end);
                line.style.stubs[end] = [out, far, 0, 0];
            }
        }
    }

    fn find_direction(&mut self, has_no_vias: bool) {
        let dirs = self.lines.iter().map(|l| match l.part.sides {
            Some((a, b)) if a == b => Some(heading(&l.bent, a)),
            _ => None,
        });
        // The other lines may have more than one side that moves, as with a bulge.
        let first = dirs.clone().next().flatten();
        let is_one = |d: Option<Pt>| d.zip(first).is_none_or(|(a, b)| is_parallel(a, b));
        let all_held = self.lines.iter().all(|l| l.part.sides.is_some());
        self.across = first.filter(|_| has_no_vias && all_held && dirs.into_iter().all(is_one));
    }

    /// Makes the branch without the things that are held, and finds out how they lie.
    fn take_off(&mut self, world: &mut World, vias: &[ItemId]) {
        self.base = world.branch(ROOT);
        self.shove = Shove::new(self.base);
        self.vias = vias.iter().map(|&v| world.item(v).clone()).collect();
        for line in &self.lines {
            world.remove_line(self.base, &mut line.old.clone());
        }
        for &via in vias {
            world.remove(self.base, via);
        }
        for (i, via) in self.vias.iter().enumerate().filter(|(_, v)| !v.traits.is_virtual) {
            let is_at = |l: &&mut Held| {
                l.via.is_none()
                    && l.old.net == via.net
                    && (0..2).any(|e| l.part.ends[e] && l.end(e) == via.pos)
            };
            match self.lines.iter_mut().find(is_at) {
                Some(line) => line.via = Some(i),
                None => {
                    let line = self.single_via(i, Pt::default());
                    self.single_vias.push((i, too_close_to(world, self.base, &line)));
                }
            }
        }
        // From the grabbed line outwards, so that each can keep to one that is there already.
        let far = |l: &Held| match l.part.sides {
            Some((a, b)) => (a..=b).map(|i| l.bent.side(i).distance_sq_to(self.grab)).min(),
            None => l.bent.points().iter().map(|&p| crate::seg::distance_sq(p, self.grab)).min(),
        };
        if self.lines.len() > 2 {
            self.lines[1..].sort_by_key(far);
        }
        for i in 0..self.lines.len() {
            let line = self.placed(i, self.lines[i].bent.points(), Pt::default());
            self.lines[i].too_close = too_close_to(world, self.base, &line);
            let near = (0..i).filter_map(|j| Some((self.lines[i].apart(&self.lines[j])?, j)));
            self.lines[i].beside = near.min().map(|(apart, j)| (j, apart));
            for j in 0..i {
                let other = self.placed(j, self.lines[j].bent.points(), Pt::default());
                if world.lines_clash(&line, &other) {
                    self.were_close.push((j, i));
                }
            }
        }
        self.leave_room();
        self.ribbon = self.as_ribbon();
    }

    fn as_ribbon(&self) -> Option<Ribbon> {
        let strands = self.lines.iter().map(|held| {
            let is_fixed = held.part.ends == [false; 2] && held.via.is_none();
            let sides = held.part.sides.filter(|_| is_fixed)?;
            let (points, free) = (held.bent.points(), held.style.free);
            Some(Strand { points, sides, free, line: &held.old })
        });
        Ribbon::of(&strands.collect::<Option<Vec<_>>>()?)
    }

    /// Lines that leave a row of pads side by side have to turn one after another, so that they
    /// keep their distance. So the first one goes on until the others have room to turn.
    fn leave_room(&mut self) {
        let Some((first, own)) = self.lines.split_first_mut().map(|(a, b)| (a, &*b)) else {
            return;
        };
        for end in 0..2 {
            if first.part.ends[end] || !first.holds_end(end) {
                continue;
            }
            let p = first.end(end);
            let dir = first.way_from(end).vec();
            let dir = dir.scaled(1.0 / dir.length());
            for (i, side) in [-1.0, 1.0].into_iter().enumerate() {
                let needs = own.iter().flat_map(|line| {
                    let ends =
                        [0, 1].into_iter().filter(|&e| line.holds_end(e) && !line.part.ends[e]);
                    ends.filter_map(move |e| {
                        let v = line.way_from(e).vec();
                        let is_along = v.dot(dir) > 0.999 * v.length();
                        let from = line.end(e).vec() - p.vec();
                        let across = side * dir.cross(from) * std::f64::consts::FRAC_PI_8.tan();
                        is_along.then(|| from.dot(dir) + line.style.stubs[e][0] as f64 + across)
                    })
                });
                first.style.stubs[end][2 + i] = round(needs.fold(0.0, f64::max));
            }
        }
    }

    fn moved_via(&self, i: usize, by: Pt) -> Item {
        let mut via = self.vias[i].clone();
        via.move_to(via.pos + by);
        via.drill_through();
        via
    }

    /// A line on its new way, with its via.
    fn placed(&self, i: usize, way: &[Pt], by: Pt) -> Line {
        let mut line = match by == Pt::default() {
            true => Line { links: Vec::new(), ..self.lines[i].old.clone() },
            false => self.lines[i].line(way),
        };
        if let Some(via) = self.lines[i].via {
            line.append_via(&self.moved_via(via, by));
        }
        line
    }

    fn single_via(&self, i: usize, by: Pt) -> Line {
        let via = self.moved_via(i, by);
        let (width, net, layers) = (1, via.net, via.layers);
        Line { width, net, layers, via: Some(LineVia::New(Box::new(via))), ..Line::default() }
    }

    fn new_branch(&mut self, world: &mut World, from: NodeId) -> NodeId {
        if let Some(last) = self.last.take() {
            world.kill(last);
        }
        let node = world.branch(from);
        self.last = Some(node);
        node
    }

    fn had_faults(&self) -> bool {
        let at_vias = self.single_vias.iter().map(|v| &v.1);
        let mut all = self.lines.iter().map(|l| &l.too_close).chain(at_vias);
        !self.were_close.is_empty() || all.any(|t| !t.is_empty())
    }

    /// Whether something of these kinds is in the way of a line. What was too close to it from
    /// the start may stay so, but must not touch it.
    fn is_held_up(&self, world: &World, node: NodeId, i: usize, line: &Line, kinds: Kinds) -> bool {
        // The vias come after the lines.
        let via = || self.single_vias.get(i - self.lines.len()).map(|v| &v.1);
        let known = self.lines.get(i).map(|l| &l.too_close).or_else(via);
        let known = known.map_or(&[][..], |k| k);
        if known.is_empty() {
            return world.line_hit(node, line, &Search::any(kinds)).is_some();
        }
        let is_known = |id: ItemId| known.contains(&world.item(id).uid);
        let (others, those) =
            (|id: ItemId, _: &Thing| !is_known(id), |id: ItemId, _: &Thing| is_known(id));
        let none = |_: &Thing, _: &Thing| Some(1);
        let search = Search { filter: Some(&others), ..Search::any(kinds) };
        let touching = Search { filter: Some(&those), clearance: Some(&none), ..search };
        [search, touching].iter().any(|s| world.line_hit(node, line, s).is_some())
    }

    /// The same for two of the lines, the one with the lower number first.
    fn do_clash(&self, world: &World, (j, a): (usize, &Line), (i, b): (usize, &Line)) -> bool {
        if !self.were_close.contains(&(j, i)) {
            return world.lines_clash(a, b);
        }
        a.layers.touch(b.layers) && a.chain.is_near(&b.chain, (a.width + b.width) / 2)
    }

    /// How far everything has to move for the pointer.
    fn shift(&self, to: Pt) -> Pt {
        let by = to - self.grab;
        let Some(dir) = self.across else { return by };
        let by = square_to(by, dir);
        let Held { bent, part, .. } = &self.lines[0];
        let (Some((side, _)), true) = (part.sides, self.settings.smooth_dragged) else { return by };
        // Onto the line of a parallel neighbour, if that is near.
        let at = bent.points()[side];
        let near = [side.checked_sub(2), Some(side + 2).filter(|&s| s < bent.sides())];
        let near = near.into_iter().flatten().filter(|&s| is_parallel(heading(bent, s), dir));
        let near = near.map(|s| square_to(bent.points()[s] - at, dir));
        let near = near.map(|onto| (distance(onto, by), onto)).min_by_key(|n| n.0);
        near.filter(|n| n.0 <= self.lines[0].old.width / 2).map_or(by, |n| n.1)
    }

    /// The best ways for all lines together. The second part tells whether none of them is in the
    /// way of another, or too close to something that can't give way.
    fn lines_at(&self, world: &World, by: Pt) -> (Vec<Line>, bool) {
        if by == Pt::default() {
            let all = (0..self.lines.len()).map(|i| self.placed(i, &[], by)).collect();
            return (all, true);
        }
        let mut best = self.lines_with(world, by, 2);
        if best.2 >= FORBIDDEN {
            let more = self.lines_with(world, by, 8);
            if more.2 < best.2 {
                best = more;
            }
        }
        (best.0, best.1)
    }

    fn lines_with(&self, world: &World, by: Pt, depth: usize) -> (Vec<Line>, bool, f64) {
        /// Few of the ways of the first line are worth a look, as the first ones are the best.
        const FIRST: usize = 16;
        let vias: Vec<Line> = self.single_vias.iter().map(|v| self.single_via(v.0, by)).collect();
        let mut finder = Finder { bundle: self, world, by, depth, vias: &vias, known: Vec::new() };
        finder.known.resize_with(self.lines.len(), Default::default);
        // Without any lines there is still one way for the vias.
        let mut best: (Vec<Rc<Laid>>, f64) = (Vec::new(), f64::INFINITY);
        if self.lines.is_empty() {
            best.1 = 0.0;
        }
        for start in finder.ways_of(0, &[]).into_iter().take(FIRST) {
            if start.1 >= best.1 {
                break;
            }
            let Some((laid, cost)) = finder.lay(0, vec![start], &[]) else { continue };
            let (mut picked, mut total) = (vec![laid], cost);
            for i in 1..self.lines.len() {
                let ways = finder.ways_of(i, &picked);
                let Some((laid, cost)) = finder.lay(i, ways, &picked) else {
                    total = f64::INFINITY;
                    break;
                };
                picked.push(laid);
                total += cost;
                if total >= best.1 {
                    break;
                }
            }
            if total < best.1 {
                best = (picked, total);
            }
        }
        let is_free = best.1 < FORBIDDEN;
        let mut lines: Vec<Line> = best.0.iter().map(|laid| laid.line.clone()).collect();
        lines.extend(vias);
        (lines, is_free, best.1)
    }

    /// Where the side before what is held of a line should be, and the one after it, to run beside
    /// those of the line that it keeps to.
    fn guides(&self, i: usize, by: Pt, picked: &[Rc<Laid>]) -> [Option<Guide>; 2] {
        let Some((other, _)) = self.lines[i].beside else { return [None; 2] };
        let (own, other, way) = (&self.lines[i], &self.lines[other], &picked[other].points);
        let (Some(a), Some(b)) = (own.part.sides, other.part.sides) else { return [None; 2] };
        let (a, b) = ([a.0, a.1], [b.0, b.1]);
        let is_same_way = {
            let [u, v] = [heading(&own.bent, a[0]), heading(&other.bent, b[0])];
            u.vec().dot(v.vec()) > 0.0
        };
        [0, 1].map(|end| {
            let side = own.bent.side(a[end]);
            let at_other = if is_same_way { end } else { 1 - end };
            let held = other.bent.side(b[at_other]);
            if !is_parallel(side.b - side.a, held.b - held.a) {
                return None;
            }
            let held = seg(held.a + by, held.b + by);
            let is_held = |j: &usize| {
                let (p, q) = (way[*j], way[j + 1]);
                is_parallel(q - p, held.b - held.a) && held.line_distance(p) <= 2
            };
            let mut sides = 0..way.len() - 1;
            let j = if at_other == 0 { sides.find(is_held) } else { sides.rfind(is_held) }?;
            let j = if at_other == 0 { j.checked_sub(1)? } else { j + 1 };
            let next = seg(*way.get(j)?, *way.get(j + 1)?);
            // To the same side of it as this line is of the held one.
            let off = crate::seg::cross(between(held.a, held.b), between(held.a, side.a + by));
            let apart = held.line_distance(side.a + by) as f64 * off.signum() as f64;
            let v = (next.b - next.a).vec();
            let across = ecad_geom::Vec2::new(-v.y, v.x).scaled(apart / v.length());
            let dir = if crate::dir::is_on_grid(&next) {
                Dir::along(&next).vector()
            } else {
                next.b - next.a
            };
            Some(((next.a.vec() + across).round(), dir))
        })
    }

    /// Whether two lines are the two of a differential pair.
    fn are_pair(&self, world: &World, i: usize, j: usize) -> bool {
        let (a, b) = (self.lines[i].old.net, self.lines[j].old.net);
        a != b && world.rules.pair(a).is_some_and(|p| p.contains(&b))
    }

    /// Puts the lines and vias on a new branch of the board.
    fn put(&mut self, world: &mut World, from: NodeId, lines: Vec<Line>, by: Pt) {
        let node = self.new_branch(world, from);
        self.moved.clear();
        for mut line in lines {
            line.via = None;
            line.links.clear();
            if line.chain.sides() > 0 {
                world.add_line(node, &mut line, false);
                self.moved.push(Moved::Line(line));
            }
        }
        for i in 0..self.vias.len() {
            let via = self.moved_via(i, by);
            if !via.traits.is_virtual {
                self.moved.push(Moved::Via(Box::new(via.clone())));
            }
            world.add(node, via);
        }
    }

    fn is_free(&self, world: &World, node: NodeId, lines: &[Line]) -> bool {
        lines.iter().enumerate().all(|(i, line)| !self.is_held_up(world, node, i, line, Kinds::ANY))
    }

    /// All lines on one way around things of these kinds, if they fit there.
    fn led_around(&self, world: &World, by: Pt, kinds: Kinds) -> Option<Vec<Line>> {
        let ribbon = self.ribbon.as_ref()?;
        let ways = ribbon.around(
            world,
            self.base,
            (self.grab + by, by),
            kinds,
            &self.settings,
            self.until,
        );
        let vias: Vec<Line> = self.single_vias.iter().map(|v| self.single_via(v.0, by)).collect();
        ways.into_iter().find_map(|ways| {
            let lines = ways.iter().enumerate().map(|(i, way)| self.lines[i].line(way));
            let lines: Vec<Line> = lines.chain(vias.iter().cloned()).collect();
            let is_good = |(i, line): (usize, &Line)| {
                line.chain.self_crossing().is_none()
                    && !self.is_held_up(world, self.base, i, line, kinds)
                    && !(0..i).any(|j| self.do_clash(world, (j, &lines[j]), (i, line)))
            };
            lines.iter().enumerate().all(is_good).then_some(lines)
        })
    }

    /// Each line on its own way around things of these kinds, and around those before it.
    fn led_singly(
        &self,
        world: &mut World,
        mut lines: Vec<Line>,
        by: Pt,
        kinds: Kinds,
    ) -> Option<Vec<Line>> {
        let node = world.branch(self.base);
        let mut is_there = true;
        for i in 0..lines.len() {
            let Some(mut placed) = self.led_alone(world, node, (&lines, i), by, kinds) else {
                is_there = false;
                break;
            };
            lines[i] = placed.clone();
            placed.via = None;
            placed.links.clear();
            if placed.chain.sides() > 0 {
                world.add_line(node, &mut placed, false);
            }
        }
        world.kill(node);
        is_there.then_some(lines)
    }

    fn led_alone(
        &self,
        world: &World,
        node: NodeId,
        (lines, i): (&[Line], usize),
        by: Pt,
        kinds: Kinds,
    ) -> Option<Line> {
        let line = &lines[i];
        // Those before it are what this branch has added.
        let is_new = |id: ItemId| world.owner(id) == Some(node);
        let counts = |id: ItemId, t: &Thing| t.kind().any_of(kinds) || is_new(id);
        let is_free = |line: &Line| {
            line.chain.self_crossing().is_none()
                && !self.is_held_up(world, self.base, i, line, kinds)
                && !(0..i).any(|j| self.do_clash(world, (j, &lines[j]), (i, line)))
        };
        if is_free(line) {
            return Some(line.clone());
        }
        // What is fixed beside it stays as it is.
        let mut whole = line.chain.clone();
        let pins = self.lines.get(i).map_or([None; 2], |held| held.pins);
        let [from, to] = pins.map(|pin| pin.and_then(|p| whole.split(p, false)));
        let (from, to) = (from.unwrap_or(0), to.unwrap_or(whole.len() - 1));
        let line = &line.along(whole.slice(from, to));
        let mut walk = Walk::new(world, node, self.settings.walk_steps, &[SHORTEST]);
        walk.filter = Some(&counts);
        walk.with_same_net = true;
        walk.largest_group = 200;
        walk.until = self.until;
        let bare = Line { via: None, ..line.clone() };
        let [_, _, way] = walk.route(&bare);
        if way.status != Status::Done {
            return None;
        }
        let mut way = way.line;
        let effort = Effort {
            merge: true,
            merge_in_line: true,
            corners: self.settings.corners,
            ..Effort::default()
        };
        let mut optimizer = Optimizer::new(world, node, effort);
        optimizer.filter = Some(&counts);
        // It stays as near as it got to where it should be.
        let hold = hold_point(&way.chain, line.chain.nearest(self.grab + by, true));
        way.chain.split(hold, false);
        optimizer.keep = Some(hold);
        optimizer.run(&mut way);
        let mut chain = whole.slice(0, from);
        chain.append(&way.chain);
        chain.append(&whole.tail(to));
        chain.simplify(0);
        way.chain = chain;
        way.via = lines[i].via.clone();
        is_free(&way).then_some(way)
    }

    /// Moves everything by a distance, if that is possible.
    fn attempt(&mut self, world: &mut World, by: Pt) -> bool {
        let (lines, is_free) = self.lines_at(world, by);
        if is_free && self.try_lines(world, lines.clone(), by) {
            return true;
        }
        if by == Pt::default() {
            return false;
        }
        let kinds: &[Kinds] = match self.settings.mode {
            Mode::Shove => &[Kinds::SOLID, Kinds::SOLID.or(Kinds::VIA)],
            _ => &[Kinds::ANY],
        };
        let mut is_there = kinds.iter().any(|&kinds| {
            if self.is_late() {
                return false;
            }
            let lines = self.led_around(world, by, kinds);
            lines.is_some_and(|lines| self.try_lines(world, lines, by))
        });
        let has_ribbon = self.ribbon.is_some();
        for &kinds in kinds.iter().filter(|_| !has_ribbon) {
            if !is_there
                && !self.is_late()
                && let Some(lines) = self.led_singly(world, lines.clone(), by, kinds)
            {
                is_there = self.try_lines(world, lines, by);
            }
        }
        is_there
    }

    /// Whether what the pointer holds has come nearer to it, and not gone back to where it was
    /// because that is shorter.
    fn follows(&self, lines: &[Line], by: Pt) -> bool {
        let Some(line) = lines.first().filter(|_| self.is_track) else { return true };
        let to = self.grab + by;
        let off = distance(line.chain.nearest(to, true), to);
        off <= line.width || off as f64 <= 0.7 * by.vec().length()
    }

    /// Puts lines on the board, if that is possible.
    fn try_lines(&mut self, world: &mut World, lines: Vec<Line>, by: Pt) -> bool {
        // Some lines can't even be drawn like this, and then there are none.
        if lines.len() < self.lines.len() || !self.follows(&lines, by) {
            return false;
        }
        let from = match self.settings.mode {
            Mode::Shove => {
                // It is a branch of what the shove may throw away.
                if let Some(last) = self.last.take() {
                    world.kill(last);
                }
                self.shove.clear_heads();
                let policy = Policy::default();
                for line in &lines {
                    self.shove.add_head(world, line, policy);
                }
                let left = self.until.map(|until| until.saturating_duration_since(Instant::now()));
                let time =
                    left.map_or(self.settings.shove_time, |t| t.min(self.settings.shove_time));
                let settings = Settings { shove_time: time, ..self.settings };
                if self.shove.run(world, &settings) != Outcome::Done
                    || (0..lines.len()).any(|i| self.shove.is_head_changed(i))
                {
                    return false;
                }
                self.shove.current()
            }
            _ => self.base,
        };
        if !self.is_free(world, from, &lines) {
            return false;
        }
        self.put(world, from, lines, by);
        self.good = by;
        true
    }

    fn is_late(&self) -> bool {
        self.until.is_some_and(|until| Instant::now() > until)
    }

    /// Back to where there was a way the last time.
    fn go_back(&mut self, world: &mut World) {
        if self.good != Pt::default() && self.attempt(world, self.good) {
            return;
        }
        if let Some(last) = self.last.take() {
            world.kill(last);
        }
        world.kill_children(self.base);
        let view = self.shove.view;
        self.shove = Shove::new(self.base);
        self.shove.view = view;
        self.good = Pt::default();
        let (lines, _) = self.lines_at(world, self.good);
        self.put(world, self.base, lines, self.good);
    }

    /// As far as possible on the way to where there is no room.
    fn approach(&mut self, world: &mut World, by: Pt) {
        let (mut near, mut far) = (self.good, by);
        // Not everything again for each move of the pointer behind a wall.
        if let Some(wall) = self.wall.take().filter(|_| self.across.is_some()) {
            let (to_wall, to_end) = ((wall - near).vec(), (by - near).vec());
            if to_wall.dot(to_end) > 0.0 && to_wall.length() < to_end.length() {
                far = wall;
            }
        }
        let mut is_there = false;
        let step = self.lines.first().map_or(10_000, |l| l.old.width / 10);
        for _ in 0..TRIES {
            let middle = near + crate::seg::halved(far - near);
            let middle = self.across.map_or(middle, |dir| square_to(middle, dir));
            if distance(middle, near) < step || self.is_late() {
                break;
            }
            is_there = self.attempt(world, middle);
            *(if is_there { &mut near } else { &mut far }) = middle;
        }
        if !self.is_late() {
            self.wall = Some(far);
        }
        self.until = None;
        if !is_there {
            self.go_back(world);
        }
    }

    fn mark(&mut self, world: &mut World, by: Pt) -> bool {
        let (lines, fits) = self.lines_at(world, by);
        if lines.len() < self.lines.len() {
            return false;
        }
        self.is_ok = self.settings.may_violate() || fits && self.is_free(world, self.base, &lines);
        self.put(world, self.base, lines, by);
        true
    }
}

impl Drag for Bundle {
    fn go_to(&mut self, world: &mut World, to: Pt) -> bool {
        let by = self.shift(to);
        if self.marks_obstacles || self.settings.mode == Mode::MarkObstacles {
            return self.mark(world, by);
        }
        self.is_ok = true;
        self.until = Some(Instant::now() + PATIENCE);
        let is_there = self.attempt(world, by);
        if !is_there {
            self.approach(world, by);
        }
        self.until = None;
        if is_there {
            return true;
        }
        if self.good == Pt::default() && self.had_faults() {
            self.marks_obstacles = true;
            return self.mark(world, by);
        }
        false
    }

    fn finish(&mut self, _: &mut World, force: bool) -> Option<NodeId> {
        self.last.filter(|_| self.is_ok || (force && self.marks_obstacles))
    }

    fn node(&self) -> NodeId {
        self.last.unwrap_or(ROOT)
    }

    fn nets(&self) -> Vec<Net> {
        let mut nets: Vec<Net> = Vec::new();
        let first = self.vias.first().filter(|_| !self.is_track).map(|v| v.net);
        let lines = self.lines.iter().map(|l| l.old.net);
        for net in first.into_iter().chain(lines).chain(self.vias.iter().map(|v| v.net)) {
            if !nets.contains(&net) {
                nets.push(net);
            }
        }
        nets
    }

    fn layer(&self) -> Option<i16> {
        self.lines.first().filter(|_| self.is_track).map(|l| l.old.layer())
    }

    fn is_origin(&self, world: &World, id: ItemId) -> bool {
        let uid = world.item(id).uid;
        self.lines.iter().any(|l| l.old.links.contains(&id))
            || self.vias.iter().any(|v| v.uid == uid)
    }

    fn moved(&self) -> &[Moved] {
        &self.moved
    }

    fn is_ok(&self) -> bool {
        self.is_ok
    }

    fn set_view(&mut self, view: Option<Rect>) {
        self.shove.view = view;
    }
}

/// A way of a line, as it would be on the board.
#[derive(Debug)]
struct Laid {
    points: Vec<Pt>,
    line: Line,
    crosses_itself: bool,
    is_blocked: bool,
}

/// Looks for ways for all lines at one place of the pointer.
struct Finder<'a, 'w> {
    bundle: &'a Bundle,
    world: &'a World<'w>,
    by: Pt,
    depth: usize,
    vias: &'a [Line],
    /// What was tried already, by line.
    known: Vec<HashMap<Vec<Pt>, Rc<Laid>>>,
}

impl Finder<'_, '_> {
    /// The ways of a line next to those that are picked already. The best ones come first.
    fn ways_of(&self, i: usize, picked: &[Rc<Laid>]) -> Vec<(Vec<Pt>, f64)> {
        let held = &self.bundle.lines[i];
        let mut style = Style { depth: self.depth, ..held.style };
        for (end, stubs) in style.stubs.iter_mut().enumerate() {
            // Only what the others need when they turn to this side.
            let is_left = held.way_from(end).vec().cross(self.by.vec()) < 0.0;
            stubs[if is_left { 3 } else { 2 }] = 0;
        }
        let guides = match picked {
            [] => [None; 2],
            _ => self.bundle.guides(i, self.by, picked),
        };
        let all = ways(held.bent.points(), &held.part, self.by, &style, guides);
        let mut all: Vec<(Vec<Pt>, f64)> = all.into_iter().map(|w| (w.points, w.cost)).collect();
        let Some((other, apart)) = held.beside.filter(|_| !picked.is_empty()) else { return all };
        // A pair should stay one, where it can.
        let weight = if self.bundle.are_pair(self.world, i, other) { 2.0 } else { 0.5 };
        for (points, cost) in &mut all {
            let long: f64 = points.windows(2).map(|w| (w[1] - w[0]).vec().length()).sum();
            let alone = long - coupled(points, &picked[other].points, apart);
            *cost += weight * alone.max(0.0);
        }
        all.sort_by(|a, b| a.1.total_cmp(&b.1));
        all
    }

    fn laid(&mut self, i: usize, points: Vec<Pt>) -> Rc<Laid> {
        let (bundle, world, by) = (self.bundle, self.world, self.by);
        let laid = |points: Vec<Pt>| {
            let kinds = match bundle.settings.mode {
                Mode::WalkAround => Kinds::ANY,
                _ => Kinds::SOLID,
            };
            let line = bundle.placed(i, &points, by);
            Rc::new(Laid {
                crosses_itself: line.chain.self_crossing().is_some(),
                is_blocked: bundle.is_held_up(world, bundle.base, i, &line, kinds),
                line,
                points,
            })
        };
        if let Some(known) = self.known[i].get(&points) {
            return known.clone();
        }
        let new = laid(points.clone());
        self.known[i].insert(points, new.clone());
        new
    }

    /// The first way that is not in the way of anything, or else the least bad one.
    fn lay(
        &mut self,
        i: usize,
        ways: Vec<(Vec<Pt>, f64)>,
        picked: &[Rc<Laid>],
    ) -> Option<(Rc<Laid>, f64)> {
        const MOST: usize = 24;
        let mut best: Option<(Rc<Laid>, f64)> = None;
        for (points, cost) in ways.into_iter().take(MOST) {
            let laid = self.laid(i, points);
            if laid.crosses_itself {
                continue;
            }
            let meets = |j: &usize| {
                self.bundle.do_clash(self.world, (*j, &picked[*j].line), (i, &laid.line))
            };
            let at_vias = self.vias.iter().filter(|v| self.world.lines_clash(&laid.line, v));
            let bad = (0..picked.len()).filter(meets).count()
                + at_vias.count()
                + laid.is_blocked as usize;
            let cost = cost + FORBIDDEN * bad as f64;
            if best.as_ref().is_none_or(|b| cost < b.1) {
                best = Some((laid, cost));
            }
            if bad == 0 {
                break;
            }
        }
        best
    }
}

pub fn too_close_to(world: &World, node: NodeId, line: &Line) -> Vec<u64> {
    let search = Search::default();
    let mut hits: Vec<ItemId> = Vec::new();
    for side in line.chain.iter() {
        hits.extend(world.hits(node, &(&line.track(side)).into(), &search).iter().map(|h| h.item));
    }
    if let Some(via) = world.via_of(line) {
        hits.extend(world.hits(node, &via.into(), &search).iter().map(|h| h.item));
    }
    let mut uids: Vec<u64> = hits.into_iter().map(|id| world.item(id).uid).collect();
    uids.sort_unstable();
    uids.dedup();
    uids
}

/// The number of the line with a track. It is added if it is not there yet.
fn line_of(world: &World, lines: &mut Vec<Held>, track: ItemId) -> usize {
    if let Some(i) = lines.iter().position(|l| l.old.links.contains(&track)) {
        return i;
    }
    lines.push(Held::new(world, track));
    lines.len() - 1
}

/// Where a line touches other things of its net on its way, by its sides. Those at its ends don't
/// count, nor do vias that move.
fn taps(world: &World, line: &Held, vias: &[ItemId]) -> Vec<(usize, Pt)> {
    /// So many places along a side are tried.
    const PLACES: Nm = 16;
    let (net, layer, width) = (line.old.net, line.old.layer(), line.old.width);
    if !net.is_some() {
        return Vec::new();
    }
    let at_ends: Vec<ItemId> = (0..2).flat_map(|i| world.at_point(ROOT, line.end(i))).collect();
    let counts = |id: ItemId, thing: &Thing| {
        let id = id.whole();
        thing.net() == net
            && !thing.item.traits.is_virtual
            && !line.old.links.contains(&id)
            && !vias.contains(&id)
            && !at_ends.iter().any(|e| e.whole() == id)
    };
    let touching = |_: &Thing, _: &Thing| Some(1);
    let search = Search {
        other_nets_only: false,
        override_exempt: true,
        clearance: Some(&touching),
        filter: Some(&counts),
        ..Search::default()
    };
    let hits = |s: Segment| {
        let track = Item::segment(s, width, net, layer);
        let hits = world.hits(ROOT, &(&track).into(), &search);
        hits.into_iter().map(|h| h.item.whole()).collect::<Vec<ItemId>>()
    };
    let mut out = Vec::new();
    for i in (0..line.bent.sides()).filter(|&i| !line.bent.is_stiff(i)) {
        let side = line.bent.side(i);
        for id in hits(side) {
            let item = world.item(id);
            let near = item.shape_on(layer).bounds().grown(width / 2);
            let places = (0..=PLACES).map(|k| {
                let part = f64::from(k) / f64::from(PLACES);
                (side.a.vec() + (side.b - side.a).vec().scaled(part)).round()
            });
            // Best where it is nearest to the middle, or to the end of a track.
            let aims: Vec<Pt> = match item.is_track() {
                true => vec![item.ends().a, item.ends().b],
                false => vec![item.pos],
            };
            let nearest = aims.iter().map(|&p| side.nearest(p));
            let is_on = |p: &Pt| near.contains(*p) && hits(seg(*p, *p)).contains(&id);
            let off = |p: &Pt| aims.iter().map(|&a| distance(a, *p)).min();
            let place = nearest.chain(places).filter(is_on).min_by_key(off);
            out.extend(place.map(|p| (i, p)));
        }
    }
    out
}

/// How far a line that leaves an end goes on before it turns. Either to the edge of the pad, or a
/// bit further.
fn stubs(world: &World, line: &Held, end: usize) -> [Nm; 2] {
    if line.part.ends[end] || line.bent.sides() == 0 {
        return [0; 2];
    }
    let p = line.end(end);
    let dir = line.way_from(end);
    let layer = line.old.layer();
    let here = world.at_point(ROOT, p).into_iter().filter(|id| !id.is_hole());
    let here = here.map(|id| world.item(id)).filter(|i| !i.is_track() && !i.traits.is_virtual);
    let here = here.filter(|i| i.net == line.old.net && i.layers.has(layer));
    let out = here.map(|i| way_out(&i.shape_on(layer).bounds(), p, dir)).max();
    out.map_or([0; 2], |out| [out, out + 2 * line.old.width])
}

/// Adds the other line of a pair to the only one that is held, or the other via.
fn add_partner(world: &World, lines: &mut Vec<Held>, vias: &mut Vec<ItemId>) {
    let partner = |net: Net| {
        let nets = world.rules.pair(net)?;
        nets.into_iter().find(|&n| n != net)
    };
    let is_loose = |id: &ItemId| !world.item(*id).is_locked();
    if let [via] = vias[..] {
        let item = world.item(via);
        let Some(net) = partner(item.net) else { return };
        let reach = 3 * item.diameter(item.layers.start);
        let others = world.in_net(ROOT, net, Kinds::VIA).into_iter().filter(is_loose);
        let others = others.filter(|&o| {
            let other = world.item(o);
            other.layers == item.layers && !other.traits.is_virtual
        });
        let near = others.map(|o| (distance(world.item(o).pos, item.pos), o)).min();
        vias.extend(near.filter(|n| n.0 <= reach).map(|n| n.1));
        return;
    }
    let ([own], []) = (&mut lines[..], &vias[..]) else { return };
    let Some(net) = partner(own.old.net) else { return };
    let mut seen: Vec<ItemId> = Vec::new();
    let mut best: Option<(f64, Held)> = None;
    for id in world.in_net(ROOT, net, Kinds::TRACK).into_iter().filter(is_loose) {
        if seen.contains(&id) || world.item(id).layers != own.old.layers {
            continue;
        }
        let other = Held::new(world, id);
        seen.extend(&other.old.links);
        let reach = reach_of_pair(own.old.width.max(other.old.width));
        let shared: f64 = other.sides_along(own, reach).iter().map(|s| s.1).sum();
        if shared > best.as_ref().map_or(0.0, |b| b.0) {
            best = Some((shared, other));
        }
    }
    let Some((_, mut other)) = best else { return };
    let reach = reach_of_pair(own.old.width.max(other.old.width));
    // Where one line has a bulge, all of it moves along with the straight part of the other one.
    for _ in 0..4 {
        if !other.hold_along(own, reach) | !own.hold_along(&other, reach) {
            break;
        }
    }
    lines.push(other);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seg::dot;

    #[test]
    fn shifts_across() {
        assert_eq!(square_to(pt(500, 30), pt(1, 0)), pt(0, 30));
        assert_eq!(square_to(pt(100, 0), pt(1, 1)), pt(50, -50));
        assert_eq!(square_to(pt(100, 0), pt(1, -1)), pt(50, 50));
        let v = square_to(pt(0, 1000), pt(4000, 3000));
        assert!(dot(between(pt(0, 0), v), (4000, 3000)).abs() < 5000, "{v:?}");
        assert_eq!(way_out(&Rect { min: pt(-10, -20), max: pt(10, 20) }, pt(0, 0), pt(0, 1)), 20);
    }
}
