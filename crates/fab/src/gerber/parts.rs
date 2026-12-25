//! Position files in the Gerber format, one for each side.

use super::aperture::Kind;
use super::attribute::{Function, Meta, Owner, PadName, name};
use super::cross::{Local, moved};
use super::layer::Plot;
use super::pad::{corner_radius, corner_set, trapezoid};
use super::solid::bounds;
use super::writer::{Path, Writer};
use super::{GerberOptions, Shared, board_origin, header};
use crate::place::{half_turn, is_placed, unescape};
use crate::{File, Job, copper_layers};
use ecad_board::{Board, Footprint, Layer, Pad, PadCopper, PadShape, PadStack};
use ecad_geom::{Angle, MM, Nm, Pt, Rect, pt};
use ecad_poly::{Fit, angle};
use std::fmt::Write;

/// Sizes of the marks. They mean nothing, but are the same in every file.
const MIDDLE: Nm = MM * 3 / 10;
const FIRST_PIN: Nm = MM * 36 / 100;
const PIN: Nm = MM / 10;
const LINE: Nm = MM / 10;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct GerberPlaceOptions {
    /// Draws the board's edge as well.
    pub edge: bool,
    /// Leaves out parts marked "do not populate".
    pub skip_dnp: bool,
    /// Leaves out parts that are not in the bill of materials.
    pub skip_unlisted: bool,
}

/// The positions of all parts that a machine places, first the front, then the back.
pub fn gerber_places(job: &Job, options: &GerberPlaceOptions) -> [File; 2] {
    [Layer::F_CU, Layer::B_CU].map(|side| one_side(job, options, side))
}

fn one_side(job: &Job, options: &GerberPlaceOptions, side: Layer) -> File {
    let board = job.board;
    // As in KiCad, the board says where 0, 0 is.
    let origin = board_origin(board);
    let shared = Shared::new(board, GerberOptions { origin, ..GerberOptions::default() });
    let mut plot = Plot { shared: &shared, layer: Layer::EDGE, writer: Writer::new(origin) };
    let parts = board.footprints.iter().filter(|f| {
        f.side == side
            && is_placed(f)
            && !(options.skip_dnp && f.has_attribute("dnp"))
            && !(options.skip_unlisted && f.has_attribute("exclude_from_bom"))
    });
    for fp in parts.clone() {
        plot.part(job, fp);
    }
    if options.edge {
        plot.drawings(board);
        for fp in parts {
            fp.shapes.iter().for_each(|s| plot.shape(s, Some(fp)));
        }
    }
    let (end, function) = match side {
        Layer::B_CU => ("bottom", format!("Component,L{},Bot", copper_layers(board).count())),
        _ => ("top", "Component,L1,Top".to_owned()),
    };
    File {
        name: format!("{}-pnp_{end}.gbr", job.name),
        text: plot.writer.finish(header(job, &function, "Positive")),
    }
}

/// What a machine wants to know about a part.
fn details(board: &Board, fp: &Footprint) -> String {
    // Old boards only say so if a part has no through holes.
    let old = board.version < 20_200_826 && fp.attributes.is_empty();
    let (library, package) = fp.lib_id.split_once(':').unwrap_or(("", &fp.lib_id));
    let mut out = String::new();
    for (kind, text) in [("CFtp", package), ("CVal", &unescape(fp.value())), ("CLbN", library)] {
        if !text.is_empty() {
            let _ = writeln!(out, "%TO.{kind},{}*%", name(text));
        }
    }
    let mount = match () {
        () if old || fp.has_attribute("through_hole") => "TH",
        () if fp.has_attribute("smd") => "SMD",
        () => "Other",
    };
    let turn = fp.transform.rotate;
    let turn = if fp.side == Layer::B_CU { Angle(180.0 + half_turn(turn)) } else { turn };
    let _ = writeln!(out, "%TO.CMnt,{mount}*%\n%TO.CRot,{}*%", short(half_turn(turn)));
    out
}

/// A number with six digits at most.
fn short(v: f64) -> String {
    let whole = if v.abs() >= 100.0 { 3 } else { 1 + usize::from(v.abs() >= 10.0) };
    let text = format!("{v:.*}", 6 - whole);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_owned() } else { text.to_owned() }
}

fn join(a: Rect, b: Rect) -> Rect {
    if a.is_empty() { b } else { a.union(b) }
}

/// The boxes of a long shape with round ends, without its position.
fn long(size: Pt, turn: f64) -> Rect {
    let half = pt(size.x / 2, size.y / 2);
    let radius = half.x.min(half.y);
    let end = angle::rotated(pt(half.x - radius, half.y - radius), turn);
    Rect::of([end, pt(-end.x, -end.y)]).grown(radius)
}

