//! Answers what rules ask about places: what lies in an area or a courtyard.

use crate::closed::{Closed, courtyard};
use crate::item::{Outlines, hole, poured};
use crate::polygon::outline;
use crate::Shape;
use ecad_board::{Board, Footprint, Layer, LayerSet, Via, ViaKind, Zone};
use ecad_geom::{Nm, Rect};
use ecad_poly::{Corners, Fit, PolySet};
use ecad_rules::{Item, Part, Rules, Settings, Shapes, side};
use ecad_sexpr::NodeId;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher, Hash};
use std::sync::{Mutex, OnceLock, PoisonError};

/// Areas are this much smaller than drawn, so that copper which was cut off along one is outside.
const SHRINK: Nm = 500;
const SHRINK_ERROR: Nm = 20_000;
const SHARDS: usize = 64;

/// Knows where everything on a board is. Pass it to [`Rules::load`] and [`Rules::on`].
///
/// [`Shapes::on_path`] needs to know what is connected, which this does not.
pub struct Places<'a> {
    outlines: Outlines<'a>,
    rooms: HashMap<NodeId, Room>,
    courtyards: HashMap<NodeId, [OnceLock<Courtyard>; 2]>,
    stacked: OnceLock<HashSet<NodeId>>,
    bounds: Known<(NodeId, Layer), Rect>,
    answers: Known<Question, bool>,
}

/// Remembers results. Several threads can ask at once.
struct Known<K, V>(Vec<Mutex<HashMap<K, V>>>);

impl<K: Hash + Eq, V: Copy> Known<K, V> {
    fn new() -> Known<K, V> {
        Known((0..SHARDS).map(|_| Mutex::default()).collect())
    }

    fn get(&self, key: K, work: impl FnOnce() -> V) -> V {
        let shard = BuildHasherDefault::<DefaultHasher>::default().hash_one(&key) as usize % SHARDS;
        let known = || self.0[shard].lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&v) = known().get(&key) {
            return v;
        }
        let v = work();
        known().insert(key, v);
        v
    }
}

/// What a zone or rule area covers.
struct Room {
    outline: PolySet,
    bounds: Rect,
    shrunk: OnceLock<Shape>,
    /// Its copper on each of its layers. That of a plane takes long to get ready.
    copper: Vec<(Layer, OnceLock<Shape>)>,
}

impl Room {
    fn new(z: &Zone) -> Room {
        let outline = outline(&z.outline);
        let copper = z.layers.iter().map(|l| (l, OnceLock::new())).collect();
        Room { bounds: outline.bounds(), outline, shrunk: OnceLock::new(), copper }
    }
}

