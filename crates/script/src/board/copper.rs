//! Tracks, vias and zones.

use super::*;
use crate::board::part::own_layer;
use ecad_board::{Fill, Keepout, PadKind};
use ecad_geom::format_mm;
use ecad_poly::{PolySet, Polygon};
use ecad_shape::item::ring_of;

pub(super) fn piece(t: &Track) -> Piece {
    t.arc().map_or(Piece::Line(t.start, t.end), Piece::Arc)
}

/// Points as files have them.
fn xy(p: Pt) -> String {
    format!("{} {}", format_mm(p.x), format_mm(p.y))
}

/// `(pts ...)` for a closed outline.
pub(super) fn points(l: &[Piece]) -> String {
    let c = chain(l);
    let all = c.points();
    let mut out = String::from("(pts");
    let mut arcs = c.arcs().iter().peekable();
    let mut done = 0;
    for i in 0..all.len() {
        if let Some(&&(from, mid)) = arcs.peek()
            && from as usize == i
        {
            arcs.next();
            let end = all[(i + 1) % all.len()];
            out += &format!(" (arc (start {}) (mid {}) (end {}))", xy(all[i]), xy(mid), xy(end));
            // Where an arc ends, the next piece starts without saying so again.
            done = i + 2;
        } else if i >= done {
            out += &format!(" (xy {})", xy(all[i]));
        }
    }
    out + ")"
}

const NO_POINT: &str = "write points as [x,y], or give pads";

impl BoardWorld<'_, '_> {
    pub(super) fn copper_words(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        match c.word() {
            "track" => return self.new_track(c),
            "via" => return self.new_via(c),
            "zone" => return self.new_zone(c),
            "keepout" => return self.new_keepout(c),
            _ => {}
        }
        let net = self.net_argument(&mut c)?;
        let layer = c.text("layer").map(|l| self.copper_layer(&l)).transpose()?;
        self.board();
        let net = net.map(|n| self.net_id(&n));
        let board = self.edit.board();
        let on = |n: NetId| net.is_none_or(|w| w == Some(n));
        Ok(match c.word() {
            "tracks" => {
                let all = board.tracks.iter().filter(|t| on(t.net) && layer.is_none_or(|l| t.layer == l));
                let nodes = all.map(|t| t.node).collect();
                self.things(TRACK, nodes)
            }
            "vias" => {
                let nodes = board.vias.iter().filter(|v| on(v.net)).map(|v| v.node).collect();
                self.things(VIA, nodes)
            }
            _ => {
                let all = board.zones.iter().filter(|z| on(z.net) && layer.is_none_or(|l| z.layers.contains(l)));
                let nodes = all.map(|z| z.node).collect();
                self.things(ZONE, nodes)
            }
        })
    }

    // ---- new copper ------------------------------------------------------------------------

