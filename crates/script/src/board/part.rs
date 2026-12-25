//! Parts, their pads, and texts.

use super::*;
use ecad_geom::Angle;
use ecad_library::Libraries;
use std::path::Path;
use ecad_poly::PolySet;
use ecad_shape::item::pad_copper;

impl BoardWorld<'_, '_> {
    pub(super) fn part_words(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        match c.word() {
            "part" => {
                let name = c.text("ref").unwrap_or_default();
                let board = self.board();
                if let Some(f) = board.footprint(&name) {
                    let node = f.node;
                    return Ok(self.thing(PART, node));
                }
                let near = nearest(&name, board.footprints.iter().map(|f| f.reference()));
                let fix = near.map_or("look at parts()".to_owned(), |n| format!("did you mean \"{n}\"?"));
                refuse(format!("there is no part {name}"), fix)
            }
            "parts" => {
                let (pattern, among) = match c.take("pattern") {
                    Some(d @ Datum::List(_)) => (None, Some(self.parts_among(d)?)),
                    Some(Datum::Text(t)) => (Some(t), None),
                    _ => (None, None),
                };
                let side = c.text("side").map(|s| Self::side(&s)).transpose()?;
                let value = c.text("value");
                let net = self.net_argument(&mut c)?.map(|n| self.net_id(&n));
                let is_wanted = |f: &&Footprint| {
                    pattern.as_ref().is_none_or(|p| fits(p, f.reference()))
                        && among.as_ref().is_none_or(|all| all.contains(&f.node))
                        && side.is_none_or(|s| f.side == s)
                        && value.as_ref().is_none_or(|v| fits(v, f.value()))
                        && net.is_none_or(|n| f.pads.iter().any(|p| Some(p.net) == n))
                };
                let mut found: Vec<&Footprint> = self.board().footprints.iter().filter(is_wanted).collect();
                found.sort_by_cached_key(|f| by_number(f.reference()));
                let nodes = found.into_iter().map(|f| f.node).collect();
                Ok(self.things(PART, nodes))
            }
            "add" => self.new_part(c),
            "footprints" => {
                let pattern = c.text("pattern").unwrap_or_default();
                Ok(self.footprints(&pattern))
            }
            _ => {
                let pairs = overlaps(self.board());
                Ok(list(pairs.into_iter().map(|p| list(p.map(|n| self.thing(PART, n))))))
            }
        }
    }

    /// The parts in a list of things. A pad stands for its part.
    fn parts_among(&mut self, d: Datum) -> Result<Vec<NodeId>, Refusal> {
        let mut things = Vec::new();
        flatten(d, &mut things);
        let mut parts = Vec::new();
        for d in things {
            let Datum::Thing(t) = d else { continue };
            if matches!(t.kind, PART | PAD)
                && let Spot::Part(i) | Spot::Pad(i, _) = self.spot(t)?
            {
                parts.push(self.board().footprints[i].node);
            }
        }
        Ok(parts)
    }

