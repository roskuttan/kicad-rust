//! The words for boards.

mod copper;
mod drawing;
mod missing;
mod net;
mod part;

use crate::values::*;
use ecad_board::{Board, EditError, Layer, NetId};
use ecad_board::{Edit, Footprint, Pad, Shape, Text, Track, Via, Zone};
use ecad_geom::{Arc, Chain, Geometry, Nm, Pt, Rect, parse_mm, pt};
use ecad_project::Paper;
use ecad_rules::{NoShapes, Rules, Size};
use ecad_sexpr::NodeId;
use ecad_shape::closed;
use kern_script::world::{Call, Datum, Refusal, Thing, Words, World};
use std::collections::HashMap;
use std::sync::LazyLock;

const KINDS: [(&str, &str); 9] = [
    ("board", "the board"),
    ("part", "a part"),
    ("pad", "a pad"),
    ("net", "a net"),
    ("track", "a track"),
    ("via", "a via"),
    ("zone", "a zone"),
    ("drawing", "a drawing"),
    ("label", "a text on the board"),
];
const BOARD: u8 = 0;
const PART: u8 = 1;
const PAD: u8 = 2;
const NET: u8 = 3;
const TRACK: u8 = 4;
const VIA: u8 = 5;
const ZONE: u8 = 6;
const DRAWING: u8 = 7;
const LABEL: u8 = 8;

pub static WORDS: LazyLock<Words> = LazyLock::new(|| {
    Words::new(
        &KINDS,
        "
board board
selected list
part(ref:str) part
parts(pattern:str=,side:str=,value:str=,net:net|str=) list
add(footprint:str,ref:str,x:num|list=,y:num=,rot:num=,side:str=,value:str=) +part
footprints(pattern:str) list
net(name:str,new:bool=) net
nets(pattern:str=) list
tracks(net:net|str=,layer:str=) list
vias(net:net|str=) list
zones(net:net|str=,layer:str=) list
drawings(layer:str=) list
labels(layer:str=) list
missing(net:net|str=) list
overlaps() list
track(*points:list|pad|via|path,net:net|str=,w:num=,layer:str=) +list
via(x:num|list|pad,y:num=,net:net|str=,d:num=,drill:num=) +via
zone(shape:shape,net:net|str,layer:str|list=,priority:num=,clearance:num=,w:num=,name:str=) +zone
keepout(shape:shape,layer:str|list=,no:str|list=,name:str=) +zone
edge(shape:shape) +none
draw(what:shape|path,layer:str=,w:num=,fill:bool=) +list
text(text:str,x:num|list,y:num=,size:num=,layer:str=,rot:num=) +label
delete(*things:part|track|via|zone|drawing|label|list) +none

board.size() list
board.box() list
board.outline() shape|list
board.layers() list

part|pad|track|via|zone|label.name() str
part.ref(to:str=) str/same
part.value(to:str=) str/same
part.field(name:str) str
part.set(name:str,to:str|num) +same
part.footprint() str
part.side(to:str=) str/same
part.flip() +same
part.lock(on:bool=) +same
part.locked() bool
part.pads() list
part.pad(number:str|num) pad
part.nets() list
part.labels() list
part.courtyard() shape|list
part|label.at(x:num|list|pad|via|part=,y:num=,rot:num=) list/same
via.at(x:num|list|pad=,y:num=) list/same
pad.at() list
part|track|via|zone|drawing|label.move(dx:num|list=,dy:num=) +same
part|label.rot(deg:num=) num/same
pad.rot() num
part|label.turn(deg:num) +same
part|pad|track|zone|drawing|label.box() list
part|pad.size() list
label.size(to:num=) num/same
part|track|via|zone|drawing|label.delete() +none

pad.number() str
pad.part() part
pad|track|via|zone.net(to:net|str=) net/same
pad|track|via|zone|drawing|label.layers() list
track|drawing|label.layer(to:str=) str/same
track|drawing.w(to:num=) num/same
track.ends() list
track.length() num
via.d(to:num=) num/same
via.drill(to:num=) num/same
zone.outline() shape|list
zone.priority(to:num=) num/same
label.text(to:str=) str/same

net.name() str
net.pads() list
net.parts() list
net.tracks() list
net.vias() list
net.zones() list
net.missing() list
net.length() num
net.class() str
net.w() num
net.clearance() num
net.via() list
",
    )
});

