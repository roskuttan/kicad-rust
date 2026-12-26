//! Puts the names of parts where they can be read: beside their part, off the pads and off each
//! other.

use crate::problem::shifted;
use ecad_board::{Board, Edit, EditError, Footprint, Layer, LayerSet, Text};
use ecad_geom::{Angle, MM, Nm, Pt, Rect, pt};
use ecad_sexpr::NodeId;
use ecad_shape::closed::board_area;
use ecad_shape::item::{self, drawing, pad_copper};
use std::collections::HashSet;

const MAX_ERROR: Nm = 10_000;
/// Between a name and what it stands beside.
const GAP: Nm = 150_000;
/// And between two names in one line, as they would read as one word.
const WORD: Nm = 500_000;
/// Rows of places around a part, each this much further away.
const ROWS: Nm = 4;
const ROW: Nm = 500_000;
/// So far a name may stand past the end of its part, or it seems to belong to the next one.
const PAST: Nm = 2_000_000;
/// Between the places along a large part, and so many of them at most.
const APART: Nm = 2_500_000;
const MOST: Nm = 24;
/// Rounds in which each name looks for a better place among the others.
const ROUNDS: usize = 4;

// What a square millimetre of overlap costs, compared with a millimetre away from the part.
const ON_PAD: f64 = 30.0;
const ON_NAME: f64 = 30.0;
const ON_LINE: f64 = 20.0;
/// Under another part it cannot be read, and beside it, it seems to be that part's name.
const ON_PART: f64 = 6.0;
const OFF_BOARD: f64 = 60.0;
/// What only touching costs, as if so many square millimetres lay on each other: a check finds that too.
const TOUCH: f64 = 0.1;

/// A name that goes elsewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Label {
    pub text: NodeId,
    pub from: Pt,
    pub to: Pt,
    /// How much it is turned about the place where it was.
    pub turn: Angle,
}

struct Name {
    text: NodeId,
    from: Pt,
    angle: f64,
    is_back: bool,
    /// Around the letters if the text stood at 0, level and upright.
    boxes: [Rect; 2],
    /// The room of its own part.
    own: Rect,
    /// What it should keep off, and what that costs.
    near: Vec<(Rect, f64)>,
    place: (Pt, usize),
}

fn corners(r: &Rect) -> [Pt; 4] {
    [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]
}

fn square(r: Rect) -> f64 {
    let (w, h) = r.size();
    w as f64 * h as f64 / f64::from(MM).powi(2)
}

fn common(a: &Rect, b: &Rect) -> f64 {
    let (min, max) = (pt(a.min.x.max(b.min.x), a.min.y.max(b.min.y)), pt(a.max.x.min(b.max.x), a.max.y.min(b.max.y)));
    if min.x < max.x && min.y < max.y { square(Rect { min, max }) } else { 0.0 }
}

fn clash(a: &Rect, b: &Rect) -> f64 {
    let area = common(a, b);
    if area > 0.0 { area + TOUCH } else { 0.0 }
}

/// The reference of a part and other fields, if they are printed on the board.
pub(crate) fn names_of(f: &Footprint) -> impl Iterator<Item = &Text> {
    let printed = LayerSet::of(&[Layer::F_SILK, Layer::B_SILK]);
    f.texts.iter().filter(move |t| t.field.is_some() && t.visible && !t.knockout && printed.contains(t.layer))
}

