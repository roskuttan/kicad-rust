//! Drags a track, a corner or a via.

use crate::chain::Chain;
use crate::dir::{Dir, Turn, is_one_of};
use crate::item::{Item, Kinds, LOCKED, Net};
use crate::line::Line;
use crate::optimize::{Effort, Optimizer};
use crate::seg::{distance_sq, seg};
use crate::settings::{Mode, Settings};
use crate::shove::{Outcome, Policy, Shove, ViaSpot};
use crate::trail::Trail;
use crate::walk::{SHORTEST, Status, Walk};
use crate::world::{ItemId, NodeId, ROOT, Search, World};
use ecad_geom::{Nm, Pt, Rect, round};
use std::fmt::Debug;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum What {
    Side(usize),
    Corner(usize),
    /// The number of a side of the arc.
    Arc(usize),
    Via(ViaSpot),
}

/// Something that is being moved.
#[derive(Clone, Debug)]
pub enum Moved {
    Line(Line),
    Via(Box<Item>),
}

/// What single things and several at once have in common while they are dragged.
pub trait Drag: Debug + Send {
    /// Moves what is held to a point. False if that is not possible. Then it stays where it was,
    /// or gets as near as it can.
    fn go_to(&mut self, world: &mut World, to: Pt) -> bool;

    /// The branch to make part of the board. `force` takes it even with errors.
    fn finish(&mut self, world: &mut World, force: bool) -> Option<NodeId>;

    fn node(&self) -> NodeId;

    /// That of what the pointer holds comes first.
    fn nets(&self) -> Vec<Net>;

    /// The layer of a dragged track. None for vias.
    fn layer(&self) -> Option<i16>;

    /// Whether something was moved, or was joined to a via that was.
    fn is_origin(&self, world: &World, id: ItemId) -> bool;

    /// What is being dragged.
    fn moved(&self) -> &[Moved];

    /// Whether the last move led to a board without new errors.
    fn is_ok(&self) -> bool;

    fn set_view(&mut self, view: Option<Rect>);
}

#[derive(Clone, Debug)]
pub struct Dragger {
    pub settings: Settings,
    what: What,
    /// Where the via is now, if things were pushed around.
    via: Option<ViaSpot>,
    line: Line,
    /// The last way of the line that worked.
    solution: Line,
    free_angle: bool,
    /// There was no way right from the start, so just show what is in the way.
    marks_obstacles: bool,
    base: NodeId,
    last: Option<NodeId>,
    shove: Shove,
    trail: Trail,
    moved: Vec<Moved>,
    is_ok: bool,
    last_ok: Pt,
}

enum Fan {
    Line(Line),
    Via(ItemId),
}

/// Whether a corner is not obtuse.
fn is_bad_corner(chain: &Chain, i: usize) -> bool {
    const BAD: u8 = Turn::Acute as u8 | Turn::Right as u8 | Turn::Back as u8;
    let p = chain.points();
    i > 0
        && i + 1 < p.len()
        && is_one_of(Dir::between(p[i - 1], p[i]).turn(Dir::between(p[i], p[i + 1])), BAD)
}

/// The point of a line to hold on to when the mouse is at `p`.
pub fn hold_point(chain: &Chain, p: Pt) -> Pt {
    let nearest = chain.nearest(p, true);
    let Some(at) = chain.find(nearest).filter(|&i| is_bad_corner(chain, i)) else {
        return nearest;
    };
    let points = chain.points();
    let good = |i: usize| (i < points.len() && !is_bad_corner(chain, i)).then(|| points[i]);
    for offset in 1..points.len() {
        let right = good(at + offset);
        let left = at.checked_sub(offset).and_then(good);
        match (left, right) {
            (Some(l), Some(r)) if distance_sq(l, p) >= distance_sq(r, p) => return r,
            (Some(l), _) => return l,
            (None, Some(r)) => return r,
            _ => {}
        }
    }
    nearest
}

impl Dragger {
    /// Takes hold of a track or a via. None if it can't be dragged. `free_angle` lets a corner
    /// go anywhere.
    pub fn new(
        world: &mut World,
        settings: Settings,
        at: Pt,
        item: ItemId,
        free_angle: bool,
    ) -> Option<Dragger> {
        world.square_hulls = !settings.turns_by_45();
        world.kill_children(ROOT);
        world.item_mut(item).marker &= !LOCKED;
        let base = world.branch(ROOT);
        let (what, line) = match world.kind(item) {
            Kinds::SEGMENT => match mark_at(world, at, item) {
                Some(via) => (What::Via(ViaSpot::of(world.item(via))), Line::default()),
                None => hold_track(world, at, item, free_angle),
            },
            Kinds::VIA => (What::Via(ViaSpot::of(world.item(item))), Line::default()),
            Kinds::ARC => hold_arc(world, base, item)?,
            _ => return None,
        };
        let mut trail = Trail::default();
        trail.add(at);
        let via = if let What::Via(via) = what { Some(via) } else { None };
        Some(Dragger {
            settings,
            what,
            via,
            solution: line.clone(),
            line,
            free_angle,
            marks_obstacles: false,
            base,
            last: None,
            shove: Shove::new(base),
            trail,
            moved: Vec::new(),
            is_ok: false,
            last_ok: at,
        })
    }