    pub(super) fn of_part(&mut self, t: Thing, mut c: Call) -> Result<Datum, Refusal> {
        let node = self.node(t)?;
        let bare = c.is_bare();
        let place = self.place;
        let f = self.part(t)?;
        let now = f.transform;
        Ok(match c.word() {
            "at" if bare => place.datum(now.translate),
            "rot" if bare => Datum::Num(now.rotate.normalized().0),
            "side" if bare => text(side_name(f.side)),
            "locked" => Datum::Bool(f.locked),
            "footprint" => text(&f.lib_id),
            "box" => numbers(place.box_of(&extent(f))),
            "size" => {
                let [x0, y0, x1, y1] = place.box_of(&extent(f));
                numbers([x1 - x0, y1 - y0])
            }
            "courtyard" => {
                let area = courtyard(f);
                if area.is_empty() {
                    return refuse(format!("{} has no closed courtyard", f.reference()), "use its .box");
                }
                place.shapes(&area.polygons)
            }
            "pads" => {
                let nodes = f.pads.iter().map(|p| p.node).collect();
                self.things(PAD, nodes)
            }
            "labels" => {
                let nodes = f.texts.iter().map(|t| t.node).collect();
                self.things(LABEL, nodes)
            }
            "pad" => {
                let number = c.text("number").unwrap_or_default();
                if let Some(p) = f.pads.iter().find(|p| p.number.eq_ignore_ascii_case(&number)) {
                    let node = p.node;
                    return Ok(self.thing(PAD, node));
                }
                let mut all: Vec<&str> = f.pads.iter().map(|p| p.number.as_str()).filter(|n| !n.is_empty()).collect();
                all.dedup();
                let more = if all.len() > 40 { " and more" } else { "" };
                all.truncate(40);
                return refuse(
                    format!("{} has no pad {number}", f.reference()),
                    format!("it has {}{more}", all.join(" ")),
                );
            }
            "nets" => {
                let mut ids: Vec<NetId> = f.pads.iter().map(|p| p.net).filter(|n| *n != NetId::NONE).collect();
                ids.sort();
                ids.dedup();
                self.net_things(ids)
            }
            "ref" | "value" if bare => text(if c.word() == "ref" { f.reference() } else { f.value() }),
            "field" => {
                let name = c.text("name").unwrap_or_default();
                match f.field(&name) {
                    Some(v) => text(v),
                    None => {
                        let all: Vec<&str> = f.texts.iter().filter_map(|t| t.field.as_deref()).collect();
                        let what = format!("{} has no field {name}", f.reference());
                        return refuse(what, format!("it has {}", all.join(" ")));
                    }
                }
            }
            "ref" | "value" | "set" => {
                let to = c.text("to").unwrap_or_default();
                let field = match c.word() {
                    "ref" => "Reference".to_owned(),
                    "value" => "Value".to_owned(),
                    _ => c.text("name").unwrap_or_default(),
                };
                if field == "Reference" {
                    let other = self.board().footprints.iter().find(|f| f.node != node && f.reference() == to);
                    if other.is_some() {
                        return refuse(format!("there is a {to} already"), "each part needs a reference of its own");
                    }
                }
                self.set_field(t, &field, &to)?;
                Datum::Thing(t)
            }
            "lock" => {
                let on = c.flag("on").unwrap_or(true);
                self.change_looks().set_locked(node, on).map_err(failed)?;
                Datum::Thing(t)
            }
            "flip" => {
                self.change().flip(&[node], now.translate).map_err(failed)?;
                Datum::Thing(t)
            }
            "side" => {
                let to = Self::side(&c.text("to").unwrap_or_default())?;
                if f.side != to {
                    self.change().flip(&[node], now.translate).map_err(failed)?;
                }
                Datum::Thing(t)
            }
            "turn" => self.put(t, now.translate, now.translate, Angle(c.num("deg").unwrap_or(0.0)))?,
            _ => {
                let to = if c.word() == "rot" { None } else { self.point(&mut c, Some(now.translate))? };
                let rot = c.num("rot").or_else(|| c.num("deg")).map_or(now.rotate, Angle);
                self.put(t, now.translate, to.unwrap_or(now.translate), rot - now.rotate)?
            }
        })
    }

    /// Moves something and turns it by an angle.
    fn put(&mut self, t: Thing, now: Pt, to: Pt, turn: Angle) -> Result<Datum, Refusal> {
        let node = self.node(t)?;
        if now != to {
            self.change().translate(&[node], to - now).map_err(failed)?;
        }
        if turn.normalized().0 != 0.0 {
            self.change().rotate(&[node], to, turn).map_err(failed)?;
        }
        Ok(Datum::Thing(t))
    }

    fn set_field(&mut self, t: Thing, name: &str, to: &str) -> Result<(), Refusal> {
        let node = self.node(t)?;
        self.change_looks().set_field(node, name, to).map_err(failed)
    }

    // ---- parts from libraries --------------------------------------------------------------

    fn libraries(&mut self) -> &Libraries {
        let folder = self.edit.board().path.parent().unwrap_or(Path::new("")).to_owned();
        self.libraries.get_or_insert_with(|| Libraries::for_project(&folder))
    }

    fn footprints(&mut self, pattern: &str) -> Datum {
        let all = self.libraries().footprints.iter().filter(|l| !l.disabled);
        let ids = all.flat_map(|l| {
            let names = l.footprint_names().unwrap_or_default();
            names.into_iter().map(|n| format!("{}:{n}", l.name)).collect::<Vec<_>>()
        });
        list(ids.filter(|id| fits(pattern, id)).map(text))
    }

    fn new_part(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        let id = c.text("footprint").unwrap_or_default();
        let wanted = c.text("ref").unwrap_or_default();
        let source = match self.libraries().footprint(&id) {
            Ok(f) => f.doc,
            Err(e) => {
                let name = id.rsplit(':').next().unwrap_or("");
                return refuse(e.to_string(), format!("search with footprints(\"*{name}*\")"));
            }
        };
        let board = self.edit.refresh();
        let taken = |name: &str| board.footprints.iter().any(|f| f.reference() == name);
        // R? becomes the next free number.
        let name = match wanted.strip_suffix('?') {
            Some(letters) => (1..).map(|i| format!("{letters}{i}")).find(|n| !taken(n)).unwrap_or_default(),
            None if taken(&wanted) => {
                return refuse(format!("there is a {wanted} already"), "write \"R?\" for the next free number");
            }
            None => wanted,
        };
        let place = Place { origin: self.place.origin };
        let at = self.point(&mut c, None)?.map_or_else(|| place.to_file([0.0, 0.0]), Ok)?;
        let back = c.text("side").map(|s| Self::side(&s)).transpose()? == Some(Layer::B_CU);
        let rot = c.num("rot").unwrap_or(0.0);
        let value = c.text("value");
        let edit = self.change();
        let node = edit.add_footprint(&source, &id).map_err(failed)?;
        edit.set_field(node, "Reference", &name).map_err(failed)?;
        if let Some(v) = value {
            edit.set_field(node, "Value", &v).map_err(failed)?;
        }
        edit.translate(&[node], at).map_err(failed)?;
        if back {
            edit.flip(&[node], at).map_err(failed)?;
        }
        let t = self.thing(PART, node);
        let Datum::Thing(part) = t else { return Ok(t) };
        let now = self.part(part)?.transform.rotate;
        self.put(part, at, at, Angle(rot) - now)
    }

