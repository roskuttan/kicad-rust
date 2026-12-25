//! The ways a line can take after a part of it has moved: the moved part in its new place, and
//! what joins it to the parts that stay.

use crate::bent::is_straight;
use crate::dir::Dir;
use crate::seg::{Line as _, between, cross, dot, seg};
use ecad_geom::{Nm, Pt};
use ecad_poly::Segment;

/// What moves of a line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Part {
    /// The first and the last side that move, if any do.
    pub sides: Option<(usize, usize)>,
    /// Whether the ends of the line move along. If an end does, so do all sides up to it that
    /// belong to `sides`.
    pub ends: [bool; 2],
}

/// How new corners may look.
#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub width: Nm,
    /// Only level and upright.
    pub is_square: bool,
    /// How far a line goes straight on from each end before it turns, to get away from a pad or to
    /// leave room for others beside it.
    pub stubs: [[Nm; 4]; 2],
    /// Sides before the first number and from the second one on can't change.
    pub free: (usize, usize),
    /// How many sides next to the moved ones may go away.
    pub depth: usize,
}

/// A line that the side before the moved part, or the one after it, should be on, so that it keeps
/// its distance from another line. A point on it, and its direction.
pub type Guide = (Pt, Pt);

#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    pub points: Vec<Pt>,
    /// Its length, and more for corners that are too sharp. The least is best.
    pub cost: f64,
}

/// A start of a line that ends on the line of the moved part.
#[derive(Clone, Debug)]
struct Lead {
    points: Vec<Pt>,
    /// For its corners.
    cost: f64,
    is_good: bool,
}

/// The direction of a side. One that is nearly level, upright or diagonal is so exactly, so that
/// rounding does not add up.
fn heading(s: &Segment) -> Pt {
    const OFF: i64 = 3;
    let exact = Dir::along(s).vector();
    let off = cross(between(Pt::default(), exact), between(s.a, s.b)).abs();
    if off <= OFF { exact } else { s.b - s.a }
}

fn long(v: Pt) -> (i64, i64) {
    (v.x as i64, v.y as i64)
}

fn cosine(a: Pt, b: Pt) -> f64 {
    dot(long(a), long(b)) as f64 / (a.vec().length() * b.vec().length())
}

fn is_ahead(from: Pt, to: Pt, dir: Pt) -> bool {
    dot(between(from, to), long(dir)) > 0
}

fn meet(a: Pt, u: Pt, b: Pt, v: Pt) -> Option<Pt> {
    let is_parallel = cosine(u, v).abs() > 0.9999;
    if is_parallel { None } else { seg(a, a + u).lines_meet(&seg(b, b + v)) }
}

/// Turns up to this one are what people want: 45 degrees.
const BLUNT: f64 = 0.70;
const SQUARE: f64 = -0.02;
const SHARP: f64 = -0.72;

struct Joiner<'a> {
    style: &'a Style,
    /// The line up to the first side that moves, and the direction of that side.
    rest: &'a [Pt],
    dir: Pt,
    /// A point on the line of the moved side, before and after.
    old_at: Pt,
    at: Pt,
    /// Sides before this one can't change.
    free: usize,
    stubs: [Nm; 4],
    guide: Option<Guide>,
}

