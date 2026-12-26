//! Footprints on the board.

use super::dims;
use super::draw::{self, angle};
use super::layers::{self, TextPlace, class};
use super::{Converter, code};
use crate::allegro::blocks::{self, Block, Key, Value};
use ecad_geom::{Angle, Chain, Geometry, Nm, Pt};
use ecad_import::board::*;
use ecad_import::models::Body;
use ecad_import::outline;
use ecad_import::{Level, Sides, file_name, map_geometry};
use ecad_poly::PolySet;
use std::collections::HashMap;

/// How far the lines that replace arcs may be off, in nanometres.
const ROUND: f64 = 2_000.0;

/// The grey of bodies that are only known by their outline and height.
const BODY: [f64; 3] = [0.25, 0.25, 0.27];

pub fn hidden(name: &str, text: impl Into<String>, back: bool) -> Field {
    Field { name: name.to_owned(), text: Text::hidden(text, back) }
}

/// What the netlist says about a part.
#[derive(Clone, Debug, Default)]
pub struct Component {
    pub reference: String,
    pub value: String,
    pub device: String,
    pub others: Vec<(String, String)>,
    pub not_fitted: bool,
}

/// How texts name a part that has no name yet.
fn is_placeholder(text: &str) -> bool {
    text.contains('*') || text.eq_ignore_ascii_case("REFDES")
}

impl<'a> Converter<'a> {
    /// The parts of the netlist by the keys of their instances.
    pub fn components(&self) -> HashMap<Key, Component> {
        let mut all = HashMap::new();
        for (key, b) in self.file.all() {
            let Block::Component(c) = b else { continue };
            let own = self.values(c.fields, key);
            for (instance, b) in self.file.from(c.first, key) {
                let Block::Instance(i) = b else { continue };
                let mut fields = own.clone();
                for (code, name, value) in self.values(i.fields, instance) {
                    fields.retain(|f| f.1 != name);
                    fields.push((code, name, value));
                }
                let mut part = Component {
                    reference: self.file.string(i.reference).trim().to_owned(),
                    device: self.file.string(c.device).trim().to_owned(),
                    ..Component::default()
                };
                for (code, name, value) in fields {
                    match code {
                        code::VALUE => part.value = value,
                        code::DEVICE if part.device.is_empty() => part.device = value,
                        code::DEVICE => {}
                        code::NOT_FITTED => {
                            let no = ["", "NO", "FALSE", "0"];
                            part.not_fitted = !no.contains(&value.to_uppercase().as_str());
                        }
                        _ => part.others.push((name, value)),
                    }
                }
                all.insert(instance, part);
            }
        }
        all
    }

    /// The values that people gave something, with their codes and names.
    fn values(&self, first: Key, owner: Key) -> Vec<(u16, String, String)> {
        let mut all: Vec<(u16, String, String)> = Vec::new();
        for f in self.file.fields(first, owner) {
            let Value::Text(text) = &f.value else { continue };
            let text = text.trim();
            let name = match f.code {
                code::VALUE => "Value",
                code::TOLERANCE => "Tolerance",
                code::PART_NUMBER => "Part Number",
                code::DEVICE => "Device Type",
                code::NOT_FITTED => "DNP",
                code::ROOM => "Room",
                n => match self.properties.get(&n) {
                    Some(name) => name,
                    None => continue,
                },
            };
            if !text.is_empty() && all.iter().all(|f| f.1 != name) {
                all.push((f.code, name.to_owned(), text.to_owned()));
            }
        }
        all
    }

    /// All parts on the board, by the footprints they have.
    pub fn parts(&mut self) {
        let components = self.components();
        let sides = Sides::of(&self.board);
        let file = self.file;
        let none = Component::default();
        for (key, b) in file.chain(file.head.footprints) {
            let Block::Footprint(def) = b else { continue };
            let name = file_name(file.string(def.name).trim());
            let name = if name.is_empty() { "Unnamed".to_owned() } else { name };
            let model = self.model(file.string(def.name), def.fields, key);
            for (own, b) in file.from(def.first, key) {
                let Block::Placed(p) = b else { continue };
                let c = components.get(&p.instance).unwrap_or(&none);
                if c.reference.is_empty() && p.pads == 0 && dims::is_dimension(&name) {
                    self.dimension(own, p);
                    continue;
                }
                let since = self.board.counts();
                let mut f = self.part(own, p, c, &name, &sides);
                f.models.extend(model.clone());
                self.finish(&mut f);
                self.board.footprints.push(f);
                self.join_group(own, &since);
            }
        }
    }