struct Courtyard {
    area: Shape,
    bounds: Rect,
    is_empty: bool,
    is_good: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Question {
    test: Test,
    item: NodeId,
    of: NodeId,
    layer: Option<Layer>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Test {
    InArea,
    HoleInArea,
    CopperInArea,
    Enclosed,
    InFront,
    InBack,
}

impl From<Closed> for Courtyard {
    fn from(c: Closed) -> Courtyard {
        let (is_empty, bounds) = (c.area.is_empty(), c.area.bounds());
        Courtyard { is_empty, bounds, is_good: c.is_good, area: Shape::Area(c.area.into()) }
    }
}

impl<'a> Places<'a> {
    pub fn new(board: &'a Board) -> Places<'a> {
        Places::with(board, Outlines::without_rules(board, Settings::of(board).setup.max_error))
    }

    /// Also knows how large rules make mask openings.
    pub fn with_rules(board: &'a Board, rules: &'a Rules) -> Places<'a> {
        Places::with(board, Outlines::new(board, rules))
    }

    fn with(board: &'a Board, outlines: Outlines<'a>) -> Places<'a> {
        let zones = board.zones.iter().chain(board.footprints.iter().flat_map(|f| &f.zones));
        Places {
            outlines,
            rooms: zones.map(|z| (z.node, Room::new(z))).collect(),
            courtyards: board.footprints.iter().map(|f| (f.node, Default::default())).collect(),
            stacked: OnceLock::new(),
            bounds: Known::new(),
            answers: Known::new(),
        }
    }

    /// Whether an item can be near some place at all.
    fn is_near(&self, item: Item<'_>, node: NodeId, layer: Layer, place: &Rect) -> bool {
        let bounds = match item {
            Item::Footprint(_) => return true,
            Item::Zone(_, z) => return self.rooms.get(&z.node).is_none_or(|r| r.bounds.touches(place)),
            Item::Track(t) if t.arc().is_none() => Rect::of([t.start, t.end]).grown(t.width / 2 + 1),
            _ => {
                let bounds = || self.outlines.shape(item, layer).bounds();
                if self.is_new(node) { bounds() } else { self.bounds.get((node, layer), bounds) }
            }
        };
        bounds.touches(place)
    }

    /// Tracks and vias that are only planned have the board itself as their node. Many of them
    /// share it, so nothing can be remembered about them.
    fn is_new(&self, node: NodeId) -> bool {
        node == self.outlines.board.doc.root()
    }

    fn answer(&self, question: Question, work: impl FnOnce() -> bool) -> bool {
        if self.is_new(question.item) { work() } else { self.answers.get(question, work) }
    }

    fn courtyard(&self, f: &Footprint, side: Layer) -> Option<&Courtyard> {
        let layer = if side.is_back() { Layer::B_COURTYARD } else { Layer::F_COURTYARD };
        let both = self.courtyards.get(&f.node)?;
        Some(both[usize::from(side.is_back())].get_or_init(|| courtyard(f, layer).into()))
    }

    fn shrunk(&self, area: NodeId) -> Option<&Shape> {
        let room = self.rooms.get(&area)?;
        Some(room.shrunk.get_or_init(|| {
            let mut out = room.outline.clone();
            out.inflate(-SHRINK, Corners::AllowAcute, SHRINK_ERROR);
            Shape::Area(out.into())
        }))
    }

    /// Whether a shape reaches into an area. Touching its edge does not count.
    fn reaches(&self, area: NodeId, shape: &Shape) -> bool {
        self.shrunk(area).is_some_and(|a| a.touches(shape, 0))
    }

    fn copper_reaches(&self, area: NodeId, z: &Zone, layer: Layer) -> bool {
        let copper = || Shape::Area(poured(z, layer).into());
        let known = self.rooms.get(&z.node).filter(|_| !self.is_new(z.node));
        match known.and_then(|r| r.copper.iter().find(|c| c.0 == layer)) {
            Some((_, known)) => self.reaches(area, known.get_or_init(copper)),
            None => self.reaches(area, &copper()),
        }
    }

    fn footprint_in_area(&self, f: &Footprint, area: NodeId, layers: LayerSet) -> bool {
        let sides = [Layer::F_CU, Layer::B_CU].map(|s| Some((side(s), self.courtyard(f, s)?)));
        sides.iter().flatten().all(|(_, c)| c.is_good)
            && sides.iter().flatten().any(|(s, c)| !(*s & layers).is_empty() && self.reaches(area, &c.area))
    }

    /// The outline of a zone, else the shape on a layer.
    fn room_or_shape(&self, item: Item<'_>, layer: Option<Layer>) -> Shape {
        match item {
            Item::Zone(_, z) => {
                Shape::Area(self.rooms.get(&z.node).map_or_else(PolySet::new, |r| r.outline.clone()).into())
            }
            _ => self.outlines.shape(item, layer.unwrap_or_else(|| any_layer(item))),
        }
    }
}

/// Where to look at an item if it does not matter.
fn any_layer(item: Item<'_>) -> Layer {
    match item {
        Item::Via(v) => v.top,
        _ => Layer::F_CU,
    }
}

impl Shapes for Places<'_> {
    fn in_area(&self, item: Item<'_>, part: Part, area: Item<'_>, layers: LayerSet, poured_only: bool) -> bool {
        let (Some(node), Item::Zone(_, zone)) = (item.node(), area) else { return false };
        let Some(room) = self.rooms.get(&zone.node) else { return false };
        let ask = |test, layer, answer: &dyn Fn() -> bool| {
            self.answer(Question { test, item: node, of: zone.node, layer }, answer)
        };
        match item {
            _ if part == Part::Hole => {
                let is_there = match item {
                    Item::Pad(..) => true,
                    Item::Via(v) => layers.iter().any(|l| v.layers().contains(l) && zone.layers.contains(l)),
                    _ => false,
                };
                let bore = || hole(item).map(|(line, width)| Shape::Track { line, width });
                is_there && ask(Test::HoleInArea, None, &|| bore().is_some_and(|b| self.reaches(zone.node, &b)))
            }
            Item::Footprint(f) => {
                ask(Test::InArea, None, &|| self.footprint_in_area(f, zone.node, zone.layers))
            }
            Item::Zone(..) if !self.is_near(item, node, Layer::F_CU, &room.bounds) => false,
            Item::Zone(_, z) if poured_only => layers.iter().any(|l| {
                ask(Test::CopperInArea, Some(l), &|| self.copper_reaches(zone.node, z, l))
            }),
            Item::Zone(..) => {
                ask(Test::InArea, None, &|| self.reaches(zone.node, &self.room_or_shape(item, None)))
            }
            _ => layers.iter().any(|l| {
                self.is_near(item, node, l, &room.bounds)
                    && ask(Test::InArea, Some(l), &|| self.reaches(zone.node, &self.outlines.shape(item, l)))
            }),
        }
    }