    fn new_track(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        let mut net = self.net_argument(&mut c)?;
        let given = net.is_some();
        let mut layer = c.text("layer").map(|l| self.copper_layer(&l)).transpose()?;
        let layer_given = layer.is_some();
        let mut pieces = Vec::new();
        let mut last: Option<Pt> = None;
        let mut from = String::new();
        for d in std::mem::take(&mut c.rest) {
            let next = match &d {
                Datum::Path(p) => {
                    let mut p = self.place.path(p)?;
                    let start = match p.first() {
                        Some(Piece::Line(a, _)) => *a,
                        Some(Piece::Arc(a)) => a.start,
                        _ => continue,
                    };
                    if let Some(l) = last.filter(|l| *l != start) {
                        pieces.push(Piece::Line(l, start));
                    }
                    last = p.last().map(|p| match p {
                        Piece::Line(_, b) => *b,
                        Piece::Arc(a) => a.end,
                        Piece::Circle(m, _) => *m,
                    });
                    pieces.append(&mut p);
                    continue;
                }
                Datum::List(l) => match pair(l) {
                    Some(p) => self.place.to_file(p)?,
                    None => return refuse("this is not a point", NO_POINT),
                },
                Datum::Thing(t) => {
                    let name = self.show(*t, false);
                    let (at, id, on) = if t.kind == PAD {
                        let (_, p) = self.pad(*t)?;
                        let on = (!matches!(p.kind, PadKind::ThroughHole)).then(|| own_layer(p));
                        (p.position, p.net, on)
                    } else {
                        let v = self.via(*t)?;
                        (v.position, v.net, None)
                    };
                    let its = self.net_text(id);
                    match &net {
                        Some(n) if *n != its && !(given && id == NetId::NONE) => {
                            let (what, fix) = if given {
                                (format!("{name} is on net {its}, not {n}"), "leave net= out".to_owned())
                            } else {
                                (format!("{name} is on net {its}, but {from} on {n}"), "connect pads of the same net".to_owned())
                            };
                            return refuse(what, fix);
                        }
                        Some(_) => {}
                        None if id == NetId::NONE => {}
                        None => (net, from) = (Some(its), name.clone()),
                    }
                    match (on, layer) {
                        (Some(on), Some(l)) if on != l => {
                            let what = format!("{name} is on {}, and the track on {}", on.name(), l.name());
                            let fix = if layer_given { "leave layer= out, or change sides with a via" } else { "change sides with a via" };
                            return refuse(what, fix);
                        }
                        (Some(on), None) => layer = Some(on),
                        _ => {}
                    }
                    at
                }
                _ => return refuse("this is not a point", NO_POINT),
            };
            if let Some(l) = last.filter(|l| *l != next) {
                pieces.push(Piece::Line(l, next));
            }
            last = Some(next);
        }
        if pieces.is_empty() {
            return refuse("a track needs two points", c.usage());
        }
        let net = net.unwrap_or_default();
        let width = match c.num("w") {
            Some(w) => length(w, "a track's width")?,
            None => self.class_size(&net, Size::TrackWidth),
        };
        let layer = layer.unwrap_or(Layer::F_CU);
        let mut nodes = Vec::new();
        for p in pieces {
            let shape = match p {
                Piece::Line(a, b) => format!("(segment (start {}) (end {})", xy(a), xy(b)),
                Piece::Arc(a) => format!("(arc (start {}) (mid {}) (end {})", xy(a.start), xy(a.mid), xy(a.end)),
                Piece::Circle(..) => return refuse("a track cannot be a circle", "use arcs"),
            };
            let new = format!("{shape} (width {}) (layer \"F.Cu\"))", format_mm(width));
            nodes.push(self.add_copper(&new, Some(layer), &net)?);
        }
        Ok(self.things(TRACK, nodes))
    }

    /// Adds something with its layer and net in the way that this file writes them.
    fn add_copper(&mut self, new: &str, layer: Option<Layer>, net: &str) -> Result<NodeId, Refusal> {
        let edit = self.change();
        let node = edit.add(new).map_err(failed)?;
        if let Some(l) = layer {
            edit.set_layer(node, l).map_err(failed)?;
        }
        edit.set_net(node, net).map_err(failed)?;
        Ok(node)
    }

    fn new_via(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        let mut net = self.net_argument(&mut c)?;
        // A via at a pad is on the net of the pad.
        let on_pad = match c.take("x") {
            Some(Datum::Thing(t)) if c.num("y").is_none() => {
                let p = self.pad(t)?.1;
                let (at, id) = (p.position, p.net);
                if net.is_none() && id != NetId::NONE {
                    net = Some(self.net_text(id));
                }
                Some(at)
            }
            Some(Datum::List(l)) if c.num("y").is_none() => match pair(&l) {
                Some(p) => Some(self.place.to_file(p)?),
                None => None,
            },
            Some(Datum::Num(x)) => match c.num("y") {
                Some(y) => Some(self.place.to_file([x, y])?),
                None => None,
            },
            _ => None,
        };
        let Some(at) = on_pad else { return refuse("a via needs a point", c.usage()) };
        let net = net.unwrap_or_default();
        let size = |w: &mut Self, given: Option<f64>, what, usual| match given {
            Some(v) => length(v, what),
            None => Ok(w.class_size(&net, usual)),
        };
        let d = size(self, c.num("d"), "a via", Size::ViaDiameter)?;
        let drill = size(self, c.num("drill"), "a hole", Size::ViaDrill)?;
        if drill >= d {
            return refuse(
                format!("the hole of {} mm leaves no copper of a via of {} mm", short(to_mm(drill)), short(to_mm(d))),
                "give d= larger than drill=",
            );
        }
        let new = format!(
            "(via (at {}) (size {}) (drill {}) (layers \"F.Cu\" \"B.Cu\"))",
            xy(at),
            format_mm(d),
            format_mm(drill)
        );
        let node = self.add_copper(&new, None, &net)?;
        Ok(self.thing(VIA, node))
    }

