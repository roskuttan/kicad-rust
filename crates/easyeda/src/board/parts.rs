//! Parts, pads and holes.

use super::layers::number;
use super::{Converter, head_values, text, values};
use crate::path::{Path, area};
use crate::record::{Group, LARGEST, Record, find, plain};
use ecad_geom::{Angle, Chain, Geometry, Nm, Pt, pt};
use ecad_import::board::*;
use ecad_import::{Level, Report, file_name, map_geometry};
use std::collections::{HashMap, HashSet};

/// Less paste than this means none at all.
const NO_PASTE: Nm = -10_000_000;

/// A field of a part that is not shown.
pub fn hidden(name: &str, text: impl Into<String>, back: bool) -> Field {
    Field { name: name.to_owned(), text: Text::hidden(text, back) }
}

/// A pad with a hole for a via of a part.
pub fn via_pad(via: &Via, at: Pt, number: String) -> Pad {
    let size = pt(via.size, via.size);
    Pad {
        kind: PadKind::ThroughHole,
        hole: Some(Hole { size: pt(via.hole, via.hole), slot: false }),
        net: via.net,
        copper: Stack::Same(Copper { shape: PadShape::Circle, size, offset: Pt::default() }),
        connect: Some(Connect::Solid),
        ..Pad::smd(number, at, size, LayerSet::ALL_COPPER)
    }
}

/// A hole without copper.
pub fn hole_pad(at: Pt, size: Nm) -> Pad {
    let size = pt(size, size);
    let layers = LayerSet::ALL_COPPER | LayerSet::of(&[Layer::F_MASK, Layer::B_MASK]);
    Pad {
        kind: PadKind::Mechanical,
        hole: Some(Hole { size, slot: false }),
        copper: Stack::Same(Copper { shape: PadShape::Circle, size, offset: Pt::default() }),
        ..Pad::smd("", at, size, layers)
    }
}

impl<'a> Converter<'a> {
    pub fn part(&mut self, group: Group<'a>) {
        let head = &group.head;
        let back = head.text(7) == "2";
        let all = head_values(head);
        let name = find(&all, "package").trim();
        let turn = head.angle(4);
        let id = head.text(6);
        let count = self.board.footprints.len();
        let mut f = Footprint {
            key: if id.is_empty() { format!("part {count}") } else { id.to_owned() },
            name: if name.is_empty() { "Unnamed".to_owned() } else { file_name(name) },
            position: self.origin.at(head, 1),
            // Parts are turned over from top to bottom here, and from left to right there.
            angle: if back { Angle(turn.0 - 180.0).normalized() } else { turn },
            back,
            locked: head.yes(10),
            ..Footprint::default()
        };
        f.fields = vec![hidden("Reference", "", back), hidden("Value", "", back)];
        for (name, value) in values(&all) {
            f.fields.push(hidden(&name, value, back));
        }
        self.fill(&mut f, &group.lines);
        self.fit(&mut f, false);
        // Copper that touches no pad only belongs to its net, so it goes to the board.
        let (own, loose): (Vec<Drawing>, Vec<Drawing>) =
            std::mem::take(&mut f.drawings).into_iter().partition(|d| d.net == 0);
        f.drawings = own;
        for d in loose {
            let geometry = map_geometry(&d.geometry, &|p| f.global(p));
            self.board.drawings.push(Drawing { geometry, ..d });
        }
        self.board.footprints.push(f);
    }

