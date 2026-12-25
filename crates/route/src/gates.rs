//! Places where a pair can start or end, and ways from one to another.
//!
//! A gate is a point for each of the two lines, with the gap between them, and short leads that
//! join them to the pads or tracks. Trying all gates of the start with all gates of the end and
//! taking the best fit makes a pair.

use crate::chain::Chain;
use crate::dir::{CornerMode, Dir, Turn, is_one_of};
use crate::item::{Item, Kinds};
use crate::pair::{Dims, N, P, PARALLEL, coupled_length};
use crate::seg::{Line as _, distance, halved, perpendicular, seg};
use ecad_geom::{Nm, Pt, Vec2, pt};
use ecad_poly::{Segment, length, resized};
use ecad_shape::Shape;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_8, SQRT_2};

/// Turns that a pair can take without losing its gap.
const GENTLE: u8 = Turn::Obtuse as u8;
pub const SMOOTH: u8 = GENTLE | Turn::Straight as u8;

const ALL_DIRS: u32 = 0xffff;

/// How far a pair runs straight after its start.
const LEAD: Nm = 400_000;

/// How many widths a pair runs straight between two turns.
const RUN: Nm = 3;

#[derive(Clone, Debug)]
pub struct Gate {
    pub at: [Pt; 2],
    /// From the pads or tracks to the gate.
    pub leads: Option<[Chain; 2]>,
    /// The way that the leads go.
    pub dir: Dir,
    is_diagonal: bool,
    /// How the pair may turn right after the leads, beside those of [`SMOOTH`].
    turns: u8,
    pub priority: i32,
    /// Which way the pair may leave, one bit for each direction. 0 if any.
    ways: u32,
}

/// A way from one gate to another.
#[derive(Clone, Debug)]
pub struct Fit {
    pub chains: [Chain; 2],
    pub score: i32,
    /// How much of the shorter line is coupled.
    pub coupled: f32,
    pub is_diagonal: bool,
}

#[derive(Clone, Debug)]
pub struct Gates {
    pub dims: Dims,
    pub all: Vec<Gate>,
}

/// Where a pair starts or ends: two pads, vias or tracks, and the points on them.
#[derive(Clone, Debug)]
pub struct Ends {
    pub items: [Item; 2],
    pub at: [Pt; 2],
    /// Somewhere along two tracks, not at their ends.
    pub is_midway: bool,
}

impl Ends {
    /// The way on from the end of each track. None for pads and vias.
    pub fn dirs(&self) -> [Dir; 2] {
        [P, N].map(|i| {
            let item = &self.items[i];
            if !item.is_track() {
                return Dir::NONE;
            }
            let (a, b) = (item.anchor(0), item.anchor(1));
            if a == self.at[i] { Dir::between(b, a) } else { Dir::between(a, b) }
        })
    }

    pub fn middle(&self) -> Pt {
        halved(self.at[P] + self.at[N])
    }

    /// The line on which the pair goes on straight.
    pub fn heading(&self) -> Segment {
        let is = |kind| self.items.iter().all(|i| i.kind == kind);
        let [p, n] = &self.items;
        let ends = if is(Kinds::SEGMENT) {
            let (a, b) = (p.ends(), n.ends());
            if a.a != a.b && b.a != b.b && a.is_nearly_parallel_to(&b) {
                let along = resized(a.b - a.a, distance(a.b, b.b));
                let middle = halved(a.b + b.b);
                return seg(middle, middle + along);
            }
            [a.b, b.b]
        } else {
            [p.anchor(0), n.anchor(0)]
        };
        let middle = halved(ends[P] + ends[N]);
        let along = perpendicular(ends[P] - ends[N]);
        seg(middle, middle + along)
    }

    /// The smallest width of the two.
    fn thickness(&self) -> Nm {
        let of = |item: &Item| {
            if item.is_track() {
                return item.width();
            }
            let size = shape_of(item).bounds();
            (size.max.x - size.min.x).min(size.max.y - size.min.y)
        };
        of(&self.items[P]).min(of(&self.items[N]))
    }
}

