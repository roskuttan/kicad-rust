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
/// Rows of places around a part, each this much further away. The far ones only win if the others are taken.
const ROWS: Nm = 14;
const ROW: Nm = 500_000;
/// Rounds in which each name looks for a better place among the others.
const ROUNDS: usize = 4;

// What a square millimetre of overlap costs, compared with a millimetre away from the part.
const ON_PAD: f64 = 30.0;
const ON_NAME: f64 = 30.0;
const ON_LINE: f64 = 20.0;
/// Under another part it cannot be read, and beside it, it seems to be that part's name.
const ON_PART: f64 = 6.0;
const OFF_BOARD: f64 = 60.0;
/// Where people take it for the name of another part.
const MISTAKEN: f64 = 8.0;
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
    /// Its letters get this size and lines of this thickness.
    pub size: Option<(Pt, Nm)>,
    /// There is no room for it anywhere: it would be cut by pads or lie over other print.
    pub hide: bool,
}

/// The smallest letters that can be read and that all makers print, and their lines compared with that.
const SMALL: Nm = 800_000;
const LINES: f64 = 0.15;
/// What small letters cost, in millimetres away from the part.
const SMALLER: f64 = 0.8;

/// The letters of a reference such as `C5` or `U3A`, or nothing if a text is not one.
pub fn letters(text: &str) -> Option<&str> {
    let (letters, number) = text.split_at(text.find(|c: char| c.is_ascii_digit())?);
    let digits = number.trim_end_matches(|c: char| c.is_ascii_uppercase());
    let is_name = (1..=4).contains(&letters.len()) && letters.bytes().all(|b| b.is_ascii_uppercase());
    (is_name && number.len() <= digits.len() + 1 && digits.bytes().all(|b| b.is_ascii_digit())).then_some(letters)
}

/// How far apart two boxes are, in millimetres. Nothing if they touch.
pub fn gap(a: &Rect, b: &Rect) -> f64 {
    let out = |lies: i32| f64::from(lies.max(0)) / f64::from(MM);
    let x = out(a.min.x - b.max.x).max(out(b.min.x - a.max.x));
    let y = out(a.min.y - b.max.y).max(out(b.min.y - a.max.y));
    x.hypot(y)
}

/// The pads of a part and what is drawn of its body, on the front and on the back.
pub fn body(f: &Footprint) -> [Rect; 2] {
    let mut out = [Rect::EMPTY; 2];
    for p in &f.pads {
        for (side, layer) in [Layer::F_CU, Layer::B_CU].into_iter().enumerate() {
            if p.layers.contains(layer) {
                let copper = pad_copper(p, p.stack.on(layer), MAX_ERROR);
                out[side] = copper.iter().fold(out[side], |a, s| a.union(s.bounds()));
            }
        }
    }
    let side = usize::from(f.side == Layer::B_CU);
    for s in f.shapes.iter().filter(|s| [Layer::F_FAB, Layer::B_FAB].iter().any(|&l| s.layers.contains(l))) {
        out[side] = drawing(&s.geometry, 0, false, MAX_ERROR).iter().fold(out[side], |a, s| a.union(s.bounds()));
    }
    out
}

/// A name this near to its part belongs to it in any case.
const NEAR: f64 = 0.8;
/// And one this near to another part seems to belong to that one, if its own is so many times as far.
const BESIDE: f64 = 0.6;
const TIMES: f64 = 2.5;

/// Whether people take a name for that of another part than its own. That can only be one whose name has
/// the same letters: nobody takes a "C5" for the name of a chip.
pub fn seems_of(name: &Rect, own: &Rect, other: &Rect) -> bool {
    let far = if own.is_empty() { f64::INFINITY } else { gap(name, own) };
    let near = gap(name, other);
    far > NEAR && near <= BESIDE && far >= TIMES * near.max(0.1)
}

struct Name {
    text: NodeId,
    from: Pt,
    angle: f64,
    is_back: bool,
    /// Around the letters if the text stood at 0, level and upright, and the same with small letters.
    boxes: [Rect; 4],
    small: Option<(Pt, Nm)>,
    /// The room of its own part.
    own: Rect,
    /// The pads and body of its part alone, and those of parts near it whose names look alike.
    body: Rect,
    alike: Vec<Rect>,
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

    let bodies: Vec<(Option<&str>, [Rect; 2])> = board.footprints.iter().map(|f| (letters(f.reference()), body(f))).collect();
    let least = ecad_rules::Settings::of(board).setup.text_height.max(SMALL);
    let mut names: Vec<Name> = Vec::new();
    let movable = board.footprints.iter().zip(rooms).enumerate().filter(|(_, (f, r))| of.contains(&f.node) && !r.is_empty());
    for (i, f, own, t) in movable.flat_map(|(i, (f, r))| names_of(f).map(move |t| (i, f, r, t))) {
        let is_back = t.layer == Layer::B_SILK;
        let small = (t.size.y > least).then(|| {
            let wide = i64::from(t.size.x) * i64::from(least) / i64::from(t.size.y);
            (pt(wide as Nm, least), (f64::from(least) * LINES) as Nm)
        });
        let box_at = |angle: f64, small: Option<(Pt, Nm)>| {
            let (size, thickness) = small.map_or((t.size, t.thickness), |s| (s.0, Some(s.1)));
            let t = Text { position: pt(0, 0), angle: Angle(angle), size, thickness, drawn: Vec::new(), ..t.clone() };
            item::text(&t, &t.text, MAX_ERROR).bounds()
        };
        let boxes = [box_at(0.0, None), box_at(90.0, None), box_at(0.0, small), box_at(90.0, small)];
        if boxes[0].is_empty() {
            continue;
        }
        let far = ROWS * ROW + (boxes[0].size().0 as Nm) + GAP;
        let reach = own.grown(far);
        let near = things[usize::from(is_back)].iter().filter(|t| t.1.touches(&reach));
        // Over the body of its own part is not nice, but better than nowhere.
        let near = near.map(|&(node, r, cost)| (r, if node == f.node && cost == ON_PART { 1.5 } else { cost })).collect();
        let (like, side) = (bodies[i].0, usize::from(is_back));
        let others = bodies.iter().enumerate().filter(|(j, b)| *j != i && like.is_some() && b.0 == like);
        let alike = others.map(|(_, b)| b.1[side]).filter(|b| !b.is_empty() && b.touches(&reach)).collect();
        let body = bodies[i].1[side];
        // As it stands now, straightened.
        let turned = usize::from((t.angle.0.rem_euclid(180.0) - 90.0).abs() < 45.0);
        names.push(Name { text: t.node, from: t.position, angle: t.angle.0, is_back, boxes, small, own, body, alike, near, place: (t.position, turned) });
    }