    /// Puts what is in a part into it.
    pub fn fill(&mut self, f: &mut Footprint, lines: &[&'a str]) {
        let mut vias = Vec::new();
        for line in lines {
            let r = Record::new(line);
            match r.kind() {
                "PAD" => {
                    if let Some(pad) = self.pad(&r, f) {
                        f.pads.push(pad);
                    }
                }
                "HOLE" => {
                    let size = r.size(3).unwrap_or(0).saturating_mul(2);
                    if size > 0 {
                        f.pads.push(hole_pad(inside(f, self.origin.at(&r, 1)), size));
                    }
                }
                "VIA" => {
                    let net = self.net(r.text(4));
                    vias.extend(self.via(&r, net));
                }
                "TEXT" => self.part_text(&r, f),
                "SVGNODE" if self.model(line, f, lines) => {}
                "COPPERAREA" => {
                    let text = "Copper areas inside of parts";
                    self.report.item(Level::Lost, text, f.name.as_str());
                }
                _ => {
                    let layer: u32 = match r.kind() {
                        "SOLIDREGION" => r.text(1),
                        "TRACK" | "ARC" => r.text(2),
                        _ => r.text(5),
                    }
                    .parse()
                    .unwrap_or(0);
                    let on_part = (number::BODY..=number::MARKS).contains(&layer);
                    for mut d in self.draw(&r, line) {
                        if on_part && f.back {
                            d.layers = LayerSet::of(&[Layer::B_FAB]);
                        }
                        d.geometry = map_geometry(&d.geometry, &|p| inside(f, p));
                        f.drawings.push(d);
                    }
                }
            }
        }
        for via in vias {
            let at = inside(f, via.position);
            let under = |p: &&Pad| {
                let on = |l: Layer| p.layers.contains(l) && p.area_on(l).contains(at);
                !p.number.is_empty() && p.net == via.net && (on(Layer::F_CU) || on(Layer::B_CU))
            };
            match f.pads.iter().find(under).map(|p| p.number.clone()) {
                Some(number) => f.pads.push(via_pad(&via, at, number)),
                None if via.net != 0 => self.board.vias.push(via),
                None => f.pads.push(via_pad(&via, at, String::new())),
            }
        }
    }

    /// What can only be done once everything is in a part.
    pub fn fit(&mut self, f: &mut Footprint, library: bool) {
        f.join_copper();
        f.mounting = Mounting::of(&f.pads);
        if library {
            for t in f.fields.iter_mut().map(|f| &mut f.text).chain(&mut f.texts) {
                t.keep_upright = false;
            }
        }
    }

    fn part_text(&mut self, r: &Record, f: &mut Footprint) {
        let layer = self.on(r, 7).first().copied().unwrap_or(Layer::F_SILK);
        let layer = if layer == Layer::EDGE { Layer::DWGS } else { layer };
        let field = match r.text(1) {
            "P" => Some(0),
            "N" => Some(1),
            _ => None,
        };
        let Some(mut t) = text::text(r, self.origin, layer) else { return };
        self.has_fonts |= t.visible && text::has_font(r);
        t.position = inside(f, t.position);
        match field {
            Some(at) => f.fields[at].text = t,
            None if t.visible => f.texts.push(t),
            None => {}
        }
    }

    fn pad(&mut self, r: &Record<'a>, f: &Footprint) -> Option<Pad> {
        let center = self.origin.at(r, 2);
        let size = pt(r.size(4).unwrap_or(0), r.size(5).unwrap_or(0));
        let hole = r.size(9).unwrap_or(0).max(0).saturating_mul(2);
        let layer: u32 = r.text(6).parse().unwrap_or(number::TOP);
        let number = plain(r.text(8));
        let what = || format!("{} of {}", number, f.name);
        if size.x <= 0 || size.y <= 0 {
            self.report.item(Level::Lost, "Pads without a size", what());
            return None;
        }
        let through = layer == number::MULTI && hole > 0;
        let plated = r.text(15) != "N";
        let mut turn = r.angle(11);
        let slot = through.then(|| self.slot(r, hole)).flatten();
        let mut layers = match layer {
            number::TOP => LayerSet::of(&[Layer::F_CU, Layer::F_MASK, Layer::F_PASTE]),
            number::BOTTOM => LayerSet::of(&[Layer::B_CU, Layer::B_MASK, Layer::B_PASTE]),
            number::MULTI => LayerSet::ALL_COPPER | LayerSet::of(&[Layer::F_MASK, Layer::B_MASK]),
            _ => self.on(r, 6).into_iter().collect(),
        };
        if layers.is_empty() {
            return None;
        }
        let outline = || {
            let place = |p: ecad_geom::Vec2| self.origin.place(p.x, p.y);
            Path::points(r.text(10)).into_iter().map(place).collect::<Vec<Pt>>()
        };
        let ring = match r.text(1) {
            "POLYGON" => Some(outline()),
            // KiCad has no pads like this.
            "ELLIPSE" if (size.x - size.y).abs() > 1_000 => {
                let (major, minor) = (size.x / 2, size.y / 2);
                Some(ecad_poly::ellipse(center, major, minor, turn.0, None, 5_000))
            }
            _ => None,
        };
        // A slot has to lie along one of the pad's sides, so another one turns the pad.
        let mut own = ring;
        let mut hole_size = pt(hole, hole);
        if let Some((length, along)) = slot {
            hole_size = slot_in(turn, pt(length, hole), along).unwrap_or_else(|| {
                let shape = shape_of(r, size).area(center, turn);
                own = own.take().or(shape.polygons.into_iter().next().map(|p| p.outline));
                turn = along;
                pt(length, hole)
            });
        }
        let copper = match own {
            None => shape_of(r, size),
            Some(ring) => {
                if ring.len() < 3 {
                    self.report.item(Level::Lost, "Pads without a shape", what());
                    return None;
                }
                custom(ring, center, turn, hole_size)?
            }
        };
        let copper = Copper { offset: Pt::default(), ..copper };
        let paste = r.length(17).unwrap_or(0);
        if paste <= NO_PASTE || paste.saturating_mul(2) <= -size.x.min(size.y) {
            layers = without(layers, [Layer::F_PASTE, Layer::B_PASTE]);
        }
        let margin = r.length(18);
        if margin.is_some_and(|m| m <= NO_PASTE || m.saturating_mul(2) <= -size.x.min(size.y)) {
            layers = without(layers, [Layer::F_MASK, Layer::B_MASK]);
        }
        let net = self.net(r.text(7));
        let kind = match (through, plated) {
            (true, true) => PadKind::ThroughHole,
            (true, false) => PadKind::Mechanical,
            _ => PadKind::Smd,
        };
        if layer != number::MULTI && hole > 0 {
            let text = "Holes in pads that are only on one side";
            self.report.item(Level::Lost, text, what());
        }
        let on_both = layer == number::MULTI && !through;
        if on_both {
            layers = layers | LayerSet::of(&[Layer::F_PASTE, Layer::B_PASTE]);
        }
        Some(Pad {
            kind,
            angle: (turn - f.angle).normalized(),
            hole: through.then_some(Hole { size: hole_size, slot: hole_size.x != hole_size.y }),
            net,
            copper: Stack::Same(copper),
            mask_margin: margin.filter(|m| *m != self.layers.mask_margin && *m > NO_PASTE),
            paste_margin: (paste != 0 && paste > NO_PASTE).then_some(paste),
            ..Pad::smd(number, inside(f, center), size, layers)
        })
    }

    /// The length and the direction of the hole of a pad, if it is not round.
    fn slot(&self, r: &Record, hole: Nm) -> Option<(Nm, Angle)> {
        let length = r.size(13).filter(|l| *l > hole)?;
        let points = Path::points(r.text(14));
        let along = match points[..] {
            [a, .., b] if a != b => Angle((a.y - b.y).atan2(b.x - a.x).to_degrees()),
            // Nothing says it, so it lies along the longer side.
            _ if r.number(4) < r.number(5) => r.angle(11) + Angle(90.0),
            _ => r.angle(11),
        };
        Some((length, along.normalized()))
    }

    /// A pad or a hole that lies on the board by itself becomes a part.
    pub fn free_pad(&mut self, r: &Record<'a>) {
        let position = self.origin.at(r, if r.kind() == "PAD" { 2 } else { 1 });
        let mut f = Footprint { position, ..Footprint::default() };
        let pad = if r.kind() == "PAD" {
            f.back = r.text(6) == "2";
            f.angle = r.angle(11);
            f.locked = r.yes(16);
            self.pad(r, &f)
        } else {
            f.locked = r.yes(5);
            let size = r.size(3).unwrap_or(0).saturating_mul(2);
            (size > 0).then(|| hole_pad(Pt::default(), size))
        };
        if let Some(pad) = pad {
            self.board.footprints.push(lone_pad(pad, f, &mut self.free));
        }
    }
}

/// How many parts were made for pads without one, by the start of their name.
pub type Free = HashMap<&'static str, u32>;

/// Makes a part of a pad or a hole that lies on the board by itself. `at` says where.
pub fn lone_pad(pad: Pad, at: Footprint, free: &mut Free) -> Footprint {
    let mm = |v: Nm| ecad_geom::format_mm((v + 5_000) / 10_000 * 10_000);
    let size = pad.copper.front().size;
    let round = |s: Pt| if s.x == s.y { mm(s.x) } else { format!("{}x{}", mm(s.x), mm(s.y)) };
    let (kind, start, measure) = match pad.hole {
        Some(h) if pad.kind == PadKind::Mechanical => ("Hole", "H", round(h.size)),
        Some(h) => ("PlatedHole", "H", round(h.size)),
        None => ("Pad", "PAD", format!("{}x{}", mm(size.x), mm(size.y))),
    };
    let count = free.entry(start).or_default();
    *count += 1;
    Footprint {
        key: format!("{kind} {count} {} {}", at.position.x, at.position.y),
        name: format!("{kind}_{measure}mm"),
        fields: vec![
            hidden("Reference", format!("{start}{count}"), at.back),
            hidden("Value", format!("{kind} {measure} mm"), at.back),
        ],
        pads: vec![pad],
        board_only: true,
        not_in_bom: true,
        not_in_positions: true,
        ..at
    }
}

/// The size of a slot as a pad has it that is turned by `turn`. `None` if it lies along none of the
/// pad's sides.
pub fn slot_in(turn: Angle, size: Pt, along: Angle) -> Option<Pt> {
    let off = (along.0 - turn.0).rem_euclid(180.0);
    let near = |a: f64| (off - a).abs() < 0.5;
    if near(0.0) || near(180.0) {
        return Some(size);
    }
    near(90.0).then(|| pt(size.y, size.x))
}

/// Copper with the shape of a ring, for a pad at `center` that is turned.
pub fn custom(ring: Vec<Pt>, center: Pt, turn: Angle, hole: Pt) -> Option<Copper> {
    let near = |v: Nm| v.clamp(-LARGEST, LARGEST);
    let ring = ring.into_iter().map(|p| p - center);
    let mut own = area([ring.map(|p| pt(near(p.x), near(p.y)).rotated(-turn)).collect()]);
    own.fracture();
    let polygon = own.polygons.first()?;
    let zero = Pt::default();
    // KiCad joins the shape with a small pad, which must not reach out of it.
    let room = polygon.outline.iter().map(|p| p.distance(zero)).fold(f64::MAX, f64::min);
    let edges = ecad_poly::edges(&polygon.outline);
    let near = edges.map(|e| f64::from(e.distance_to(zero))).fold(room, f64::min);
    let across = if polygon.contains(zero) { (near * 1.8) as Nm } else { 0 };
    let across = across.min(2_000_000).max(hole.x.min(hole.y)).max(1_000);
    let chain = |p: &ecad_poly::Polygon| Geometry::Polygon(Chain::from_points(p.outline.clone()));
    let shapes = own.polygons.iter().map(|p| Drawing::filled(chain(p), Layer::F_CU)).collect();
    let shape = PadShape::Custom { round_anchor: true, shapes };
    Some(Copper { shape, size: pt(across, across), offset: zero })
}

/// Makes ids and designators differ from each other.
pub fn name_parts(board: &mut Board, report: &mut Report) {
    let mut keys = HashSet::new();
    let real = |f: &Footprint| !f.board_only;
    let given = board.footprints.iter().filter(|f| real(f));
    let mut taken: HashSet<String> = given.map(|f| f.reference().to_owned()).collect();
    let mut twice = HashSet::new();
    let mut number = 0;
    for (i, f) in board.footprints.iter_mut().enumerate() {
        if !keys.insert(f.key.clone()) {
            f.key = format!("{} {i}", f.key);
            keys.insert(f.key.clone());
        }
        let own = f.reference().to_owned();
        if real(f) && !own.is_empty() {
            if !twice.insert(own.clone()) {
                let text = "Designators that several parts have, in the original too";
                report.item(Level::Info, text, own);
            }
            continue;
        }
        // Those of holes are ours, so they give way.
        if !real(f) && taken.insert(own.clone()) {
            continue;
        }
        let start = own.trim_end_matches(|c: char| c.is_ascii_digit());
        let start = if start.is_empty() { "UNK" } else { start };
        let free = loop {
            number += 1;
            let name = format!("{start}{number}");
            if taken.insert(name.clone()) {
                break name;
            }
        };
        if real(f) {
            let text = "Parts without a designator got one";
            report.item(Level::Info, text, free.as_str());
        }
        f.fields[0].text.text = free;
    }
}

pub fn without(layers: LayerSet, gone: [Layer; 2]) -> LayerSet {
    layers.iter().filter(|l| !gone.contains(l)).collect()
}

/// The shape of a pad that has a name for it.
fn shape_of(r: &Record, size: Pt) -> Copper {
    let shape = match r.text(1) {
        "RECT" => PadShape::Rect,
        _ if size.x == size.y => PadShape::Circle,
        _ => PadShape::Oval,
    };
    Copper { shape, size, offset: Pt::default() }
}

/// Where something is in a part. In damaged files it can be further away than areas can reach.
pub fn inside(f: &Footprint, p: Pt) -> Pt {
    let near = |v: Nm| v.clamp(-2 * LARGEST, 2 * LARGEST);
    let p = f.local(p);
    pt(near(p.x), near(p.y))
}