fn shape_of(item: &Item) -> &Shape {
    item.shape_on(item.size_layer(item.layers.start))
}

/// Repeated points stay, because a side without a direction doesn't fit to any other.
fn chain_of(points: &[Pt]) -> Chain {
    let mut chain = Chain::default();
    points.iter().for_each(|&p| chain.push_always(p));
    chain
}

/// Only one point if there is nothing between the two.
fn trace(from: Pt, to: Pt, diagonal: bool) -> Chain {
    Dir::NONE.trace(from, to, diagonal, CornerMode::Mitered45)
}

/// A vector of half a length, but not too short.
fn half_of(dir: Pt, whole: Nm) -> Pt {
    if dir == pt(0, 0) {
        return dir;
    }
    (whole / 2..).map(|l| resized(dir, l)).find(|&v| length(v + v) >= whole).unwrap_or(dir)
}

/// Whether both lines go on from one part to the next without a sharp corner.
fn joins(before: &[Chain; 2], after: &[Chain; 2], turns: u8) -> bool {
    before.iter().zip(after).all(|(a, b)| {
        let is_open = a.sides() == 0 || b.sides() == 0;
        is_open || is_one_of(Dir::along(&a.last_side()).turn(Dir::along(&b.side(0))), turns)
    })
}

impl Gate {
    fn new(at: [Pt; 2], is_diagonal: bool) -> Gate {
        let (leads, dir) = (None, Dir::NONE);
        Gate { at, leads, dir, is_diagonal, turns: GENTLE, priority: 0, ways: 0 }
    }

    /// Joins the gate to where the pair comes from.
    fn lead_from(&mut self, from: [Pt; 2]) {
        if self.leads.is_none() {
            let lead = |i: usize| trace(self.at[i], from[i], self.is_diagonal).reversed();
            self.leads = Some([lead(P), lead(N)]);
        }
    }

    /// The same gate further on. Both lines end side by side there.
    fn moved_on(&self, by: Nm) -> Gate {
        const OFF: i64 = 10;
        let step = resized(self.dir.vector(), by);
        let across = self.dir.right().right().vector();
        let mut to = self.at.map(|p| p + step);
        let upright = to.map(|p| seg(p, p + across));
        let behind = |line: &Segment, p: Pt| line.side(p) * (line.line_distance(p) as i64) < -OFF;
        if behind(&upright[N], to[P]) {
            to[P] = upright[N].project(to[P]);
        } else if behind(&upright[P], to[N]) {
            to[N] = upright[P].project(to[N]);
        }
        let mut gate = Gate { at: to, ..self.clone() };
        for (lead, p) in gate.leads.iter_mut().flatten().zip(to) {
            lead.push(p);
        }
        gate
    }

    /// The same gate after a turn by 45 degrees. The line on the outside gets a little longer.
    fn turned(&self, left: bool, dims: &Dims) -> Gate {
        let more = (dims.pitch() as f64 * FRAC_PI_8.tan()) as Nm + 1;
        let step = resized(self.dir.vector(), more);
        let ahead = seg(self.at[N], self.at[N] + self.dir.vector());
        let is_swapped = ahead.side(self.at[P]) > 0;
        let dir = if left == is_swapped { self.dir.right() } else { self.dir.left() };
        let outside = if left { N } else { P };
        let mut gate = self.clone();
        let leads = gate.leads.get_or_insert_with(|| self.at.map(|p| chain_of(&[p])));
        leads[outside].push(leads[outside].last() + step);
        gate.at = [leads[P].last(), leads[N].last()];
        gate.is_diagonal = !self.is_diagonal;
        (gate.dir, gate.ways) = (dir, dir.mask());
        gate
    }

    pub fn allows(&self, dir: Dir) -> bool {
        self.ways == 0 || self.ways & dir.mask() != 0
    }

    /// The lead of one line, or only its end if there is none.
    pub fn lead(&self, i: usize) -> Chain {
        self.leads.as_ref().map_or_else(|| chain_of(&[self.at[i]]), |leads| leads[i].clone())
    }

