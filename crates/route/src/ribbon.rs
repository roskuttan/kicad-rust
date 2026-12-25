//! Several lines that run side by side, led around things as one wide line. So they bend
//! together, and keep their distance.

use crate::drag::hold_point;
use crate::item::{Item, Kinds, Net, Thing};
use crate::line::Line;
use crate::optimize::{Effort, Optimizer};
use crate::seg::{between, cross, halved, seg};
use crate::settings::Settings;
use crate::slide::{Part, Style, straightened, ways};
use crate::walk::{CLOCKWISE, COUNTERCLOCKWISE, SHORTEST, Status, Walk};
use crate::wide::beside;
use crate::world::{ItemId, NodeId, Search, World};
use ecad_geom::{Nm, Pt, Vec2, pt};
use std::f64::consts::SQRT_2;
use std::time::Instant;

/// One of the lines, as it is on the board.
pub struct Strand<'a> {
    pub points: &'a [Pt],
    /// The sides that move.
    pub sides: (usize, usize),
    /// Sides before the first number and from the second one on can't change.
    pub free: (usize, usize),
    pub line: &'a Line,
}

/// How a line lies in the ribbon. All of it is in the direction of the ribbon.
#[derive(Clone, Debug)]
struct Lie {
    is_turned: bool,
    /// How far to the left of the middle.
    off: f64,
    points: Vec<Pt>,
    /// Its side that is beside the first one of the ribbon.
    first: usize,
    /// A piece of it, for the rules.
    item: Item,
}

#[derive(Clone, Debug)]
pub struct Ribbon {
    lies: Vec<Lie>,
    /// The middle, as it is on the board.
    points: Vec<Pt>,
    part: Part,
    /// How far the outer lines are from the middle.
    half: f64,
    /// All lines go straight on for so long before the ribbon starts to turn, and after it.
    margin: f64,
    line: Line,
}

/// Lines count as parallel, and side by side everywhere, if they are off by no more than this.
const OFF: f64 = 20.0;
/// So many sides next to the moved ones can bend.
const MOST: usize = 4;
/// The tangent of 22.5 degrees. On the outside of a turn by 45 degrees a line needs so much more.
const TURN: f64 = 0.4143;

fn unit(a: Pt, b: Pt) -> Vec2 {
    let v = (b - a).vec();
    v.scaled(1.0 / v.length())
}

/// What a line looks like from the first one.
struct Seen {
    points: Vec<Pt>,
    sides: (usize, usize),
    free: (usize, usize),
    is_turned: bool,
}

impl Seen {
    fn new(strand: &Strand, along: Vec2) -> Seen {
        let mut points = strand.points.to_vec();
        let ((a, b), (from, to)) = (strand.sides, strand.free);
        if unit(points[a], points[a + 1]).dot(along) >= 0.0 {
            return Seen { points, sides: (a, b), free: (from, to), is_turned: false };
        }
        points.reverse();
        let n = points.len() - 1;
        Seen { points, sides: (n - 1 - b, n - 1 - a), free: (n - to, n - from), is_turned: true }
    }

    /// How far to the left of a side of another line one of its own is, if it is parallel.
    fn off(&self, side: usize, other: &Seen, at: usize) -> Option<f64> {
        let (a, b) = (other.points[at], other.points[at + 1]);
        let (c, d) = (self.points[side], self.points[side + 1]);
        let u = unit(a, b);
        let [x, y] = [c, d].map(|p| u.cross(p.vec() - a.vec()));
        ((x - y).abs() < OFF && u.dot(unit(c, d)) > 0.9).then_some((x + y) / 2.0)
    }
}