    fn part(
        &mut self,
        key: Key,
        p: &blocks::Placed,
        c: &Component,
        name: &str,
        sides: &Sides,
    ) -> Footprint {
        let file = self.file;
        let turn = angle(p.angle);
        let mut f = Footprint {
            key: format!("part {key:x}"),
            name: name.to_owned(),
            ..Footprint::default()
        };
        // The places of pads are those of a part on the front.
        for (_, b) in file.walk(blocks_chain(p.pads, key), next_pad) {
            let Block::PlacedPad(placed) = b else { continue };
            let Some(Block::Pad(pad)) = file.get(placed.pad) else { continue };
            let Some(Block::Stack(s)) = file.get(pad.stack) else {
                let text = "Pads whose padstack is missing in the file";
                self.report.item(Level::Lost, text, c.reference.as_str());
                continue;
            };
            let net = match file.get(placed.assignment) {
                Some(Block::Assignment(a)) => self.nets.get(&a.net).copied().unwrap_or(0),
                _ => 0,
            };
            let number = file.string(pad.name).trim();
            let mut pads = self.pad(s, number, pad, net);
            if let Some(Block::PinNumber(n)) = file.get(placed.number)
                && let Some(Block::PinName(n)) = file.get(n.name)
                && let Some(first) = pads.first_mut().filter(|p| p.number == number)
            {
                let name = file.string(n.name).trim();
                first.pin_name = if name == number { "" } else { name }.to_owned();
            }
            f.pads.extend(pads);
        }
        // Parts are turned over from left to right there, and from top to bottom here.
        if p.back {
            f.flip(sides);
        }
        f.position = file.place(p.at);
        f.angle = if p.back { (turn + Angle(180.0)).normalized() } else { turn };
        f.board_only = c.reference.is_empty();
        f.not_in_bom = f.board_only;
        f.not_in_positions = f.board_only;
        f.not_fitted = c.not_fitted;

        f.fields = vec![
            hidden("Reference", c.reference.as_str(), p.back),
            hidden("Value", c.value.as_str(), p.back),
        ];
        if !c.device.is_empty() {
            f.fields.push(hidden("Device Type", c.device.as_str(), p.back));
        }
        f.fields.extend(c.others.iter().map(|(n, v)| hidden(n, v.as_str(), p.back)));
        self.texts(&mut f, self.file.from(p.texts, key));
        let mut bounds = Vec::new();
        for first in [p.graphics, p.others, p.areas] {
            for (own, b) in file.from(first, key) {
                self.part_drawing(&mut f, own, b, &mut bounds);
            }
        }
        self.courtyards(&mut f, bounds);
        f
    }