    /// The length of both leads.
    pub fn lead_length(&self) -> i64 {
        self.leads.iter().flatten().map(Chain::length).sum()
    }
}

/// A way between two gates, if it is good enough.
fn fit(entry: &Gate, target: &Gate, diagonal: bool, with_vias: bool, dims: &Dims) -> Option<Fit> {
    let middle = [P, N].map(|i| trace(entry.at[i], target.at[i], diagonal));
    if middle[P].sides() > 0
        && !(entry.allows(Dir::along(&middle[P].side(0)))
            && target.allows(Dir::along(&middle[P].last_side()).opposite()))
    {
        return None;
    }
    let mut chains = match &entry.leads {
        Some(leads) => {
            if !joins(leads, &middle, entry.turns | SMOOTH) {
                return None;
            }
            let mut chains = leads.clone();
            chains.iter_mut().zip(&middle).for_each(|(c, m)| c.append(m));
            chains
        }
        None => middle,
    };
    if let Some([p, n]) = &target.leads {
        let leads = [p.reversed(), n.reversed()];
        if !joins(&chains, &leads, target.turns | SMOOTH) {
            return None;
        }
        chains.iter_mut().zip(&leads).for_each(|(c, l)| c.append(l));
    }
    chains.iter_mut().for_each(Chain::tidy);
    let coupled = coupling(&chains, with_vias, dims)? as f32;
    let shorter = chains[P].length().min(chains[N].length()) as f32;
    Some(Fit {
        chains,
        score: entry.priority + target.priority,
        coupled: if shorter >= 1.0 { coupled / shorter } else { 0.0 },
        is_diagonal: diagonal,
    })
}

/// How much of two lines is coupled. None if they get too close to each other, or to the via at
/// the end of the other one.
pub fn coupling(chains: &[Chain; 2], with_vias: bool, dims: &Dims) -> Option<i64> {
    let coupled = coupled_length(&chains[P], &chains[N], dims)?;
    if !chains[P].crossings(&chains[N]).is_empty() {
        return None;
    }
    if with_vias {
        let least = dims.via_diameter / 2 + 1 + dims.min_clearance - dims.width / 2;
        let is_near = |line: &Chain, p: Pt| {
            let nearest = line.iter().map(|s| s.distance_sq_to(p)).min().unwrap_or(0);
            (nearest.isqrt() as Nm) < least
        };
        if is_near(&chains[N], chains[P].last()) || is_near(&chains[P], chains[N].last()) {
            return None;
        }
    }
    Some(coupled)
}

impl Gates {
    pub fn new(dims: Dims) -> Gates {
        Gates { dims, all: Vec::new() }
    }

    /// Simple gates to all sides, wherever the two points are: both lines go straight on, and
    /// come together or apart by 45 degrees, at once or as late as possible.
    pub fn add_simple(&mut self, from: [Pt; 2]) {
        self.add_simple_to(from, Dir::all(), &[0]);
    }

    /// The same for two pads that have others beside them: both lines go straight on until they
    /// are past the pads, and part after that.
    pub fn add_past(&mut self, ends: &Ends) {
        for dir in Dir::all() {
            let v = dir.vector().vec();
            let off = |i: usize| {
                let r = shape_of(&ends.items[i]).bounds();
                let (low, high) = ((r.min - ends.at[i]).vec(), (r.max - ends.at[i]).vec());
                let most = (low.x * v.x).max(high.x * v.x) + (low.y * v.y).max(high.y * v.y);
                (most / v.length()).round() as Nm
            };
            let past = off(P).max(off(N));
            let runs = [past, past + self.dims.pitch() / 2];
            self.add_simple_to(ends.at, std::iter::once(dir), &runs);
        }
    }

    /// The same for two new vias around a point, side by side in any direction in which there is
    /// room for them.
    pub fn add_vias(&mut self, middle: Pt, have_room: impl Fn([Pt; 2]) -> bool) {
        let off = (self.dims.via_diameter + self.dims.via_gap + 1) / 2;
        for across in Dir::all() {
            let off = resized(across.vector(), off);
            let vias = [middle + off, middle - off];
            if have_room(vias) {
                let ways = [across.right().right(), across.left().left()];
                self.add_simple_to(vias, ways.into_iter(), &[0]);
            }
        }
    }

