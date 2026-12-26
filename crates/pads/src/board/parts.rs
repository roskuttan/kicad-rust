//! Footprints on the board.

use super::Converter;
use super::draw::{self, angle, place};
use super::layers::What;
use super::pads::Openings;
use crate::design::{Decal, Label, Owner, Part, PartType, PieceKind, Show};
use ecad_geom::{Chain, pt};
use ecad_import::board::*;
use ecad_import::models::Body;
use ecad_import::{Level, Sides, file_name, letters, map_chain};
use ecad_poly::PolySet;
use std::collections::{HashMap, HashSet};

/// The grey of bodies that are only known by their outline and height.
const BODY: [f64; 3] = [0.25, 0.25, 0.27];

/// Attributes that steer the program and say nothing about the part.
const INNER: [&str; 5] = ["Rules.", "DFT.", "Routing.", "Strategy.", "CAE."];
const HEIGHT: &str = "Geometry.Height";

const REFERENCE: &str = "Ref.Des.";
const TYPE: &str = "Part Type";

/// A length such as `0.5mm`, `50.00mil` or `900000dbunit`, in nanometres.
fn said_length(text: &str) -> Option<f64> {
    let text = text.trim();
    let end = text.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(text.len());
    let number: f64 = text[..end].trim().parse().ok()?;
    let unit = match text[end..].trim().to_lowercase().as_str() {
        "mm" => 1e6,
        "mil" | "mils" => 25_400.0,
        "in" | "inch" => 25_400_000.0,
        "dbunit" => 2.0 / 3.0,
        _ => return None,
    };
    Some(number * unit)
}

/// KiCad's word for the kind of a pin.
fn pin_kind(kind: char) -> &'static str {
    match kind {
        'S' => "output",
        'B' => "bidirectional",
        'C' => "open_collector",
        'T' => "tri_state",
        'L' => "input",
        'Z' => "passive",
        'P' | 'G' => "power_in",
        _ => "",
    }
}

/// Room for all pads of a part.
fn around(f: &Footprint) -> PolySet {
    let mut all = PolySet::new();
    let own = |d: &&Drawing| {
        let is_own = |l: Layer| {
            matches!(l, Layer::F_FAB | Layer::F_SILK | Layer::B_FAB | Layer::B_SILK)
        };
        d.layers.iter().any(is_own)
    };
    let bounds = f.drawings.iter().filter(own).map(|d| ecad_import::geometry_bounds(&d.geometry));
    let bounds = bounds.reduce(|a, b| a.union(b));
    if let Some(r) = bounds.filter(|r| r.min.x < r.max.x && r.min.y < r.max.y) {
        all.push(vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]);
    }
    all
}

impl<'a> Converter<'a> {
    pub fn parts(&mut self) {
        let design = self.design;
        let sides = Sides::of(&self.board);
        let decals: HashMap<&str, &Decal> =
            design.decals.iter().map(|d| (d.name.as_str(), d)).collect();
        let clusters: HashMap<i64, &str> =
            design.clusters.iter().map(|(name, id)| (*id, name.as_str())).collect();
        for p in &design.parts {
            let kind = design.types.get(&p.kind);
            let known = |n: &String| decals.get(n.as_str()).copied();
            // Files made by hand have no types, only footprints with these names.
            let decal = match (&p.decal, kind) {
                (Some(name), _) => known(name),
                (None, Some(t)) => {
                    t.decals.get(p.alternate).and_then(known).or(t.decals.iter().find_map(known))
                }
                (None, None) => None,
            };
            let decal = decal.or_else(|| known(&p.kind));
            if decal.is_none() {
                let text = "Parts whose footprint is not in the file, so they have no pads";
                self.report.item(Level::Lost, text, p.name.as_str());
            }
            let since = self.board.counts();
            let f = self.part(p, kind, decal, &sides);
            self.know_pads(&f);
            self.board.footprints.push(f);
            if let Some(name) = &p.reuse {
                self.join(name, &since);
            } else if let Some(id) = p.cluster {
                let name = clusters.get(&id).map_or_else(|| format!("Cluster {id}"), |n| (*n).into());
                self.join(&name, &since);
            }
        }
        self.lost_pins();
    }

