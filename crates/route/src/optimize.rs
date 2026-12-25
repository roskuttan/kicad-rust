//! Straightens lines: fewer corners, better ways out of pads.

use crate::chain::Chain;
use crate::dir::{CornerMode, Dir, Turn, is_one_of};
use crate::item::{Item, Kinds, Net};
use crate::line::{Line, count_corners};
use crate::seg::{Line as _, seg};
use crate::world::{Filter, ItemId, NodeId, Override, Search, World};
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::Segment;
use ecad_poly::angle::{of, rotated};
use ecad_shape::Shape;
use std::f64::consts::SQRT_2;

/// What to do to a line.
#[derive(Clone, Copy, Debug, Default)]
pub struct Effort {
    /// Replace several sides by a diagonal and a straight one.
    pub merge: bool,
    /// Leave out sides between two that would meet at an obtuse angle.
    pub merge_obtuse: bool,
    /// Join sides that lie in one line.
    pub merge_in_line: bool,
    /// Leave pads in the middle of a side or at a corner.
    pub smart_pads: bool,
    /// Go straight between things that are close together.
    pub fanout: bool,
    /// No right or acute angles near the dragged point.
    pub only_obtuse: bool,
    pub corners: CornerMode,
}

pub struct Optimizer<'a> {
    pub world: &'a World<'a>,
    pub node: NodeId,
    /// What counts as in the way.
    pub kinds: Kinds,
    pub filter: Option<Filter<'a>>,
    pub clearance: Option<Override<'a>>,
    pub effort: Effort,
    /// The line has to go on passing through this point.
    pub keep: Option<Pt>,
    /// Only change what is in here.
    pub area: Option<Rect>,
}

const NOT_OBTUSE: u8 =
    Turn::Acute as u8 | Turn::Right as u8 | Turn::Back as u8 | Turn::Unknown as u8;

fn corner_cost(chain: &Chain) -> i32 {
    let dirs: Vec<Dir> = chain.iter().map(|s| Dir::along(&s)).collect();
    let cost = |w: &[Dir]| match w[0].turn(w[1]) {
        Turn::Obtuse => 10,
        Turn::Straight => 5,
        Turn::Acute => 50,
        Turn::Right => 30,
        Turn::Back => 60,
        Turn::Unknown => 100,
    };
    dirs.windows(2).map(cost).sum()
}

/// Whether two sides have exactly the same direction, or the opposite one.
fn is_parallel(a: &Segment, b: &Segment) -> bool {
    let half = |mut x: f64| {
        while x <= -180.0 {
            x += 360.0;
        }
        while x > 180.0 {
            x -= 360.0;
        }
        x
    };
    let angle = |s: &Segment| half(of((s.a - s.b).vec()));
    matches!(half(angle(a) - angle(b)).abs(), 0.0 | 180.0)
}

/// Twice the area between a line and a way around a part of it.
fn area_between(old: [Pt; 3], new: &Chain) -> f64 {
    let ring: Vec<Pt> = old.into_iter().chain(new.points().iter().rev().copied()).collect();
    let mut area = 0.0;
    let mut before = ring[ring.len() - 1].vec();
    for p in ring {
        let p = p.vec();
        area += (before.x + p.x) * (before.y - p.y);
        before = p;
    }
    area.abs()
}

