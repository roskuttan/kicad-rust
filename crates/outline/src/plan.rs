//! A drawing of a case, or of the board itself: which of its lines are closed, which of them is
//! the board, and which are holes in it.

use crate::dxf::{Lines, Stroke, lines};
use crate::fit;
use crate::form::Kind;
use crate::found::form_of;
use crate::inset::inset;
use crate::path::{Path, Piece};
use ecad_geom::{Arc, MM, Nm, Pt, Rect, Vec2, pt};
use ecad_poly::{Ring, edges, ring_area, ring_contains};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Ends this near to each other meet, in millimetres.
const NEAR: f64 = 0.02;
/// Gaps up to this are closed if nothing else is near.
const GAP: f64 = 0.5;
/// Larger ones cannot be drawn on a board.
const MOST: f64 = 2000.0;
/// What is this much of the area around it is no hole.
const WALL: f64 = 0.75;
/// Room between a board and the wall of its case.
const PLAY: Nm = MM / 2;
/// Layers with such names are for the board.
const NAMES: [&str; 7] = ["edge", "outline", "contour", "board", "pcb", "platine", "umriss"];

/// Units that drawings come in, with their size in millimetres.
pub const UNITS: [(&str, f64); 6] =
    [("mm", 1.0), ("cm", 10.0), ("m", 1000.0), ("in", 25.4), ("mil", 0.0254), ("ft", 304.8)];

/// A closed line of a drawing.
#[derive(Clone, Debug)]
pub struct Loop {
    pub path: Path,
    pub ring: Ring,
    /// In square millimetres.
    pub area: f64,
    pub layer: String,
    /// The next larger one around it.
    pub inside: Option<usize>,
    /// Those that touch each other have the same number.
    group: usize,
}

/// All closed lines of a drawing. They keep their places to each other, around 0.
#[derive(Clone, Debug)]
pub struct Drawing {
    lines: Lines,
    /// Millimetres for one unit of the drawing.
    pub unit: f64,
    /// Whether the drawing doesn't say in which unit it is, or cannot mean it.
    pub is_guess: bool,
    /// The largest first.
    pub loops: Vec<Loop>,
    /// Lines that close nothing, and so are left out.
    pub open: usize,
    /// Gaps that were closed.
    pub mended: usize,
}

/// A piece between two places where lines meet.
struct Link {
    piece: Piece,
    layer: u32,
    ends: [usize; 2],
}

fn ends_of(piece: &Piece) -> Option<[Pt; 2]> {
    match piece {
        Piece::Line(a, b) => Some([*a, *b]),
        Piece::Arc(a) => Some([a.start, a.end]),
        Piece::Circle(..) => None,
    }
}

fn between(piece: &Piece, [a, b]: [Pt; 2]) -> Piece {
    match piece {
        Piece::Arc(old) => Piece::Arc(Arc { start: a, mid: old.mid, end: b }),
        _ => Piece::Line(a, b),
    }
}

fn length_of(piece: &Piece) -> f64 {
    match piece {
        Piece::Line(a, b) => a.distance(*b),
        // Enough to tell which way it leaves.
        Piece::Arc(a) => a.start.distance(a.mid) + a.mid.distance(a.end),
        Piece::Circle(_, r) => f64::from(*r),
    }
}

/// Where a piece is after this many nanometres from its start.
fn along(piece: &Piece, far: f64) -> Vec2 {
    match piece {
        Piece::Arc(a) => {
            let (s, m, e) = (a.start.vec(), a.mid.vec(), a.end.vec());
            let Some((c, r)) = fit::circle(s, m, e) else { return s + (e - s).scaled(0.001) };
            let way = (m - s).cross(e - s).signum();
            let (sin, cos) = (way * far / r).sin_cos();
            let from = s - c;
            c + Vec2::new(from.x * cos - from.y * sin, from.x * sin + from.y * cos)
        }
        Piece::Line(a, b) => {
            let way = b.vec() - a.vec();
            a.vec() + way.scaled(far / way.length().max(1.0))
        }
        Piece::Circle(c, _) => c.vec(),
    }
}