    /// The outline of a zone, as its file has it.
    fn zone_outline(&mut self, c: &mut Call) -> Result<String, Refusal> {
        let Some(Datum::Shape(s)) = c.take("shape") else { return refuse("a zone needs a shape", c.usage()) };
        let loops = self.place.loops(&s)?;
        Ok(loops.iter().map(|l| format!("(polygon {})", points(l))).collect())
    }

    fn zone_layers(&self, layers: &[Layer]) -> String {
        let names: Vec<String> = layers.iter().map(|l| format!("\"{}\"", l.name())).collect();
        if let [one] = names.as_slice() { format!("(layer {one})") } else { format!("(layers {})", names.join(" ")) }
    }

    fn new_zone(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        let net = self.net_argument(&mut c)?.unwrap_or_default();
        let layers = c.take("layer");
        let layers = self.copper_layers(layers, &[Layer::F_CU])?;
        let outline = self.zone_outline(&mut c)?;
        let clearance = match c.num("clearance") {
            Some(v) => length(v, "a clearance")?,
            None => 500_000,
        };
        let width = c.num("w").map_or(Ok(250_000), |w| length(w, "a zone's thinnest copper"))?;
        let priority = whole(c.num("priority").unwrap_or(0.0))?;
        let name = c.text("name").map(|n| format!("(name {})", ecad_edit::values::quoted(&n))).unwrap_or_default();
        let new = format!(
            "(zone {} {name} (hatch edge 0.5) {} (connect_pads (clearance {})) (min_thickness {}) \
             (filled_areas_thickness no) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) {outline})",
            self.zone_layers(&layers),
            if priority > 0 { format!("(priority {priority})") } else { String::new() },
            format_mm(clearance),
            format_mm(width),
        );
        let node = self.add_copper(&new, None, &net)?;
        Ok(self.thing(ZONE, node))
    }

    fn new_keepout(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        let layers = c.take("layer");
        let copper: Vec<Layer> = self.copper().iter().filter_map(|n| Layer::from_name(n)).collect();
        let layers = self.copper_layers(layers, &copper)?;
        let outline = self.zone_outline(&mut c)?;
        let mut no = Keepout { tracks: true, vias: true, copper: true, ..Keepout::default() };
        if let Some(d) = c.take("no") {
            let mut names = Vec::new();
            flatten(d, &mut names);
            no = Keepout::default();
            for n in names {
                let Datum::Text(n) = n else { return refuse("this is not text", "such as no=[\"tracks\",\"vias\"]") };
                match &*n {
                    "tracks" => no.tracks = true,
                    "vias" => no.vias = true,
                    "pads" => no.pads = true,
                    "copper" | "zones" => no.copper = true,
                    "parts" => no.footprints = true,
                    _ => return refuse(format!("a keepout cannot forbid {n}"), "use tracks vias pads copper parts"),
                }
            }
        }
        let name = c.text("name").map(|n| format!("(name {})", ecad_edit::values::quoted(&n))).unwrap_or_default();
        let word = |on: bool| if on { "not_allowed" } else { "allowed" };
        let new = format!(
            "(zone {} {name} (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25) \
             (filled_areas_thickness no) (keepout (tracks {}) (vias {}) (pads {}) (copperpour {}) (footprints {})) \
             (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) {outline})",
            self.zone_layers(&layers),
            word(no.tracks),
            word(no.vias),
            word(no.pads),
            word(no.copper),
            word(no.footprints),
        );
        let node = self.add_copper(&new, None, "")?;
        Ok(self.thing(ZONE, node))
    }

    // ---- what there is ---------------------------------------------------------------------

    /// Gives something the net that a script wants.
    fn connect(&mut self, t: Thing, c: &mut Call) -> Result<Datum, Refusal> {
        let node = self.node(t)?;
        let to = self.net_name(c.take("to"))?;
        self.change().set_net(node, &to).map_err(failed)?;
        Ok(Datum::Thing(t))
    }