    fn enclosed(&self, item: Item<'_>, area: Item<'_>, layer: Option<Layer>) -> bool {
        let (Some(node), Item::Zone(_, zone)) = (item.node(), area) else { return false };
        let Some(room) = self.rooms.get(&zone.node) else { return false };
        let on = layer.unwrap_or_else(|| any_layer(item));
        if !self.is_near(item, node, on, &room.bounds) {
            return false;
        }
        self.answer(Question { test: Test::Enclosed, item: node, of: zone.node, layer }, || {
            let mut rest = match item {
                Item::Zone(_, z) => self.rooms.get(&z.node).map_or_else(PolySet::new, |r| r.outline.clone()),
                Item::Footprint(f) => {
                    let mut out = PolySet::new();
                    zone.layers.iter().for_each(|l| out.append(self.outlines.footprint(f, l, Fit::Outside)));
                    out
                }
                _ => self.outlines.polygons(item, on, 0, Fit::Outside),
            };
            if rest.is_empty() {
                return false;
            }
            rest.subtract(&room.outline);
            rest.is_empty()
        })
    }

    fn in_courtyard(&self, item: Item<'_>, of: &Footprint, side: Layer, layer: Option<Layer>) -> bool {
        let (Some(node), Some(c)) = (item.node(), self.courtyard(of, side)) else { return false };
        let test = if side.is_back() { Test::InBack } else { Test::InFront };
        !c.is_empty
            && self.is_near(item, node, layer.unwrap_or_else(|| any_layer(item)), &c.bounds)
            && self.answer(Question { test, item: node, of: of.node, layer }, || {
                c.area.touches(&self.room_or_shape(item, layer), 0)
            })
    }

    fn has_courtyard(&self, of: &Footprint, side: Layer) -> bool {
        self.courtyard(of, side).is_some_and(|c| !c.is_empty)
    }

    fn touch(&self, a: Item<'_>, b: Item<'_>, layer: Layer) -> bool {
        self.outlines.shape(a, layer).touches(&self.outlines.shape(b, layer), 0)
    }

    fn is_stacked(&self, via: &Via) -> bool {
        self.stacked.get_or_init(|| stacked(self.outlines.board)).contains(&via.node)
    }
}

