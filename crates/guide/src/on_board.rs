//! What a board still needs before it can be made.

use crate::tip::{Fix, Level, Mark, Shape, Tip};
use ecad_board::{Board, EditError, Footprint, Layer, NetId, Pad, PadKind};
use ecad_connect::Network;
use ecad_geom::{MM, Nm, Pt, Rect, format_mm, pt};
use ecad_poly::PolySet;
use ecad_shape::closed::{Closed, board_area, courtyard};
use ecad_shape::item::Outlines;
use ecad_shape::{Shape as Body, Tree};
use std::collections::{HashMap, HashSet};

const MOST: usize = 200;
/// More parts than this beside the board are one tip, not one each.
const FEW: usize = 3;
const MAX_ERROR: Nm = 5000;
/// Between the parts and a new edge.
const ROOM: Nm = 3 * MM;
const CORNER: Nm = 2 * MM;

/// How many parts are at a place of their own on the board.
pub(crate) struct Placed {
    pub done: usize,
    pub total: usize,
    pub tips: Vec<Tip>,
}

/// Whether it is a part, and not a hole, a logo or the like.
fn is_part(f: &Footprint) -> bool {
    f.pads.iter().any(|p| p.kind != PadKind::Mechanical) && !f.has_attribute("board_only")
}

/// Everything but its texts, which may be far away.
fn extent(f: &Footprint, yards: &[Closed; 2]) -> Rect {
    let drawn = yards.iter().fold(Rect::EMPTY, |r, y| r.union(y.area.bounds()));
    f.pads.iter().map(|p| pad_box(p, f.side)).fold(drawn, Rect::union)
}

pub(crate) fn placement(board: &Board) -> Placed {
    let parts: Vec<&Footprint> = board.footprints.iter().filter(|f| is_part(f)).collect();
    let yards: Vec<[Closed; 2]> = parts
        .iter()
        .map(|f| [Layer::F_COURTYARD, Layer::B_COURTYARD].map(|l| courtyard(f, l)))
        .collect();
    let extents: Vec<Rect> = parts.iter().zip(&yards).map(|(f, y)| extent(f, y)).collect();
    let mut tips = Vec::new();
    let mut unplaced: HashSet<usize> = HashSet::new();

    let edge = board_area(board, MAX_ERROR);
    let has_edge = !edge.area.is_empty();
    if parts.is_empty() {
        return Placed { done: 0, total: 0, tips };
    }
    if !has_edge {
        unplaced.extend(0..parts.len());
        tips.push(no_edge(board, &edge, extents.iter().copied().fold(Rect::EMPTY, Rect::union)));
    } else {
        let outside: Vec<usize> =
            (0..parts.len()).filter(|&i| is_outside(parts[i], &edge.area)).collect();
        unplaced.extend(&outside);
        tips.extend(beside(&parts, &outside));
    }

    let mut close = Vec::new();
    let overlaps = overlaps(&yards);
    for &(a, b) in overlaps.iter().take(MOST) {
        // Those that still wait beside the board are told of already.
        if has_edge && (unplaced.contains(&a) || unplaced.contains(&b)) {
            continue;
        }
        // On dense boards parts are often closer than their courtyards ask for, and it works. It
        // does not once their pads meet.
        let deep = pads_meet(parts[a], parts[b]);
        if deep {
            unplaced.extend([a, b]);
        }
        let level = if deep { Level::Problem } else { Level::Advice };
        let tip = overlap(level, [parts[a], parts[b]], [extents[a], extents[b]]);
        if deep { tips.push(tip) } else { close.push(tip) }
    }
    if close.len() > FEW {
        close = vec![all_close(&close)];
    }
    tips.extend(close);
    tips.sort_by_key(|t| t.level);
    Placed { done: parts.len() - unplaced.len(), total: parts.len(), tips }
}

/// Connectors may stand out over the edge, but not with all of their pads.
fn is_outside(f: &Footprint, area: &PolySet) -> bool {
    let mut pads = f.pads.iter().filter(|p| p.kind != PadKind::Mechanical);
    pads.all(|p| !area.contains(p.position))
}

