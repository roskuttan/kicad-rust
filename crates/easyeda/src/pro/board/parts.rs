//! Parts, and the footprints they are made of.

use super::super::archive::{Archive, Device, Document, wanted};
use super::super::row::{Row, number as read_number, text};
use super::super::shape::{self, MIL, mil};
use super::super::sheet::{is_internal, resolve};
use super::layers::number;
use super::rules::{COVERED, connect};
use super::{Converter, bodies};
use crate::board::content;
use crate::board::parts::{custom, hidden, hole_pad, inside, lone_pad, slot_in, via_pad, without};
use crate::record::LARGEST;
use ecad_geom::{Angle, Nm, Pt, pt};
use ecad_import::board::*;
use ecad_import::{Level, Sides};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashMap;

/// A larger hole is cut with the outline of the board and not drilled.
const LARGEST_DRILL: Nm = 6_500_000;

/// Holes that are less off the middle of their pads only are so because of rounding.
const OFF: Nm = 2_540;

/// A part of a board or a sheet, with all that is said about it.
pub struct Component<'a> {
    pub row: &'a Row,
    about: HashMap<Cow<'a, str>, &'a Row>,
    device: Option<&'a Device>,
}

impl<'a> Component<'a> {
    /// The parts of a drawing.
    pub fn all(doc: &'a Document, file: &'a Archive) -> Vec<Component<'a>> {
        let mut about: HashMap<Cow<str>, HashMap<Cow<str>, &Row>> = HashMap::new();
        for r in doc.all("ATTR") {
            about.entry(r.text("parentId")).or_default().insert(r.text("key"), r);
        }
        let all = doc.all("COMPONENT").map(|row| {
            let about = about.remove(row.id.as_str()).unwrap_or_default();
            let device = about.get("Device").map(|r| r.text("value")).unwrap_or_default();
            Component { row, about, device: file.devices.get(device.as_ref()) }
        });
        all.collect()
    }

    fn raw(&self, name: &str) -> String {
        let own = self.about.get(name).map(|r| r.text("value"));
        let own = own.or_else(|| self.row.get("attrs")?.get(name).map(text));
        let own = own.filter(|v| !v.is_empty());
        own.map_or_else(|| self.device.map_or("", |d| d.value(name)).to_owned(), Cow::into_owned)
    }

    pub fn value(&self, name: &str) -> String {
        resolve(&self.raw(name), &|n| self.raw(n), 4)
    }

    /// Which footprint it needs.
    pub fn need(&self) -> Need {
        need(&|name| self.value(name))
    }

    /// What is said about it that is of use to people, by name.
    fn facts(&self) -> Vec<(String, String)> {
        let own = self.row.get("attrs").and_then(Value::as_object).into_iter().flatten();
        let device = self.device.iter().flat_map(|d| &d.values).map(|(n, _)| n.clone());
        let mut out: Vec<(String, String)> = Vec::new();
        for name in own.map(|(n, _)| n.clone()).chain(device) {
            let value = self.value(&name);
            let known = out.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name));
            let is_own = name == "Datasheet" || name == "Description" || !is_internal(&name);
            if is_own && !known && !value.is_empty() {
                out.push((name, value));
            }
        }
        out
    }
}

/// A footprint and how high the part on it is, in micrometres. Zero if nobody knows, and `None`
/// if it has no model.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
pub struct Need {
    pub footprint: String,
    pub height: Option<i64>,
}

/// The footprint of a part that has these values.
pub fn need(value: &dyn Fn(&str) -> String) -> Need {
    let (title, model) = (value("3D Model Title"), value("3D Model"));
    let height = (!title.is_empty() || !model.is_empty())
        .then(|| bodies::height(&title, &value("3D Model Transform")));
    Need { footprint: value("Footprint"), height }
}

/// A footprint of the file as we have it.
pub struct Template {
    /// Its place in [`Board::templates`].
    pub at: usize,
    /// The ids of the first pads in it.
    pub pads: Vec<String>,
}

/// The copper of a pad on one layer, in the places of its footprint.
enum Form {
    Named(Copper),
    /// It has a shape of its own.
    Ring(Vec<Pt>),
}