/// Finds places for the names of some parts. The others are left alone.
pub fn labels(board: &Board, of: &HashSet<NodeId>) -> Vec<Label> {
    // What is in the way on the front and on the back.
    let mut things: [Vec<(NodeId, Rect, f64)>; 2] = Default::default();
    let edge = board_area(board, MAX_ERROR);
    let mut rooms = Vec::new();
    for f in &board.footprints {
        let moves = of.contains(&f.node);
        let own_names: Vec<NodeId> = names_of(f).map(|t| t.node).filter(|_| moves).collect();
        let mut room = Rect::EMPTY;
        for p in &f.pads {
            for (side, layer) in [Layer::F_CU, Layer::B_CU].into_iter().enumerate() {
                let hole = p.drill.map_or(0, |d| d.size.x.max(d.size.y) / 2);
                if !p.layers.contains(layer) && hole == 0 {
                    continue;
                }
                let copper = pad_copper(p, p.stack.on(layer), MAX_ERROR);
                let copper = copper.iter().fold(Rect::EMPTY, |a, s| a.union(s.bounds()));
                let r = copper.union(Rect::of([p.position]).grown(hole)).grown(GAP / 2);
                things[side].push((f.node, r, ON_PAD));
                room = room.union(r);
            }
        }
        let mut body = Rect::EMPTY;
        for s in &f.shapes {
            for (side, layer) in [Layer::F_SILK, Layer::B_SILK].into_iter().enumerate() {
                if s.layers.contains(layer) {
                    // Line by line, as the inside of an outline is free.
                    for piece in drawing(&s.geometry, s.width, false, MAX_ERROR) {
                        things[side].push((f.node, piece.bounds().grown(GAP / 2), ON_LINE));
                        room = room.union(piece.bounds());
                    }
                }
            }
            if [Layer::F_FAB, Layer::B_FAB].iter().any(|&l| s.layers.contains(l)) {
                body = drawing(&s.geometry, 0, false, MAX_ERROR).iter().fold(body, |b, s| b.union(s.bounds()));
            }
        }
        let side = usize::from(f.side == Layer::B_CU);
        if !body.is_empty() {
            things[side].push((f.node, body, ON_PART));
            room = room.union(body);
        }
        for t in f.texts.iter().filter(|t| t.visible && !own_names.contains(&t.node)) {
            for (side, layer) in [Layer::F_SILK, Layer::B_SILK].into_iter().enumerate() {
                if t.layer == layer {
                    things[side].push((f.node, item::text(t, &t.text, MAX_ERROR).bounds(), ON_NAME));
                }
            }
        }
        rooms.push(room);
    }
    for t in board.texts.iter().filter(|t| t.visible) {
        for (side, layer) in [Layer::F_SILK, Layer::B_SILK].into_iter().enumerate() {
            if t.layer == layer {
                things[side].push((t.node, item::text(t, &t.text, MAX_ERROR).bounds(), ON_NAME));
            }
        }
    }

    let mut names: Vec<Name> = Vec::new();
    let movable = board.footprints.iter().zip(rooms).filter(|(f, r)| of.contains(&f.node) && !r.is_empty());
    for (f, own, t) in movable.flat_map(|(f, r)| names_of(f).map(move |t| (f, r, t))) {
        let is_back = t.layer == Layer::B_SILK;
        let box_at = |angle: f64| {
            let t = Text { position: pt(0, 0), angle: Angle(angle), ..t.clone() };
            item::text(&t, &t.text, MAX_ERROR).bounds()
        };
        let boxes = [box_at(0.0), box_at(90.0)];
        if boxes[0].is_empty() {
            continue;
        }
        let far = ROWS * ROW + (boxes[0].size().0 as Nm) + GAP;
        let reach = own.grown(far);
        let near = things[usize::from(is_back)].iter().filter(|t| t.1.touches(&reach));
        // Over the body of its own part is not nice, but better than nowhere.
        let near = near.map(|&(node, r, cost)| (r, if node == f.node && cost == ON_PART { 1.5 } else { cost })).collect();
        // As it stands now, straightened.
        let turned = usize::from((t.angle.0.rem_euclid(180.0) - 90.0).abs() < 45.0);
        names.push(Name { text: t.node, from: t.position, angle: t.angle.0, is_back, boxes, own, near, place: (t.position, turned) });
    }

    let on_board = |r: &Rect| !edge.is_good || corners(r).iter().all(|&c| edge.area.contains(c));
    for round in 0..ROUNDS {
        let mut is_changed = false;
        for i in 0..names.len() {
            let me = &names[i];
            let reach = me.own.grown(ROWS * ROW + me.boxes[0].size().0 as Nm + GAP);
            let box_of = |n: &Name| {
                let r = shifted(&n.boxes[n.place.1], n.place.0).grown(GAP / 2);
                let by = if n.place.1 == 0 { pt(WORD, 0) } else { pt(0, WORD) };
                Rect { min: r.min - by, max: r.max + by }
            };
            // In the first round those behind it have no place yet.
            let known = if round == 0 { i } else { names.len() };
            let others: Vec<Rect> = names[..known].iter().enumerate()
                .filter(|(j, n)| *j != i && n.is_back == me.is_back)
                .map(|(_, n)| box_of(n)).filter(|r| r.touches(&reach)).collect();
            let rate = |at: Pt, turned: usize, extra: f64| {
                let r = shifted(&me.boxes[turned], at);
                let things: f64 = me.near.iter().map(|(t, cost)| cost * clash(&r, t)).sum();
                let names: f64 = others.iter().map(|o| ON_NAME * clash(&r, o)).sum();
                let off = if on_board(&r.grown(GAP)) { 0.0 } else { OFF_BOARD * square(r) };
                things + names + off + extra
            };
            let mut best = (f64::INFINITY, me.place);
            for (at, turned, extra) in places(me) {
                if extra < best.0 {
                    let cost = rate(at, turned, extra);
                    if cost < best.0 {
                        best = (cost, (at, turned));
                    }
                }
            }
            is_changed |= names[i].place != best.1;
            names[i].place = best.1;
        }
        if !is_changed {
            break;
        }
    }
    names.iter().map(|n| {
        let turn = Angle(n.place.1 as f64 * 90.0 - n.angle).normalized();
        Label { text: n.text, from: n.from, to: n.place.0, turn }
    }).filter(|l| l.from != l.to || l.turn.0 != 0.0).collect()
}