fn reversed(piece: &Piece) -> Piece {
    match *piece {
        Piece::Line(a, b) => Piece::Line(b, a),
        Piece::Arc(a) => Piece::Arc(Arc { start: a.end, mid: a.mid, end: a.start }),
        circle => circle,
    }
}

/// Joins ends that are near to each other. Gives the number of each end's place.
fn meet(ends: &[Pt]) -> Vec<usize> {
    let near = NEAR * f64::from(MM);
    let cell = |p: Pt| ((f64::from(p.x) / near).floor() as i64, (f64::from(p.y) / near).floor() as i64);
    let mut places: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut of = Vec::with_capacity(ends.len());
    for (i, p) in ends.iter().enumerate() {
        let (x, y) = cell(*p);
        let around = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (x + dx, y + dy)));
        let known = around.filter_map(|c| places.get(&c)).flatten().copied();
        let nearest = known.min_by(|a, b| ends[*a].distance(*p).total_cmp(&ends[*b].distance(*p)));
        let place = nearest.filter(|n| ends[*n].distance(*p) <= near).unwrap_or(i);
        if place == i {
            places.entry((x, y)).or_default().push(i);
        }
        of.push(place);
    }
    of
}

/// Joins ends that nothing else ends at, each with the nearest one if that is mutual. Gives how
/// many gaps that closed.
fn mend(links: &mut [Link], at: &[Pt]) -> usize {
    let mut count: HashMap<usize, usize> = HashMap::new();
    links.iter().flat_map(|l| l.ends).for_each(|e| *count.entry(e).or_default() += 1);
    let mut loose: Vec<usize> = count.iter().filter(|c| *c.1 == 1).map(|c| *c.0).collect();
    loose.sort_unstable();
    // A drawing with this many is one of something else.
    if loose.len() > 2000 {
        return 0;
    }
    let nearest = |i: usize| {
        let others = loose.iter().copied().filter(|o| *o != i);
        others.map(|o| (at[o].distance(at[i]), o)).min_by(|a, b| a.0.total_cmp(&b.0))
    };
    let mut joined: HashMap<usize, usize> = HashMap::new();
    for &i in &loose {
        let Some((far, o)) = nearest(i).filter(|n| n.0 <= GAP * f64::from(MM)) else { continue };
        let is_short = links.iter().any(|l| l.ends == [i, o] || l.ends == [o, i]);
        if o > i && far > 0.0 && !is_short && nearest(o).is_some_and(|n| n.1 == i) {
            joined.insert(o, i);
        }
    }
    for end in links.iter_mut().flat_map(|l| &mut l.ends) {
        *end = joined.get(end).copied().unwrap_or(*end);
    }
    joined.len()
}