    fn new_branch(&mut self, world: &mut World) -> NodeId {
        if let Some(last) = self.last.take() {
            world.kill(last);
        }
        let node = world.branch(self.base);
        self.last = Some(node);
        node
    }

    /// The line after its dragged part has moved, without regard to others.
    fn dragged(&self, to: Pt, snap: Nm) -> Line {
        let mut line = self.line.clone();
        line.snap = if self.settings.smooth_dragged { line.width / snap } else { 0 };
        match self.what {
            What::Side(i) => line.drag_side(to, i),
            What::Corner(i) => line.drag_corner(to, i, self.free_angle, Dir::NONE),
            What::Arc(i) => line.drag_arc(to, i),
            What::Via(_) => {}
        }
        line
    }

    fn show_line(&mut self, line: Line) {
        self.moved = vec![Moved::Line(line)];
    }

    fn mark(&mut self, world: &mut World, to: Pt) -> bool {
        let node = self.new_branch(world);
        if let What::Via(via) = self.what {
            self.mark_via(world, node, via, to);
        } else {
            let mut line = self.dragged(to, 4);
            line.links.clear();
            world.remove_line(node, &mut self.line.clone());
            world.add_line(node, &mut line, false);
            self.show_line(line);
        }
        let any = Search::any(Kinds::ANY);
        let is_free = |moved: &Moved| match moved {
            Moved::Line(line) => !world.is_blocked(node, line),
            Moved::Via(via) => world.hits(node, &(&**via).into(), &any).is_empty(),
        };
        self.is_ok = self.settings.may_violate() || self.moved.iter().all(is_free);
        true
    }

    fn mark_via(&mut self, world: &mut World, node: NodeId, via: ViaSpot, to: Pt) {
        self.moved.clear();
        for fan in fan_of(world, node, via) {
            match fan {
                Fan::Line(mut old) => {
                    let mut new = old.clone();
                    new.links.clear();
                    if let Some(corner) = old.chain.find(via.pos) {
                        new.drag_corner(to, corner, self.free_angle, Dir::NONE);
                    }
                    self.moved.push(Moved::Line(new.clone()));
                    world.replace_line(node, &mut old, &mut new, false);
                }
                Fan::Via(id) => {
                    let mut new = world.item(id).clone();
                    new.move_to(to);
                    new.drill_through();
                    self.moved.push(Moved::Via(Box::new(new.clone())));
                    world.replace(node, id, new);
                }
            }
        }
    }

    fn go_around(&mut self, world: &mut World, to: Pt) -> bool {
        let node = self.new_branch(world);
        self.is_ok = if let What::Via(via) = self.what {
            self.via_around(world, node, via, to)
        } else {
            let line = self.dragged(to, 4);
            let way = if world.is_blocked(ROOT, &line) {
                self.way_around(world, node, &line)
            } else {
                Some(line)
            };
            match way.filter(|w| w.chain.len() >= 2) {
                Some(way) => {
                    let old = self.line.clone();
                    world.remove_line(node, &mut old.clone());
                    self.put(world, node, way, &old, to);
                    true
                }
                None => false,
            }
        };
        self.is_ok
    }

    fn way_around(&self, world: &World, node: NodeId, line: &Line) -> Option<Line> {
        let mut walk = Walk::new(world, node, self.settings.walk_steps, &[SHORTEST]);
        walk.longest = Some(30.0);
        walk.with_same_net = true;
        let [_, _, way] = walk.route(line);
        (way.status == Status::Done).then_some(way.line)
    }

    /// Moves a via to the nearest free place, and its tracks along.
    fn via_around(&mut self, world: &mut World, node: NodeId, via: ViaSpot, to: Pt) -> bool {
        self.moved.clear();
        let fan = fan_of(world, node, via);
        if fan.is_empty() {
            return true;
        }
        let mut target = None;
        for fan in &fan {
            let &Fan::Via(id) = fan else { continue };
            let mut new = world.item(id).clone();
            new.move_to(to);
            new.drill_through();
            world.remove(node, id);
            let lead = Pt::default() - self.trail.lead();
            let room = world.make_room(node, &new, lead, Kinds::ANY, self.settings.via_steps);
            if let Some(force) = room {
                new.move_to(to + force);
                target = Some(new.pos);
                self.moved.push(Moved::Via(Box::new(new.clone())));
                world.add(node, new);
            }
        }
        let Some(target) = target else { return false };
        for fan in fan {
            let Fan::Line(mut old) = fan else { continue };
            let mut new = old.clone();
            new.links.clear();
            if let Some(corner) = old.chain.find(via.pos) {
                new.drag_corner(target, corner, self.free_angle, Dir::NONE);
            }
            if world.is_blocked(ROOT, &new) {
                let Some(way) = self.way_around(world, node, &new) else { return false };
                world.remove_line(node, &mut old.clone());
                self.put(world, node, way, &old, to);
            } else {
                self.moved.push(Moved::Line(new.clone()));
                world.replace_line(node, &mut old, &mut new, false);
            }
        }
        true
    }