/// Places around a part and on it, each with what it costs by itself.
fn places(me: &Name) -> Vec<(Pt, usize, f64)> {
    let mut out = Vec::new();
    let own = &me.own;
    let center = crate::state::middle(own);
    for (turned, b) in me.boxes.iter().enumerate() {
        let half = crate::state::middle(b);
        // Upright names are harder to read.
        let upright = turned as f64 * 0.3;
        out.push((center - half, turned, 0.8 + upright));
        for row in 0..ROWS {
            let away = GAP + row * ROW;
            let cost = upright + f64::from(away) / f64::from(MM);
            let (left, right) = (own.min.x - away - b.max.x, own.max.x + away - b.min.x);
            let (above, below) = (own.min.y - away - b.max.y, own.max.y + away - b.min.y);
            // In the middle of a side, in line with its ends, between those, and a little past the ends.
            // Along large parts there are more places in between.
            let along_side = |middle: Nm, first: Nm, last: Nm| {
                let (a, b) = (middle / 2 + first / 2, middle / 2 + last / 2);
                let past = |end: Nm, inner: Nm| 2 * end - inner.clamp(end - PAST, end + PAST);
                let mut all = vec![
                    (middle, 0.0), (first, 0.1), (last, 0.1), (a, 0.15), (b, 0.15), (past(first, a), 0.3), (past(last, b), 0.3),
                ];
                let more = ((last - first).abs() / APART).min(MOST);
                all.extend((1..more).map(|i| (first + (last - first) / more * i, 0.2)));
                all
            };
            let across = along_side(center.x - half.x, own.min.x - b.min.x, own.max.x - b.max.x);
            let along = along_side(center.y - half.y, own.min.y - b.min.y, own.max.y - b.max.y);
            out.extend(across.iter().flat_map(|&(x, more)| [(pt(x, above), turned, cost + more), (pt(x, below), turned, cost + more + 0.05)]));
            out.extend(along.iter().flat_map(|&(y, more)| [(pt(right, y), turned, cost + more + 0.1), (pt(left, y), turned, cost + more + 0.15)]));
        }
    }
    out
}

/// Moves the names on the board that they were found for.
pub fn apply(labels: &[Label], e: &mut Edit) -> Result<(), EditError> {
    for l in labels {
        if l.turn.0 != 0.0 {
            e.rotate(&[l.text], l.from, l.turn)?;
        }
        if l.to != l.from {
            e.translate(&[l.text], l.to - l.from)?;
        }
    }
    Ok(())
}