/// The microvias that sit on another one, or carry one.
fn stacked(board: &Board) -> HashSet<NodeId> {
    let is_micro = |v: &&Via| v.kind == ViaKind::Micro && v.top != v.bottom;
    let vias: Vec<&Via> = board.vias.iter().filter(is_micro).collect();
    let cell = vias.iter().map(|v| v.drill).max().unwrap_or(0).max(1);
    let mut at: HashMap<(Layer, Nm, Nm), Vec<&Via>> = HashMap::new();
    for v in &vias {
        at.entry((v.top, v.position.x.div_euclid(cell), v.position.y.div_euclid(cell))).or_default().push(v);
    }
    let mut out = HashSet::new();
    for v in &vias {
        let (x, y) = (v.position.x.div_euclid(cell), v.position.y.div_euclid(cell));
        for (dx, dy) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (dx, dy))) {
            for under in at.get(&(v.bottom, x + dx, y + dy)).into_iter().flatten() {
                let apart = (v.position - under.position).vec().length();
                if apart <= f64::from(v.drill + under.drill) / 2.0 {
                    out.extend([v.node, under.node]);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_board::Track;
    use ecad_geom::pt;

    const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "x")
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal))
        (segment (start 1 1) (end 4 1) (width 0.2) (layer "F.Cu") (net 0))
        (segment (start 8 1) (end 12 1) (width 0.2) (layer "F.Cu") (net 0))
        (segment (start 10.1 0) (end 10.1 5) (width 0.2) (layer "F.Cu") (net 0))
        (segment (start 1 1) (end 4 1) (width 0.2) (layer "B.Cu") (net 0))
        (via micro (at 5 5) (size 0.3) (drill 0.1) (layers "F.Cu" "In1.Cu") (net 0))
        (via micro (at 5.05 5) (size 0.3) (drill 0.1) (layers "In1.Cu" "In2.Cu") (net 0))
        (via micro (at 7 5) (size 0.3) (drill 0.1) (layers "F.Cu" "In1.Cu") (net 0))
        (footprint "f" (layer "F.Cu") (at 20 20)
            (fp_rect (start -1 -1) (end 1 1) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
            (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")))
        (zone (net 0) (net_name "") (layer "F.Cu") (name "a") (hatch edge 0.5) (keepout (tracks not_allowed)
            (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed))
            (polygon (pts (xy 0 0) (xy 10 0) (xy 10 10) (xy 0 10)))))"#;

    #[test]
    fn finds_what_is_in_an_area() {
        let board = Board::parse(BOARD).unwrap();
        let places = Places::new(&board);
        let area = Item::Zone(None, &board.zones[0]);
        let front = LayerSet::of(&[Layer::F_CU]);
        let track = |i: usize| Item::Track(&board.tracks[i]);
        let inside = |i| places.in_area(track(i), Part::Copper, area, front, false);
        // The third only touches the edge.
        assert_eq!([0, 1, 2].map(inside), [true, true, false]);
        let enclosed = |i| places.enclosed(track(i), area, Some(Layer::F_CU));
        assert_eq!([0, 1, 2].map(enclosed), [true, false, false]);
    }

    #[test]
    fn looks_again_at_planned_tracks() {
        let board = Board::parse(BOARD).unwrap();
        let places = Places::new(&board);
        let area = Item::Zone(None, &board.zones[0]);
        let is_inside = |x: Nm| {
            let node = board.doc.root();
            let track = Track { node, start: pt(x, 0), end: pt(x + 1000, 0), ..board.tracks[0].clone() };
            places.in_area(Item::Track(&track), Part::Copper, area, LayerSet::of(&[Layer::F_CU]), false)
        };
        assert_eq!([5_000_000, 50_000_000, 5_000_000].map(is_inside), [true, false, true]);
    }

    #[test]
    fn knows_courtyards_and_stacks() {
        let board = Board::parse(BOARD).unwrap();
        let places = Places::new(&board);
        let f = &board.footprints[0];
        assert!(places.has_courtyard(f, Layer::F_CU) && !places.has_courtyard(f, Layer::B_CU));
        let front = Some(Layer::F_CU);
        assert!(places.in_courtyard(Item::Pad(f, &f.pads[0]), f, Layer::F_CU, front));
        assert!(!places.in_courtyard(Item::Track(&board.tracks[0]), f, Layer::F_CU, front));
        let stacked: Vec<bool> = board.vias.iter().map(|v| places.is_stacked(v)).collect();
        assert_eq!(stacked, [true, true, false]);
    }
}
