//! Logos and other parts that are only printed: they get a free place once everything else has one, as
//! they need nothing but room where nobody prints or solders.

use crate::problem::{BACK, FRONT, keep_out_ring};
use crate::wish::{Spot, Wish, wish};
use ecad_board::{Board, EditError, Footprint, Layer, LayerSet, NetId};
use ecad_geom::{Angle, MM, Nm, Pt, Rect, pt};
use ecad_poly::PolySet;
use ecad_sexpr::NodeId;
use ecad_shape::closed::{board_area, courtyard};
use ecad_shape::item::{self, drawing, pad_copper};
use ecad_shape::Shape;
use std::collections::HashSet;

const MAX_ERROR: Nm = 5_000;
/// Between a logo and pads, other prints or the next logo, and from the edge of the board.
const GAP: Nm = 200_000;
const EDGE: Nm = 500_000;
/// Places are looked for in steps of this, or larger ones on boards that would have too many.
const CELL: Nm = 100_000;
const CELLS: f64 = 1_000.0;
/// Where the copper areas are looked at too, which takes longer.
const COARSE: Nm = 500_000;

const COPPER: [Layer; 2] = [Layer::F_CU, Layer::B_CU];
const SILK: [Layer; 2] = [Layer::F_SILK, Layer::B_SILK];
const MASK: [Layer; 2] = [Layer::F_MASK, Layer::B_MASK];
const YARD: [Layer; 2] = [Layer::F_COURTYARD, Layer::B_COURTYARD];

/// What is printed on the front and on the back, as boxes around the part's origin, and whether the
/// solder mask is left out there, so that copper shows.
#[derive(Clone, Copy, Debug, Default)]
struct Print {
    boxes: [Option<Rect>; 2],
    is_open: [bool; 2],
}

fn layers(all: &[Layer]) -> LayerSet {
    LayerSet::of(all)
}

fn has(a: LayerSet, b: LayerSet) -> bool {
    !(a & b).is_empty()
}

fn joined(a: Option<Rect>, b: Rect) -> Option<Rect> {
    if b.is_empty() { a } else { Some(a.map_or(b, |a| a.union(b))) }
}

fn print(f: &Footprint) -> Print {
    let mut out = Print::default();
    for side in [FRONT, BACK] {
        let printed = layers(&[SILK[side], MASK[side]]);
        for s in f.shapes.iter().filter(|s| has(s.layers, printed)) {
            let b = drawing(&s.geometry, s.width, false, MAX_ERROR).iter().fold(Rect::EMPTY, |a, s| a.union(s.bounds()));
            out.boxes[side] = joined(out.boxes[side], b);
            out.is_open[side] |= s.layers.contains(MASK[side]);
        }
        for t in f.texts.iter().filter(|t| t.visible && printed.contains(t.layer)) {
            out.boxes[side] = joined(out.boxes[side], item::text(t, &t.text, MAX_ERROR).bounds());
            out.is_open[side] |= t.layer == MASK[side];
        }
    }
    let at = f.transform.translate;
    out.boxes = out.boxes.map(|b| b.map(|b| Rect { min: b.min - at, max: b.max - at }));
    out
}

/// Around all that is printed of a part.
pub(crate) fn printed(f: &Footprint) -> Rect {
    let at = f.transform.translate;
    let all = print(f).boxes.into_iter().flatten().fold(Rect::EMPTY, Rect::union);
    if all.is_empty() { all } else { Rect { min: all.min + at, max: all.max + at } }
}

/// Whether a part is only a print: it has neither pads nor copper, holes or areas.
pub fn is_art(f: &Footprint) -> bool {
    let real = LayerSet::ALL_COPPER | layers(&[Layer::EDGE]);
    f.pads.is_empty()
        && f.zones.is_empty()
        && !f.shapes.iter().any(|s| has(s.layers, real))
        && !f.texts.iter().any(|t| t.visible && real.contains(t.layer))
        && !printed(f).is_empty()
}

impl Print {
    fn turned(&self, by: Angle) -> Print {
        let turn = |b: Rect| Rect::of([b.min, pt(b.max.x, b.min.y), b.max, pt(b.min.x, b.max.y)].map(|p| p.rotated(by)));
        Print { boxes: self.boxes.map(|b| b.map(turn)), ..*self }
    }