/// Follows the lines around each area that they enclose. The links come twice, once in each
/// direction: `2 * i` and `2 * i + 1`. Gives the turns and which one each belongs to.
fn faces(links: &[Link], pieces: &[Piece]) -> (Vec<Vec<usize>>, Vec<usize>) {
    let half = |h: usize| if h.is_multiple_of(2) { pieces[h / 2] } else { reversed(&pieces[h / 2]) };
    let mut out: BTreeMap<usize, Vec<(f64, usize)>> = BTreeMap::new();
    for h in 0..2 * links.len() {
        out.entry(links[h / 2].ends[h % 2]).or_default().push((0.0, h));
    }
    for all in out.values_mut() {
        // So near to the place where they meet that no arc bends into another one.
        let short = all.iter().map(|a| length_of(&pieces[a.1 / 2])).fold(f64::MAX, f64::min);
        let far = (short / 4.0).min(50_000.0);
        for (angle, h) in all.iter_mut() {
            let piece = half(*h);
            let start = ends_of(&piece).map_or(Vec2::default(), |e| e[0].vec());
            let way = along(&piece, far) - start;
            *angle = way.y.atan2(way.x);
        }
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let next = |h: usize| {
        let back = h ^ 1;
        let all = &out[&links[back / 2].ends[back % 2]];
        let i = all.iter().position(|a| a.1 == back).unwrap_or(0);
        all[(i + all.len() - 1) % all.len()].1
    };
    let (mut turns, mut of) = (Vec::new(), vec![usize::MAX; 2 * links.len()]);
    for first in 0..of.len() {
        if of[first] != usize::MAX {
            continue;
        }
        let (mut turn, mut h) = (Vec::new(), first);
        while of[h] == usize::MAX {
            of[h] = turns.len();
            turn.push(h);
            h = next(h);
        }
        turns.push(turn);
    }
    (turns, of)
}

/// A point within a ring.
fn inner(ring: &Ring) -> Option<Pt> {
    let r = Rect::of(ring.iter().copied());
    let candidates = (1..8).filter_map(|i| {
        let y = i64::from(r.min.y) + r.size().1 * i / 8;
        // Never through a corner.
        let y = y as f64 + 0.5;
        let mut all: Vec<f64> = edges(ring)
            .filter(|e| (f64::from(e.a.y) > y) != (f64::from(e.b.y) > y))
            .map(|e| {
                let (a, b) = (e.a.vec(), e.b.vec());
                a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x)
            })
            .collect();
        all.sort_by(f64::total_cmp);
        let spans = all.chunks_exact(2).map(|s| (s[1] - s[0], pt(((s[0] + s[1]) / 2.0) as Nm, y as Nm)));
        spans.max_by(|a, b| a.0.total_cmp(&b.0))
    });
    candidates.max_by(|a, b| a.0.total_cmp(&b.0)).map(|c| c.1)
}

impl Drawing {
    pub fn read(bytes: &[u8]) -> Result<Drawing, String> {
        let lines = lines(bytes)?;
        if lines.strokes.is_empty() {
            return Err("The drawing has no lines".into());
        }
        let said = lines.unit.unwrap_or(1.0);
        let is_guess = lines.unit.is_none();
        // As large as a board can be, or a case that it goes into.
        let fits = |d: &Drawing| (3.0..1200.0).contains(&d.size());
        let own = Drawing::with(lines.clone(), said).map(|d| Drawing { is_guess, ..d });
        let mut others = [1.0, 25.4, 0.0254];
        if let Ok(d) = &own {
            let is_small = is_guess && lines.is_metric == Some(false) && d.size() < 20.0;
            if d.loops.is_empty() || fits(d) && !is_small {
                return own;
            }
            if is_small {
                others = [25.4, 1.0, 1000.0];
            }
        }
        for unit in others.into_iter().filter(|u| *u != said) {
            if let Ok(other) = Drawing::with(lines.clone(), unit)
                && fits(&other)
            {
                return Ok(Drawing { is_guess: true, ..other });
            }
        }
        own
    }

    /// The same drawing, if one of its units is this many millimetres.
    pub fn in_unit(&self, unit: f64) -> Result<Drawing, String> {
        Drawing::with(self.lines.clone(), unit)
    }

    /// The longer side of its largest line, in millimetres.
    fn size(&self) -> f64 {
        let r = self.loops.first().map_or(Rect::EMPTY, |l| l.path.bounds());
        let (w, h) = if r.is_empty() { (0, 0) } else { r.size() };
        w.max(h) as f64 / f64::from(MM)
    }