    pub(super) fn of_track(&mut self, t: Thing, mut c: Call) -> Result<Datum, Refusal> {
        let node = self.node(t)?;
        let bare = c.is_bare();
        let place = self.place;
        let k = self.track(t)?;
        Ok(match c.word() {
            "ends" => list([k.start, k.end].map(|p| place.datum(p))),
            "length" => Datum::Num(run(&piece(k)) / 1e6),
            "box" => {
                let r = k.arc().map_or_else(|| Rect::of([k.start, k.end]), |a| a.bounds());
                numbers(place.box_of(&r.grown(k.width / 2)))
            }
            "layers" => list([text(k.layer.name())]),
            "layer" if bare => text(k.layer.name()),
            "w" if bare => Datum::Num(to_mm(k.width)),
            "net" if bare => {
                let net = k.net;
                self.net_or_none(net)
            }
            "net" => self.connect(t, &mut c)?,
            "layer" => {
                let to = self.copper_layer(&c.text("to").unwrap_or_default())?;
                self.change().set_layer(node, to).map_err(failed)?;
                Datum::Thing(t)
            }
            _ => {
                let w = length(c.num("to").unwrap_or(0.0), "a track's width")?;
                self.change().set_width(node, w).map_err(failed)?;
                Datum::Thing(t)
            }
        })
    }

    pub(super) fn show_track(&mut self, t: Thing, _: bool) -> Result<String, Refusal> {
        let place = self.place;
        let k = self.track(t)?;
        let (ends, net) = (format!("{} to {}", place.shown(k.start), place.shown(k.end)), k.net);
        let curved = if k.mid.is_some() { "curved " } else { "" };
        let rest = format!("w {} on {}", short(to_mm(k.width)), k.layer.name());
        Ok(format!("{curved}track {ends} {rest}, net {}", self.net_shown(net)))
    }

    pub(super) fn of_via(&mut self, t: Thing, mut c: Call) -> Result<Datum, Refusal> {
        let node = self.node(t)?;
        let bare = c.is_bare();
        let place = self.place;
        let v = self.via(t)?;
        let (at, d, drill) = (v.position, v.size_on(v.top), v.drill);
        Ok(match c.word() {
            "at" if bare => place.datum(at),
            "d" if bare => Datum::Num(to_mm(d)),
            "drill" if bare => Datum::Num(to_mm(drill)),
            "layers" => list(v.layers().iter().filter(|l| l.is_copper()).map(|l| text(l.name()))),
            "net" if bare => {
                let net = v.net;
                self.net_or_none(net)
            }
            "net" => self.connect(t, &mut c)?,
            "at" => {
                let to = self.point(&mut c, Some(at))?.unwrap_or(at);
                if to != at {
                    self.change().translate(&[node], to - at).map_err(failed)?;
                }
                Datum::Thing(t)
            }
            word => {
                let to = length(c.num("to").unwrap_or(0.0), if word == "d" { "a via" } else { "a hole" })?;
                let (d, drill, name) = if word == "d" { (to, drill, "size") } else { (d, to, "drill") };
                if drill >= d {
                    return refuse(
                        format!("a hole of {} mm needs a via wider than {} mm", short(to_mm(drill)), short(to_mm(d))),
                        "change d first if both grow, drill first if both shrink",
                    );
                }
                let set = |doc: &mut ecad_sexpr::Doc| ecad_edit::values::set_value(doc, node, name, &format_mm(to));
                self.change().change(node, set).map_err(failed)?.map_err(failed)?;
                Datum::Thing(t)
            }
        })
    }

    pub(super) fn show_via(&mut self, t: Thing, _: bool) -> Result<String, Refusal> {
        let place = self.place;
        let v = self.via(t)?;
        let (at, net) = (place.shown(v.position), v.net);
        let size = format!("d {} drill {}", short(to_mm(v.size_on(v.top))), short(to_mm(v.drill)));
        Ok(format!("via {at} {size}, net {}", self.net_shown(net)))
    }