    /// Straightens a dragged line and adds it to the board.
    fn put(&mut self, world: &mut World, node: NodeId, mut line: Line, old: &Line, to: Pt) -> Line {
        line.links.clear();
        line.marker = 0;
        let settings = &self.settings;
        let effort = Effort {
            merge: true,
            merge_in_line: settings.smooth_dragged,
            only_obtuse: settings.only_obtuse,
            corners: settings.corners,
            ..Effort::default()
        };
        let mut optimizer = Optimizer::new(world, node, effort);
        let anchor = if line.chain.find(to).is_some() { to } else { hold_point(&line.chain, to) };
        optimizer.keep = Some(anchor);
        line.chain.split(anchor, false);
        if !settings.optimize_dragged {
            let area = line.changed_area(old);
            optimizer.area = Some(area.unwrap_or(Rect { min: to, max: to }));
        }
        optimizer.run(&mut line);
        let done = line.clone();
        world.add_line(node, &mut line, false);
        self.show_line(line);
        done
    }

    fn push(&mut self, world: &mut World, to: Pt) -> bool {
        if let Some(last) = self.last.take() {
            world.kill(last);
        }
        self.shove.clear_heads();
        if let Some(via) = self.via {
            self.shove.add_via_head(via, to);
            let outcome = self.shove.run(world, &self.settings);
            if self.shove.are_heads_changed() {
                self.via = self.shove.head_via(0).or(self.via);
            }
            let node = world.branch(self.shove.current());
            self.last = Some(node);
            self.moved.clear();
            self.is_ok = outcome == Outcome::Done
                || self.via.is_some_and(|via| self.via_around(world, node, via, to));
            return self.is_ok;
        }
        let mut line = self.dragged(to, 2);
        let is_reversed = self.what == What::Corner(0);
        let mut is_ok = false;
        if line.chain.len() >= 2 {
            world.remove_line(self.shove.current(), &mut line);
            let policy = Policy { free_ends: true, reversed: is_reversed, ..Policy::default() };
            self.shove.add_head(world, &line, policy);
            is_ok = self.shove.run(world, &self.settings) == Outcome::Done;
        }
        if is_ok
            && self.shove.are_heads_changed()
            && let Some(changed) = self.shove.changed_head(0)
        {
            line = changed.clone();
        }
        let node = world.branch(self.shove.current());
        self.last = Some(node);
        if is_ok {
            let old = self.line.clone();
            self.solution = self.put(world, node, line, &old, to);
        }
        self.is_ok = is_ok;
        is_ok
    }
}

impl Drag for Dragger {
    fn go_to(&mut self, world: &mut World, to: Pt) -> bool {
        self.trail.add(to);
        let is_first = self.last.is_none();
        let marks = self.free_angle || self.marks_obstacles;
        let ok = match self.settings.mode {
            _ if marks => self.mark(world, to),
            Mode::MarkObstacles => self.mark(world, to),
            Mode::Shove => self.push(world, to),
            Mode::WalkAround => self.go_around(world, to),
        };
        if ok {
            self.last_ok = to;
        } else if is_first {
            self.marks_obstacles = true;
            self.last_ok = to;
            return self.mark(world, to);
        } else if let Some(last) = self.last {
            let parent = world.parent(last).unwrap_or(ROOT);
            world.kill(last);
            let node = world.branch(parent);
            self.last = Some(node);
            self.moved.clear();
            self.solution.links.clear();
            world.add_line(node, &mut self.solution, false);
        }
        ok
    }

    fn finish(&mut self, world: &mut World, force: bool) -> Option<NodeId> {
        self.last?;
        if !self.is_ok && !self.marks_obstacles {
            self.go_to(world, self.last_ok);
        }
        self.last.filter(|_| self.is_ok || (force && self.marks_obstacles))
    }

    fn node(&self) -> NodeId {
        self.last.unwrap_or(ROOT)
    }

    fn nets(&self) -> Vec<Net> {
        vec![self.via.map_or(self.line.net, |v| v.net)]
    }

    fn layer(&self) -> Option<i16> {
        (!matches!(self.what, What::Via(_))).then(|| self.line.layer())
    }