    fn at(&self, at: Pt) -> Print {
        Print { boxes: self.boxes.map(|b| b.map(|b| Rect { min: b.min + at, max: b.max + at })), ..*self }
    }

    fn all(&self) -> Rect {
        self.boxes.iter().flatten().fold(Rect::EMPTY, |a, b| a.union(*b))
    }
}

/// Which places are taken, as a picture of the board that says at once whether a box is free.
struct Map {
    from: Pt,
    cell: Nm,
    size: (usize, usize),
    taken: Vec<bool>,
    /// How many are taken above and left of each corner.
    sums: Vec<u32>,
}

impl Map {
    fn new(area: &PolySet, bounds: &Rect, cell: Nm) -> Map {
        let (w, h) = bounds.size();
        let size = ((w / i64::from(cell)) as usize + 1, (h / i64::from(cell)) as usize + 1);
        let mut out = Map { from: bounds.min, cell, size, taken: Vec::new(), sums: Vec::new() };
        out.taken = (0..size.0 * size.1).map(|i| !area.contains(out.middle(i % size.0, i / size.0))).collect();
        out
    }

    fn middle(&self, x: usize, y: usize) -> Pt {
        self.from + pt(x as Nm * self.cell + self.cell / 2, y as Nm * self.cell + self.cell / 2)
    }

    /// The cells that a box lies on, if it is on the board.
    fn cells(&self, r: &Rect) -> [usize; 4] {
        let at = |v: Nm, from: Nm, most: usize| (((i64::from(v) - i64::from(from)) / i64::from(self.cell)).max(0) as usize).min(most - 1);
        let (w, h) = self.size;
        [at(r.min.x, self.from.x, w), at(r.min.y, self.from.y, h), at(r.max.x, self.from.x, w), at(r.max.y, self.from.y, h)]
    }

    fn take(&mut self, s: &Shape, gap: Nm) {
        let b = s.bounds();
        if b.is_empty() {
            return;
        }
        let half = self.cell / 2;
        let [x0, y0, x1, y1] = self.cells(&b.grown(gap));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = y * self.size.0 + x;
                let here = Rect::of([self.middle(x, y)]).grown(half);
                self.taken[i] = self.taken[i] || s.touches(&Shape::Rect(here), gap);
            }
        }
    }

    fn count(&mut self) {
        let (w, h) = self.size;
        self.sums = vec![0; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0;
            for x in 0..w {
                row += u32::from(self.taken[y * w + x]);
                self.sums[(y + 1) * (w + 1) + x + 1] = self.sums[y * (w + 1) + x + 1] + row;
            }
        }
    }

    fn is_free(&self, r: &Rect, bounds: &Rect) -> bool {
        if !(bounds.contains(r.min) && bounds.contains(r.max)) {
            return false;
        }
        let [x0, y0, x1, y1] = self.cells(r);
        let at = |x: usize, y: usize| self.sums[y * (self.size.0 + 1) + x];
        at(x1 + 1, y1 + 1) + at(x0, y0) == at(x0, y1 + 1) + at(x1 + 1, y0)
    }
}

/// What is free on a board for things that are printed.
struct Free {
    bounds: Rect,
    /// By side, for a print and for one that leaves the mask out.
    maps: [[Map; 2]; 2],
    /// The copper areas on the front and back with their nets.
    poured: [Vec<(NetId, Shape)>; 2],
    /// The net with the most pads, whose copper may well be seen.
    ground: NetId,
}