impl Joiner<'_> {
    /// What a corner costs. One that is no sharper than what was there before is fine.
    fn corner(&self, from: Pt, to: Pt, old: f64) -> Option<(f64, bool)> {
        let turn = cosine(from, to);
        let width = self.style.width as f64;
        match turn {
            t if t > 0.9999 => Some((0.0, true)),
            t if t >= BLUNT || t >= old - 0.01 && t > SHARP => Some((width / 2.0, true)),
            t if t >= SQUARE => Some((width * 8.0, self.style.is_square)),
            t if t > SHARP => Some((width * 40.0, false)),
            _ => None,
        }
    }

    fn side(&self, i: usize) -> Pt {
        heading(&seg(self.rest[i], self.rest[i + 1]))
    }

    /// Follows the old line up to a corner, then goes over the given points. Sides from `gone` on
    /// are no longer part of it. Only the last one should change, others cost their length.
    fn lead(&self, corner: usize, gone: usize, then: &[Pt]) -> Option<Lead> {
        let last = self.rest.len() - 1;
        let mut points = self.rest[..=corner].to_vec();
        let mut dirs = Vec::new();
        if corner > 0 {
            dirs.push(self.side(corner - 1));
        }
        for &p in then {
            let from = points[points.len() - 1];
            if p == from {
                continue;
            }
            dirs.push(heading(&seg(from, p)));
            points.push(p);
        }
        dirs.push(self.dir);
        let old = match corner {
            _ if last == 0 => 1.0,
            // The corner that the moved side has always had.
            _ if corner + 1 >= last => cosine(self.side(last - 1), self.dir),
            0 => 1.0,
            _ => cosine(self.side(corner - 1), self.side(corner)),
        };
        let cost = length(self.rest.get(gone..last).unwrap_or_default());
        let mut lead = Lead { points, cost, is_good: true };
        for d in dirs.windows(2) {
            let (cost, is_good) = self.corner(d[0], d[1], old)?;
            lead.cost += cost;
            lead.is_good &= is_good;
        }
        Some(lead)
    }

    /// The directions that lead to the moved side at a good angle.
    fn jogs(&self) -> impl Iterator<Item = Pt> + '_ {
        let is_square = self.style.is_square;
        Dir::all().filter(move |d| !is_square || !d.is_diagonal()).map(Dir::vector).filter(
            move |&d| {
                let c = cosine(d, self.dir);
                if is_square { c.abs() < 0.1 } else { (0.38..0.93).contains(&c) }
            },
        )
    }

    fn is_there(&self, p: Pt) -> bool {
        seg(self.at, self.at + self.dir).line_distance(p) <= 1
    }

    fn jogs_from(&self, corner: usize, out: &mut Vec<Lead>) {
        let from = self.rest[corner];
        if self.is_there(from) {
            out.extend(self.lead(corner, corner, &[]));
            return;
        }
        for jog in self.jogs() {
            let on = |p: Pt| meet(p, jog, self.at, self.dir).filter(|&x| is_ahead(p, x, jog));
            out.extend(on(from).and_then(|x| self.lead(corner, corner, &[x])));
            if self.rest.len() > 1 {
                continue;
            }
            // Straight away from the pad first.
            for stub in self.stubs.iter().filter(|&&s| s > 0) {
                let v = self.dir.vec().scaled(*stub as f64 / self.dir.vec().length());
                let p = (from.vec() + v).round();
                out.extend(on(p).and_then(|x| self.lead(corner, corner, &[p, x])));
            }
        }
    }

    /// Along the guide, from where the line meets it.
    fn guided_from(&self, corner: usize, out: &mut Vec<Lead>) {
        let Some((on, along)) = self.guide else { return };
        let (from, last) = (self.rest[corner], self.rest.len() - 1);
        let (dir, gone) =
            if corner < last { (self.side(corner), corner + 1) } else { (self.dir, corner) };
        if (corner < last || last == 0)
            && let Some(turn) = meet(from, dir, on, along)
            && let Some(x) = meet(on, along, self.at, self.dir)
            && is_ahead(from, turn, dir)
        {
            out.extend(self.lead(corner, gone, &[turn, x]));
        }
    }

    fn leads(&self) -> Vec<Lead> {
        let mut out = Vec::new();
        let last = self.rest.len() - 1;
        self.jogs_from(last, &mut out);
        self.guided_from(last, &mut out);
        for i in (self.free..last).rev() {
            if last - i > 2 && (last - i > self.style.depth || out.iter().any(|l| l.is_good)) {
                break;
            }
            let (from, dir) = (self.rest[i], self.side(i));
            // Straight on, or not as far as before.
            if let Some(x) = meet(from, dir, self.at, self.dir)
                && is_ahead(from, x, dir)
            {
                out.extend(self.lead(i, i + 1, &[x]));
            }
            // The side between this one and the moved one stays as long as it was.
            if i + 2 == last
                && let Some(old) = meet(from, dir, self.old_at, self.dir)
                && let Some(new) = meet(from, dir, self.at, self.dir)
            {
                let jog = self.side(i + 1);
                let through = self.rest[i + 1] + (new - old);
                if let Some(x) = meet(through, jog, self.at, self.dir)
                    && is_ahead(from, through, dir)
                    && is_ahead(through, x, jog)
                {
                    out.extend(self.lead(i, i + 1, &[through, x]));
                }
            }
            self.jogs_from(i, &mut out);
            self.guided_from(i, &mut out);
        }
        out
    }
}