    /// Pins of nets that no footprint has a pad for.
    fn lost_pins(&mut self) {
        let parts = self.design.parts.iter().zip(&self.board.footprints);
        let pads: HashSet<(&str, &str)> = parts
            .flat_map(|(p, f)| f.pads.iter().map(|pad| (p.name.as_str(), pad.number.as_str())))
            .collect();
        let mut lost: Vec<_> = self.pins.keys().filter(|p| !pads.contains(p)).collect();
        lost.sort_unstable();
        for (part, pin) in lost {
            let text = "Pins that nets have, but the footprints do not";
            self.report.item(Level::Lost, text, format!("{part}.{pin}"));
        }
    }

    /// Keeps the places of pads, for the ends of tracks.
    fn know_pads(&mut self, f: &Footprint) {
        for p in f.pads.iter().filter(|p| p.net != 0) {
            let size = p.copper.front().size;
            let own = self.pads_at.entry(f.global(p.position)).or_default();
            own.push((p.layers, size.x.min(size.y)));
        }
    }

    /// The attributes of a part. Its own come before those of its type and of its footprint.
    fn attributes(&self, p: &Part, kind: Option<&PartType>, decal: Option<&Decal>) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut add = |name: &str, value: &str| {
            let (name, value) = (name.trim(), value.trim());
            let known = |o: &(String, String)| o.0.eq_ignore_ascii_case(name);
            if !name.is_empty() && !value.is_empty() && !out.iter().any(known) {
                out.push((name.to_owned(), value.to_owned()));
            }
        };
        let owners = [
            Owner::Part(p.name.clone()),
            Owner::PartType(p.kind.clone()),
            Owner::Decal(decal.map_or_else(String::new, |d| d.name.clone())),
        ];
        for (i, owner) in owners.iter().enumerate() {
            for (name, value) in self.values.get(owner).into_iter().flatten() {
                add(name, value);
            }
            let own = match i {
                1 => kind.map(|k| &k.values),
                2 => decal.map(|d| &d.values),
                _ => None,
            };
            own.into_iter().flatten().for_each(|(name, value)| add(name, value));
        }
        out
    }

    fn part(&mut self, p: &Part, kind: Option<&PartType>, decal: Option<&Decal>, sides: &Sides) -> Footprint {
        let title = decal.map_or(p.kind.as_str(), |d| d.name.as_str());
        let name = file_name(title);
        let name = if name.is_empty() { "Unnamed".to_owned() } else { name };
        let mut f = Footprint { key: format!("part {}", p.name), name, ..Footprint::default() };
        if let Some(d) = decal {
            if p.back {
                // Its padstacks speak of the front, but the films are those of the back.
                self.masks = turned(&self.masks);
                self.pastes = turned(&self.pastes);
            }
            self.pads_of(&mut f, p, kind, d);
            if p.back {
                self.masks = turned(&self.masks);
                self.pastes = turned(&self.pastes);
            }
            self.pieces(&mut f, p, d, sides);
        }
        let attributes = self.attributes(p, kind, decal);
        let find = |name: &str| attributes.iter().find(|a| a.0.eq_ignore_ascii_case(name));
        let hidden = |name: &str, text: &str| Field {
            name: name.to_owned(),
            text: Text::hidden(letters::plain(text), false),
        };
        let value = find("Value").map_or(p.kind.as_str(), |v| v.1.as_str());
        f.fields = vec![hidden("Reference", &p.name), hidden("Value", value)];
        if value != p.kind {
            f.fields.push(hidden(TYPE, &p.kind));
        }
        for (name, value) in &attributes {
            let is_inner = INNER.iter().any(|i| name.starts_with(i)) || name == HEIGHT;
            let taken = f.fields.iter().any(|f| f.name.eq_ignore_ascii_case(name));
            if !is_inner && !taken {
                f.fields.push(hidden(name, value));
            }
        }
        self.labels(&mut f, p, decal, &attributes, sides);
        let height = find(HEIGHT).and_then(|h| said_length(&h.1)).filter(|h| *h > 0.0);
        if let Some(height) = height {
            let body = Body::prism(&around(&f), 0.0, height / 1e6, BODY);
            if let Some(body) = body {
                let file = self.models.make(&f.name, vec![body]);
                let model = Model {
                    file,
                    offset: [0.0; 3],
                    rotate: [0.0; 3],
                    scale: [1.0; 3],
                    opacity: 1.0,
                };
                f.models.push(model);
            }
        }
        f.join_copper();
        f.mounting = Mounting::of(&f.pads);
        f.locked = p.fixed;
        // Turned first and then turned over from left to right. Ours go from top to bottom.
        f.angle = angle(if p.back { 180.0 - p.angle } else { p.angle });
        if p.back {
            f.flip(sides);
        }
        f.position = place(p.at);
        let turn = f.angle;
        for t in f.fields.iter_mut().map(|f| &mut f.text).chain(&mut f.texts) {
            t.angle = (t.angle + turn).normalized();
        }
        f
    }

    fn pads_of(&mut self, f: &mut Footprint, p: &Part, kind: Option<&PartType>, d: &Decal) {
        let gates = || kind.into_iter().flat_map(|k| k.gates.iter().flatten());
        for (i, pin) in d.pins.iter().enumerate() {
            // Pins joined by the footprint have their names in one word, and the nets have them by number.
            let name = kind.and_then(|k| k.names.get(i)).filter(|n| !n.contains(','));
            let number = name.unwrap_or(&pin.name);
            let Some(stack) = d.stacks.get(&(i + 1)).or_else(|| d.stacks.get(&0)) else {
                let text = "Pads whose padstack is missing in the file";
                self.report.item(Level::Lost, text, format!("{}.{number}", p.name));
                continue;
            };
            let net = self.pins.get(&(p.name.as_str(), number.as_str())).copied();
            let fixed = || {
                let signals = kind.into_iter().flat_map(|k| &k.signals);
                let mut own = signals.filter(|s| s.0 == *number).map(|s| self.net(Some(&s.1)));
                own.next_back().unwrap_or(0)
            };
            let net = net.unwrap_or_else(fixed);
            let mut pads = self.pad(stack, number, place(pin.at), net, &d.name);
            if let Some(g) = gates().find(|g| g.number == *number)
                && let Some(first) = pads.first_mut().filter(|p| !p.number.is_empty())
            {
                if g.name != *number {
                    first.pin_name.clone_from(&g.name);
                }
                pin_kind(g.kind).clone_into(&mut first.pin_kind);
            }
            f.pads.extend(pads);
        }
    }

    /// Our layer for something of a part. For a part on the back it is the one that becomes the
    /// right one when the part is turned over.
    fn part_layer(&mut self, n: i32, what: What, back: bool, sides: &Sides) -> Option<Layer> {
        if !back {
            return self.layers.made(n, what);
        }
        let layer = self.layers.made(self.layers.turned(n), what)?;
        Some(sides.other(layer))
    }

    fn pieces(&mut self, f: &mut Footprint, p: &Part, d: &Decal, sides: &Sides) {
        for (i, piece) in d.pieces.iter().enumerate() {
            match piece.kind {
                PieceKind::CopperHole => {}
                PieceKind::Keepout => {
                    if let Some(mut z) = self.keepout(piece, &d.name) {
                        // KiCad takes arcs in a part for others than those in its library.
                        for c in &mut z.outline {
                            *c = Chain::from_points(map_chain(c, &|p| p).flat(draw::ERROR));
                        }
                        f.zones.push(z);
                    }
                }
                PieceKind::Copper => {
                    let layer = self.part_layer(piece.layer, What::Copper, p.back, sides);
                    let layer = layer.unwrap_or_else(|| self.layers.hidden());
                    let net = piece.pin.and_then(|n| f.pads.get(n)).map_or(0, |p| p.net);
                    let own = draw::with_holes(piece, i, &d.pieces, layer);
                    let net = if layer.is_copper() { net } else { 0 };
                    f.drawings.extend(own.into_iter().map(|d| Drawing { net, ..d }));
                }
                PieceKind::BoardHole => f.drawings.extend(draw::lines(piece, Layer::EDGE)),
                _ => {
                    // Lines on copper layers or on all layers are the outline of the part.
                    let layer = if piece.layer <= self.design.copper {
                        let back = piece.layer == self.design.copper && piece.layer > 1;
                        let back = back != p.back;
                        let layer = self.layers.outline(back);
                        Some(if p.back { sides.other(layer) } else { layer })
                    } else {
                        self.part_layer(piece.layer, What::Lines, p.back, sides)
                    };
                    let layer = layer.unwrap_or_else(|| self.layers.hidden());
                    f.drawings.extend(draw::lines(piece, layer));
                }
            }
        }
        for t in &d.texts {
            if let Some(layer) = self.part_layer(t.layer, What::Text, p.back, sides) {
                let layer = if layer.is_copper() { Layer::F_SILK } else { layer };
                let own = draw::text(t, layer);
                let is_kept = p.back && sides.other(layer) == layer;
                f.texts.extend(own.map(|t| Text { mirror: t.mirror != is_kept, ..t }));
            }
        }
    }

    /// Where the values of a part are written. What the part says comes before what its footprint
    /// says.
    fn labels(
        &mut self,
        f: &mut Footprint,
        p: &Part,
        decal: Option<&Decal>,
        attributes: &[(String, String)],
        sides: &Sides,
    ) {
        let is_own = |l: &&Label| !p.labels.iter().any(|o| o.look.text == l.look.text);
        let from_decal = decal.into_iter().flat_map(|d| &d.labels).filter(is_own);
        let mut all: Vec<(&Label, Text)> = Vec::new();
        for l in p.labels.iter().chain(from_decal) {
            let what = match l.look.text.as_str() {
                REFERENCE => What::Name,
                TYPE => What::Type,
                _ => What::Value,
            };
            if l.show == Show::Nothing || l.look.layer == 0 {
                continue;
            }
            // Programs with only one kind of layer say where the text is as one sees it.
            let seen = self.design.layers.is_empty() && l.look.layer > self.design.copper;
            let layer = if seen && p.back {
                self.layers.made(l.look.layer, what).map(|l| sides.other(l))
            } else {
                self.part_layer(l.look.layer, what, p.back, sides)
            };
            let Some(layer) = layer else { continue };
            let Some(mut text) = draw::text(&l.look, layer) else { continue };
            if p.back && (sides.other(layer) == layer) != seen {
                text.mirror = !text.mirror;
            }
            text.keep_upright = l.upright;
            all.push((l, text));
        }
        let on_silk = |t: &Text| matches!(t.layer, Layer::F_SILK | Layer::B_SILK);
        all.sort_by_key(|(_, t)| !on_silk(t));
        let mut placed: Vec<String> = Vec::new();
        for (l, text) in all {
            let name = l.look.text.as_str();
            let (field, value) = match name {
                REFERENCE => ("Reference", Some(p.name.as_str())),
                TYPE if f.fields[1].text.text == letters::plain(&p.kind) => {
                    ("Value", Some(p.kind.as_str()))
                }
                TYPE => (TYPE, Some(p.kind.as_str())),
                other => {
                    let own = attributes.iter().find(|a| a.0.eq_ignore_ascii_case(other));
                    (if other.eq_ignore_ascii_case("Value") { "Value" } else { other }, own.map(|a| a.1.as_str()))
                }
            };
            let Some(value) = value else { continue };
            let at = f.fields.iter().position(|f| f.name.eq_ignore_ascii_case(field));
            match (l.show, at) {
                (Show::Value, Some(at)) if !placed.iter().any(|p| p == field) => {
                    placed.push(field.to_owned());
                    let own = f.fields[at].text.text.clone();
                    f.fields[at].text = Text { text: own, ..text };
                }
                (Show::Value, _) if field == "Reference" => {
                    f.texts.push(Text { text: "${REFERENCE}".to_owned(), ..text });
                }
                (Show::Value, _) => {
                    f.texts.push(Text { text: letters::plain(value), ..text });
                }
                (Show::Name, _) => f.texts.push(text),
                _ => {
                    let both = format!("{} = {}", text.text, letters::plain(value));
                    f.texts.push(Text { text: both, ..text });
                }
            }
        }
    }
}

/// The openings of a part that lies on the other side.
fn turned(all: &[Openings; 2]) -> [Openings; 2] {
    let [a, b] = all;
    let own = |film: &Openings, stack: &Openings| Openings { own: stack.own.clone(), ..film.clone() };
    [own(b, a), own(a, b)]
}