impl Ribbon {
    /// None if the lines don't run side by side where they move.
    pub fn of(strands: &[Strand]) -> Option<Ribbon> {
        let first = strands.first()?;
        let (a, b) = first.sides;
        let along = unit(first.points[a], first.points[a + 1]);
        let seen: Vec<Seen> = strands.iter().map(|s| Seen::new(s, along)).collect();
        let own = &seen[0];
        let count = b - a;
        if strands
            .iter()
            .any(|s| s.sides.1 - s.sides.0 != count || s.line.layers != first.line.layers)
        {
            return None;
        }
        let offs: Option<Vec<f64>> = seen.iter().map(|s| s.off(s.sides.0, own, a)).collect();
        let offs = offs?;
        // `at` counts from the first side that moves.
        let is_beside = |at: isize| {
            seen.iter().zip(&offs).all(|(s, off)| {
                let place = |s: &Seen| {
                    let side = s.sides.0.checked_add_signed(at)?;
                    (s.free.0..s.free.1).contains(&side).then_some(side)
                };
                let (Some(i), Some(j)) = (place(s), place(own)) else { return false };
                s.off(i, own, j).is_some_and(|o| (o - off).abs() < OFF)
            })
        };
        if !(0..=count).all(|i| is_beside(i as isize)) {
            return None;
        }
        let mut before = (1..=MOST).take_while(|&i| is_beside(-(i as isize))).count();
        let mut after = (1..=MOST).take_while(|&i| is_beside((count + i) as isize)).count();

        let (low, high) =
            offs.iter().fold((0.0f64, 0.0f64), |(low, high), &o| (low.min(o), high.max(o)));
        // Rounded so that what is parallel to the moved side stays where it is.
        let step = if along.x.abs().min(along.y.abs()) < 0.01 { 1.0 } else { SQRT_2 };
        let middle = ((low + high) / 2.0 * step).round() / step;
        let margin = (high - low) / 2.0 * TURN + 100.0;
        // Where all of them are side by side on an outer side, seen along that of the first one.
        let range = |at: isize| {
            let side = |s: &Seen| s.sides.0.wrapping_add_signed(at);
            let from = own.points[side(own)];
            let u = unit(from, own.points[side(own) + 1]);
            let ends =
                |s: &Seen| [side(s), side(s) + 1].map(|i| u.dot(s.points[i].vec() - from.vec()));
            let start = seen.iter().map(|s| ends(s)[0]).fold(f64::NEG_INFINITY, f64::max);
            let end = seen.iter().map(|s| ends(s)[1]).fold(f64::INFINITY, f64::min);
            (from.vec(), u, start, end)
        };
        loop {
            let outer = [-(before as isize), (count + after) as isize].map(range);
            let is_one = before + count + after == 0;
            let has_room = |(_, _, start, end): (Vec2, Vec2, f64, f64)| {
                end - start > if is_one { 4.0 } else { 2.0 } * margin
            };
            match outer.map(has_room) {
                [true, true] => {}
                [false, _] if before > 0 => {
                    before -= 1;
                    continue;
                }
                [_, false] if after > 0 => {
                    after -= 1;
                    continue;
                }
                _ => return None,
            }
            let [(p, u, start, _), (q, v, _, end)] = outer;
            let place = |p: Vec2, u: Vec2, at: f64| {
                Vec2 { x: p.x + u.x * at - u.y * middle, y: p.y + u.y * at + u.x * middle }.round()
            };
            // The corners are those of a line beside the first one.
            let corners = &own.points[own.sides.0 - before..=own.sides.1 + after + 1];
            let mut points = match middle.abs() < 1.0 {
                true => corners.to_vec(),
                false => beside(corners, middle)?,
            };
            if points.len() != corners.len() {
                return None;
            }
            let last = points.len() - 1;
            points[0] = place(p, u, start);
            points[last] = place(q, v, end);
            let lies = seen.iter().zip(&offs).zip(strands).map(|((s, off), strand)| Lie {
                is_turned: s.is_turned,
                off: off - middle,
                points: s.points.clone(),
                first: s.sides.0 - before,
                item: strand.line.as_item(),
            });
            let width = strands.iter().map(|s| s.line.width).max()?;
            let line = Line {
                width: (high - low).ceil() as Nm + width,
                net: Net::NONE,
                links: Vec::new(),
                via: None,
                ..first.line.clone()
            };
            return Some(Ribbon {
                lies: lies.collect(),
                points,
                part: Part { sides: Some((before, before + count)), ends: [false; 2] },
                half: (high - low) / 2.0,
                margin,
                line,
            });
        }
    }

