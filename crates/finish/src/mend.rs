//! Pads that a copper area holds with too few bridges get a short track or a via into it. If there is no
//! room for one and they are connected in another way, the area keeps off.

use crate::doubts::loose;
use ecad_board::{Board, Edit, EditError, Layer, Pad};
use ecad_connect::{Piece, pieces};
use ecad_drc::{Finding, Kind, Live, Severity};
use ecad_geom::{Angle, MM, Nm, Pt, format_mm, pt};
use ecad_rules::{Item, Rules, Size};
use ecad_shape::item::Outlines;
use ecad_shape::{Places, Shape};
use std::collections::HashSet;

/// The ways out of a pad that are tried.
const TURNS: usize = 16;
/// So far beyond the pad they end, in steps.
const STEP: Nm = 200_000;
const STEPS: Nm = 10;
/// Between the ring of a via and a pad, so that no solder flows into its hole.
const SOLDER: Nm = 100_000;
/// Other pads further away than this do not matter.
const NEAR: f64 = 10e6;
/// One bridge can take away the room of another one, so the whole is looked at again.
const ROUNDS: usize = 3;
/// So many are looked at one by one.
const MOST: usize = 20;

/// A track from the middle of a pad, maybe with a via at its end.
struct Way {
    from: Pt,
    to: Pt,
    width: Nm,
    layer: String,
    net: String,
    /// Its size and its hole.
    via: Option<(Nm, Nm)>,
}

impl Way {
    fn store(&self, e: &mut Edit) -> Result<(), EditError> {
        let at = |p: Pt| format!("{} {}", format_mm(p.x), format_mm(p.y));
        let (from, to, width) = (at(self.from), at(self.to), format_mm(self.width));
        let track = format!("(segment (start {from}) (end {to}) (width {width}) (layer \"{}\"))", self.layer);
        let node = e.add(&track)?;
        e.set_net(node, &self.net)?;
        if let Some((size, drill)) = self.via {
            let (size, drill) = (format_mm(size), format_mm(drill));
            let via = format!("(via (at {to}) (size {size}) (drill {drill}) (layers \"F.Cu\" \"B.Cu\"))");
            let node = e.add(&via)?;
            e.set_net(node, &self.net)?;
        }
        Ok(())
    }
}

fn weak(board: &Board) -> Vec<Finding<Kind>> {
    let all = ecad_drc::check(board.clone(), false).findings.into_iter();
    all.filter(|f| f.kind == Kind::StarvedThermal && f.severity == Severity::Error && f.excluded.is_none()).collect()
}

/// Gives the board with its areas filled again, or nothing if there is nothing that helps.
pub fn mend(board: &Board) -> Result<Option<Board>, EditError> {
    let mut left = weak(board);
    let mut best: Option<Board> = None;
    // Ways that made nothing better are not tried again.
    let mut skip = 0;
    for _ in 0..ROUNDS {
        if left.is_empty() {
            break;
        }
        let own = best.as_ref().unwrap_or(board);
        let ways = ways(own, &left, skip)?;
        if ways.is_empty() {
            break;
        }
        let mut next = own.clone();
        next.edit("Join pads", |e| ways.iter().try_for_each(|w| w.store(e)))?;
        fill(&mut next)?;
        let now = weak(&next);
        if now.len() < left.len() {
            (left, best) = (now, Some(next));
        } else {
            skip += 1;
        }
    }
    // What is joined in another way does without the area. The others keep what they have.
    let open = loose(best.as_ref().unwrap_or(board)).len();
    for finding in left.iter().take(MOST) {
        let own = best.as_ref().unwrap_or(board);
        let Some(pad) = pad_of(own, finding).map(|p| p.node) else { continue };
        let mut next = own.clone();
        next.edit("Keep areas off", |e| e.keep_areas_off(pad))?;
        fill(&mut next)?;
        if loose(&next).len() <= open && weak(&next).len() < weak(own).len() {
            best = Some(next);
        }
    }
    Ok(best)
}

fn fill(board: &mut Board) -> Result<(), EditError> {
    let poured = ecad_fill::refill(board.clone());
    board.edit("Fill zones", |e| poured.store(e))
}

fn pad_of<'a>(board: &'a Board, finding: &Finding<Kind>) -> Option<&'a Pad> {
    let mut pads = board.footprints.iter().flat_map(|f| &f.pads);
    pads.find(|p| finding.items.iter().any(|i| i.node == p.node))
}