    fn with(lines: Lines, unit: f64) -> Result<Drawing, String> {
        let (middle, size) = bounds(&lines);
        if size * unit > MOST {
            return Err(format!("The drawing is {:.0} m large", size * unit / 1000.0));
        }
        let mut layers: Vec<&str> = lines.strokes.iter().map(|s| s.1.as_str()).collect();
        layers.sort_unstable();
        layers.dedup();
        let mm = unit * f64::from(MM);
        // Boards count downwards.
        let at = |p: Vec2| Vec2::new((p.x - middle.x) * mm, (middle.y - p.y) * mm).round();
        let mut whole = Vec::new();
        let mut parts = Vec::new();
        for (stroke, layer) in &lines.strokes {
            let layer = layers.binary_search(&layer.as_str()).unwrap_or(0) as u32;
            match stroke {
                Stroke::Line(a, b) => parts.push((Piece::Line(at(*a), at(*b)), layer)),
                Stroke::Circle(c, r) => whole.push((Path::circle(at(*c), (r * mm) as Nm), layer)),
                Stroke::Arc(c, r, from, over) => {
                    let on = |a: f64| at(*c + Vec2::new(a.cos(), a.sin()).scaled(*r));
                    let [start, mid, end] = [0.0, 0.5, 1.0].map(|k| on(from + over * k));
                    if over.abs() > 6.28 {
                        whole.push((Path::circle(at(*c), (r * mm) as Nm), layer));
                    } else {
                        parts.push((Piece::Arc(Arc { start, mid, end }), layer));
                    }
                }
                Stroke::Curve(points) => {
                    let mut points: Vec<Pt> = points.iter().map(|p| at(*p)).collect();
                    points.dedup();
                    parts.extend(fit::pieces(&points, true).into_iter().map(|p| (p, layer)));
                }
            }
        }
        let (mut loops, open, mended) = Drawing::close(parts, whole.len());
        // Circles by themselves, each once.
        let mut known = BTreeSet::new();
        for (i, (path, layer)) in whole.into_iter().enumerate() {
            let [Piece::Circle(c, r)] = path.0[..] else { continue };
            let near = |v: Nm| v / (MM / 100);
            if r > 0 && known.insert((near(c.x), near(c.y), near(r))) {
                loops.push((path, layer, i));
            }
        }
        let mut loops: Vec<Loop> = loops
            .into_iter()
            .map(|(path, layer, group)| {
                let ring = path.ring();
                let area = ring_area(&ring).abs() / f64::from(MM) / f64::from(MM);
                let layer = layers.get(layer as usize).unwrap_or(&"").to_string();
                Loop { path, ring, area, layer, inside: None, group }
            })
            .filter(|l| l.area > 1e-3)
            .collect();
        loops.sort_by(|a, b| b.area.total_cmp(&a.area));
        // What is drawn twice is one, and a line by itself was followed on both of its sides.
        let place = |l: &Loop| Rect::of(l.ring.iter().copied());
        let mut known: HashMap<[Nm; 4], Vec<f64>> = HashMap::new();
        loops.retain(|l| {
            let r = place(l);
            let near = |v: Nm| v / (MM / 100);
            let areas = known.entry([r.min.x, r.min.y, r.max.x, r.max.y].map(near)).or_default();
            let is_new = !areas.iter().any(|a| (a - l.area).abs() < 1e-3 * a);
            areas.push(l.area);
            is_new
        });
        let boxes: Vec<Rect> = loops.iter().map(place).collect();
        for i in 0..loops.len() {
            let Some(p) = inner(&loops[i].ring) else { continue };
            // Those before it are larger, and the last of them is the nearest around.
            let is_around = |o: &usize| boxes[*o].contains(p) && ring_contains(&loops[*o].ring, p);
            loops[i].inside = (0..i).rev().find(is_around);
        }
        drop(layers);
        Ok(Drawing { lines, unit, is_guess: false, loops, open, mended })
    }