    /// Something that is drawn in a part. Its places are those of the board.
    pub fn part_drawing(
        &mut self,
        f: &mut Footprint,
        key: Key,
        b: &Block,
        bounds: &mut Vec<Bound>,
    ) {
        let Some(on) = b.on() else { return };
        if !self.drawn.insert(key) || layers::is_noise(on) || self.is_silk_copy(on, b) {
            return;
        }
        if let Block::Text(t) = b {
            let layer = self.layers.get(on).unwrap_or(Layer::F_FAB);
            f.texts
                .extend(self.text(t, layer).map(|t| Text { position: f.local(t.position), ..t }));
            return;
        }
        if let Some(side) = layers::PLACE_BOUND.iter().position(|l| *l == on) {
            if let Some((_, chains)) = draw::shape(self.file, key, b) {
                let (low, high) = self.heights(b, key);
                bounds.push(Bound { back: side == 1, area: outline::area(&chains), low, high });
            }
            return;
        }
        let (at, turn) = (f.position, f.angle);
        let local = |g: &Geometry| map_geometry(g, &|p| (p - at).rotated(-turn));
        match on.class {
            class::COPPER => {
                let Some(layer) = self.layers.copper(on.sub.into()) else { return };
                let net = self.items.get(&key).copied().unwrap_or(0);
                for d in draw::drawings(self.file, key, b, layer) {
                    f.drawings.push(Drawing { geometry: local(&d.geometry), net, ..d });
                }
            }
            class::ROUTE_KEEPIN..=class::ROUTE_KEEPOUT
            | class::PACKAGE_KEEPIN..=class::PACKAGE_KEEPOUT
            | class::VIA_KEEPOUT
            | class::ANTI_COPPER
            | class::BOUNDARY
            | class::REGION => {
                for mut z in self.keepout(key, b) {
                    // KiCad takes arcs in a part for others than those in its library, only
                    // because they lie elsewhere. Copper that was poured around them stays outside.
                    for c in &mut z.outline {
                        let own = ecad_import::map_chain(c, &|p| f.local(p));
                        *c = Chain::from_points(own.flat(ROUND));
                    }
                    f.zones.push(z);
                }
            }
            _ => {
                let Some(layer) = self.layers.get(on) else { return };
                for d in draw::drawings(self.file, key, b, layer) {
                    f.drawings.push(Drawing { geometry: local(&d.geometry), ..d });
                }
            }
        }
    }

    /// How far from the board something begins and ends, in nanometres.
    fn heights(&self, b: &Block, key: Key) -> (Nm, Option<Nm>) {
        let fields = match b {
            Block::Area(a) => a.fields,
            Block::Rect(r) => r.fields,
            _ => 0,
        };
        let get = |code| match self.file.field(fields, key, code) {
            Some(Value::Number(n)) => Some(self.file.length((*n as i32).into())),
            _ => None,
        };
        (get(code::LOWEST).unwrap_or(0).max(0), get(code::HEIGHT).filter(|h| *h > 0))
    }

    /// Makes one courtyard for each side out of the areas that a part takes up, and a body if
    /// their heights are known.
    pub fn courtyards(&mut self, f: &mut Footprint, bounds: Vec<Bound>) {
        for back in [false, true] {
            let mut all = PolySet::new();
            bounds.iter().filter(|b| b.back == back).for_each(|b| all.union(&b.area));
            let layer = if back { Layer::B_COURTYARD } else { Layer::F_COURTYARD };
            for p in &all.polygons {
                for r in p.rings() {
                    let ring = r.iter().map(|p| f.local(*p)).collect();
                    let g = Geometry::Polygon(Chain::from_points(ring));
                    f.drawings.push(Drawing::line(g, draw::usual_width(layer), layer));
                }
            }
        }
        self.bodies.clear();
        for b in &bounds {
            let Some(high) = b.high.filter(|_| b.back == f.back) else { continue };
            let mut area = b.area.clone();
            area.map(|p| f.local(p));
            if f.back {
                // Models are placed as in the library, where the part is on the front.
                area.map(|p| Pt { x: p.x, y: -p.y });
            }
            let mm = |v: Nm| f64::from(v) / 1e6;
            self.bodies.extend(Body::prism(&area, mm(b.low), mm(high), BODY));
        }
    }

    pub fn finish(&mut self, f: &mut Footprint) {
        let bodies = std::mem::take(&mut self.bodies);
        if f.models.is_empty() && !bodies.is_empty() {
            let file = self.models.make(&f.name, bodies);
            f.models.push(Model {
                file,
                offset: [0.0; 3],
                rotate: [0.0; 3],
                scale: [1.0; 3],
                opacity: 1.0,
            });
        }
        f.join_copper();
        f.mounting = Mounting::of(&f.pads);
        self.tie(f);
    }