/// Where an item is in the lists of the board.
#[derive(Clone, Copy)]
enum Spot {
    Part(usize),
    Pad(usize, usize),
    PartText(usize, usize),
    Track(usize),
    Via(usize),
    Zone(usize),
    Drawing(usize),
    Text(usize),
}

pub struct BoardWorld<'e, 'b> {
    edit: &'e mut Edit<'b>,
    place: Place,
    selected: Vec<NodeId>,
    /// Things that a script has, by their number.
    nodes: HashMap<u64, NodeId>,
    /// Nets that a script has, new ones too, by their number.
    nets: Vec<String>,
    /// Empty when the board has changed since.
    spots: Option<HashMap<NodeId, Spot>>,
    /// With the number of nets they were read for.
    rules: Option<(usize, Rules)>,
    libraries: Option<ecad_library::Libraries>,
    pub changed: bool,
    /// Copper has changed, or what it has to stay away from.
    copper: bool,
}

fn gone<T>() -> Result<T, Refusal> {
    refuse("this is not on the board any more", "do not use what was deleted")
}

/// A change that the board did not take.
fn failed(e: EditError) -> Refusal {
    (e.to_string(), "change something else about it".to_owned())
}

/// `[x,y]`, from a script.
fn pair(d: &[Datum]) -> Option<[f64; 2]> {
    match d {
        [Datum::Num(x), Datum::Num(y)] => Some([*x, *y]),
        // Points in 3D, as some words of the language give them.
        [Datum::Num(x), Datum::Num(y), Datum::Num(z)] if z.abs() < 1e-9 => Some([*x, *y]),
        _ => None,
    }
}

impl<'e, 'b> BoardWorld<'e, 'b> {
    pub fn new(edit: &'e mut Edit<'b>, selected: &[NodeId]) -> Self {
        let place = Place { origin: origin(edit.board()) };
        BoardWorld {
            edit,
            place,
            selected: selected.to_vec(),
            nodes: HashMap::new(),
            nets: Vec::new(),
            spots: None,
            rules: None,
            libraries: None,
            changed: false,
            copper: false,
        }
    }

    /// Whether zones have copper that does not fit the board any more.
    pub fn fills_are_old(&self) -> bool {
        self.copper && self.edit.board().zones.iter().any(|z| !z.fills.is_empty())
    }

    /// The board as it is now.
    fn board(&mut self) -> &Board {
        self.edit.refresh()
    }