fn no_edge(board: &Board, edge: &Closed, parts: Rect) -> Tip {
    let has_lines = board.shapes.iter().any(|s| s.layers.contains(Layer::EDGE));
    if has_lines {
        let says = "The manufacturer cuts along the drawing on Edge.Cuts, so it has to go all the \
                    way around. Drag the ends together where it is open.";
        let marks: Vec<Mark> =
            edge.faults.iter().map(|f| Mark::point(f.at).on(Layer::EDGE)).collect();
        let tip = Tip::new("edge-open", Level::Problem, "The board's edge is not closed");
        let tip = tip.says(says).lesson("edge").marks(marks);
        return match edge.faults.first() {
            Some(f) => tip.at(f.at),
            None => tip,
        };
    }
    let says = "The drawing on Edge.Cuts is where the manufacturer cuts the board. Any closed \
                shape will do.";
    let area = round_out(parts.grown(ROOM));
    let (w, h) = area.size();
    let label = format!("Draw one around the parts, {} × {} mm", w / MM as i64, h / MM as i64);
    let fix = Fix::board(&label, move |e| edge_around(e, area));
    let corner = |x, y| pt(x, y);
    let ghost = Mark {
        layer: Some(Layer::EDGE),
        shape: Shape::Area(vec![
            area.min,
            corner(area.max.x, area.min.y),
            area.max,
            corner(area.min.x, area.max.y),
        ]),
    };
    Tip::new("no-edge", Level::Problem, "The board has no edge yet")
        .says(says)
        .lesson("edge")
        .fix(fix.with_ghost(vec![ghost]))
}

/// To whole millimetres, so that the size of the board is a round number.
fn round_out(r: Rect) -> Rect {
    let down = |v: Nm| v.div_euclid(MM) * MM;
    let up = |v: Nm| -down(-v);
    Rect { min: pt(down(r.min.x), down(r.min.y)), max: pt(up(r.max.x), up(r.max.y)) }
}

/// Draws a rectangle with round corners on `Edge.Cuts`.
fn edge_around(e: &mut ecad_board::Edit, r: Rect) -> Result<(), EditError> {
    let (w, h) = r.size();
    let radius = (CORNER as i64).min(w / 2).min(h / 2) as Nm;
    let bow = (radius as f64 * (1.0 - std::f64::consts::FRAC_1_SQRT_2)).round() as Nm;
    let (a, b) = (r.min, r.max);
    let place = |p: Pt| format!("{} {}", format_mm(p.x), format_mm(p.y));
    let end = "(stroke (width 0.1) (type default)) (layer \"Edge.Cuts\"))";
    // Clockwise from the top.
    let sides = [
        (pt(a.x + radius, a.y), pt(b.x - radius, a.y)),
        (pt(b.x, a.y + radius), pt(b.x, b.y - radius)),
        (pt(b.x - radius, b.y), pt(a.x + radius, b.y)),
        (pt(a.x, b.y - radius), pt(a.x, a.y + radius)),
    ];
    let bows = [
        pt(b.x - bow, a.y + bow),
        pt(b.x - bow, b.y - bow),
        pt(a.x + bow, b.y - bow),
        pt(a.x + bow, a.y + bow),
    ];
    for (i, (from, to)) in sides.into_iter().enumerate() {
        e.add(&format!("(gr_line (start {}) (end {}) {end}", place(from), place(to)))?;
        let (mid, next) = (bows[i], sides[(i + 1) % 4].0);
        let points = [to, mid, next].map(place);
        let [start, mid, stop] = points;
        e.add(&format!("(gr_arc (start {start}) (mid {mid}) (end {stop}) {end}"))?;
    }
    Ok(())
}

fn beside(parts: &[&Footprint], outside: &[usize]) -> Vec<Tip> {
    let says = "It lies outside the edge. Drag it onto the board, close to the parts it is \
                connected to.";
    let tip = |title: String| Tip::new("outside", Level::Problem, title).lesson("placement");
    if outside.len() > FEW {
        let title = format!("{} parts are not on the board yet", outside.len());
        let says = "They lie outside the edge. Drag them onto the board. Start with those that \
                    must be at one place, such as connectors.";
        let nodes = outside.iter().map(|&i| parts[i].node);
        return vec![tip(title).says(says).about(nodes)];
    }
    let each = outside.iter().map(|&i| {
        let title = format!("{} is not on the board yet", parts[i].reference());
        tip(title).says(says).about([parts[i].node])
    });
    each.collect()
}