    /// Both lines go straight on for one of the `runs` at first.
    fn add_simple_to(
        &mut self,
        from: [Pt; 2],
        dirs: impl Iterator<Item = Dir>,
        runs: &[Nm],
    ) {
        const PRIORITY: i32 = 60;
        let half = self.dims.pitch() as f64 / 2.0;
        let run = self.dims.width as f64;
        for dir in dirs {
            let v = dir.vector().vec();
            let u = Vec2 { x: v.x / v.length(), y: v.y / v.length() };
            let places = from.map(|p| {
                let p = p.vec();
                (p.x * u.x + p.y * u.y, p.y * u.x - p.x * u.y)
            });
            let at = |along: f64, side: f64| {
                let (x, y) = (along * u.x - side * u.y, along * u.y + side * u.x);
                pt(x.round() as Nm, y.round() as Nm)
            };
            let (middle, apart) = ((places[P].1 + places[N].1) / 2.0, places[P].1 - places[N].1);
            for sign in [1.0, -1.0] {
                // Lines that are far apart can't change sides.
                if apart * sign < -half {
                    continue;
                }
                let sides = [middle + sign * half, middle - sign * half];
                let shifts = [P, N].map(|i| (sides[i] - places[i].1).abs());
                for &first in runs {
                    let first = f64::from(first);
                    let far = [P, N].map(|i| places[i].0 + first + shifts[i]);
                    let level = far[P].max(far[N]);
                    let ends = sides.map(|side| at(level + run, side));
                    let lead = |i: usize, is_late: bool| {
                        let ((along, side), shift) = (places[i], shifts[i]);
                        let mut lead = Chain::default();
                        lead.push(from[i]);
                        if is_late {
                            lead.push(at(level - shift, side));
                            lead.push(at(level, sides[i]));
                        } else {
                            lead.push(at(along + first, side));
                            lead.push(at(along + first + shift, sides[i]));
                        }
                        lead.push(ends[i]);
                        lead
                    };
                    for is_late in [false, true] {
                        self.add(Gate {
                            leads: Some([lead(P, is_late), lead(N, is_late)]),
                            priority: PRIORITY,
                            dir,
                            ways: dir.mask(),
                            ..Gate::new(ends, dir.is_diagonal())
                        });
                    }
                }
            }
        }
    }

    /// Everything that goes from one of these gates to one of the others.
    pub fn fits(&self, targets: &Gates, with_vias: bool, dims: &Dims) -> Vec<Fit> {
        let mut out = Vec::new();
        for diagonal in [true, false] {
            for entry in &self.all {
                let all = targets.all.iter();
                out.extend(all.filter_map(|t| fit(entry, t, diagonal, with_vias, dims)));
            }
        }
        out
    }

    fn add(&mut self, gate: Gate) {
        self.all.push(gate);
    }

    /// Adds a gate, and others after one or two turns to the same side.
    fn add_with_turns(&mut self, gate: Gate) {
        let run = RUN * self.dims.width;
        let [left, right] = [true, false].map(|left| gate.turned(left, &self.dims));
        self.add(gate);
        let far = left.moved_on(run);
        self.add(left);
        let twice = far.turned(true, &self.dims);
        self.add(far);
        self.add(twice);
        let twice = right.moved_on(run).turned(false, &self.dims);
        self.add(right);
        self.add(twice);
    }