    /// Pads that lie on each other with different nets join them on purpose.
    fn tie(&mut self, f: &mut Footprint) {
        let [a, b] = &f.pads[..] else { return };
        let on = |p: &Pad| -> LayerSet { p.layers.iter().filter(|l| l.is_copper()).collect() };
        let common = on(a).iter().find(|l| on(b).contains(*l));
        if a.net == 0 || b.net == 0 || a.net == b.net || a.number == b.number {
            return;
        }
        let Some(layer) = common else { return };
        if ecad_import::touch(&a.area_on(layer), &b.area_on(layer)) && f.net_ties.is_empty() {
            f.net_ties.push(format!("{}, {}", a.number, b.number));
            let text = "Parts that join two nets on purpose are net ties now";
            self.report.item(Level::Info, text, f.reference());
        }
    }

    pub fn text(&self, t: &blocks::Text, layer: Layer) -> Option<Text> {
        draw::text(self.file, &self.letters, t, layer)
    }

    /// The texts of a part. For its name and its values, the best place is kept as that of the
    /// field.
    pub fn texts<'b>(
        &mut self,
        f: &mut Footprint,
        all: impl IntoIterator<Item = (Key, &'b Block)>,
    ) {
        let mut own: Vec<(u8, TextPlace, bool, Text)> = Vec::new();
        for (key, b) in all {
            let Block::Text(t) = b else { continue };
            if !self.drawn.insert(key) || layers::is_noise(t.on) || self.is_silk_copy(t.on, b) {
                continue;
            }
            let layer = self.layers.get(t.on);
            let place = layers::text_place(t.on.sub).filter(|_| layers::is_part_text(t.on.class));
            let Some(text) = self.text(t, layer.unwrap_or(Layer::F_FAB)) else { continue };
            let text = Text { position: f.local(text.position), ..text };
            match (place, layer) {
                (Some((place, back)), Some(_)) => own.push((t.on.class, place, back, text)),
                (None, Some(_)) => f.texts.push(text),
                _ => {}
            }
        }
        let is_silk = |t: &Text| matches!(t.layer, Layer::F_SILK | Layer::B_SILK);
        for (class, name) in [
            (class::REFERENCE, "Reference"),
            (class::VALUE, "Value"),
            (class::DEVICE, "Device Type"),
            (class::TOLERANCE, "Tolerance"),
            (class::PART_NUMBER, "Part Number"),
        ] {
            let mut all: Vec<_> = own.iter().filter(|o| o.0 == class).collect();
            all.sort_by_key(|(_, place, back, t)| {
                std::cmp::Reverse((is_silk(t), *place, *back == f.back))
            });
            let Some((_, place, _, best)) = all.first() else { continue };
            let shown = is_silk(best)
                || (*place != TextPlace::Display
                    && matches!(class, class::REFERENCE | class::VALUE));
            let at = f.fields.iter().position(|f| f.name == name);
            let at = at.unwrap_or_else(|| {
                f.fields.push(hidden(name, "", f.back));
                f.fields.len() - 1
            });
            let known = f.fields[at].text.text.clone();
            let known = if known.is_empty() && !is_placeholder(&best.text) {
                best.text.clone()
            } else {
                known
            };
            let is_empty = known.is_empty();
            f.fields[at].text = Text { text: known, visible: shown && !is_empty, ..best.clone() };
            if class == class::REFERENCE {
                // The others show the name once more, such as on the assembly drawing.
                for (_, place, _, t) in all.iter().skip(1) {
                    if *place != TextPlace::Display {
                        let same = is_placeholder(&t.text) || t.text == f.reference();
                        let text = if same { "${REFERENCE}".to_owned() } else { t.text.clone() };
                        f.texts.push(Text { text, ..t.clone() });
                    }
                }
            }
        }
        if f.board_only {
            // Without a part in the netlist, a name is only a drawing.
            f.fields[0].text.visible = false;
        }
    }
}

/// An area that a part takes up.
pub struct Bound {
    back: bool,
    area: PolySet,
    low: Nm,
    high: Option<Nm>,
}

fn blocks_chain(first: Key, end: Key) -> crate::allegro::file::Chain {
    crate::allegro::file::Chain { first, end }
}

fn next_pad(b: &Block) -> Key {
    match b {
        Block::PlacedPad(p) => p.next,
        _ => 0,
    }
}