    pub(super) fn of_zone(&mut self, t: Thing, mut c: Call) -> Result<Datum, Refusal> {
        let node = self.node(t)?;
        let bare = c.is_bare();
        let place = self.place;
        let z = self.zone(t)?;
        Ok(match c.word() {
            "outline" => place.shapes(&zone_area(z).polygons),
            "box" => numbers(place.box_of(&z.outline.iter().map(around).fold(Rect::EMPTY, Rect::union))),
            "layers" => list(z.layers.iter().map(|l| text(l.name()))),
            "priority" if bare => Datum::Num(z.priority as f64),
            "net" if bare => {
                let net = z.net;
                self.net_or_none(net)
            }
            "net" => self.connect(t, &mut c)?,
            _ => {
                let to = whole(c.num("to").unwrap_or(0.0))?;
                let set = |doc: &mut ecad_sexpr::Doc| ecad_edit::values::set_value(doc, node, "priority", &to.to_string());
                self.change().change(node, set).map_err(failed)?.map_err(failed)?;
                Datum::Thing(t)
            }
        })
    }

    pub(super) fn show_zone(&mut self, t: Thing, full: bool) -> Result<String, Refusal> {
        let place = self.place;
        let z = self.zone(t)?;
        let layers = z.layers.iter().map(Layer::name).collect::<Vec<_>>().join(" ");
        let name = if z.name.is_empty() { String::new() } else { format!(" \"{}\"", z.name) };
        let (net, is_keepout) = (z.net, z.keepout.is_some());
        let [x0, y0, x1, y1] = place.box_of(&z.outline.iter().map(around).fold(Rect::EMPTY, Rect::union)).map(short);
        let more = format!(", box [{x0},{y0}]..[{x1},{y1}], priority {}, {}", z.priority, if z.fills.is_empty() { "not filled" } else { "filled" });
        let head = if is_keepout { format!("keepout{name} on {layers}") } else { format!("zone{name} {} on {layers}", self.net_shown(net)) };
        Ok(if full { head + &more } else { head })
    }

    // ---- drawings --------------------------------------------------------------------------

    pub(super) fn of_drawing(&mut self, t: Thing, mut c: Call) -> Result<Datum, Refusal> {
        let node = self.node(t)?;
        let bare = c.is_bare();
        let place = self.place;
        let s = self.drawing(t)?;
        Ok(match c.word() {
            "layers" => list(s.layers.iter().map(|l| text(l.name()))),
            "layer" if bare => s.layers.iter().next().map_or(Datum::None, |l| text(l.name())),
            "w" if bare => Datum::Num(to_mm(s.width)),
            "box" => {
                let all = ecad_shape::item::drawing(&s.geometry, s.width, s.fill != Fill::None, CURVES);
                let r = all.iter().fold(Rect::EMPTY, |r, s| r.union(s.bounds()));
                numbers(place.box_of(&r))
            }
            "layer" => {
                let to = self.layer(&c.text("to").unwrap_or_default())?;
                self.change().set_layer(node, to).map_err(failed)?;
                Datum::Thing(t)
            }
            _ => {
                let w = length(c.num("to").unwrap_or(0.0), "a line's width")?;
                self.change().set_width(node, w).map_err(failed)?;
                Datum::Thing(t)
            }
        })
    }

    pub(super) fn show_drawing(&mut self, t: Thing, _: bool) -> Result<String, Refusal> {
        use Geometry::*;
        let place = self.place;
        let s = self.drawing(t)?;
        let layers = s.layers.iter().map(Layer::name).collect::<Vec<_>>().join(" ");
        let what = match &s.geometry {
            Line(a, b) => format!("line {} to {}", place.shown(*a), place.shown(*b)),
            Rect { a, b, .. } => format!("rectangle {} to {}", place.shown(*a), place.shown(*b)),
            Circle { center, radius } => format!("circle r {} at {}", short(to_mm(*radius)), place.shown(*center)),
            Arc(a) => format!("arc {} to {}", place.shown(a.start), place.shown(a.end)),
            Polygon(c) => format!("polygon with {} corners", c.points().len()),
            Bezier(p) => format!("curve {} to {}", place.shown(p[0]), place.shown(p[3])),
            Ellipse { center, .. } => format!("ellipse at {}", place.shown(*center)),
        };
        Ok(format!("{what} on {layers}"))
    }
}

fn zone_area(z: &Zone) -> PolySet {
    let mut rings = z.outline.iter().map(ring_of);
    let Some(outline) = rings.next() else { return PolySet::new() };
    PolySet { polygons: vec![Polygon { outline, holes: rings.collect() }] }
}

fn whole(v: f64) -> Result<u32, Refusal> {
    if v >= 0.0 && v.fract() == 0.0 && v < 1e6 { Ok(v as u32) } else { refuse("a priority is a whole number", "such as 1") }
}