    /// Finds the closed lines among pieces. Their numbers begin after `first`. Gives how many
    /// pieces are left, and how many gaps were closed.
    fn close(parts: Vec<(Piece, u32)>, first: usize) -> (Vec<(Path, u32, usize)>, usize, usize) {
        let parts: Vec<_> = parts.into_iter().filter(|p| length_of(&p.0) > 1000.0).collect();
        let ends: Vec<Pt> = parts.iter().filter_map(|p| ends_of(&p.0)).flatten().collect();
        let places = meet(&ends);
        let mut links: Vec<Link> = Vec::with_capacity(parts.len());
        let mut known = HashMap::new();
        for (i, (piece, layer)) in parts.into_iter().enumerate() {
            let link = [places[2 * i], places[2 * i + 1]];
            let short = link[0] == link[1] && !matches!(piece, Piece::Arc(_));
            // Only once, in whichever direction.
            let key = (link[0].min(link[1]), link[0].max(link[1]));
            let mid = match piece {
                Piece::Arc(a) => a.mid,
                _ => pt(ends[2 * i].x / 2 + ends[2 * i + 1].x / 2, ends[2 * i].y / 2 + ends[2 * i + 1].y / 2),
            };
            let mids: &mut Vec<Pt> = known.entry(key).or_default();
            if short || mids.iter().any(|m| m.distance(mid) < NEAR * f64::from(MM)) {
                continue;
            }
            mids.push(mid);
            links.push(Link { piece, layer, ends: link });
        }
        let count = links.len();
        let mended = mend(&mut links, &ends);
        let pieces = |links: &[Link]| -> Vec<Piece> {
            links.iter().map(|l| between(&l.piece, l.ends.map(|e| ends[e]))).collect()
        };
        // A line with the same area on both of its sides closes nothing.
        let (_, of) = faces(&links, &pieces(&links));
        let mut i = 0;
        links.retain(|_| {
            i += 1;
            of[2 * i - 2] != of[2 * i - 1]
        });
        let drawn = pieces(&links);
        let (turns, of) = faces(&links, &drawn);
        // What touches has the same group.
        let mut group: HashMap<usize, usize> = HashMap::new();
        let mut lead: Vec<usize> = (0..turns.len()).collect();
        fn root(lead: &mut [usize], mut i: usize) -> usize {
            while lead[i] != i {
                lead[i] = lead[lead[i]];
                i = lead[i];
            }
            i
        }
        for (h, turn) in of.iter().enumerate() {
            let place = links[h / 2].ends[h % 2];
            let (a, b) = (root(&mut lead, *turn), *group.entry(place).or_insert(*turn));
            let b = root(&mut lead, b);
            lead[a] = b;
        }
        let mut loops = Vec::new();
        for (i, turn) in turns.iter().enumerate() {
            let group = first + root(&mut lead, i);
            // Cut apart where it comes by the same place twice.
            let mut stack: Vec<usize> = Vec::new();
            for &h in turn {
                stack.push(h);
                let end = links[h / 2].ends[1 - h % 2];
                let from = stack.iter().rposition(|s| links[s / 2].ends[s % 2] == end);
                let Some(from) = from else { continue };
                let cut = stack.split_off(from);
                let half = |h: &usize| if h.is_multiple_of(2) { drawn[h / 2] } else { reversed(&drawn[h / 2]) };
                let path = Path(cut.iter().map(half).collect());
                loops.push((path, links[cut[0] / 2].layer, group));
            }
        }
        (loops, count - links.len(), mended)
    }
}

/// The middle of a drawing and its longer side, in its own units.
fn bounds(lines: &Lines) -> (Vec2, f64) {
    let (mut min, mut max) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
    let mut add = |p: Vec2| {
        min = Vec2::new(min.x.min(p.x), min.y.min(p.y));
        max = Vec2::new(max.x.max(p.x), max.y.max(p.y));
    };
    for (s, _) in &lines.strokes {
        match s {
            Stroke::Line(a, b) => [*a, *b].into_iter().for_each(&mut add),
            Stroke::Curve(all) => all.iter().copied().for_each(&mut add),
            Stroke::Circle(c, r) => {
                [*c + Vec2::new(*r, *r), *c - Vec2::new(*r, *r)].into_iter().for_each(&mut add);
            }
            Stroke::Arc(c, r, from, over) => {
                let on = |k: i32| {
                    let a = from + over * f64::from(k) / 32.0;
                    *c + Vec2::new(a.cos(), a.sin()).scaled(*r)
                };
                (0..=32).map(on).for_each(&mut add);
            }
        }
    }
    let size = max - min;
    ((min + max).scaled(0.5), size.x.max(size.y))
}

/// A drawing with what a person chose in it.
#[derive(Clone, Debug)]
pub struct Plan {
    pub drawing: Drawing,
    /// The line that is the edge of the board.
    pub board: usize,
    /// Lines within the board that are holes.
    pub holes: BTreeSet<usize>,
    /// How much smaller the board is than its line.
    pub gap: Nm,
}

impl Plan {
    /// Chooses the board: on a layer that says so, or what goes into the case, or the largest.
    pub fn read(bytes: &[u8]) -> Result<Plan, String> {
        Plan::of(Drawing::read(bytes)?)
    }

