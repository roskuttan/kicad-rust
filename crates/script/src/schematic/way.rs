//! Finds ways for wires: level and upright, around parts, and without touching other nets.

use super::STEP;
use super::part::extent;
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_schematic::Design;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

/// Prices, where ten is one step.
const BEND: u32 = 30;
const CROSSING: u32 = 40;
/// For each step inside a part or along its edge, and between its pins.
const INSIDE: u32 = 300;
const BESIDE: u32 = 30;
/// For leaving or reaching a pin from the side.
const SIDEWAYS: u32 = 60;
/// How far a way may lead around at first, in steps.
const AROUND: Nm = 12 * STEP;

/// A place, and the way out of the part if it is a pin.
type End = (Pt, Option<Pt>);

pub(super) fn on(line: [Pt; 2], p: Pt) -> bool {
    let [a, b] = line;
    let across = (b.x as i64 - a.x as i64) * (p.y as i64 - a.y as i64)
        - (b.y as i64 - a.y as i64) * (p.x as i64 - a.x as i64);
    across == 0
        && (a.x.min(b.x)..=a.x.max(b.x)).contains(&p.x)
        && (a.y.min(b.y)..=a.y.max(b.y)).contains(&p.y)
}

fn is_power(design: &Design, part: usize) -> bool {
    design.parts[part].reference.starts_with('#')
}

/// What a new wire must not touch.
struct Others {
    /// By their y and by their x.
    points: [HashMap<Nm, Vec<Nm>>; 2],
    /// Level lines by their y, upright ones by their x, with where they begin and end.
    lines: [HashMap<Nm, Vec<(Nm, Nm)>>; 2],
    slanted: Vec<[Pt; 2]>,
    /// Parts, by themselves and with their pins.
    bodies: Vec<[Rect; 2]>,
}

impl Others {
    /// Everything on a sheet that is not connected to one of these places.
    fn new(design: &Design, sheet: usize, ends: [Pt; 2]) -> Others {
        let page = design.page(sheet);
        let lines: Vec<[Pt; 2]> = page.lines.iter().map(|l| [l.from, l.to]).collect();
        let pins = design.sheets[sheet].parts.clone().flat_map(|i| design.pins(&design.parts[i]));
        let mut points: HashSet<Pt> = pins.map(|p| p.at).collect();
        points.extend(page.sheets.iter().flat_map(|s| &s.pins).map(|p| p.at));
        points.extend(page.labels.iter().map(|l| l.at));
        points.extend(page.no_connects.iter().map(|m| m.at));
        points.extend(page.bus_entries.iter().flat_map(|e| [e.from, e.to]));
        let dots: HashSet<Pt> = page.junctions.iter().map(|j| j.at).collect();

        let mut own: HashSet<Pt> = ends.into();
        let mut is_own = vec![false; lines.len()];
        loop {
            let before = own.len();
            for (l, mine) in lines.iter().zip(&mut is_own).filter(|(_, m)| !**m) {
                let joined = l.iter().any(|p| own.contains(p))
                    || own.iter().any(|&p| {
                        (dots.contains(&p) || ends.contains(&p) || points.contains(&p)) && on(*l, p)
                    });
                if joined {
                    *mine = true;
                    own.extend(l);
                    own.extend(points.iter().chain(&dots).filter(|&&p| on(*l, p)));
                }
            }
            if own.len() == before {
                break;
            }
        }
        let mut o = Others {
            points: Default::default(),
            lines: Default::default(),
            slanted: Vec::new(),
            bodies: Vec::new(),
        };
        let line_ends = lines.iter().zip(&is_own).filter(|(_, m)| !**m).flat_map(|(l, _)| *l);
        for p in points.iter().copied().chain(line_ends).filter(|p| !own.contains(p)) {
            o.points[0].entry(p.y).or_default().push(p.x);
            o.points[1].entry(p.x).or_default().push(p.y);
        }
        for ([a, b], _) in lines.iter().zip(&is_own).filter(|(_, m)| !**m) {
            if a.y == b.y {
                o.lines[0].entry(a.y).or_default().push((a.x.min(b.x), a.x.max(b.x)));
            } else if a.x == b.x {
                o.lines[1].entry(a.x).or_default().push((a.y.min(b.y), a.y.max(b.y)));
            } else {
                o.slanted.push([*a, *b]);
            }
        }
        let body = |i: usize| match [false, true].map(|pins| extent(design, i, pins)) {
            [_, all] if is_power(design, i) => [Rect::EMPTY, all],
            both => both,
        };
        o.bodies = design.sheets[sheet].parts.clone().map(body).collect();
        o.bodies.extend(page.sheets.iter().map(|s| [Rect::of([s.at, s.at + s.size]); 2]));
        o
    }