    let mut bad = vec![false; names.len()];
    let on_board = |r: &Rect| !edge.is_good || corners(r).iter().all(|&c| edge.area.contains(c));
    for round in 0..ROUNDS {
        let mut is_changed = false;
        for i in 0..names.len() {
            let me = &names[i];
            let reach = me.own.grown(ROWS * ROW + me.boxes[0].size().0 as Nm + GAP);
            let box_of = |n: &Name| {
                let r = shifted(&n.boxes[n.place.1], n.place.0).grown(GAP / 2);
                let by = if n.place.1 % 2 == 0 { pt(WORD, 0) } else { pt(0, WORD) };
                Rect { min: r.min - by, max: r.max + by }
            };
            // In the first round those behind it have no place yet.
            let known = if round == 0 { i } else { names.len() };
            let others: Vec<Rect> = names[..known].iter().enumerate()
                .filter(|(j, n)| *j != i && n.is_back == me.is_back)
                .map(|(_, n)| box_of(n)).filter(|r| r.touches(&reach)).collect();
            // What a check would find, which nobody can read either.
            let faults = |r: &Rect| {
                let printed = me.near.iter().filter(|(_, cost)| *cost >= ON_LINE);
                let things: f64 = printed.map(|(t, cost)| cost * clash(r, t)).sum();
                let names: f64 = others.iter().map(|o| ON_NAME * clash(r, o)).sum();
                let off = if on_board(&r.grown(GAP)) { 0.0 } else { OFF_BOARD * square(*r) };
                things + names + off
            };
            let rate = |at: Pt, turned: usize, extra: f64| {
                let r = shifted(&me.boxes[turned], at);
                let bodies = me.near.iter().filter(|(_, cost)| *cost < ON_LINE);
                let bodies: f64 = bodies.map(|(t, cost)| cost * clash(&r, t)).sum();
                let mistaken = me.alike.iter().any(|b| seems_of(&r, &me.body, b));
                faults(&r) + bodies + extra + if mistaken { MISTAKEN } else { 0.0 }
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
            // Boxes are larger than what a check compares by the gaps that names keep.
            let shown = shifted(&me.boxes[best.1.1], best.1.0).grown(-GAP / 2);
            let beside = |n: &Name| shifted(&n.boxes[n.place.1], n.place.0);
            bad[i] = !on_board(&shown)
                || me.near.iter().any(|(t, cost)| *cost >= ON_LINE && common(&shown, t) > 0.0)
                || names[..known].iter().enumerate().any(|(j, n)| {
                    j != i && !bad[j] && n.is_back == me.is_back && common(&shown, &beside(n)) > 0.0
                });
            is_changed |= names[i].place != best.1;
            names[i].place = best.1;
        }
        if !is_changed {
            break;
        }
    }
    names.iter().zip(bad).map(|(n, hide)| {
        let turn = Angle((n.place.1 % 2) as f64 * 90.0 - n.angle).normalized();
        let size = n.small.filter(|_| n.place.1 >= 2 && !hide);
        Label { text: n.text, from: n.from, to: n.place.0, turn, size, hide }
    }).filter(|l| l.from != l.to || l.turn.0 != 0.0 || l.size.is_some() || l.hide).collect()
}

/// Places around a part and on it, each with what it costs by itself.
fn places(me: &Name) -> Vec<(Pt, usize, f64)> {
    let mut out = Vec::new();
    let own = &me.own;
    let center = crate::state::middle(own);
    let sizes = if me.small.is_some() { 4 } else { 2 };
    for (turned, b) in me.boxes[..sizes].iter().enumerate() {
        let half = crate::state::middle(b);
        // Upright names are harder to read.
        let upright = (turned % 2) as f64 * 0.3 + (turned / 2) as f64 * SMALLER;
        out.push((center - half, turned, 0.8 + upright));
        for row in 0..ROWS {
            let away = GAP + row * ROW;
            let cost = upright + f64::from(away) / f64::from(MM);
            let (left, right) = (own.min.x - away - b.max.x, own.max.x + away - b.min.x);
            let (above, below) = (own.min.y - away - b.max.y, own.max.y + away - b.min.y);
            // In the middle of a side, in line with its ends, between those, and half past the ends.
            let along_side = |middle: Nm, first: Nm, last: Nm| {
                let (a, b) = (middle / 2 + first / 2, middle / 2 + last / 2);
                [(middle, 0.0), (first, 0.1), (last, 0.1), (a, 0.15), (b, 0.15), (2 * first - a, 0.3), (2 * last - b, 0.3)]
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
        if let Some((size, thickness)) = l.size {
            e.set_text_size(l.text, size, thickness)?;
        }
        if l.hide {
            e.hide_text(l.text)?;
        }
    }
    Ok(())
}