    /// The gates of a pair that has started already, or of what it can end at.
    pub fn add_ends(&mut self, ends: &Ends, is_diagonal: bool) {
        let all = |kinds: Kinds| ends.items.iter().all(|i| i.kind.any_of(kinds));
        if all(Kinds::TRACK) {
            return self.add_tracks(ends, is_diagonal);
        }
        if !all(Kinds::SOLID.or(Kinds::VIA)) {
            return;
        }
        let near = ends.thickness() / 10;
        let reach = match shape_of(&ends.items[P]) {
            Shape::Circle { .. } => return self.add_around(ends.at, near, false),
            Shape::Track { line, width } => {
                let long = line.length();
                [width + long, long]
            }
            shape => {
                let b = shape.bounds();
                let (w, h) = (b.max.x - b.min.x, b.max.y - b.min.y);
                [(w.max(h) + 1) * 3 / 2, w.max(h) - w.min(h)]
            }
        };
        self.add_from_pads(ends.at, reach);
        self.add_around(ends.at, near, false);
    }

    /// Straight out of two pads next to each other, then together.
    fn add_from_pads(&mut self, pads: [Pt; 2], reach: [Nm; 2]) {
        let [p, n] = pads;
        let (w, h) = ((p.x - n.x).abs(), (p.y - n.y).abs());
        if p == n || !(w == 0 || h == 0 || w == h) {
            return;
        }
        let out = perpendicular(p - n);
        let narrower = (distance(p, n) - self.dims.pitch()).max(0);
        for (k, reach) in (0..).zip(reach) {
            let first = half_of(out, reach);
            if first == pt(0, 0) {
                continue;
            }
            let ahead = first + half_of(first, narrower);
            let aside = half_of(n - p, narrower);
            for sign in [1, -1] {
                let turn = |v: Pt| pt(v.x * sign, v.y * sign);
                let at = [p + turn(ahead) + aside, n + turn(ahead) - aside];
                let lead = |i: usize| chain_of(&[pads[i], pads[i] + turn(first), at[i]]);
                let dir = Dir::of(turn(first));
                let gate = Gate {
                    leads: Some([lead(P), lead(N)]),
                    priority: 101 - k,
                    dir,
                    ways: dir.mask(),
                    ..Gate::new(at, false)
                };
                let far = gate.moved_on(LEAD);
                self.add(gate);
                self.add_with_turns(far);
            }
        }
    }

    /// Goes on from the ends of two tracks.
    fn add_tracks(&mut self, ends: &Ends, is_diagonal: bool) {
        self.add(Gate { priority: 100, ..Gate::new(ends.at, is_diagonal) });
        let [dir, other] = ends.dirs();
        if dir != other {
            return;
        }
        // The one that is behind catches up.
        let across = dir.right().right().vector();
        let lines = ends.items.each_ref().map(Item::ends);
        let lead = |i: usize| {
            let level = seg(ends.at[1 - i], ends.at[1 - i] + across);
            let mut lead = chain_of(&[ends.at[i]]);
            if let Some(p) = level.lines_meet(&lines[i]).filter(|&p| !lines[i].has(p)) {
                lead.push(p);
            }
            lead
        };
        let leads = [lead(P), lead(N)];
        let gate = Gate {
            leads: Some(leads.clone()),
            priority: 100,
            dir,
            ways: dir.mask(),
            ..Gate::new([leads[P].last(), leads[N].last()], !is_diagonal)
        };
        let back = Gate { dir: dir.opposite(), ..gate.clone() };
        self.add_with_turns(gate);
        self.add_with_turns(back);
    }

    /// The gap around a point, turned to all sides. With vias, those are what goes there.
    pub fn add_cursor(&mut self, at: Pt, with_vias: bool) {
        let Dims { via_gap, via_diameter, .. } = self.dims;
        let gap = if with_vias { via_gap + via_diameter } else { self.dims.pitch() };
        let slanted = half_of(pt(gap, gap), gap);
        let half = (gap + 1) / 2;
        let slanted =
            [(-1, -1), (1, -1), (-1, 1), (1, 1)].map(|(x, y)| pt(slanted.x * x, slanted.y * y));
        let level = [pt(half, 0), pt(-half, 0), pt(0, half), pt(0, -half)];
        for (is_diagonal, all) in [(false, slanted), (true, level)] {
            for off in all {
                let ends = [at + off, at - off];
                if with_vias {
                    self.add_around(ends, 0, true);
                } else {
                    let along = Dir::of(off).right().right();
                    let ways = along.mask() | along.opposite().mask();
                    self.add(Gate { ways, ..Gate::new(ends, is_diagonal) });
                }
            }
        }
    }