    pub(super) fn show_part(&mut self, t: Thing, full: bool) -> Result<String, Refusal> {
        let place = self.place;
        let f = self.part(t)?;
        let name = if f.reference().is_empty() { "a part without a reference" } else { f.reference() };
        if !full {
            return Ok(name.to_owned());
        }
        let [x0, y0, x1, y1] = place.box_of(&extent(f)).map(short);
        Ok(format!(
            "{name} {} at {}, rot {}, {}{}, {} pads, box [{x0},{y0}]..[{x1},{y1}], {}",
            f.value(),
            place.shown(f.transform.translate),
            short(f.transform.rotate.normalized().0),
            side_name(f.side),
            if f.locked { ", locked" } else { "" },
            f.pads.len(),
            f.lib_id,
        ))
    }

    // ---- pads ------------------------------------------------------------------------------

    pub(super) fn of_pad(&mut self, t: Thing, mut c: Call) -> Result<Datum, Refusal> {
        let node = self.node(t)?;
        let bare = c.is_bare();
        let place = self.place;
        let (f, p) = self.pad(t)?;
        Ok(match c.word() {
            "at" => place.datum(p.position),
            "rot" => Datum::Num(p.angle.normalized().0),
            "number" => text(&p.number),
            "part" => {
                let node = f.node;
                self.thing(PART, node)
            }
            "size" => {
                let size = p.stack.on(own_layer(p)).size;
                numbers([size.x, size.y].map(to_mm))
            }
            "box" => numbers(place.box_of(&pad_box(p))),
            "layers" => list(p.layers.iter().filter(|l| l.is_copper()).map(|l| text(l.name()))),
            "net" if bare => {
                let net = p.net;
                self.net_or_none(net)
            }
            _ => {
                let to = self.net_name(c.take("to"))?;
                self.change().set_net(node, &to).map_err(failed)?;
                Datum::Thing(t)
            }
        })
    }

    pub(super) fn show_pad(&mut self, t: Thing, full: bool) -> Result<String, Refusal> {
        let place = self.place;
        let (f, p) = self.pad(t)?;
        let name = format!("{}.{}", f.reference(), if p.number.is_empty() { "-" } else { &p.number });
        if !full {
            return Ok(name);
        }
        let (at, net, layers) = (p.position, p.net, copper_of(p));
        Ok(format!("{name} at {}, net {}, {layers}", place.shown(at), self.net_shown(net)))
    }

    // ---- texts -----------------------------------------------------------------------------

    pub(super) fn of_label(&mut self, t: Thing, mut c: Call) -> Result<Datum, Refusal> {
        let node = self.node(t)?;
        let bare = c.is_bare();
        let place = self.place;
        let l = self.label(t)?;
        Ok(match c.word() {
            "at" if bare => place.datum(l.position),
            "rot" if bare => Datum::Num(l.angle.normalized().0),
            "text" if bare => text(&l.text),
            "size" if bare => Datum::Num(to_mm(l.size.y)),
            "layer" if bare => text(l.layer.name()),
            "layers" => list([text(l.layer.name())]),
            "box" => {
                let shape = ecad_shape::item::text(l, &l.text, CURVES);
                numbers(place.box_of(&shape.bounds()))
            }
            "text" => {
                let to = c.text("to").unwrap_or_default();
                self.change_looks().set_text(node, &to).map_err(failed)?;
                Datum::Thing(t)
            }
            "size" => {
                let size = length(c.num("to").unwrap_or(0.0), "a letter")?;
                self.set_letters(node, size)?;
                Datum::Thing(t)
            }
            "layer" => {
                let to = self.layer(&c.text("to").unwrap_or_default())?;
                let l = self.label(t)?;
                if l.layer.is_back() != to.is_back() && l.mirror != to.is_back() {
                    self.mirror(node, to.is_back())?;
                }
                self.change_looks().set_layer(node, to).map_err(failed)?;
                Datum::Thing(t)
            }
            "turn" => {
                let at = l.position;
                self.put(t, at, at, Angle(c.num("deg").unwrap_or(0.0)))?
            }
            _ => {
                let (at, angle) = (l.position, l.angle);
                let to = if c.word() == "rot" { None } else { self.point(&mut c, Some(at))? };
                let rot = c.num("rot").or_else(|| c.num("deg")).map_or(angle, Angle);
                self.put(t, at, to.unwrap_or(at), rot - angle)?
            }
        })
    }