impl Free {
    fn new(board: &Board, moving: &HashSet<NodeId>) -> Option<Free> {
        let closed = board_area(board, MAX_ERROR);
        let bounds = closed.area.bounds();
        if !closed.is_good || bounds.is_empty() {
            return None;
        }
        let (w, h) = bounds.size();
        let cell = CELL.max(((w as f64 * h as f64).sqrt() / CELLS) as Nm);
        let map = |side: usize, is_open: bool| {
            let mut map = Map::new(&closed.area, &bounds, cell);
            for ring in closed.area.rings() {
                for (i, &a) in ring.iter().enumerate() {
                    map.take(&Shape::track(a, ring[(i + 1) % ring.len()], 0), EDGE);
                }
            }
            let printed = layers(&[SILK[side], MASK[side]]);
            let seen = if is_open { printed | layers(&[COPPER[side]]) } else { printed };
            let others = board.footprints.iter().filter(|f| !moving.contains(&f.node));
            for f in others.clone() {
                let yard = courtyard(f, YARD[side]);
                if yard.is_good && !yard.area.is_empty() {
                    map.take(&Shape::Area(yard.area.into()), 0);
                } else {
                    map.take(&Shape::Rect(crate::labels::body(f)[side]), 0);
                }
                for p in f.pads.iter().filter(|p| p.layers.contains(COPPER[side]) || p.drill.is_some()) {
                    pad_copper(p, p.stack.on(COPPER[side]), MAX_ERROR).iter().for_each(|s| map.take(s, GAP));
                }
            }
            let shapes = others.clone().flat_map(|f| &f.shapes).chain(&board.shapes).filter(|s| has(s.layers, seen));
            shapes.flat_map(|s| drawing(&s.geometry, s.width, false, MAX_ERROR)).for_each(|s| map.take(&s, GAP));
            let texts = others.flat_map(|f| &f.texts).chain(&board.texts).filter(|t| t.visible && seen.contains(t.layer));
            texts.for_each(|t| map.take(&Shape::Rect(item::text(t, &t.text, MAX_ERROR).bounds()), GAP));
            for z in board.zones.iter().filter(|z| z.keepout.is_some_and(|k| k.footprints) && z.layers.contains(COPPER[side])) {
                if let Some(area) = keep_out_ring(z) {
                    map.take(&Shape::Area(area.into()), 0);
                }
            }
            if is_open {
                board.tracks.iter().filter(|t| t.layer == COPPER[side]).for_each(|t| map.take(&Shape::track(t.start, t.end, t.width), GAP));
                board.vias.iter().for_each(|v| map.take(&Shape::Circle { center: v.position, radius: v.size_on(COPPER[side]) / 2 }, GAP));
            }
            map.count();
            map
        };
        let poured = COPPER.map(|layer| {
            let own = ecad_connect::pieces(board).into_iter().filter(|p| p.layer == layer);
            own.map(|p| (p.net, Shape::Area((*p.copper).clone()))).collect()
        });
        let mut pads = vec![0; board.nets.len()];
        board.footprints.iter().flat_map(|f| &f.pads).filter(|p| p.net != NetId::NONE).for_each(|p| pads[p.net.0 as usize] += 1);
        let ground = (0..pads.len()).max_by_key(|&i| pads[i]).map_or(NetId::NONE, |i| NetId(i as u32));
        Some(Free { bounds, maps: [FRONT, BACK].map(|side| [map(side, false), map(side, true)]), poured, ground })
    }

    fn fits(&self, p: &Print) -> bool {
        [FRONT, BACK].into_iter().all(|s| p.boxes[s].is_none_or(|b| self.maps[s][usize::from(p.is_open[s])].is_free(&b, &self.bounds)))
    }

    /// Whether what shows through the open mask is copper of one net at most, and whether of ground.
    fn shows(&self, p: &Print) -> Option<bool> {
        let mut nets = HashSet::new();
        for side in [FRONT, BACK] {
            if let (Some(b), true) = (p.boxes[side], p.is_open[side]) {
                let here = Shape::Rect(b);
                nets.extend(self.poured[side].iter().filter(|(_, s)| s.touches(&here, GAP)).map(|(net, _)| *net));
            }
        }
        (nets.len() <= 1).then(|| nets.iter().all(|&n| n == self.ground))
    }