/// One way for each of these pads, the shortest that is in nobody's way after so many others.
fn ways(board: &Board, weak: &[Finding<Kind>], skip: usize) -> Result<Vec<Way>, EditError> {
    let rules = Rules::load(board, &Places::new(board));
    let outlines = Outlines::new(board, &rules);
    let areas = large(board);
    let mut live = Live::new(board.clone(), &[], &[]);
    let mut all: Vec<Way> = Vec::new();
    for finding in weak {
        let Some(pad) = pad_of(board, finding) else { continue };
        let Some(layer) = finding.layer.as_deref().and_then(Layer::from_name) else { continue };
        let mut skipped = 0;
        for way in tries(board, &rules, &outlines, &areas, pad, layer) {
            let found = live.check(|e| all.iter().chain([&way]).try_for_each(|w| w.store(e)))?;
            if found.iter().any(|f| f.severity == Severity::Error) {
                continue;
            }
            if skipped == skip {
                all.push(way);
                break;
            }
            skipped += 1;
        }
    }
    Ok(all)
}

/// Vias into the area on another side come first, as they lead to more copper for sure.
fn tries(board: &Board, rules: &Rules, outlines: &Outlines, areas: &[Piece], pad: &Pad, on: Layer) -> Vec<Way> {
    let class = rules.net_class(pad.net);
    let size = |s: Size, or: Nm| class.get(s).unwrap_or(or);
    let copper = |p: &Pad, layer: Layer| {
        let own = board.footprints.iter().find(|f| f.pads.iter().any(|q| q.node == p.node));
        own.map(|f| outlines.shape(Item::Pad(f, p), layer))
    };
    let Some(own) = copper(pad, on) else { return Vec::new() };
    let dot = |center: Pt, radius: Nm| Shape::Circle { center, radius };
    let is_in = |piece: &&Piece, at: Pt, radius: Nm| piece.copper.touches(&dot(at, radius), 0);
    let (width, via) = (size(Size::TrackWidth, 200_000), (size(Size::ViaDiameter, 600_000), size(Size::ViaDrill, 300_000)));
    let others = || board.footprints.iter().flat_map(|f| f.pads.iter().map(move |p| (f, p)));
    let near: Vec<Shape> = others()
        .filter(|(_, p)| p.net == pad.net && p.position.distance(pad.position) < NEAR)
        .flat_map(|(f, p)| [Layer::F_CU, Layer::B_CU].map(|l| (f, p, l)))
        .filter(|(f, p, l)| outlines.has_copper(Item::Pad(f, p), *l))
        .map(|(f, p, l)| outlines.shape(Item::Pad(f, p), l))
        .collect();
    let mut all: Vec<(bool, f64, Way)> = Vec::new();
    for turn in 0..TURNS {
        let way = pt(MM, 0).rotated(Angle(360.0 * turn as f64 / TURNS as f64));
        let after = |d: Nm| {
            let part = |v: Nm| (f64::from(v) * f64::from(d) / f64::from(MM)).round() as Nm;
            pad.position + pt(part(way.x), part(way.y))
        };
        let Some(out) = (0..40).map(|i| i * STEP).find(|&d| !own.touches(&dot(after(d), 0), 0)) else { continue };
        for to in (0..STEPS).map(|i| after(out + i * STEP)) {
            let is_same = |p: &&Piece| p.net == pad.net;
            let is_other = |p: &&Piece| is_same(p) && p.layer != on && is_in(p, to, 0);
            let is_beside = |p: &&Piece| is_same(p) && p.layer == on && is_in(p, to, 0);
            let has_room = || near.iter().all(|p| !p.touches(&dot(to, via.0 / 2 + SOLDER), 0));
            let made = |via| Way {
                from: pad.position, to, width, via, layer: on.name().to_string(), net: board.nets[pad.net.0 as usize].clone(),
            };
            let length = pad.position.distance(to);
            if areas.iter().any(|p| is_other(&p)) && has_room() {
                all.push((false, length, made(Some(via))));
            }
            if areas.iter().any(|p| is_beside(&p)) {
                all.push((true, length, made(None)));
            }
        }
    }
    all.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    all.into_iter().map(|w| w.2).collect()
}

/// The largest piece of each area on each layer. A pad that only reaches a smaller one may be joined to
/// nothing else there.
fn large(board: &Board) -> Vec<Piece> {
    let mut all = pieces(board);
    let extent = |p: &Piece| {
        let (w, h) = p.copper.bounds().size();
        w as f64 * h as f64
    };
    all.sort_by(|a, b| extent(b).total_cmp(&extent(a)));
    let mut seen = HashSet::new();
    all.retain(|p| seen.insert((p.zone, p.layer)));
    all
}