    /// Whether a level or upright line would connect to something else.
    fn blocks(&self, a: Pt, b: Pt) -> bool {
        let level = a.y == b.y;
        let (row, from, to) =
            if level { (a.y, a.x.min(b.x), a.x.max(b.x)) } else { (a.x, a.y.min(b.y), a.y.max(b.y)) };
        let k = usize::from(!level);
        self.points[k].get(&row).is_some_and(|all| all.iter().any(|v| (from..=to).contains(v)))
            || self.lines[k].get(&row).is_some_and(|all| all.iter().any(|&(s, e)| s <= to && from <= e))
    }

    /// Whether another line passes here, so that a wire may cross but not end or bend.
    fn passes(&self, p: Pt) -> bool {
        let within = |all: Option<&Vec<(Nm, Nm)>>, v: Nm| {
            all.is_some_and(|l| l.iter().any(|&(s, e)| s <= v && v <= e))
        };
        within(self.lines[0].get(&p.y), p.x)
            || within(self.lines[1].get(&p.x), p.y)
            || self.slanted.iter().any(|&l| on(l, p))
    }
}

/// The corners of a wire from one place to another. `None` if everything is in the way.
pub(super) fn find(design: &Design, sheet: usize, a: End, b: End) -> Option<Vec<Pt>> {
    if a.0 == b.0 {
        return Some(vec![a.0, b.0]);
    }
    let others = Others::new(design, sheet, [a.0, b.0]);
    // A power symbol on a pin takes the way out of it, so the wire goes aside.
    let power = design.sheets[sheet].parts.clone().filter(|&i| is_power(design, i));
    let taken: Vec<Pt> = power.flat_map(|i| design.pins(&design.parts[i])).map(|p| p.at).collect();
    let [a, b] = [a, b].map(|(at, out)| (at, out.filter(|_| !taken.contains(&at))));
    let paper = design.page(sheet).paper.size;
    let mm = |v: f64| ecad_geom::round(v * ecad_geom::MM as f64);
    let ends = Rect::of([a.0, b.0]);
    let paper = Rect::of([pt(0, 0), pt(mm(paper.x), mm(paper.y))]).union(ends);
    // Most ways are short. The whole sheet is searched only if there is none nearby.
    [ends.grown(AROUND), paper].into_iter().find_map(|room| {
        let room = Rect {
            min: pt(room.min.x.max(paper.min.x), room.min.y.max(paper.min.y)),
            max: pt(room.max.x.min(paper.max.x), room.max.y.min(paper.max.y)),
        };
        search(&others, room, a, b)
    })
}

const WAYS: [Pt; 4] = [Pt { x: 1, y: 0 }, Pt { x: 0, y: -1 }, Pt { x: -1, y: 0 }, Pt { x: 0, y: 1 }];