    fn is_origin(&self, world: &World, id: ItemId) -> bool {
        match self.what {
            What::Via(via) => world
                .joint(ROOT, via.pos, via.layers.start, via.net)
                .is_some_and(|j| j.links.contains(&id)),
            _ => self.line.links.contains(&id),
        }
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

/// The marked junction at the end of a track, if that is where it was taken.
fn mark_at(world: &World, at: Pt, track: ItemId) -> Option<ItemId> {
    let item = world.item(track);
    let ends = item.ends();
    let half = (item.width() / 2) as f64;
    let is_near = |p: Pt| (at.vec() - p.vec()).length() <= half;
    let end = [ends.a, ends.b].into_iter().find(|&p| is_near(p))?;
    let joint = world.joint_of(ROOT, end, item)?;
    let is_mark = |id: &ItemId| {
        let item = world.item(*id);
        item.is_via() && item.traits.is_virtual
    };
    joint.links.iter().copied().find(is_mark)
}

fn hold_track(world: &World, at: Pt, track: ItemId, free_angle: bool) -> (What, Line) {
    let (line, side) = world.line_with(ROOT, track, &Default::default());
    let item = world.item(track);
    let ends = item.ends();
    let half = (item.width() / 2) as f64;
    let from = |p: Pt| (at.vec() - p.vec()).length();
    let (a, b) = (from(ends.a), from(ends.b));
    let what = if a < half || b < half {
        What::Corner(side + (b <= a) as usize)
    } else if free_angle {
        let is_next = b < a && side + 2 < line.chain.len() && !line.chain.on_arc(side + 1);
        What::Corner(side + is_next as usize)
    } else {
        What::Side(side)
    };
    (what, line)
}

/// An arc without straight parts beside it gets very short ones, to tell it the direction.
fn hold_arc(world: &mut World, base: NodeId, track: ItemId) -> Option<(What, Line)> {
    const LARGEST: f64 = 179.0;
    const STUB: f64 = 250.0;
    let item = world.item(track);
    let ecad_shape::Shape::Arc(arc) = &item.shape else { return None };
    if ecad_poly::arc_sweep(&arc.arc).abs() >= LARGEST {
        return None;
    }
    let (line, side) = world.line_with(ROOT, track, &Default::default());
    let on_arc: Vec<usize> = (0..line.chain.len()).filter(|&i| line.chain.on_arc(i)).collect();
    let first = line.chain.arc_at(*on_arc.first()?)?.arc;
    let is_first = |i: &&usize| line.chain.arc_at(**i).is_some_and(|a| a.arc == first);
    let last = on_arc.iter().rfind(is_first)?;
    let mut stubs = Vec::new();
    let arc = &arc.arc;
    let center = ecad_poly::arc_center(arc.start, arc.mid, arc.end);
    let mut add = |end: Pt| {
        let d = end.vec() - center.vec();
        let mid = arc.mid.vec() - end.vec();
        let sign = if -d.y * mid.x + d.x * mid.y > 0.0 { -1.0 } else { 1.0 };
        let long = d.length();
        let out = |c: f64| if long > 0.0 { round(sign * c / long * STUB) } else { STUB as Nm };
        let far = end + Pt { x: out(-d.y), y: if long > 0.0 { out(d.x) } else { 0 } };
        stubs.push((far, end));
    };
    if on_arc[0] == 0 {
        add(arc.start);
    }
    if *last + 1 == line.chain.len() {
        add(arc.end);
    }
    if stubs.is_empty() {
        return Some((What::Arc(side), line));
    }
    let new = stubs.into_iter().enumerate().map(|(i, (far, end))| {
        let ends = if i == 0 && on_arc[0] == 0 { seg(far, end) } else { seg(end, far) };
        let mut stub = Item::segment(ends, item.width(), item.net, item.layers.start);
        stub.layers = item.layers;
        stub
    });
    for stub in new.collect::<Vec<Item>>() {
        world.add_track(base, stub);
    }
    let (line, side) = world.line_with(base, track, &Default::default());
    Some((What::Arc(side), line))
}

/// The lines that start at a via, and the via. The lines run away from it.
fn fan_of(world: &World, node: NodeId, via: ViaSpot) -> Vec<Fan> {
    let Some(joint) = world.joint(node, via.pos, via.layers.start, via.net) else {
        return Vec::new();
    };
    let mut fan = Vec::new();
    let mut has_via = false;
    for &link in &joint.links {
        if world.item(link).is_track() {
            let (mut line, side) = world.line_with(node, link, &Default::default());
            if side != 0 {
                line.reverse();
            }
            fan.push(Fan::Line(line));
        } else if world.kind(link) == Kinds::VIA && !std::mem::replace(&mut has_via, true) {
            fan.push(Fan::Via(link));
        }
    }
    fan
}