    /// The corners of all lines after the moved part has gone as far as this, on short ways around
    /// things of some kinds, but as near as possible to `grab`. The best ones come first.
    pub fn around(
        &self,
        world: &World,
        node: NodeId,
        (grab, by): (Pt, Pt),
        kinds: Kinds,
        settings: &Settings,
        until: Option<Instant>,
    ) -> Vec<Vec<Vec<Pt>>> {
        /// Only so many of the ways without anything around are led around things.
        const FIRST: usize = 3;
        let clearance = |thing: &Thing, _: &Thing| {
            let search = Search { with_epsilon: false, ..Search::default() };
            // Something of a net of its own can touch one of the lines, but not the others.
            let bounds = thing.shape(self.line.layer()).bounds();
            let is_left = self.has_on_left(halved(bounds.min + bounds.max));
            let needs = self.lies.iter().map(|l| {
                let inside = if is_left { self.half - l.off } else { self.half + l.off };
                let clearance = world.clearance(thing, &(&l.item).into(), &search);
                if clearance < 0 { clearance } else { (clearance - inside as Nm).max(0) }
            });
            needs.max()
        };
        let counts = |_: ItemId, t: &Thing| t.kind().any_of(kinds);
        let search =
            Search { filter: Some(&counts), clearance: Some(&clearance), ..Search::any(kinds) };
        let is_free = |at: Pt| {
            let dot = self.line.along([at, at + pt(1, 0)].into_iter().collect());
            world.line_hit(node, &dot, &search).is_none()
        };
        let Some(cut) = self.cut(is_free) else { return Vec::new() };
        let style = Style {
            width: self.line.width,
            is_square: !settings.turns_by_45(),
            stubs: [[0; 4]; 2],
            free: (0, cut.points.len() - 1),
            depth: 4,
        };
        let mut walk = Walk::new(world, node, settings.walk_steps, &[SHORTEST]);
        walk.filter = Some(&counts);
        walk.clearance = Some(&clearance);
        walk.with_same_net = true;
        walk.until = until;
        walk.largest_group = 200;
        let effort = Effort {
            merge: true,
            merge_in_line: true,
            corners: settings.corners,
            ..Effort::default()
        };
        let mut optimizer = Optimizer::new(world, node, effort);
        optimizer.filter = Some(&counts);
        optimizer.clearance = Some(&clearance);

        let mut out: Vec<(f64, Vec<Pt>)> = Vec::new();
        let straight = ways(&cut.points, &cut.part, by, &style, [None; 2]);
        for sides in [&[SHORTEST][..], &[CLOCKWISE, COUNTERCLOCKWISE]] {
            walk.ways = [0, 1, 2].map(|w| sides.contains(&w));
            for way in straight.iter().take(FIRST) {
                let line = self.line.along(way.points.iter().copied().collect());
                for found in walk.route(&line) {
                    if found.status != Status::Done {
                        continue;
                    }
                    let mut line = found.line;
                    let hold = hold_point(&line.chain, grab);
                    line.chain.split(hold, false);
                    optimizer.keep = Some(hold);
                    optimizer.run(&mut line);
                    let points = line.chain.points().to_vec();
                    if let Some(cost) = self.cost(&cut, &points)
                        && out.iter().all(|o| o.1 != points)
                    {
                        out.push((cost, points));
                    }
                }
            }
            if !out.is_empty() {
                break;
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.iter().filter_map(|o| self.split(&cut, &o.1)).collect()
    }

    /// Whether a point is on the left of the ribbon, as it is on the board.
    fn has_on_left(&self, p: Pt) -> bool {
        let sides = self.points.windows(2).map(|w| seg(w[0], w[1]));
        let near = sides.min_by_key(|s| s.distance_sq_to(p));
        near.is_some_and(|s| cross(between(s.a, s.b), between(s.a, p)) > 0)
    }

    /// The part that has room as one wide line. At its ends the lines may come from things that
    /// they fit between, but the wide line does not.
    fn cut(&self, is_free: impl Fn(Pt) -> bool) -> Option<Cut> {
        let (a, b) = self.part.sides?;
        let sides = self.points.len() - 1;
        let turned: Vec<Pt> = self.points.iter().rev().copied().collect();
        let step = self.line.width as f64 / 4.0;
        // The side and the point from where on there is room. It is not beyond the middle of what
        // moves.
        let find = |points: &[Pt], last: usize| {
            let mut found = None;
            for i in 0..=last {
                let (from, u) = (points[i].vec(), unit(points[i], points[i + 1]));
                let long = points[i].distance(points[i + 1]);
                let most = if i == last { long / 2.0 } else { long } - self.margin;
                for n in 0.. {
                    let at = n as f64 * step;
                    if at > most.max(0.0) {
                        break;
                    }
                    let p = (from + u.scaled(at)).round();
                    let is_free = is_free(p);
                    if !is_free {
                        found = None;
                    } else if found.is_none() && at >= self.margin {
                        found = Some((i, p, (p.vec() - u.scaled(self.margin)).round()));
                    }
                }
            }
            found
        };
        let (before, start, begin) = find(&self.points, a)?;
        let (after, end, finish) = find(&turned, sides - 1 - b)?;
        let mut points = vec![start];
        points.extend(&self.points[before + 1..sides - after]);
        points.push(end);
        Some(Cut {
            part: Part { sides: Some((a - before, b - before)), ends: [false; 2] },
            points,
            before,
            after,
            ends: [begin, finish],
        })
    }

    /// How long the ribbon is, and more for sharp corners. None if it turns back somewhere.
    fn cost(&self, cut: &Cut, points: &[Pt]) -> Option<f64> {
        let mut whole = vec![cut.ends[0]];
        whole.extend(points);
        whole.push(cut.ends[1]);
        let mut cost: f64 = whole.windows(2).map(|w| (w[1] - w[0]).vec().length()).sum();
        for w in whole.windows(3) {
            let turn = unit(w[0], w[1]).dot(unit(w[1], w[2]));
            if turn < -0.02 {
                return None;
            }
            let part = if turn > 0.9999 {
                0.0
            } else if turn > 0.7 {
                0.25
            } else {
                2.0
            };
            cost += part * self.line.width as f64;
        }
        Some(cost)
    }

    /// The single lines of a ribbon that goes this way.
    fn split(&self, cut: &Cut, way: &[Pt]) -> Option<Vec<Vec<Pt>>> {
        let mut whole = vec![cut.ends[0]];
        whole.extend(way);
        whole.push(cut.ends[1]);
        let sides = self.points.len() - 1;
        let lines = self.lies.iter().map(|lie| {
            let strand = beside(&whole, lie.off)?;
            let inner = strand.get(1..strand.len() - 1)?;
            let before = &lie.points[..=lie.first + cut.before];
            let after = &lie.points[lie.first + sides - cut.after..];
            let points: Vec<Pt> = before.iter().chain(inner).chain(after).copied().collect();
            let mut points = straightened(points);
            if lie.is_turned {
                points.reverse();
            }
            Some(points)
        });
        lines.collect()
    }
}

/// The middle part of a ribbon.
struct Cut {
    points: Vec<Pt>,
    part: Part,
    /// So many sides are left out before it and after it.
    before: usize,
    after: usize,
    /// It is reached from here, straight on, and left to there.
    ends: [Pt; 2],
}