fn length(points: &[Pt]) -> f64 {
    points.windows(2).map(|w| (w[1] - w[0]).vec().length()).sum()
}

pub fn straightened(points: Vec<Pt>) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::with_capacity(points.len());
    for p in points {
        if out.last() == Some(&p) {
            continue;
        }
        while out.len() > 1 && is_straight(out[out.len() - 2], out[out.len() - 1], p) {
            out.pop();
        }
        out.push(p);
    }
    out
}

fn reversed(points: &[Pt]) -> Vec<Pt> {
    points.iter().rev().copied().collect()
}

/// All good ways for a line along `points`, of which a part has moved by some distance. The best
/// ones come first.
pub fn ways(
    points: &[Pt],
    part: &Part,
    by: Pt,
    style: &Style,
    guides: [Option<Guide>; 2],
) -> Vec<Way> {
    let mut out: Vec<Way> = Vec::new();
    let mut add = |points: Vec<Pt>, corners: f64| {
        let points = straightened(points);
        if points.len() > 1 && out.iter().all(|w| w.points != points) {
            let cost = length(&points) + corners;
            out.push(Way { points, cost });
        }
    };
    match part.sides {
        _ if part.ends == [true; 2] => add(points.iter().map(|&p| p + by).collect(), 0.0),
        Some(sides) => {
            if !slide(points, sides, part.ends, by, style, guides, &mut add) {
                bridge(points, sides, part.ends, by, style, &mut add);
            }
        }
        None if part.ends[0] => {
            let last = points.len() - 1;
            let (from, to) = style.free;
            let sides = last;
            let free = (sides.saturating_sub(to), sides.saturating_sub(from));
            let [a, b] = style.stubs;
            let style = Style { free, stubs: [b, a], ..*style };
            follow(&reversed(points), by, &style, &mut |p, cost| add(reversed(&p), cost));
        }
        None => follow(points, by, style, &mut add),
    }
    out.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    out
}