    fn of(drawing: Drawing) -> Result<Plan, String> {
        if drawing.loops.is_empty() {
            return Err("Nothing in the drawing is closed all around".into());
        }
        let is_named = |l: &Loop| {
            let name = l.layer.to_lowercase();
            NAMES.iter().any(|n| name.contains(n))
        };
        let loops = &drawing.loops;
        // The edge of the paper around all is no board.
        let first = usize::from(loops.len() > 1 && is_paper(&loops[0]) && loops[1..].iter().all(|l| l.inside.is_some()));
        let named = loops.iter().position(is_named);
        // A line that is nearly as large as the one around it is the inside of a wall.
        let is_wall = |b: usize| {
            loops.iter().position(|l| {
                l.inside == Some(b) && l.group != loops[b].group && l.area > WALL * loops[b].area
            })
        };
        let inside = if named.is_none() { is_wall(first) } else { None };
        let gap = if inside.is_some() { PLAY } else { 0 };
        let board = named.or(inside).unwrap_or(first);
        let mut new = Plan { drawing, board, holes: BTreeSet::new(), gap };
        new.choose(board);
        Ok(new)
    }

    /// Takes another line as the board. Its holes are the lines within it, but not what is within
    /// those.
    pub fn choose(&mut self, board: usize) {
        let loops = &self.drawing.loops;
        let is_hole = |l: &Loop| l.inside == Some(board) && l.group != loops[board].group;
        self.board = board;
        self.holes = (0..loops.len()).filter(|i| is_hole(&loops[*i])).collect();
    }

    /// Whether a line lies within the board.
    pub fn is_within(&self, line: usize) -> bool {
        let mut at = Some(line);
        while let Some(i) = at {
            at = self.drawing.loops[i].inside;
            if at == Some(self.board) {
                return true;
            }
        }
        false
    }

    /// The same drawing in another unit.
    pub fn in_unit(&self, unit: f64) -> Result<Plan, String> {
        let new = self.drawing.in_unit(unit)?;
        // The same lines, unless some are too small now.
        if new.loops.len() != self.drawing.loops.len() {
            return Ok(Plan { gap: self.gap, ..Plan::of(new)? });
        }
        Ok(Plan { drawing: new, ..self.clone() })
    }

    /// The edge of the board and its holes, with the middle of the board here.
    pub fn paths_at(&self, center: Pt) -> Result<Vec<Path>, String> {
        let by = center - self.center();
        Ok(self.paths()?.iter().map(|p| p.moved(by)).collect())
    }

    /// The edge of the board and its holes, as they lie in the drawing.
    pub fn paths(&self) -> Result<Vec<Path>, String> {
        let line = &self.drawing.loops[self.board];
        let edge = match self.gap {
            ..=0 => Some(line.path.clone()),
            gap => inset(&line.path, gap),
        };
        let mut paths = vec![edge.ok_or("The gap leaves nothing")?];
        paths.extend(self.holes.iter().map(|h| self.drawing.loops[*h].path.clone()));
        Ok(paths)
    }

    /// The middle of the board in the drawing.
    pub fn center(&self) -> Pt {
        crate::found::middle(&self.drawing.loops[self.board].path.bounds())
    }
}

/// Whether this is a sheet of paper: a rectangle in one of the usual sizes.
fn is_paper(line: &Loop) -> bool {
    let is_plain = form_of(&line.ring, None).is_some_and(|f| f.kind() == Kind::Rectangle);
    let (w, h) = Rect::of(line.ring.iter().copied()).size();
    let mm = |v: i64| v as f64 / f64::from(MM);
    let (long, short) = (mm(w.max(h)), mm(w.min(h)));
    let sizes = [(297.0, 210.0), (420.0, 297.0), (594.0, 420.0), (841.0, 594.0), (1189.0, 841.0), (279.4, 215.9), (431.8, 279.4)];
    is_plain && sizes.iter().any(|(l, s)| (long - l).abs() < 1.5 && (short - s).abs() < 1.5)
}