    /// All sorts of gates around two points. Points are in line with each other if they are off by
    /// no more than `near`.
    fn add_around(&mut self, from: [Pt; 2], near: Nm, is_via: bool) {
        let [p, n] = from;
        let gap = self.dims.pitch();
        let is_wide = distance(p, n) > 3 * gap;
        let line = |p: Pt, dx: Nm, dy: Nm| seg(p - pt(dx, dy), p + pt(dx, dy));
        const L: Nm = 100;
        let [flat_p, flat_n] = [p, n].map(|p| [line(p, L, 0), line(p, 0, L)]);
        let [slant_p, slant_n] = [p, n].map(|p| [line(p, L, L), line(p, -L, L)]);
        let away = Dir::of(p - n).right().right();
        self.add(Gate {
            turns: Turn::Unknown as u8,
            priority: -1,
            ways: away.mask() | away.opposite().mask(),
            ..Gate::new(from, false)
        });
        let near = if near == 0 { PARALLEL } else { near };
        for i in 0..2 {
            let is_flat = flat_p[i].nearly_in_line_with(&flat_n[i], near);
            let is_slanted = slant_p[i].nearly_in_line_with(&slant_n[i], near);
            if is_via || !(is_flat || is_slanted) {
                continue;
            }
            let mut add = |at: [Pt; 2], priority: i32| {
                self.add(Gate { priority, ways: ALL_DIRS, ..Gate::new(at, is_slanted) });
            };
            let off = half_of(n - p, gap + gap / 2);
            let middle = halved(p + n);
            add([middle - off, middle + off], if is_wide { 2 } else { 1 });
            let off = half_of(n - p, 2 * gap);
            let side = perpendicular(off);
            add([p - off, p - off + side], 2);
            add([p - off, p - off - side], 2);
            add([n + off + side, n + off], 2);
            add([n + off - side, n + off], 2);
        }
        let long = |by: f64| (gap as f64 * by).ceil() as Nm;
        let is_corner = |m: &Pt| *m != p && *m != n;
        let away = Dir::of(p - n).left().left();
        for i in 0..2 {
            for j in 0..2 {
                // Both come from the sides and turn into the same way.
                let slanted = || slant_n[i].lines_meet(&slant_p[j]);
                let slanted = (!slant_n[i].in_line(&slant_p[j])).then(slanted).flatten();
                let flat = (i != j).then(|| flat_p[i].lines_meet(&flat_n[j])).flatten();
                for (is_diagonal, m) in [(true, slanted), (false, flat)] {
                    let Some(m) = m.filter(is_corner) else { continue };
                    let half = long(FRAC_1_SQRT_2);
                    let off = resized(p - m, half);
                    let at = [m + off, m + resized(n - m, half)];
                    let dir = if away.is_obtuse(Dir::of(off)) { away.opposite() } else { away };
                    let mut gate = Gate {
                        priority: if is_wide { 10 } else { 20 },
                        dir,
                        ways: dir.mask(),
                        ..Gate::new(at, is_diagonal)
                    };
                    gate.lead_from(from);
                    let far = gate.moved_on(LEAD);
                    self.add(gate);
                    if !is_via {
                        self.add_with_turns(far);
                    }
                }
                // One comes level, the other slanted.
                let corners =
                    [flat_n[i].lines_meet(&slant_p[j]), flat_p[i].lines_meet(&slant_n[j])];
                for m in corners.into_iter().flatten().filter(|m| !is_via && is_corner(m)) {
                    for (far, near) in [(long(SQRT_2), gap), (gap, long(SQRT_2))] {
                        let off = [resized(p - m, far), resized(n - m, near)];
                        if Dir::of(off[P]).turn(Dir::of(off[N])) != Turn::Acute {
                            self.add(Gate::new([m + off[P], m + off[N]], true));
                        }
                    }
                }
            }
        }
        self.all.iter_mut().for_each(|g| g.lead_from(from));
    }
}