/// The sides `first..=last` have moved.
fn slide(
    points: &[Pt],
    (first, last): (usize, usize),
    ends: [bool; 2],
    by: Pt,
    style: &Style,
    guides: [Option<Guide>; 2],
    add: &mut impl FnMut(Vec<Pt>, f64),
) -> bool {
    let n = points.len();
    let mut found = false;
    // An outer side that has no room any more goes away.
    let runs = (0..=last - first).flat_map(|gone| {
        (0..=gone).map(move |a| (first + a, last - (gone - a))).filter(|(a, b)| a <= b)
    });
    for (first, last) in runs {
        let leads = |points: &[Pt], first: usize, end: usize, free: usize| {
            let (moves, stubs, guide) = (ends[end], style.stubs[end], guides[end]);
            let at = points[first];
            if moves && first == 0 {
                return vec![Lead { points: vec![at + by], cost: 0.0, is_good: true }];
            }
            let rest = &points[..=first];
            let dir = heading(&seg(at, points[first + 1]));
            let free = free.min(first);
            Joiner { style, rest, dir, old_at: at, at: at + by, free, stubs, guide }.leads()
        };
        let front = leads(points, first, 0, style.free.0);
        let turned = reversed(points);
        let free = (n - 1).saturating_sub(style.free.1);
        let back = leads(&turned, n - 2 - last, 1, free);
        let dirs = [first, last].map(|i| heading(&seg(points[i], points[i + 1])));
        // The corners between the moved sides.
        let between: Vec<Pt> = points[first + 1..=last].iter().map(|&p| p + by).collect();
        for a in &front {
            for b in &back {
                let (x, y) = (a.points[a.points.len() - 1], b.points[b.points.len() - 1]);
                let (to, from) = match (between.first(), between.last()) {
                    (Some(&p), Some(&q)) => (p, q),
                    _ => (y, x),
                };
                let mut all = a.points.clone();
                if is_ahead(x, to, dirs[0]) && is_ahead(from, y, dirs[1]) {
                    all.extend(&between);
                } else if between.is_empty()
                    && let Some(corner) = shortcut(&a.points, &b.points)
                {
                    // Nothing is left of the moved side.
                    all.pop();
                    all.push(corner);
                    all.extend(b.points.iter().rev().skip(1));
                    add(all, a.cost + b.cost);
                    found = true;
                    continue;
                } else {
                    continue;
                }
                all.extend(b.points.iter().rev());
                add(all, a.cost + b.cost);
                found = true;
            }
        }
        if found {
            break;
        }
    }
    found
}

/// Moves the sides as they are, and joins them to where they were with any corners. For when there
/// is no better way.
fn bridge(
    points: &[Pt],
    (first, last): (usize, usize),
    ends: [bool; 2],
    by: Pt,
    style: &Style,
    add: &mut impl FnMut(Vec<Pt>, f64),
) {
    let mode = match style.is_square {
        true => crate::dir::CornerMode::Mitered90,
        false => crate::dir::CornerMode::Mitered45,
    };
    let n = points.len() - 1;
    let starts = [Some(first), first.checked_sub(1).filter(|&i| i >= style.free.0)];
    let stops = [Some(last + 1), Some(last + 2).filter(|&i| i <= style.free.1)];
    let moved: Vec<Pt> = points[first..=last + 1].iter().map(|&p| p + by).collect();
    let joined = |from: Pt, to: Pt| {
        [false, true].map(|d| Dir::NONE.trace(from, to, d, mode).points().to_vec())
    };
    let whole = |i: usize| ends[0] && first == 0 && i == 0;
    let is_whole = |i: usize| ends[1] && last + 1 == n && i == n;
    for start in starts.into_iter().flatten() {
        for stop in stops.into_iter().flatten() {
            let before = match whole(start) {
                true => [vec![moved[0]], Vec::new()],
                false => joined(points[start], moved[0]),
            };
            let after = match is_whole(stop) {
                true => [vec![moved[moved.len() - 1]], Vec::new()],
                false => joined(moved[moved.len() - 1], points[stop]),
            };
            for a in before.iter().filter(|a| !a.is_empty()) {
                for b in after.iter().filter(|b| !b.is_empty()) {
                    let mut all = points[..start].to_vec();
                    all.extend(a);
                    all.extend(&moved[1..]);
                    all.extend(&b[1..]);
                    all.extend(&points[stop + 1..]);
                    all.dedup();
                    let sides: Vec<Pt> = all.windows(2).map(|w| w[1] - w[0]).collect();
                    let turns = sides.windows(2).map(|w| match cosine(w[0], w[1]) {
                        t if t >= BLUNT => 0.5,
                        t if t >= SQUARE => 8.0,
                        t if t > SHARP => 40.0,
                        _ => f64::INFINITY,
                    });
                    let cost = turns.sum::<f64>() * style.width as f64;
                    if cost.is_finite() {
                        add(all, cost);
                    }
                }
            }
        }
    }
}