    /// The best free place for some prints that stay as they lie to each other, as how far they move.
    /// `at_edge` is the edge that they are to be at, in quarter turns, and where along it.
    fn place(&self, prints: &[Print], at_edge: Option<(u8, Option<f64>)>) -> Option<Pt> {
        let all = prints.iter().fold(Rect::EMPTY, |a, p| a.union(p.all()));
        let is_open = prints.iter().any(|p| p.is_open != [false; 2]);
        let step = i64::from(if is_open { COARSE.max(self.maps[0][0].cell) } else { self.maps[0][0].cell });
        let (b, (w, h)) = (self.bounds, all.size());
        let (room_x, room_y) = (b.size().0 - w, b.size().1 - h);
        if room_x < 0 || room_y < 0 {
            return None;
        }
        let mut places: Vec<(i64, i64, i64)> = Vec::new();
        for y in (0..=room_y / step).map(|i| i * step) {
            for x in (0..=room_x / step).map(|i| i * step) {
                // Low and at the right first, as people do it.
                let edges = [room_x - x, y, x, room_y - y];
                let cost = match at_edge {
                    None => edges[0].min(edges[3]).min(edges[1] + step).min(edges[2] + step),
                    Some((quarter, along)) => {
                        let middle = if quarter % 2 == 0 { y + h / 2 } else { x + w / 2 };
                        let off = along.map_or(0, |a| (middle - (a * f64::from(MM)) as i64).abs());
                        edges[usize::from(quarter & 3)] + 4 * off
                    }
                };
                places.push((cost, x, y));
            }
        }
        places.sort_unstable();
        let mut second = None;
        for (_, x, y) in places {
            let by = b.min + pt(x as Nm, y as Nm) - all.min;
            let moved = || prints.iter().map(|p| p.at(by));
            if !moved().all(|p| self.fits(&p)) {
                continue;
            }
            let shown: Option<Vec<bool>> = moved().map(|p| self.shows(&p)).collect();
            match shown {
                Some(all) if all.iter().all(|is_ground| *is_ground) => return Some(by),
                Some(_) => second = second.or(Some(by)),
                None => {}
            }
        }
        second
    }

    fn take(&mut self, p: &Print) {
        for side in [FRONT, BACK] {
            if let Some(b) = p.boxes[side] {
                for map in &mut self.maps[side] {
                    map.take(&Shape::Rect(b), GAP);
                    map.count();
                }
            }
        }
    }
}

/// Prints side by side in lines of so many, around the first one's origin, with how far each one moves.
fn lined_up(prints: &[Print], columns: usize) -> Vec<Pt> {
    let gap = 2 * GAP;
    let boxes: Vec<Rect> = prints.iter().map(Print::all).collect();
    let (wide, high) = boxes.iter().map(Rect::size).fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
    let place = |(i, b): (usize, &Rect)| {
        let (column, row) = ((i % columns) as Nm, (i / columns) as Nm);
        let (w, h) = b.size();
        // In the middle of its cell.
        let at = pt(column * (wide as Nm + gap) + ((wide - w) / 2) as Nm, row * (high as Nm + gap) + ((high - h) / 2) as Nm);
        at - b.min
    };
    boxes.iter().enumerate().map(place).collect()
}

/// Where one part goes: whether it changes sides, its angle, and the place of its origin.
struct Step {
    node: NodeId,
    flips: bool,
    angle: f64,
    to: Pt,
}