impl<'a> Optimizer<'a> {
    pub fn new(world: &'a World, node: NodeId, effort: Effort) -> Optimizer<'a> {
        Optimizer {
            world,
            node,
            kinds: Kinds::ANY,
            filter: None,
            clearance: None,
            effort,
            keep: None,
            area: None,
        }
    }

    /// Changes the line for the better. False if there was nothing to do. The line is no longer
    /// linked to tracks on the board.
    pub fn run(&self, line: &mut Line) -> bool {
        line.links.clear();
        let has_arcs = !line.chain.arcs().is_empty();
        let effort = &self.effort;
        let mut any = effort.only_obtuse && self.fix_corners(line);
        if effort.merge && !has_arcs {
            any |= self.merge(line);
        }
        if effort.merge_obtuse && !has_arcs {
            any |= self.merge_obtuse(line);
        }
        if effort.merge_in_line {
            any |= merge_in_line(&mut line.chain);
        }
        if effort.smart_pads && !has_arcs {
            any |= self.smart_pads(line);
        }
        if effort.fanout && !has_arcs {
            any |= self.clean_fanout(line);
        }
        any
    }

    fn is_free(&self, line: &Line, way: &Chain) -> bool {
        let line = line.along(way.clone());
        let search =
            Search { filter: self.filter, clearance: self.clearance, ..Search::any(self.kinds) };
        self.world.line_hit(self.node, &line, &search).is_none()
    }

    /// Whether `new` may take the place of the sides from corner `start` to `end`.
    fn is_allowed(&self, (start, end): (usize, usize), chain: &Chain, new: &Chain) -> bool {
        self.keeps_point(start, end, chain, new)
            && self.stays_in_area(start, end, chain, new)
            && (!self.effort.only_obtuse || is_obtuse_way(start, end, chain, new))
    }

    fn keeps_point(&self, start: usize, end: usize, chain: &Chain, new: &Chain) -> bool {
        let Some(p) = self.keep else { return true };
        let is_on = |s: Segment| s.distance_sq_to(p) <= 1;
        !(start..end).any(|i| is_on(chain.side(i))) || new.iter().any(is_on)
    }

    fn stays_in_area(&self, start: usize, end: usize, chain: &Chain, new: &Chain) -> bool {
        let Some(area) = self.area else { return true };
        let p = chain.points();
        match (area.contains(p[start]), area.contains(p[end])) {
            (true, true) => true,
            (false, true) if start + 1 < p.len() && area.contains(p[start + 1]) => {
                is_parallel(&new.side(0), &chain.side(start))
            }
            (true, false) if area.contains(p[end - 1]) => {
                is_parallel(&new.last_side(), &chain.side(end - 1))
            }
            _ => false,
        }
    }

    fn merge(&self, line: &mut Line) -> bool {
        let before = line.chain.sides();
        let Some(mut step) = before.checked_sub(1) else {
            line.chain.tidy();
            return false;
        };
        line.chain.tidy();
        let mut chain = line.chain.clone();
        loop {
            step = step.min(chain.sides().saturating_sub(2));
            if step < 1 {
                break;
            }
            match self.merge_step(line, &chain, step) {
                Some(better) => chain = better,
                None => step -= 1,
            }
        }
        line.chain = chain;
        line.chain.sides() < before
    }

    /// Tries to replace `step + 1` sides by a simple way.
    fn merge_step(&self, line: &Line, chain: &Chain, step: usize) -> Option<Chain> {
        if line.chain.sides() < 2 {
            return None;
        }
        let cost = corner_cost(chain);
        for i in 0..chain.sides().saturating_sub(step) {
            if chain.is_arc_side(i) || chain.is_arc_side(i + step) {
                continue;
            }
            let (a, b) = (chain.side(i).a, chain.side(i + step).b);
            let ways = [false, true].map(|diagonal| {
                let way = Dir::NONE.trace(a, b, diagonal, self.effort.corners);
                if !self.is_free(line, &way) || !self.is_allowed((i, i + step + 1), chain, &way) {
                    return None;
                }
                let mut new = chain.clone();
                new.replace(i, i + step, &way);
                new.tidy();
                Some((corner_cost(&new), new))
            });
            let costs = ways.each_ref().map(|w| w.as_ref().map_or(i32::MAX, |w| w.0));
            let [straight, diagonal] = ways;
            let best = if costs[0] < cost && costs[0] < costs[1] {
                straight
            } else if costs[1] < cost {
                diagonal
            } else {
                None
            };
            if let Some((_, new)) = best {
                return Some(new);
            }
        }
        None
    }

    fn merge_obtuse(&self, line: &mut Line) -> bool {
        let before = line.chain.sides();
        let Some(mut step) = line.chain.len().checked_sub(3) else { return false };
        let mut chain = line.chain.clone();
        loop {
            let sides = chain.sides();
            step = step.min(sides.saturating_sub(2));
            if step < 2 {
                break;
            }
            let shorter = (0..sides - step).find_map(|i| {
                let (a, b) = (chain.side(i), chain.side(i + step));
                if !Dir::along(&a).is_obtuse(Dir::along(&b)) {
                    return None;
                }
                let p = a.lines_meet(&b)?;
                let (x, y) = (seg(a.a, p), seg(p, b.b));
                let is_better = Dir::along(&x).is_obtuse(Dir::along(&y))
                    && self.is_free(line, &Chain::from([a.a, p, b.b]));
                is_better.then_some((i, p))
            });
            match shorter {
                Some((i, p)) => chain.replace_with_point(i + 1, i + step, p),
                None if step <= 2 => break,
                None => step -= 1,
            }
        }
        line.chain = chain;
        line.chain.sides() < before
    }

    // Pads

    fn pad_or_via(&self, layer: i16, net: Net, p: Pt) -> Option<ItemId> {
        let joint = self.world.joint(self.node, p, layer, net)?;
        let is_it = |&&id: &&ItemId| self.world.kind(id).any_of(Kinds::VIA.or(Kinds::SOLID));
        joint.links.iter().find(is_it).copied()
    }

    fn smart_pads(&self, line: &mut Line) -> bool {
        if line.chain.len() < 3 {
            return false;
        }
        let pad = |p| self.pad_or_via(line.layer(), line.net, p);
        let (start, end) = (pad(line.chain.first()), pad(line.chain.last()));
        let used = start.and_then(|pad| self.smart_pad(line, pad, false, 3));
        if let Some(pad) = end {
            let last = line.chain.len() as i32 - 1 - used.unwrap_or(0) as i32;
            self.smart_pad(line, pad, true, last);
        }
        line.chain.tidy();
        true
    }

    /// Finds the best way out of a pad at one end of the line. Returns up to which corner the line
    /// has changed.
    fn smart_pad(&self, line: &mut Line, pad: ItemId, at_end: bool, last: i32) -> Option<usize> {
        let pad = self.world.item(pad);
        if pad.is_via() || pad.traits.off_center {
            return None;
        }
        let exits = exits(pad, line.width);
        let chain = if at_end { line.chain.reversed() } else { line.chain.clone() };
        let points = chain.points();
        let own_length = chain.length();
        let last = last.min(3).min(points.len() as i32 - 1);
        let mut ways: Vec<(usize, i64, Chain)> = Vec::new();
        for i in 1..=last.max(0) as usize {
            let first = Shape::Track { line: seg(points[0], points[i]), width: 0 };
            if !pad.shape.touches(&first, line.width / 2) {
                continue;
            }
            for exit in &exits {
                let out = Dir::along(&exit.last_side());
                for diagonal in [true, false] {
                    let way =
                        Dir::NONE.trace(exit.last(), points[i], diagonal, CornerMode::Mitered45);
                    if way.sides() == 0
                        || is_one_of(out.turn(Dir::along(&way.side(0))), NOT_OBTUSE)
                        || exit.length() > own_length
                    {
                        continue;
                    }
                    let mut new = exit.clone();
                    new.append(&way);
                    for &p in &points[i + 1..] {
                        new.push(p);
                    }
                    if count_corners(&new, NOT_OBTUSE) == 0 {
                        let new = if at_end { new.reversed() } else { new };
                        ways.push((i, exit.length(), new.tidied()));
                    }
                }
            }
        }
        let mut least = corner_cost(&line.chain);
        let mut longest = 0;
        let mut best = None;
        for (i, exit, way) in ways {
            let cost = corner_cost(&way);
            // Checked first, because finding out whether the way is free takes longer.
            let is_better = cost < least || (cost == least && exit > longest);
            if is_better && self.is_free(line, &way) {
                longest = longest.max(exit);
                least = cost;
                best = Some((i, way));
            }
        }
        let (i, way) = best?;
        line.chain = way;
        Some(i)
    }

    /// Goes straight between a pad or via and the next one if they are close to each other.
    fn clean_fanout(&self, line: &mut Line) -> bool {
        if line.chain.len() < 3 {
            return false;
        }
        let (start, end) = (line.chain.first(), line.chain.last());
        let pad = |p| self.pad_or_via(line.layer(), line.net, p).is_some();
        let is_short = line.chain.length() < line.width as i64 * 10;
        if !is_short || !pad(start) || !(pad(end) || line.via.is_some()) {
            return false;
        }
        for diagonal in [false, true] {
            let way = Dir::NONE.trace(start, end, diagonal, self.effort.corners);
            if self.is_free(line, &way) {
                line.chain = way;
                return true;
            }
        }
        false
    }

    // Corners after dragging

    fn fix_corners(&self, line: &mut Line) -> bool {
        if line.chain.sides() == 0 {
            return false;
        }
        let point = self.keep.unwrap_or(line.chain.last());
        let Some(at) = line.chain.find(point).filter(|&i| i > 0) else { return false };
        let chain = &line.chain;
        if chain.is_arc_side(at - 1) || chain.is_arc_side(at) {
            return false;
        }
        if at + 1 >= chain.len() {
            return self.fix_corner(line, at - 1);
        }
        let turn = Dir::along(&chain.side(at - 1)).turn(Dir::along(&chain.side(at)));
        if turn != Turn::Straight {
            return self.fix_corner(line, at);
        }
        let mut any = self.fix_corner(line, at - 1);
        line.chain.split(point, false);
        if let Some(at) = line.chain.find(point)
            && at > 0
            && at + 1 < line.chain.len()
        {
            any |= self.fix_corner(line, at + 1);
        }
        any
    }

    /// Replaces a corner that is not obtuse by the way that stays closest to it.
    fn fix_corner(&self, line: &mut Line, at: usize) -> bool {
        let chain = &line.chain;
        if at == 0 || at + 1 >= chain.len() || chain.is_arc_side(at - 1) || chain.is_arc_side(at) {
            return false;
        }
        let (s, t) = (chain.side(at - 1), chain.side(at));
        let turn = Dir::along(&s).turn(Dir::along(&t));
        if !matches!(turn, Turn::Right | Turn::Acute | Turn::Back)
            || self.area.is_some_and(|area| !area.contains(chain.points()[at]))
        {
            return false;
        }
        let ways = [false, true].map(|d| Dir::NONE.trace(s.a, t.b, d, CornerMode::Mitered45));
        let mut best: Option<(f64, Chain)> = None;
        for way in ways.into_iter().filter(|w| w.sides() >= 1 && self.is_free(line, w)) {
            let area = area_between([s.a, s.b, t.b], &way);
            if best.as_ref().is_none_or(|b| area < b.0) {
                best = Some((area, way));
            }
        }
        let Some((_, way)) = best else { return false };
        line.chain.replace(at - 1, at, &way);
        line.chain.tidy();
        true
    }
}

/// Whether there is no sharper corner than an obtuse one in the new part and at its ends.
fn is_obtuse_way(start: usize, end: usize, chain: &Chain, new: &Chain) -> bool {
    let is_fine = |a: Segment, b: Segment| {
        matches!(Dir::along(&a).turn(Dir::along(&b)), Turn::Obtuse | Turn::Straight)
    };
    let n = new.sides();
    n < 1
        || (1..n).all(|i| is_fine(new.side(i - 1), new.side(i)))
            && (start == 0 || is_fine(chain.side(start - 1), new.side(0)))
            && (end >= chain.sides() || is_fine(new.last_side(), chain.side(end)))
}

fn merge_in_line(chain: &mut Chain) -> bool {
    let before = chain.sides();
    let mut i = 0;
    while i + 1 < chain.sides() {
        let (a, b) = (chain.side(i), chain.side(i + 1));
        if a.a != a.b && b.a != b.b && a.in_line(&b) && !chain.on_arc(i + 1) {
            chain.remove(i + 1);
        }
        i += 1;
    }
    chain.sides() < before
}

/// The ways from the center of a pad to where a track can start to turn.
fn exits(pad: &Item, width: Nm) -> Vec<Chain> {
    match &pad.shape {
        Shape::Circle { center, radius } => {
            let reach = pt((*radius as f64 * SQRT_2) as Nm, 0);
            let end = |i: i32| *center + rotated(reach, -45.0 * i as f64);
            (0..8).map(|i| Chain::from([*center, end(i)])).collect()
        }
        Shape::Rect(r) => {
            let (w, h) = r.size();
            rect_exits(r.min, w as Nm, h as Nm, width)
        }
        Shape::Track { line, width: w } => {
            let half = pt(w / 2, w / 2);
            let r = Rect::of([line.a - half, line.b + half]);
            let (w, h) = r.size();
            rect_exits(r.min, w as Nm, h as Nm, width)
        }
        Shape::Polygon(ring) => {
            let (w, h) = Rect::of(ring.iter().copied()).size();
            let reach = pt((w.max(h) / 2 + 5) as Nm, 0);
            let outline = Chain::ring(ring.iter().copied());
            let exit = |i: i32| {
                let end = pad.pos + rotated(reach, -45.0 * i as f64);
                let (_, p) = *outline.meets(&seg(pad.pos, end)).first()?;
                Some(Chain::from([pad.pos, p]))
            };
            (0..8).filter_map(exit).collect()
        }
        _ => Vec::new(),
    }
}

fn rect_exits(corner: Pt, w: Nm, h: Nm, width: Nm) -> Vec<Chain> {
    let c = corner + pt(w / 2, h / 2);
    let across = pt(w / 2 + width, 0);
    let down = pt(0, h / 2 + width);
    let mut exits: Vec<Chain> =
        [c + across, c - across, c + down, c - down].map(|p| Chain::from([c, p])).to_vec();
    if (w - h).abs() < 2 {
        // KiCad rejects the diagonal ways out of square pads.
        return exits;
    }
    let l = width + w.min(h) / 2;
    let (right, left) = (pt(l, l), pt(-l, l));
    let to = c + pt((w - h).max(0) / 2, (h - w).max(0) / 2);
    let back = c - pt((w - h).max(0) / 2, (h - w).max(0) / 2);
    let diagonal = if w >= h {
        [(to, right), (to, pt(l, -l)), (back, left), (back, pt(-l, -l))]
    } else {
        [(to, right), (back, pt(l, -l)), (to, left), (back, pt(-l, -l))]
    };
    exits.extend(diagonal.map(|(p, by)| Chain::from([c, p, p + by])));
    exits
}