    /// For a change of items that zones and tracks have to do with.
    fn change(&mut self) -> &mut Edit<'b> {
        self.copper = true;
        self.change_looks()
    }

    fn change_looks(&mut self) -> &mut Edit<'b> {
        self.changed = true;
        self.spots = None;
        self.edit
    }

    // ---- things ----------------------------------------------------------------------------

    fn thing(&mut self, kind: u8, node: NodeId) -> Datum {
        let id = node.index() as u64;
        self.nodes.insert(id, node);
        Datum::Thing(Thing { kind, id })
    }

    fn things(&mut self, kind: u8, nodes: Vec<NodeId>) -> Datum {
        list(nodes.into_iter().map(|n| self.thing(kind, n)))
    }

    fn net_thing(&mut self, name: &str) -> Datum {
        let known = self.nets.iter().position(|n| n == name);
        let id = known.unwrap_or_else(|| {
            self.nets.push(name.to_owned());
            self.nets.len() - 1
        });
        Datum::Thing(Thing { kind: NET, id: id as u64 })
    }

    fn node(&self, t: Thing) -> Result<NodeId, Refusal> {
        self.nodes.get(&t.id).copied().map_or_else(gone, Ok)
    }

    fn spot_of(&mut self, node: NodeId) -> Option<Spot> {
        let board = self.edit.refresh();
        let spots = self.spots.get_or_insert_with(|| {
            let mut all = HashMap::new();
            for (i, f) in board.footprints.iter().enumerate() {
                all.insert(f.node, Spot::Part(i));
                all.extend(f.pads.iter().enumerate().map(|(j, p)| (p.node, Spot::Pad(i, j))));
                all.extend(f.texts.iter().enumerate().map(|(j, t)| (t.node, Spot::PartText(i, j))));
            }
            all.extend(board.tracks.iter().enumerate().map(|(i, t)| (t.node, Spot::Track(i))));
            all.extend(board.vias.iter().enumerate().map(|(i, v)| (v.node, Spot::Via(i))));
            all.extend(board.zones.iter().enumerate().map(|(i, z)| (z.node, Spot::Zone(i))));
            all.extend(board.shapes.iter().enumerate().map(|(i, s)| (s.node, Spot::Drawing(i))));
            all.extend(board.texts.iter().enumerate().map(|(i, t)| (t.node, Spot::Text(i))));
            all
        });
        spots.get(&node).copied()
    }

    fn spot(&mut self, t: Thing) -> Result<Spot, Refusal> {
        let node = self.node(t)?;
        self.spot_of(node).map_or_else(gone, Ok)
    }

    fn part(&mut self, t: Thing) -> Result<&Footprint, Refusal> {
        match self.spot(t)? {
            Spot::Part(i) => Ok(&self.edit.board().footprints[i]),
            _ => gone(),
        }
    }

    fn pad(&mut self, t: Thing) -> Result<(&Footprint, &Pad), Refusal> {
        match self.spot(t)? {
            Spot::Pad(i, j) => {
                let f = &self.edit.board().footprints[i];
                Ok((f, &f.pads[j]))
            }
            _ => gone(),
        }
    }

    fn track(&mut self, t: Thing) -> Result<&Track, Refusal> {
        match self.spot(t)? {
            Spot::Track(i) => Ok(&self.edit.board().tracks[i]),
            _ => gone(),
        }
    }

    fn via(&mut self, t: Thing) -> Result<&Via, Refusal> {
        match self.spot(t)? {
            Spot::Via(i) => Ok(&self.edit.board().vias[i]),
            _ => gone(),
        }
    }

    fn zone(&mut self, t: Thing) -> Result<&Zone, Refusal> {
        match self.spot(t)? {
            Spot::Zone(i) => Ok(&self.edit.board().zones[i]),
            _ => gone(),
        }
    }

    fn drawing(&mut self, t: Thing) -> Result<&Shape, Refusal> {
        match self.spot(t)? {
            Spot::Drawing(i) => Ok(&self.edit.board().shapes[i]),
            _ => gone(),
        }
    }

    fn label(&mut self, t: Thing) -> Result<&Text, Refusal> {
        match self.spot(t)? {
            Spot::Text(i) => Ok(&self.edit.board().texts[i]),
            Spot::PartText(i, j) => Ok(&self.edit.board().footprints[i].texts[j]),
            _ => gone(),
        }
    }

    // ---- places and layers -----------------------------------------------------------------

    /// Where something is that a script can name instead of a point.
    fn position(&mut self, t: Thing) -> Result<Pt, Refusal> {
        Ok(match t.kind {
            PART => self.part(t)?.transform.translate,
            PAD => self.pad(t)?.1.position,
            VIA => self.via(t)?.position,
            LABEL => self.label(t)?.position,
            _ => return refuse("this is not one point", "give [x,y]"),
        })
    }

    /// The point that `x` and `y` give together. What is left out stays as it is `now`.
    fn point(&mut self, c: &mut Call, now: Option<Pt>) -> Result<Option<Pt>, Refusal> {
        let y = c.num("y");
        let x = match c.take("x") {
            Some(Datum::Thing(t)) if y.is_none() => return self.position(t).map(Some),
            Some(Datum::List(l)) if y.is_none() => {
                let Some(p) = pair(&l) else {
                    return refuse("this is not a point", "write [x,y] with two numbers");
                };
                return self.place.to_file(p).map(Some);
            }
            Some(Datum::Num(x)) => Some(x),
            None => None,
            _ => return refuse("a point and also y", "write x,y or [x,y]"),
        };
        let now = now.map(|p| self.place.to_script(p));
        match (x.or(now.map(|n| n[0])), y.or(now.map(|n| n[1]))) {
            _ if x.is_none() && y.is_none() => Ok(None),
            (Some(x), Some(y)) => self.place.to_file([x, y]).map(Some),
            _ => refuse("a point needs x and y", c.usage()),
        }
    }

    fn layer(&mut self, name: &str) -> Result<Layer, Refusal> {
        let layers = &self.edit.board().layers;
        let own = |l: &&ecad_board::LayerDef| {
            l.layer.name().eq_ignore_ascii_case(name)
                || l.user_name.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(name))
        };
        if let Some(l) = layers.iter().find(own) {
            return Ok(l.layer);
        }
        match name.to_lowercase().as_str() {
            "front" | "top" => return Ok(Layer::F_CU),
            "back" | "bottom" => return Ok(Layer::B_CU),
            _ => {}
        }
        let names: Vec<String> = layers.iter().map(|l| l.layer.name()).collect();
        let fix = match nearest(name, names.iter().map(String::as_str)) {
            Some(n) => format!("did you mean \"{n}\"?"),
            None => format!("the board has {}", names.join(" ")),
        };
        refuse(format!("there is no layer {name}"), fix)
    }

    fn copper_layer(&mut self, name: &str) -> Result<Layer, Refusal> {
        let layer = self.layer(name)?;
        if layer.is_copper() {
            return Ok(layer);
        }
        refuse(format!("{} is not a copper layer", layer.name()), format!("use {}", self.copper().join(" or ")))
    }

    /// The names of the copper layers from front to back.
    fn copper(&self) -> Vec<String> {
        let copper = self.edit.board().layers.iter().map(|l| l.layer).filter(|l| l.is_copper());
        let mut copper: Vec<Layer> = copper.collect();
        copper.sort_by_key(|l| l.copper_depth());
        copper.into_iter().map(Layer::name).collect()
    }

    /// One layer or a list of them. `all` stands for every copper layer.
    fn copper_layers(&mut self, d: Option<Datum>, usual: &[Layer]) -> Result<Vec<Layer>, Refusal> {
        let Some(d) = d else { return Ok(usual.to_vec()) };
        let mut names = Vec::new();
        flatten(d, &mut names);
        let mut out = Vec::new();
        for n in names {
            let Datum::Text(n) = n else { return refuse("a layer is a name", "such as \"F.Cu\"") };
            if n.eq_ignore_ascii_case("all") {
                out.extend(self.copper().iter().filter_map(|n| Layer::from_name(n)));
            } else {
                out.push(self.copper_layer(&n)?);
            }
        }
        if out.is_empty() { refuse("there is no layer in this list", "such as [\"F.Cu\",\"B.Cu\"]") } else { Ok(out) }
    }

    fn side(name: &str) -> Result<Layer, Refusal> {
        match name.to_lowercase().as_str() {
            "front" | "top" | "f.cu" => Ok(Layer::F_CU),
            "back" | "bottom" | "b.cu" => Ok(Layer::B_CU),
            _ => refuse(format!("there is no side {name}"), "write \"front\" or \"back\""),
        }
    }

    /// The area inside the board's edge.
    fn area(&mut self) -> Result<ecad_poly::PolySet, Refusal> {
        let area = closed::board_area(self.board(), CURVES);
        if area.is_good && !area.area.is_empty() {
            return Ok(area.area);
        }
        let own = |f: &&Footprint| f.shapes.iter().any(|s| s.layers.contains(Layer::EDGE));
        let parts: Vec<&str> = self.edit.board().footprints.iter().filter(own).map(|f| f.reference()).collect();
        let fix = match parts.as_slice() {
            [] => "draw one, such as edge(rect([0,0],[50,40]))".to_owned(),
            all => format!("join it with the lines that {} has on Edge.Cuts", all.join(" and ")),
        };
        refuse("the board has no closed outline", fix)
    }

    /// The box around the board's edge.
    fn edge_box(&mut self) -> Result<[f64; 4], Refusal> {
        let area = self.area()?.bounds();
        let board = self.edit.board();
        let all = board.shapes.iter().chain(board.footprints.iter().flat_map(|f| &f.shapes));
        let edge = all.filter(|s| s.layers.contains(Layer::EDGE)).map(|s| bounds(&s.geometry));
        // What is far from the area is not its edge. The area itself has no exact curves.
        let near = area.grown(CURVES);
        let edge = edge.filter(|r| near.contains(r.min) && near.contains(r.max));
        let edge = edge.fold(Rect::EMPTY, Rect::union);
        Ok(self.place.box_of(if edge.is_empty() { &area } else { &edge }))
    }

    // ---- net classes -----------------------------------------------------------------------

    fn net_id(&self, name: &str) -> Option<NetId> {
        let nets = &self.edit.board().nets;
        nets.iter().position(|n| n == name).map(|i| NetId(i as u32))
    }

    /// A size that the class of a net gives.
    fn class_size(&mut self, net: &str, size: Size) -> Nm {
        self.class(net, |c| c.get(size)).unwrap_or(200_000)
    }

    fn class<R>(&mut self, net: &str, f: impl FnOnce(&ecad_rules::NetClass) -> R) -> R {
        self.board();
        let id = self.net_id(net).unwrap_or(NetId::NONE);
        let board = self.edit.board();
        let count = board.nets.len();
        if self.rules.as_ref().is_none_or(|r| r.0 != count) {
            self.rules = Some((count, Rules::load(board, &NoShapes)));
        }
        let (_, rules) = self.rules.as_ref().expect("read just now");
        f(rules.net_class(id))
    }

    // ---- words -----------------------------------------------------------------------------

    fn all(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        match c.word() {
            "board" => return Ok(Datum::Thing(Thing { kind: BOARD, id: 0 })),
            "selected" => {
                let nodes = self.selected.clone();
                let all = nodes.into_iter().filter_map(|n| {
                    let kind = kind_of(self.spot_of(n)?);
                    Some(self.thing(kind, n))
                });
                return Ok(Datum::List(all.collect()));
            }
            "delete" => {
                let mut things = Vec::new();
                std::mem::take(&mut c.rest).into_iter().for_each(|d| flatten(d, &mut things));
                let mut nodes = Vec::new();
                for d in things {
                    match d {
                        Datum::Thing(t) if !matches!(t.kind, BOARD | NET | PAD) => nodes.push(self.node(t)?),
                        _ => return refuse("this cannot be deleted", "give parts, tracks, vias, zones, drawings or texts"),
                    }
                }
                return self.remove(nodes);
            }
            _ => {}
        }
        match c.word() {
            "part" | "parts" | "overlaps" | "add" | "footprints" => self.part_words(c),
            "net" | "nets" | "missing" => self.net_words(c),
            "track" | "tracks" | "via" | "vias" | "zone" | "zones" | "keepout" => self.copper_words(c),
            _ => self.drawing_words(c),
        }
    }

    fn remove(&mut self, mut nodes: Vec<NodeId>) -> Result<Datum, Refusal> {
        nodes.sort();
        nodes.dedup();
        for n in &nodes {
            if self.spot_of(*n).is_none() {
                return gone();
            }
        }
        if !nodes.is_empty() {
            self.change().delete(&nodes).map_err(failed)?;
        }
        Ok(Datum::None)
    }

    fn of_board(&mut self, c: &Call) -> Result<Datum, Refusal> {
        Ok(match c.word() {
            "layers" => list(self.copper().iter().map(text)),
            "outline" => {
                let area = self.area()?;
                self.place.shapes(&area.polygons)
            }
            word => {
                let [x0, y0, x1, y1] = self.edge_box()?;
                if word == "size" { numbers([x1 - x0, y1 - y0]) } else { numbers([x0, y0, x1, y1]) }
            }
        })
    }

    /// What several kinds of things have in common.
    fn of_any(&mut self, t: Thing, c: &mut Call) -> Result<Option<Datum>, Refusal> {
        let node = self.node(t)?;
        Ok(Some(match c.word() {
            "name" => text(self.show(t, false)),
            "delete" => self.remove(vec![node])?,
            "move" => {
                let by = match (c.take("dx"), c.num("dy")) {
                    (Some(Datum::List(l)), None) => pair(&l),
                    (Some(Datum::Num(x)), y) => Some([x, y.unwrap_or(0.0)]),
                    (None, Some(y)) => Some([0.0, y]),
                    _ => None,
                };
                let Some(by) = by else {
                    return refuse("this is not a distance", "write .move(dx,dy) or .move([dx,dy])");
                };
                let by = self.place.to_file(by)? - self.place.origin;
                self.spot(t)?;
                if by != pt(0, 0) {
                    self.change().translate(&[node], by).map_err(failed)?;
                }
                Datum::Thing(t)
            }
            _ => return Ok(None),
        }))
    }
}