    pub(super) fn show_label(&mut self, t: Thing, full: bool) -> Result<String, Refusal> {
        let place = self.place;
        let l = self.label(t)?;
        if !full {
            return Ok(format!("\"{}\"", l.text));
        }
        let field = l.field.as_ref().map(|f| format!("{f} ")).unwrap_or_default();
        Ok(format!(
            "{field}\"{}\" at {}, rot {}, size {}, {}{}",
            l.text,
            place.shown(l.position),
            short(l.angle.normalized().0),
            short(to_mm(l.size.y)),
            l.layer.name(),
            if l.visible { "" } else { ", hidden" },
        ))
    }
}

pub(super) fn side_name(side: Layer) -> &'static str {
    if side == Layer::B_CU { "back" } else { "front" }
}

/// References in the order people count: R2 before R10.
pub(crate) fn by_number(name: &str) -> (String, u64, String) {
    let letters = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = name[letters.len()..].parse().unwrap_or(0);
    (letters.to_owned(), number, name.to_owned())
}

/// The first copper layer that a pad has.
pub(super) fn own_layer(p: &Pad) -> Layer {
    let copper = p.layers.iter().filter(|l| l.is_copper());
    copper.min_by_key(|l| l.copper_depth()).unwrap_or(Layer::F_CU)
}

/// Lines of a courtyard that miss each other by less than this still meet.
const GAP: Nm = 10_000;

fn copper_of(p: &Pad) -> String {
    let mut copper = p.layers.iter().filter(|l| l.is_copper());
    match (copper.next(), copper.next()) {
        (Some(l), None) => l.name(),
        (None, _) => "no copper".to_owned(),
        _ => "all copper layers".to_owned(),
    }
}

fn pad_box(p: &Pad) -> Rect {
    let shapes = pad_copper(p, p.stack.on(own_layer(p)), CURVES);
    shapes.iter().fold(Rect::EMPTY, |r, s| r.union(s.bounds()))
}

/// The room that a part needs, on both sides if it says so.
fn courtyard(f: &Footprint) -> PolySet {
    let own = if f.side == Layer::B_CU { [Layer::B_COURTYARD, Layer::F_COURTYARD] } else { [Layer::F_COURTYARD, Layer::B_COURTYARD] };
    let areas = own.into_iter().map(|layer| {
        // Not `closed::courtyard`: it is a little smaller, so that parts may touch.
        let drawn: Vec<&Shape> = f.shapes.iter().filter(|s| s.layers.contains(layer)).collect();
        closed::close(&drawn, CURVES, GAP, true)
    });
    areas.filter(|a| a.is_good).map(|a| a.area).find(|a| !a.is_empty()).unwrap_or_default()
}

/// The box around the courtyard, or around the pads of parts that have none.
fn extent(f: &Footprint) -> Rect {
    let area = courtyard(f);
    if !area.is_empty() {
        return area.bounds();
    }
    let pads = f.pads.iter().fold(Rect::EMPTY, |r, p| r.union(pad_box(p)));
    if pads.is_empty() { Rect::of([f.transform.translate]) } else { pads }
}

/// Parts whose courtyards overlap on the same side.
fn overlaps(board: &Board) -> Vec<[NodeId; 2]> {
    let mut out = Vec::new();
    for layer in [Layer::F_COURTYARD, Layer::B_COURTYARD] {
        let areas = board.footprints.iter().map(|f| (f, closed::courtyard(f, layer)));
        let areas = areas.filter(|(_, a)| a.is_good && !a.area.is_empty());
        let mut areas: Vec<_> = areas.map(|(f, a)| (f, a.area.bounds(), a.area)).collect();
        areas.sort_by_key(|a| a.1.min.x);
        for (i, (f, room, area)) in areas.iter().enumerate() {
            for (g, other_room, other) in areas[i + 1..].iter().take_while(|o| o.1.min.x <= room.max.x) {
                if !room.touches(other_room) {
                    continue;
                }
                let mut common = area.clone();
                common.intersect(other);
                let mut pair = [f, g];
                pair.sort_by_cached_key(|f| by_number(f.reference()));
                let pair = pair.map(|f| f.node);
                if !common.is_empty() && !out.contains(&pair) {
                    out.push(pair);
                }
            }
        }
    }
    out
}