fn search(others: &Others, room: Rect, a: End, b: End) -> Option<Vec<Pt>> {
    let rows = |from: Nm, to: Nm, own: [Nm; 2]| {
        let first = from.div_euclid(STEP) + i32::from(from.rem_euclid(STEP) != 0);
        let mut all: Vec<Nm> = (first..=to.div_euclid(STEP)).map(|k| k * STEP).chain(own).collect();
        all.sort_unstable();
        all.dedup();
        all
    };
    let xs = rows(room.min.x, room.max.x, [a.0.x, b.0.x]);
    let ys = rows(room.min.y, room.max.y, [a.0.y, b.0.y]);
    let (w, h) = (xs.len(), ys.len());
    let mut extra = vec![0; w * h];
    for (r, price, edge) in others.bodies.iter().flat_map(|[body, all]| [(all, BESIDE, 1), (body, INSIDE, 0)])
    {
        let span = |all: &[Nm], from: Nm, to: Nm| {
            all.partition_point(|v| *v < from + edge)..all.partition_point(|v| *v <= to - edge)
        };
        for y in span(&ys, r.min.y, r.max.y) {
            for x in span(&xs, r.min.x, r.max.x) {
                extra[y * w + x] = price.max(extra[y * w + x]);
            }
        }
    }
    let cell = |p: Pt| Some(ys.binary_search(&p.y).ok()? * w + xs.binary_search(&p.x).ok()?);
    let place = |c: usize| pt(xs[c % w], ys[c / w]);
    let (start, goal) = (cell(a.0)?, cell(b.0)?);
    let way_of =
        |out: Option<Pt>| out.and_then(|o| WAYS.iter().position(|d| *d == pt(o.x.signum(), o.y.signum())));
    let (leave, reach) = (way_of(a.1), way_of(b.1).map(|k| (k + 2) % 4));

    let mut best = vec![u32::MAX; w * h * 4];
    let mut from = vec![usize::MAX; w * h * 4];
    let mut open = BinaryHeap::new();
    let left = |c: usize| {
        let d = place(c) - b.0;
        ((d.x.unsigned_abs() as u64 + d.y.unsigned_abs() as u64) * 10 / STEP as u64) as u32
    };
    for d in 0..4 {
        let price = if leave.is_some_and(|l| l != d) { SIDEWAYS } else { 0 };
        best[start * 4 + d] = price;
        open.push(Reverse((price + left(start), start * 4 + d)));
    }
    let mut end = None;
    while let Some(Reverse((guess, state))) = open.pop() {
        let (c, d) = (state / 4, state % 4);
        let price = best[state];
        if guess > price.saturating_add(left(c)) + SIDEWAYS {
            continue;
        }
        if c == goal {
            end = Some(state);
            break;
        }
        let here = place(c);
        let crossed = c != start && others.passes(here);
        for (k, step) in WAYS.iter().enumerate() {
            if k == (d + 2) % 4 || (k != d && (c == start || crossed)) {
                continue;
            }
            let (x, y) = (c % w, c / w);
            let next = match (step.x, step.y) {
                (1, _) if x + 1 < w => c + 1,
                (-1, _) if x > 0 => c - 1,
                (_, 1) if y + 1 < h => c + w,
                (_, -1) if y > 0 => c - w,
                _ => continue,
            };
            let there = place(next);
            if others.blocks(here, there) || (next == goal && others.passes(there) && goal != start) {
                continue;
            }
            let length = (there - here).vec().length();
            let steps = (length * 10.0 / STEP as f64).round() as u32;
            let mut new = price + steps;
            if k != d {
                new += BEND;
            }
            if crossed {
                new += CROSSING;
            }
            new += extra[c].max(extra[next]) * steps.max(1) / 10;
            if next == goal && reach.is_some_and(|r| r != k) {
                new += SIDEWAYS;
            }
            let state_there = next * 4 + k;
            if new < best[state_there] {
                best[state_there] = new;
                from[state_there] = state;
                open.push(Reverse((new + left(next), state_there)));
            }
        }
    }
    let mut state = end?;
    let mut way = vec![b.0];
    while from[state] != usize::MAX {
        let before = from[state];
        if before % 4 != state % 4 || before / 4 == start {
            way.push(place(before / 4));
        }
        state = before;
    }
    way.reverse();
    Some(way)
}