/// Gives the logos among `parts` a free place on a board that is otherwise finished, together if they
/// fit so, and on the side they are on if there is room. A place that a person wants comes first. Gives
/// those that have no room; they stay where they were.
pub fn place_art(board: &mut Board, parts: &HashSet<NodeId>) -> Result<Vec<NodeId>, EditError> {
    let art = |b: &Board| -> Vec<(NodeId, Print, f64, usize, Option<Wish>)> {
        let own = b.footprints.iter().filter(|f| parts.contains(&f.node) && !f.locked && is_art(f));
        let mut own: Vec<&Footprint> = own.collect();
        own.sort_by_key(|f| (f.reference().trim_end_matches(|c: char| c.is_ascii_digit()).to_owned(), number(f.reference())));
        let side = |f: &Footprint| if f.side == Layer::B_CU { BACK } else { FRONT };
        own.iter().map(|f| (f.node, print(f), f.transform.rotate.0, side(f), wish(f).and_then(Result::ok))).collect()
    };
    let here = art(board);
    if here.is_empty() {
        return Ok(Vec::new());
    }
    let moving: HashSet<NodeId> = here.iter().map(|a| a.0).collect();
    let Some(mut free) = Free::new(board, &moving) else { return Ok(here.iter().map(|a| a.0).collect()) };
    // What they look like from the other side.
    let mut turned = board.clone();
    turned.edit("Turn over", |e| {
        here.iter().try_for_each(|a| {
            let at = e.board().footprints.iter().find(|f| f.node == a.0).map_or(pt(0, 0), |f| f.transform.translate);
            e.flip_upright(&[a.0], at)
        })
    })?;
    let there = art(&turned);
    let lies = |i: usize, flips: bool, angle: f64| {
        let own = if flips { &there[i] } else { &here[i] };
        own.1.turned(Angle(angle - own.2))
    };
    let mut steps: Vec<Step> = Vec::new();
    let mut left: Vec<usize> = Vec::new();
    for (i, own) in here.iter().enumerate() {
        let Some(wish) = own.4.filter(|w| w.spot.is_some()) else {
            left.push(i);
            continue;
        };
        let flips = wish.side.is_some_and(|s| s != own.3);
        let angle = wish.turned.unwrap_or(0.0);
        let b = &free.bounds;
        let nm = |mm: f64| (mm * f64::from(MM)).round() as Nm;
        let to = match wish.spot {
            Some(Spot::At(x, y)) => Some(b.min + pt(nm(x), nm(y))),
            Some(Spot::Middle) => Some(crate::state::middle(b)),
            Some(Spot::Edge(quarter, along)) => free.place(&[lies(i, flips, angle)], Some((quarter, along))),
            None => None,
        };
        if let Some(to) = to {
            free.take(&lies(i, flips, angle).at(to));
            steps.push(Step { node: own.0, flips, angle, to });
        }
    }
    let may = |i: usize, flips: bool| here[i].4.and_then(|w| w.side).is_none_or(|s| (s != here[i].3) == flips);
    // All together, in a line, in a column or as a square.
    let square = (1..).find(|n| n * n >= left.len()).unwrap_or(1);
    let columns = [left.len(), square, 1];
    'whole: for flips in [false, true] {
        for angle in [0.0, 90.0] {
            for columns in columns {
                if left.len() < 2 || !left.iter().all(|&i| may(i, flips)) {
                    break 'whole;
                }
                let own: Vec<Print> = left.iter().map(|&i| lies(i, flips, angle)).collect();
                let line = lined_up(&own, columns);
                let own: Vec<Print> = own.iter().zip(&line).map(|(p, &by)| p.at(by)).collect();
                if let Some(by) = free.place(&own, None) {
                    own.iter().for_each(|p| free.take(&p.at(by)));
                    steps.extend(left.drain(..).zip(line).map(|(i, at)| Step { node: here[i].0, flips, angle, to: at + by }));
                    break 'whole;
                }
            }
        }
    }
    // The largest first, each on its own.
    left.sort_by_key(|&i| {
        let (w, h) = here[i].1.all().size();
        std::cmp::Reverse(w * h)
    });
    for i in left {
        let ways = [(false, 0.0), (false, 90.0), (true, 0.0), (true, 90.0)];
        let place = |(flips, angle)| Some((flips, angle, free.place(&[lies(i, flips, angle)], None)?));
        if let Some((flips, angle, to)) = ways.into_iter().filter(|w| may(i, w.0)).find_map(place) {
            free.take(&lies(i, flips, angle).at(to));
            steps.push(Step { node: here[i].0, flips, angle, to });
        }
    }
    let placed: HashSet<NodeId> = steps.iter().map(|s| s.node).collect();
    board.edit("Place logos", |e| {
        for s in &steps {
            let Some(f) = e.board().footprints.iter().find(|f| f.node == s.node) else { continue };
            let from = f.transform.translate;
            let angle = (if s.flips { &there } else { &here }).iter().find(|a| a.0 == s.node).map_or(0.0, |a| a.2);
            if s.flips {
                e.flip_upright(&[s.node], from)?;
            }
            e.rotate(&[s.node], from, Angle(s.angle - angle).normalized())?;
            e.translate(&[s.node], s.to - from)?;
        }
        Ok::<_, EditError>(())
    })?;
    Ok(here.iter().map(|a| a.0).filter(|n| !placed.contains(n)).collect())
}

fn number(name: &str) -> u32 {
    let digits = name.len() - name.bytes().rev().take_while(u8::is_ascii_digit).count();
    name[digits..].parse().unwrap_or(0)
}