/// Where the last sides of two leads cross, if they turn by at most a right angle there.
fn shortcut(a: &[Pt], b: &[Pt]) -> Option<Pt> {
    let last = |p: &[Pt]| Some(seg(*p.get(p.len().checked_sub(2)?)?, *p.last()?));
    let (a, b) = (last(a)?, last(b)?);
    let at = a.meet(&b)?;
    (cosine(a.b - a.a, b.a - b.b) >= SQUARE).then_some(at)
}

/// Only the last point has moved.
fn follow(points: &[Pt], by: Pt, style: &Style, add: &mut impl FnMut(Vec<Pt>, f64)) {
    let last = points.len() - 1;
    let to = points[last] + by;
    if by == Pt::default() {
        return add(points.to_vec(), 0.0);
    }
    if style.free.1 >= last && last > 0 {
        slide(points, (last - 1, last - 1), [false, true], by, style, [None; 2], add);
    }
    let first = style.free.0.max(last.saturating_sub(style.depth.max(2) + 1));
    let mode = match style.is_square {
        true => crate::dir::CornerMode::Mitered90,
        false => crate::dir::CornerMode::Mitered45,
    };
    for i in first..last.max(first + 1) {
        if i > last {
            break;
        }
        for diagonal in [false, true] {
            let trace = Dir::NONE.trace(points[i], to, diagonal, mode);
            let mut all = points[..i].to_vec();
            all.extend(trace.points());
            // From the last side that stays.
            let from = i.saturating_sub(1);
            let sides: Vec<Pt> =
                all[from..].windows(2).map(|w| heading(&seg(w[0], w[1]))).collect();
            let old = match i {
                0 => 1.0,
                _ if i < last => {
                    let side = |i: usize| heading(&seg(points[i], points[i + 1]));
                    cosine(side(i - 1), side(i))
                }
                _ => 1.0,
            };
            let width = style.width as f64;
            let cost = sides.windows(2).enumerate().map(|(k, w)| match cosine(w[0], w[1]) {
                t if t > 0.9999 => 0.0,
                t if t >= BLUNT || (k == 0 && t >= old - 0.01 && t > SHARP) => width / 2.0,
                t if t >= SQUARE => width * 8.0,
                t if t > SHARP => width * 40.0,
                _ => f64::INFINITY,
            });
            let is_on = i < last && {
                let first = trace.points().get(1).copied().unwrap_or(to);
                cosine(first - points[i], points[i + 1] - points[i]) > 0.9999
            };
            let gone = points.get(i + is_on as usize..last).unwrap_or_default();
            let cost: f64 = cost.sum::<f64>() + length(gone);
            if cost.is_finite() {
                add(all, cost);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    fn style(sides: usize) -> Style {
        Style { width: 10, is_square: false, stubs: [[0; 4]; 2], free: (0, sides), depth: 2 }
    }

    fn best(points: &[(Nm, Nm)], sides: (usize, usize), by: (Nm, Nm)) -> Vec<(Nm, Nm)> {
        let points: Vec<Pt> = points.iter().map(|&(x, y)| pt(x, y)).collect();
        let part = Part { sides: Some(sides), ends: [false; 2] };
        let ways = ways(&points, &part, pt(by.0, by.1), &style(points.len() - 1), [None; 2]);
        ways[0].points.iter().map(|p| (p.x, p.y)).collect()
    }

    #[test]
    fn side_slides_between_its_neighbours() {
        let line = [(0, 0), (1000, 0), (1500, 500), (3000, 500), (3500, 0), (5000, 0)];
        let up = best(&line, (2, 2), (0, 200));
        assert_eq!(up, [(0, 0), (1000, 0), (1700, 700), (2800, 700), (3500, 0), (5000, 0)]);
        // Not moved, and moved until it is in line with the rest.
        assert_eq!(best(&line, (2, 2), (0, 0)), line);
        assert_eq!(best(&line, (2, 2), (0, -500)), [(0, 0), (5000, 0)]);
        let over = best(&line, (2, 2), (0, -600));
        assert_eq!(over, [(0, 0), (1000, 0), (1100, -100), (3400, -100), (3500, 0), (5000, 0)]);
    }

    #[test]
    fn straight_line_gets_jogs() {
        let moved = best(&[(0, 0), (5000, 0)], (0, 0), (0, 300));
        assert_eq!(moved, [(0, 0), (300, 300), (4700, 300), (5000, 0)]);
        // No room for the moved side, so only the crossing of the jogs is left.
        let far = best(&[(0, 0), (5000, 0)], (0, 0), (0, 3000));
        assert_eq!(far, [(0, 0), (2500, 2500), (5000, 0)]);
    }

    #[test]
    fn jogs_keep_to_a_guide() {
        let points = [pt(0, 0), pt(5000, 0)];
        let part = Part { sides: Some((0, 0)), ends: [false; 2] };
        let guides = [Some((pt(500, 0), pt(1, 1))), Some((pt(4500, 0), pt(-1, 1)))];
        let found = ways(&points, &part, pt(0, 300), &style(1), guides);
        let guided = [pt(0, 0), pt(500, 0), pt(800, 300), pt(4200, 300), pt(4500, 0), pt(5000, 0)];
        assert!(found.iter().any(|w| w.points == guided), "{found:?}");
    }

    #[test]
    fn corner_keeps_its_chamfer() {
        let line = [(0, 0), (3000, 0), (3400, 400), (3400, 5000)];
        // Out: the chamfer grows. In: it moves along.
        let out = best(&line, (2, 2), (300, 0));
        assert_eq!(out, [(0, 0), (3000, 0), (3700, 700), (3700, 5000 - 300), (3400, 5000)]);
        let inside = best(&line, (2, 2), (-600, 0));
        assert_eq!(inside, [(0, 0), (2400, 0), (2800, 400), (2800, 4400), (3400, 5000)]);
    }

    #[test]
    fn corner_moves_as_a_whole() {
        let line = [(0, 0), (1000, 0), (2000, 1000), (2000, 3000), (1000, 4000), (0, 4000)];
        let moved = best(&line, (1, 2), (200, 0));
        assert_eq!(moved[1..4], [(1200, 0), (2200, 1000), (2200, 2800)]);
    }

    #[test]
    fn short_side_goes_far() {
        let points = [pt(0, 0), pt(1000, 0)];
        let part = Part { sides: Some((0, 0)), ends: [false, true] };
        let ways = ways(&points, &part, pt(0, 2000), &style(1), [None; 2]);
        assert!(!ways.is_empty());
        for w in ways {
            assert_eq!(w.points[0], pt(0, 0));
            assert_eq!(w.points[w.points.len() - 1], pt(1000, 2000), "{w:?}");
        }
    }

    #[test]
    fn end_moves_with_its_side() {
        let points = [pt(0, 0), pt(1000, 0), pt(2000, 1000), pt(2000, 3000)];
        let part = Part { sides: None, ends: [false, true] };
        let found = ways(&points, &part, pt(200, 500), &style(3), [None; 2]);
        assert_eq!(found[0].points, [pt(0, 0), pt(1000, 0), pt(2200, 1200), pt(2200, 3500)]);
        let turned = reversed(&points);
        let part = Part { sides: None, ends: [true, false] };
        let found = ways(&turned, &part, pt(200, 500), &style(3), [None; 2]);
        assert_eq!(
            reversed(&found[0].points),
            [pt(0, 0), pt(1000, 0), pt(2200, 1200), pt(2200, 3500)]
        );
        let both = Part { sides: None, ends: [true; 2] };
        let found = ways(&points, &both, pt(5, 6), &style(3), [None; 2]);
        assert_eq!(found[0].points[0], pt(5, 6));
        assert_eq!(found.len(), 1);
    }
}