impl Plot<'_> {
    fn part(&mut self, job: &Job, fp: &Footprint) {
        let reference = ecad_scene::shown(fp.reference(), job.board, Some(fp), "");
        let owner = Owner { part: Some(&reference), ..Owner::default() };
        let middle = Meta { function: Function::PartMiddle, owner };
        let at = fp.transform.translate;
        self.writer.flash_part(at, MIDDLE, &middle, &details(job.board, fp));

        let yard = match fp.side {
            Layer::B_CU => Layer::B_COURTYARD,
            _ => Layer::F_COURTYARD,
        };
        let yard = ecad_shape::closed::courtyard(fp, yard);
        if yard.is_good && !yard.area.is_empty() {
            let outline = Meta { function: Function::Courtyard, owner };
            for p in &yard.area.polygons {
                self.writer.outline(Path::closed(&p.outline), LINE, &outline);
            }
        } else if let Some(corners) = self.pads_box(fp) {
            let outline = Meta { function: Function::PadsOutline, owner };
            self.writer.outline(Path::closed(&corners), LINE, &outline);
        }

        self.writer.name_pads();
        let pads = || fp.pads.iter().filter(|p| p.layers.contains(fp.side));
        let is_first = |p: &&Pad| matches!(&*p.number, "1" | "A1");
        let rest = pads().filter(|p| !is_first(p));
        let marks = pads().filter(is_first).map(|p| (p, Kind::Diamond, FIRST_PIN));
        for (p, kind, size) in marks.chain(rest.map(|p| (p, Kind::Circle, PIN))) {
            let pin = self.shared.pin_function(p);
            let pad = PadName { part: &reference, number: &p.number, pin: &pin };
            let owner = Owner { pad: Some(pad), ..Owner::default() };
            let meta = Meta { function: Function::Pin, owner };
            self.writer.flash(p.position, kind, pt(size, size), 0, 0.0, &meta);
        }
        self.writer.end_part();
    }

    /// The box around a pad's copper on all layers and its hole.
    fn pad_box(&self, local: &Local, p: &Pad) -> Rect {
        let at = local.point(p.position);
        let turn = (p.angle + -local.0.transform.rotate).normalized().0;
        let copper = |c: &PadCopper| {
            let middle = at + angle::rotated(c.offset, turn);
            let r = self.copper_box(c, turn);
            Rect { min: r.min + middle, max: r.max + middle }
        };
        let all = match &p.stack {
            PadStack::Same(c) => copper(c),
            PadStack::FrontInnerBack { front, inner, back } => {
                [front, inner, back].map(copper).into_iter().fold(Rect::EMPTY, join)
            }
            PadStack::Custom(layers) => {
                layers.iter().map(|(_, c)| copper(c)).fold(Rect::EMPTY, join)
            }
        };
        let hole = p.drill.map_or(Pt::default(), |d| d.size);
        let hole = long(hole, turn);
        join(all, Rect { min: hole.min + at, max: hole.max + at })
    }

    /// Around 0, 0.
    fn copper_box(&self, c: &PadCopper, turn: f64) -> Rect {
        let half = pt(c.size.x / 2, c.size.y / 2);
        let corners = |ring: &[Pt], radius| {
            Rect::of(ring.iter().map(|&p| angle::rotated(p, turn))).grown(radius)
        };
        let plain = |half: Pt, radius| {
            let ring = [half, pt(-half.x, half.y), pt(-half.x, -half.y), pt(half.x, -half.y)];
            corners(&ring, radius)
        };
        match &c.shape {
            PadShape::Circle => Rect::of([Pt::default()]).grown(half.x),
            PadShape::Oval => long(c.size, turn),
            PadShape::Rect => plain(half, 0),
            PadShape::RoundRect { radius_ratio } => {
                let radius = corner_radius(c.size, *radius_ratio);
                plain(half - pt(radius, radius), radius)
            }
            PadShape::Trapezoid { delta } => corners(&trapezoid(c.size, *delta), 0),
            PadShape::ChamferedRect { radius_ratio, chamfer_ratio, corners } => {
                let radius = corner_radius(c.size, *radius_ratio);
                let look = corner_set(radius, *chamfer_ratio, corners);
                let error = self.shared.max_error;
                let zero = Pt::default();
                let ring = ecad_poly::rect(zero, c.size, Angle(turn), &look, 0, error, Fit::Inside);
                Rect::of(ring)
            }
            PadShape::Custom { round_anchor, shapes } => {
                let anchor = match round_anchor {
                    true => Rect::of([Pt::default()]).grown(half.x),
                    false => plain(half, 0),
                };
                let turned = |g| moved(g, |p| angle::rotated(p, turn), Angle(turn));
                shapes.iter().map(|s| bounds(&turned(&s.geometry), s.width)).fold(anchor, join)
            }
        }
    }

    /// The corners of the smallest box around all pads that is turned like the part.
    fn pads_box(&self, fp: &Footprint) -> Option<[Pt; 4]> {
        let local = Local(fp);
        let r = fp.pads.iter().map(|p| self.pad_box(&local, p)).fold(Rect::EMPTY, join);
        if r.is_empty() {
            return None;
        }
        let (top, bottom) = match fp.side {
            Layer::B_CU => (r.max.y, r.min.y),
            _ => (r.min.y, r.max.y),
        };
        let corners = [(r.min.x, top), (r.min.x, bottom), (r.max.x, bottom), (r.max.x, top)];
        Some(corners.map(|(x, y)| local.board(pt(x, y))))
    }
}

#[cfg(test)]
mod tests {
    use super::short;

    #[test]
    fn numbers() {
        assert_eq!(short(-90.0), "-90");
        assert_eq!(short(22.5), "22.5");
        assert_eq!(short(-0.0), "0");
        assert_eq!(short(157.123456), "157.123");
        assert_eq!(short(100.0), "100");
    }
}