/// How far straight pieces may be off the curves they stand for, for outlines that scripts read.
const CURVES: Nm = 5_000;

/// The box around a drawing, without its pen.
fn bounds(g: &Geometry) -> Rect {
    match g {
        Geometry::Circle { center, radius } => Rect::of([*center]).grown(*radius),
        Geometry::Arc(a) => a.bounds(),
        Geometry::Polygon(c) => around(c),
        _ => {
            let all = ecad_shape::item::drawing(g, 0, false, CURVES);
            all.iter().fold(Rect::EMPTY, |r, s| r.union(s.bounds()))
        }
    }
}

/// The box around an outline.
fn around(c: &Chain) -> Rect {
    let p = c.points();
    let arcs = c.arcs().iter().map(|&(i, mid)| {
        let i = i as usize;
        Arc { start: p[i], mid, end: p[(i + 1) % p.len()] }.bounds()
    });
    arcs.fold(Rect::of(p.iter().copied()), Rect::union)
}

fn kind_of(s: Spot) -> u8 {
    match s {
        Spot::Part(_) => PART,
        Spot::Pad(..) => PAD,
        Spot::Track(_) => TRACK,
        Spot::Via(_) => VIA,
        Spot::Zone(_) => ZONE,
        Spot::Drawing(_) => DRAWING,
        Spot::Text(_) | Spot::PartText(..) => LABEL,
    }
}