/// The type and the numbers of a shape or a hole, in either version.
fn kind_and_size(v: &Value) -> (Cow<'_, str>, [Nm; 2], f64) {
    let get = |name: &str, at: usize| {
        let v = v.get(name).or_else(|| v.get(at))?;
        read_number(v)
    };
    let word = ["padType", "holeType"].iter().find_map(|n| v.get(*n)).or_else(|| v.get(0));
    let size = |name, at| get(name, at).map_or(0, mil).clamp(-LARGEST, LARGEST);
    let size = [size("width", 1), size("height", 2)];
    (word.map(text).unwrap_or_default(), size, get("radius", 3).unwrap_or(0.0))
}

impl Converter<'_> {
    fn point(&self, r: &Row, x: &str, y: &str) -> Pt {
        let (x, y) = (r.number(x).unwrap_or(0.0), r.number(y).unwrap_or(0.0));
        self.origin.place(x * MIL, -y * MIL)
    }

    /// The shape of a pad at `center` that is turned.
    fn form(&self, v: &Value, center: Pt, turn: Angle) -> Option<Form> {
        let (kind, [w, h], radius) = kind_and_size(v);
        let turned = |ring: Vec<Pt>| -> Vec<Pt> {
            ring.into_iter().map(|p| (p - center).rotated(turn) + center).collect()
        };
        let named = |shape| Form::Named(Copper { shape, size: pt(w, h), offset: Pt::default() });
        let is_round = (w - h).abs() <= 1_000;
        Some(match kind.as_ref() {
            "POLY" | "POLYGON" => {
                let path = shape::path(v.get("path").or_else(|| v.get(1)), MIL);
                let ring = path.outlines(self.origin).into_iter().next()?.flat(5_000.0);
                Form::Ring(turned(ring))
            }
            "NGON" => {
                let sides = v.get("sides").or_else(|| v.get(2)).and_then(read_number)?;
                let sides = sides.clamp(3.0, 360.0) as u32;
                let corner =
                    |i| pt(w / 2, 0).rotated(Angle(360.0 / f64::from(sides) * f64::from(i)));
                Form::Ring(turned((0..sides).map(|i| corner(i) + center).collect()))
            }
            _ if w <= 0 || h <= 0 => return None,
            "RECT" if radius > 0.0 => {
                named(PadShape::RoundRect { radius: (radius / 200.0).min(0.5) })
            }
            "RECT" => named(PadShape::Rect),
            _ if is_round => named(PadShape::Circle),
            "ELLIPSE" => Form::Ring(ecad_poly::ellipse(center, w / 2, h / 2, turn.0, None, 5_000)),
            _ => named(PadShape::Oval),
        })
    }

    pub fn pad(&mut self, r: &Row, of: &str) -> Option<Pad> {
        let center = self.point(r, "centerX", "centerY");
        let turn = Angle(r.number("padAngle").unwrap_or(0.0)).normalized();
        let layer = r.count("layerId").unwrap_or(number::TOP);
        let number = r.text("num").into_owned();
        let what = || format!("{number} of {of}");
        let shape = r.get("defaultPad").and_then(|v| self.form(v, center, turn));
        let hole = r.get("hole").map(kind_and_size).filter(|(_, s, _)| s[0] > 0);
        let hole = hole.map(|(kind, [w, h], _)| match kind.as_ref() {
            "SLOT" if h > 0 => pt(w, h),
            _ => pt(w, w),
        });
        let Some(shape) = shape else {
            // Holes without copper may have none.
            let own = hole.filter(|h| h.x == h.y).map(|h| hole_pad(center, h.x));
            if own.is_none() {
                self.report.item(Level::Lost, "Pads without a size or a shape", what());
            }
            return own;
        };
        let through = layer == number::MULTI && hole.is_some();
        if layer != number::MULTI && hole.is_some() {
            let text = "Holes in pads that are only on one side";
            self.report.item(Level::Lost, text, what());
        }

        // The hole can be off the middle, and KiCad has the place of the hole.
        let mut position = center;
        if through {
            let off = |name: &str| r.number(name).map_or(0, mil);
            let off = pt(off("padOffsetX"), -off("padOffsetY"));
            if off.x.abs() > OFF || off.y.abs() > OFF {
                position = off.rotated(turn) + center;
            }
        }
        // A slot has to lie along one of the pad's sides, so another one turns the pad.
        let along = turn + Angle(r.number("relativeAngle").unwrap_or(0.0));
        let size = hole.filter(|_| through).unwrap_or_default();
        let (hole_size, angle) = match slot_in(turn, size, along) {
            _ if size.x == size.y => (size, turn),
            Some(size) => (size, turn),
            None => (size, along.normalized()),
        };
        let copper = |form: Form| match form {
            Form::Named(c) if angle == turn => {
                Some(Copper { offset: (center - position).rotated(-turn), ..c })
            }
            Form::Named(c) => {
                let ring = c.area(center, turn).polygons.into_iter().next()?.outline;
                custom(ring, position, angle, hole_size)
            }
            Form::Ring(ring) if ring.len() > 2 => custom(ring, position, angle, hole_size),
            Form::Ring(_) => None,
        };
        let Some(front) = copper(shape) else {
            self.report.item(Level::Lost, "Pads without a size or a shape", what());
            return None;
        };
        let small = front.size.x.min(front.size.y);
        let mut stack = Stack::Same(front.clone());
        let special = r.list("specialPad");
        if !special.is_empty() && layer == number::MULTI {
            // Each says between which layers a pad looks otherwise.
            let mut all = Vec::new();
            for l in self.layers.copper().iter() {
                let own = l.copper_depth();
                let here = special.iter().find_map(|s| {
                    let layer = |at| {
                        let n = s.get(at).and_then(read_number)?;
                        self.layers.get(n as i64).map(Layer::copper_depth)
                    };
                    let (from, to) = (layer(0)?, layer(1)?);
                    (from.min(to)..=from.max(to)).contains(&own).then(|| s.get(2)).flatten()
                });
                let here = here.and_then(|v| self.form(v, center, turn)).and_then(copper);
                all.push((l, here.unwrap_or_else(|| front.clone())));
            }
            if all.iter().any(|(_, c)| *c != front) {
                stack = Stack::Custom(all);
            } else {
                let text = "Pads that have another shape on some layers now have one on all";
                self.report.item(Level::Changed, text, what());
            }
        }

        let mut layers = match layer {
            number::TOP => LayerSet::of(&[Layer::F_CU, Layer::F_MASK, Layer::F_PASTE]),
            number::BOTTOM => LayerSet::of(&[Layer::B_CU, Layer::B_MASK, Layer::B_PASTE]),
            number::MULTI => LayerSet::ALL_COPPER | LayerSet::of(&[Layer::F_MASK, Layer::B_MASK]),
            _ => self.on(r).into_iter().collect(),
        };
        if layers.is_empty() {
            return None;
        }
        let is_covered = |v: f64| v <= COVERED || mil(v).saturating_mul(2) <= -small;
        let (top, bottom) = (r.number("topSolderExpansion"), r.number("bottomSolderExpansion"));
        let mask = if layer == number::BOTTOM { bottom } else { top };
        for (own, l) in [(top, Layer::F_MASK), (bottom, Layer::B_MASK)] {
            if own.is_some_and(is_covered) {
                layers = without(layers, [l, l]);
            }
        }
        let is_test = matches!(r.text("padType").as_ref(), "TEST" | "TEST_POINT" | "1");
        let paste = match layer {
            number::BOTTOM => r.number("bottomPasteExpansion"),
            _ => r.number("topPasteExpansion"),
        };
        let no_paste = paste.map_or(is_test, is_covered);
        if no_paste {
            layers = without(layers, [Layer::F_PASTE, Layer::B_PASTE]);
        }
        let given = |v: Option<f64>, usual: Nm| {
            v.filter(|v| !is_covered(*v)).map(mil).filter(|v| *v != usual)
        };
        let plated = r.get("plated").is_none() || r.yes("plated");
        let connect = r.get("connectMode").map(|v| connect(&text(v)));
        let spoke = |name: &str| r.number(name).filter(|v| *v > 0.0).map(mil);
        let thermal = match (connect, spoke("spokeSpace"), spoke("spokeWidth")) {
            (Some(Connect::Thermal), Some(gap), Some(spoke)) => {
                let angle = Angle(r.number("spokeAngle").unwrap_or(90.0));
                Some(Thermal { gap, spoke, angle })
            }
            _ => None,
        };
        Some(Pad {
            kind: match (through, plated) {
                (true, true) => PadKind::ThroughHole,
                (true, false) => PadKind::Mechanical,
                _ => PadKind::Smd,
            },
            angle,
            hole: through.then_some(Hole { size: hole_size, slot: hole_size.x != hole_size.y }),
            net: self.net(&r.text("netName")),
            copper: stack,
            mask_margin: given(mask, self.openings.mask),
            paste_margin: given(paste, self.openings.paste).filter(|_| !through),
            connect,
            thermal,
            unconnected: unconnected(r),
            ..Pad::smd(number, position, Pt::default(), layers)
        })
    }

    /// Round cut-outs that can be drilled. The others are drawn.
    pub fn drilled(&self, r: &Row) -> Option<(Pt, Nm)> {
        let layer = r.count("layerId")?;
        if r.kind != "FILL" || !matches!(layer, number::MULTI | number::HOLES) {
            return None;
        }
        let path = shape::path(r.get("path"), MIL);
        match shape::lines(&path, self.origin, 0)[..] {
            [ecad_geom::Geometry::Circle { center, radius }] if radius <= LARGEST_DRILL / 2 => {
                (radius > 0).then_some((center, radius * 2))
            }
            _ => None,
        }
    }

    /// Reads a footprint. Gives the ids of its pads, too.
    pub fn footprint(
        &mut self,
        doc: &Document,
        need: &Need,
        name: String,
    ) -> (Footprint, Vec<String>) {
        self.origin = super::origin(doc);
        let mut f = Footprint {
            key: name.clone(),
            name: name.clone(),
            description: content(&doc.description),
            fields: vec![hidden("Reference", "REF**", false), hidden("Value", name, false)],
            ..Footprint::default()
        };
        let (mut ids, mut vias) = (Vec::new(), Vec::new());
        for r in &doc.rows {
            match r.kind.as_str() {
                "PAD" => {
                    if let Some(p) = self.pad(r, &f.name) {
                        f.pads.push(p);
                        ids.push(r.id.clone());
                    }
                }
                "VIA" => vias.extend(self.via(r)),
                "FILL" | "POLY" | "LINE" | "ARC" | "IMAGE" => match self.drilled(r) {
                    Some((at, size)) => {
                        f.pads.push(hole_pad(at, size));
                        ids.push(r.id.clone());
                    }
                    None => f.drawings.extend(self.draw(r)),
                },
                "STRING" => {
                    for l in self.text_layers(r) {
                        f.texts.extend(self.text(r, &r.text("text"), l));
                    }
                }
                "REGION" => f.zones.extend(self.region(r)),
                "POUR" => {
                    let text = "Copper areas inside of parts";
                    self.report.item(Level::Lost, text, f.name.as_str());
                }
                _ => self.other(r),
            }
        }
        for via in vias {
            let at = via.position;
            let under = |p: &&Pad| {
                let on = |l: Layer| p.layers.contains(l) && p.area_on(l).contains(at);
                !p.number.is_empty() && (on(Layer::F_CU) || on(Layer::B_CU))
            };
            let number = f.pads.iter().find(under).map(|p| p.number.clone()).unwrap_or_default();
            f.pads.push(via_pad(&via, at, number));
            ids.push(String::new());
        }
        f.join_copper();
        f.mounting = Mounting::of(&f.pads);
        if let Some(height) = need.height {
            self.body(doc, height, &mut f);
        }
        f.place_texts();
        (f, ids)
    }

    /// Puts a part on the board.
    pub fn part(&mut self, c: &Component, template: Option<&Template>, sides: &Sides) {
        let row = c.row;
        let reference = c.value("Designator");
        let mut f = match template {
            Some(t) => self.board.templates[t.at].clone(),
            None => {
                let text = "Parts whose footprints are not in the file";
                self.report.item(Level::Lost, text, reference.as_str());
                let name = c.value("Footprint");
                let name = if name.is_empty() { "Unknown".to_owned() } else { name };
                Footprint { name: ecad_import::file_name(&name), ..Footprint::default() }
            }
        };
        if row.count("layerId") == Some(number::BOTTOM) {
            f.flip(sides);
        }
        f.key.clone_from(&row.id);
        f.locked = row.yes("locked");
        f.position = self.point(row, "x", "y");
        f.angle = Angle(row.number("angle").unwrap_or(0.0)).normalized();
        for t in &mut f.texts {
            t.angle = (t.angle + f.angle).normalized();
        }
        let (mut by_id, mut by_number) = (HashMap::new(), HashMap::new());
        for r in self.pad_nets.remove(row.id.as_str()).into_iter().flatten() {
            let net = self.net(&r.text("padNet"));
            by_id.insert(r.text("padId"), net);
            by_number.insert(r.text("num"), net);
        }
        let ids = template.map_or(&[][..], |t| &t.pads);
        for (i, p) in f.pads.iter_mut().enumerate() {
            let own = ids.get(i).filter(|id| !id.is_empty()).and_then(|id| by_id.get(id.as_str()));
            let same = || by_number.get(p.number.as_str()).filter(|_| !p.number.is_empty());
            p.net = own.or_else(same).copied().unwrap_or(0);
        }

        let value = c.value("Value");
        let names = ["Name", "Manufacturer Part"].map(|n| (n, c.value(n)));
        let named = names.into_iter().find(|(_, v)| !v.is_empty());
        let title = || c.device.map(|d| ("Name", d.title.clone())).unwrap_or_default();
        let (seen, value) = match value.is_empty() {
            false => ("Value", value),
            true => named.unwrap_or_else(title),
        };
        f.fields = vec![
            self.part_text(c, "Designator", "Reference", &reference, &f),
            self.part_text(c, seen, "Value", &value, &f),
        ];
        if self.is_alone {
            for (name, value) in c.facts() {
                let known = f.fields.iter().any(|f| f.name.eq_ignore_ascii_case(&name));
                if !known && !(name == "Name" && value == f.fields[1].text.text) {
                    f.fields.push(self.part_text(c, &name, &name, &value, &f));
                }
            }
            f.not_in_bom = !wanted(&c.value("Add into BOM"));
        }
        let unique = c.value("Unique ID");
        self.ids.insert(f.key.clone(), unique);
        self.board.footprints.push(f);
    }

    /// Something a part says, where it is on the board if it is shown.
    fn part_text(
        &mut self,
        c: &Component,
        key: &str,
        name: &str,
        value: &str,
        f: &Footprint,
    ) -> Field {
        let row = c.about.get(key).copied();
        let row = row.filter(|r| r.yes("valueVisible") && r.get("x").is_some());
        let layer = row.and_then(|r| self.text_layers(r).first().copied());
        let text = row.zip(layer).and_then(|(r, l)| self.text(r, value, l));
        let Some(mut text) = text else { return hidden(name, content(value), f.back) };
        text.position = inside(f, text.position);
        Field { name: name.to_owned(), text }
    }

    /// A pad or a hole that lies on the board by itself becomes a part.
    pub fn free_pad(&mut self, r: &Row) {
        let drilled = self.drilled(r).map(|(at, size)| hole_pad(at, size));
        let Some(mut pad) = drilled.or_else(|| self.pad(r, "the board")) else { return };
        let at = Footprint {
            position: std::mem::take(&mut pad.position),
            angle: std::mem::take(&mut pad.angle),
            back: r.count("layerId") == Some(number::BOTTOM),
            locked: r.yes("locked"),
            ..Footprint::default()
        };
        self.board.footprints.push(lone_pad(pad, at, &mut self.free));
    }
}

/// What happens to the copper around holes on inner layers where nothing is connected.
pub fn unconnected(r: &Row) -> Unconnected {
    if r.list("unusedInnerLayers").is_empty() { Unconnected::Keep } else { Unconnected::KeepEnds }
}