fn pad_box(p: &Pad, side: Layer) -> Rect {
    let size = p.stack.on(side).size;
    let turned = (p.angle.normalized().0 / 90.0).round() as i32 % 2 == 1;
    let (w, h) = if turned { (size.y, size.x) } else { (size.x, size.y) };
    Rect { min: p.position - pt(w / 2, h / 2), max: p.position + pt(w / 2, h / 2) }
}

fn pads_meet(a: &Footprint, b: &Footprint) -> bool {
    [Layer::F_CU, Layer::B_CU].into_iter().any(|side| {
        let boxes = |f: &Footprint| -> Vec<Rect> {
            let on = f.pads.iter().filter(|p| p.layers.contains(side));
            on.map(|p| pad_box(p, side)).collect()
        };
        let others = boxes(b);
        boxes(a).iter().any(|r| others.iter().any(|o| r.touches(o)))
    })
}

/// Parts on the same side that need the same room.
fn overlaps(yards: &[[Closed; 2]]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    for side in 0..2 {
        let areas: Vec<(usize, Body, Rect)> = yards
            .iter()
            .enumerate()
            .filter(|(_, y)| y[side].is_good && !y[side].area.is_empty())
            .map(|(i, y)| {
                let bounds = y[side].area.bounds();
                (i, Body::Area(y[side].area.clone().into()), bounds)
            })
            .collect();
        let boxes: Vec<Rect> = areas.iter().map(|a| a.2).collect();
        let tree = Tree::new(&boxes);
        for (k, (i, body, bounds)) in areas.iter().enumerate() {
            let near = tree.find(bounds).into_iter().filter(|&o| o > k);
            let hits = near.filter(|&o| body.touches(&areas[o].1, 0));
            found.extend(hits.map(|o| (*i, areas[o].0)));
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

fn overlap(level: Level, [a, b]: [&Footprint; 2], [ra, rb]: [Rect; 2]) -> Tip {
    let title = format!("{} and {} overlap", a.reference(), b.reference());
    let says = "Each part has a courtyard, the room that it and the soldering need. These two \
                share some of it, so they may not fit next to each other.";
    let common = Rect {
        min: pt(ra.min.x.max(rb.min.x), ra.min.y.max(rb.min.y)),
        max: pt(ra.max.x.min(rb.max.x), ra.max.y.min(rb.max.y)),
    };
    let at = pt((common.min.x + common.max.x) / 2, (common.min.y + common.max.y) / 2);
    Tip::new("overlap", level, title).says(says).lesson("courtyard").about([a.node, b.node]).at(at)
}

/// On dense boards this holds for many parts, and one tip for each would hide all others.
fn all_close(tips: &[Tip]) -> Tip {
    let mut nodes: Vec<_> = tips.iter().flat_map(|t| t.nodes.iter().copied()).collect();
    nodes.sort();
    nodes.dedup();
    let title = format!("{} parts stand closer than their courtyards", nodes.len());
    let says = "A courtyard is the room that a part and the soldering need. On dense boards parts \
                often share it. Ask who puts the parts on whether that is fine.";
    let marks = tips.iter().filter_map(|t| t.at).map(Mark::point).collect();
    Tip::new("overlap", Level::Advice, title)
        .says(says)
        .lesson("courtyard")
        .about(nodes)
        .marks(marks)
}

/// How many connections the nets ask for, and how many are made.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) struct Joined {
    pub done: usize,
    pub total: usize,
}

pub(crate) fn joined(board: &Board) -> Joined {
    let left = Network::new(&Outlines::without_rules(board, MAX_ERROR)).gaps().len();
    let mut pads: HashMap<NetId, usize> = HashMap::new();
    for p in board.footprints.iter().flat_map(|f| &f.pads).filter(|p| p.net != NetId::NONE) {
        *pads.entry(p.net).or_default() += 1;
    }
    // A piece of track that leads nowhere is one more to join.
    let total = pads.values().map(|n| n - 1).sum::<usize>().max(left);
    Joined { done: total - left, total }
}