/// Scripts measure from the drill and place origin, or from the lower left corner of the page if
/// the board has none.
pub fn origin(board: &Board) -> Pt {
    let doc = &board.doc;
    let at = doc.find(doc.root(), "setup").and_then(|s| doc.find(s, "aux_axis_origin"));
    if let Some(n) = at {
        let mm = |i| doc.arg(n, i).and_then(|a| parse_mm(doc.raw(a))).unwrap_or(0);
        if (mm(0), mm(1)) != (0, 0) {
            return pt(mm(0), mm(1));
        }
    }
    let page = doc.find(doc.root(), "paper").or_else(|| doc.find(doc.root(), "page"));
    let paper = page.map_or_else(Paper::default, |n| Paper::read(doc, n));
    pt(0, ecad_geom::round(paper.size.y * ecad_geom::MM as f64))
}

impl World for BoardWorld<'_, '_> {
    fn words(&self) -> &'static Words {
        &WORDS
    }

    fn call(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        let Some(Datum::Thing(t)) = c.on else { return self.all(c) };
        match t.kind {
            BOARD => return self.of_board(&c),
            NET => return self.of_net(t, &c),
            _ => {}
        }
        if let Some(d) = self.of_any(t, &mut c)? {
            return Ok(d);
        }
        match t.kind {
            PART => self.of_part(t, c),
            PAD => self.of_pad(t, c),
            TRACK => self.of_track(t, c),
            VIA => self.of_via(t, c),
            ZONE => self.of_zone(t, c),
            DRAWING => self.of_drawing(t, c),
            _ => self.of_label(t, c),
        }
    }

    fn show(&mut self, t: Thing, full: bool) -> String {
        let shown = match t.kind {
            BOARD => Ok(if full { self.show_board() } else { "the board".to_owned() }),
            NET => Ok(self.show_net(t, full)),
            PART => self.show_part(t, full),
            PAD => self.show_pad(t, full),
            TRACK => self.show_track(t, full),
            VIA => self.show_via(t, full),
            ZONE => self.show_zone(t, full),
            DRAWING => self.show_drawing(t, full),
            _ => self.show_label(t, full),
        };
        shown.unwrap_or_else(|_| "deleted".to_owned())
    }
}

impl BoardWorld<'_, '_> {
    fn show_board(&mut self) -> String {
        let size = match self.edge_box() {
            Ok(b) => {
                let [x0, y0, x1, y1] = b.map(short);
                format!("{} x {} mm, box [{x0},{y0}]..[{x1},{y1}]", short(b[2] - b[0]), short(b[3] - b[1]))
            }
            Err(_) => "no closed outline".to_owned(),
        };
        let copper = self.copper().join(" ");
        let missing = missing::missing(self.board(), None).len();
        let b = self.edit.board();
        let back = b.footprints.iter().filter(|f| f.side == Layer::B_CU).count();
        format!(
            "{size}, copper {copper}, {} parts ({back} on the back), {} nets, {} tracks, {} vias, {} zones, {missing} missing connections",
            b.footprints.len(),
            b.nets.iter().filter(|n| !n.is_empty()).count(),
            b.tracks.len(),
            b.vias.len(),
            b.zones.len(),
        )
    }
}
