//! What may be how close to what, from the design rules of a board.

use crate::hash::FastMap;
use crate::item::{Kinds, Layers, Net, Origin, Thing};
use crate::places::{CopperLayers, Place};
use crate::router::best;
use crate::world::Rules;
use ecad_board::{Board, Layer, NetId, Pad, Track, Via, ViaKind, Zone};
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::Segment;
use ecad_rules::{Checker, Item, Kind, Severity, pair_name};
use ecad_shape::Shape;
use ecad_shape::item::pad_copper;
use ecad_shape::polygon::outline;
use std::cell::{OnceCell, RefCell};
use std::sync::Arc;

/// Distances may fall short of a rule by this much, because outlines are rounded.
pub const EPSILON: Nm = 500;

/// All that the answer for one of two things depends on.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Key {
    /// The number on the board, for things whose own settings may matter.
    origin: Origin,
    net: Net,
    layers: Layers,
    kind: u8,
    via: u8,
    size: Nm,
    drill: Nm,
    /// Only set if rules ask where things are.
    ends: [Pt; 2],
}

struct ZoneArea {
    net: NetId,
    layers: ecad_board::LayerSet,
    area: Shape,
}

pub struct BoardRules<'a> {
    checker: Checker<'a>,
    places: Arc<[Place]>,
    layers: CopperLayers,
    /// No rule names single tracks or vias, so those with the same net and size are alike.
    is_plain: bool,
    needs_place: bool,
    has_physical: bool,
    answers: RefCell<FastMap<[Key; 2], Nm>>,
    pairs: FastMap<Net, [Net; 2]>,
    zones: OnceCell<Vec<ZoneArea>>,
    /// The copper that areas are filled with.
    pours: OnceCell<FastMap<(NetId, Layer), Vec<Pour>>>,
}

/// A piece of copper with its edges sorted into rows, so that points in it are found fast.
struct Pour {
    number: u32,
    area: Rect,
    rows: Vec<Vec<Segment>>,
}

impl Pour {
    fn new(ring: &[Pt]) -> Option<Pour> {
        let area = Rect::of(ring.iter().copied());
        if ring.len() < 3 {
            return None;
        }
        let count = (ring.len() / 4).clamp(1, 1024);
        let mut pour = Pour { number: 0, area, rows: vec![Vec::new(); count] };
        for (i, &a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            for row in pour.row(a.y.min(b.y))..=pour.row(a.y.max(b.y)) {
                pour.rows[row].push(Segment { a, b });
            }
        }
        Some(pour)
    }

    fn row(&self, y: Nm) -> usize {
        let (off, high) = ((y - self.area.min.y) as i64, (self.area.max.y - self.area.min.y) as i64);
        ((off * self.rows.len() as i64 / (high + 1)) as usize).min(self.rows.len() - 1)
    }

    fn contains(&self, p: Pt) -> bool {
        let crosses = |s: &&Segment| {
            let (a, b) = if s.a.y <= s.b.y { (s.a, s.b) } else { (s.b, s.a) };
            let (run, rise) = ((b.x - a.x) as i64, (b.y - a.y) as i64);
            a.y <= p.y && p.y < b.y && (p.x - a.x) as i64 * rise < (p.y - a.y) as i64 * run
        };
        self.area.contains(p) && self.rows[self.row(p.y)].iter().filter(crosses).count() % 2 == 1
    }

    fn touches(&self, shape: &Shape) -> bool {
        let area = shape.bounds();
        if !self.area.touches(&area) {
            return false;
        }
        let middle = pt(
            area.min.x + (area.max.x - area.min.x) / 2,
            area.min.y + (area.max.y - area.min.y) / 2,
        );
        if self.contains(middle) && shape.contains(middle) {
            return true;
        }
        let near = |s: &&Segment| {
            Rect::of([s.a, s.b]).touches(&area) && Shape::track(s.a, s.b, 0).touches(shape, 0)
        };
        let rows = self.row(area.min.y.max(self.area.min.y))..=self.row(area.max.y.min(self.area.max.y));
        area.min != area.max && self.rows[rows].iter().flatten().any(|s| near(&s))
    }
}

/// All copper of areas. Where an area is not filled yet, its outline stands for it.
fn pours_of(board: &Board, layers: &CopperLayers) -> FastMap<(NetId, Layer), Vec<Pour>> {
    let mut out: FastMap<(NetId, Layer), Vec<Pour>> = FastMap::default();
    let of_parts = board.footprints.iter().flat_map(|f| &f.zones);
    let is_area = |z: &&Zone| z.keepout.is_none() && z.teardrop.is_none();
    for z in of_parts.chain(&board.zones).filter(is_area) {
        for fill in &z.fills {
            let own = out.entry((z.net, fill.layer)).or_default();
            own.extend(Pour::new(fill.outline.points()));
        }
        if z.fills.is_empty() {
            for layer in (0..64).filter_map(|n| layers.layer(n)).filter(|&l| z.layers.contains(l)) {
                let own = out.entry((z.net, layer)).or_default();
                own.extend(z.outline.iter().filter_map(|c| Pour::new(c.points())));
            }
        }
    }
    for (number, pour) in out.values_mut().flatten().enumerate() {
        pour.number = number as u32;
    }
    out
}

/// Both nets of each differential pair, by either of them.
fn pairs_of(board: &Board) -> FastMap<Net, [Net; 2]> {
    let numbers: FastMap<&str, u32> =
        board.nets.iter().enumerate().map(|(i, name)| (&**name, i as u32)).collect();
    let pair = |(i, name): (usize, &String)| {
        let (_, other, is_positive) = pair_name(name)?;
        let (own, other) = (Net::new(i as u32), Net::new(*numbers.get(&*other)?));
        Some((own, if is_positive { [own, other] } else { [other, own] }))
    };
    board.nets.iter().enumerate().filter_map(pair).collect()
}

/// The kinds of rules that a clearance is made of.
const KINDS: [Kind; 6] = [
    Kind::Clearance,
    Kind::HoleClearance,
    Kind::HoleToHole,
    Kind::EdgeClearance,
    Kind::PhysicalClearance,
    Kind::PhysicalHoleClearance,
];

/// What rules are asked about: something on the board, or a track or via that is not there yet.
enum Subject<'a> {
    Placed(Item<'a>),
    Track(Box<Track>),
    Via(Box<Via>),
}

impl Subject<'_> {
    fn item(&self) -> Item<'_> {
        match self {
            Subject::Placed(i) => *i,
            Subject::Track(t) => Item::Track(t),
            Subject::Via(v) => Item::Via(v),
        }
    }
}

impl<'a> BoardRules<'a> {
    pub fn new(checker: Checker<'a>, places: Arc<[Place]>, layers: CopperLayers) -> BoardRules<'a> {
        let rules = checker.rules;
        BoardRules {
            is_plain: !KINDS.iter().any(|&k| rules.has_custom(k)),
            needs_place: KINDS.iter().any(|&k| rules.needs_place(k)),
            has_physical: rules.has_custom(Kind::PhysicalClearance)
                || rules.has_custom(Kind::PhysicalHoleClearance),
            pairs: pairs_of(checker.board),
            checker,
            places,
            layers,
            answers: RefCell::default(),
            zones: OnceCell::new(),
            pours: OnceCell::new(),
        }
    }

    /// The largest distance that any rule or item asks for.
    pub fn largest_clearance(board: &Board, rules: &ecad_rules::Rules) -> Nm {
        let setup = &rules.settings.setup;
        let floors =
            [setup.clearance, setup.hole_clearance, setup.hole_to_hole, setup.edge_clearance];
        let ruled = rules.all().iter().flat_map(|r| &r.constraints);
        let ruled = ruled.filter(|c| KINDS.contains(&c.kind)).filter_map(|c| c.range.min);
        let zones = board.footprints.iter().flat_map(|f| &f.zones).chain(&board.zones);
        let zones = zones.map(|z| z.clearance);
        let of_part = |node| {
            let own = board.doc.find(node, "clearance").and_then(|n| board.doc.arg(n, 0));
            own.and_then(|a| ecad_geom::parse_mm(board.doc.raw(a)))
        };
        let parts = board.footprints.iter().filter_map(|f| of_part(f.node));
        let pads = board.footprints.iter().flat_map(|f| &f.pads).filter_map(|p| p.clearance);
        let all = floors.into_iter().chain(ruled).chain(zones).chain(parts).chain(pads);
        all.max().unwrap_or(0).min(500_000_000) + EPSILON
    }

    fn place(&self, t: &Thing) -> Option<Item<'a>> {
        self.places.get(t.item.parent? as usize).map(|p| p.on(self.checker.board))
    }

    fn key(&self, t: &Thing) -> Key {
        let item = t.item;
        let is_alike = self.is_plain && (item.is_track() || item.is_via());
        let size = if item.is_via() { item.diameter(0) } else { item.width() };
        Key {
            origin: item.parent.filter(|_| !is_alike).unwrap_or(Origin::MAX),
            net: item.net,
            layers: t.layers(),
            kind: t.kind().bits(),
            via: item.via.as_ref().map_or(0, |v| v.kind as u8),
            size,
            drill: item.drill(),
            ends: if self.needs_place { [item.anchor(0), item.anchor(1)] } else { [pt(0, 0); 2] },
        }
    }

    fn subject(&self, t: &Thing, layer: Layer) -> Subject<'a> {
        if let Some(item) = self.place(t) {
            return Subject::Placed(item);
        }
        let node = self.checker.board.doc.root();
        let net = NetId(t.net().code().unwrap_or(0));
        let item = t.item;
        if t.kind().any_of(Kinds::VIA.or(Kinds::HOLE)) {
            let mut via = Via::new(node);
            via.kind = item.via.as_ref().map_or(ViaKind::Through, |v| v.kind);
            via.position = item.pos;
            via.net = net;
            via.drill = item.drill();
            via.set_size(item.diameter(0));
            let layers = item.layers;
            via.top = self.layers.layer(layers.start).unwrap_or(Layer::F_CU);
            via.bottom = self.layers.layer(layers.end).unwrap_or(Layer::B_CU);
            return Subject::Via(Box::new(via));
        }
        let Segment { a, b } = item.ends();
        Subject::Track(Box::new(Track {
            node,
            start: a,
            end: b,
            mid: match &item.shape {
                Shape::Arc(arc) => Some(arc.arc.mid),
                _ => None,
            },
            width: item.width(),
            layer,
            net,
            locked: item.is_locked(),
            mask_opening: false,
            mask_margin: None,
        }))
    }

    fn is_drilled(&self, t: &Thing) -> bool {
        if !t.is_hole() {
            return false;
        }
        match (&t.item.via, self.place(t)) {
            (Some(via), _) => via.kind != ViaKind::Micro,
            (None, Some(Item::Pad(_, p))) => {
                p.drill.is_some_and(|d| d.size.x > 0 && d.size.x == d.size.y)
            }
            _ => false,
        }
    }

    /// Whether it is a drawing on `Edge.Cuts` or `Margin`.
    fn is_edge(&self, t: &Thing) -> bool {
        let Some(Item::Shape(_, s)) = self.place(t) else { return false };
        s.layers.contains(Layer::EDGE) || s.layers.contains(Layer::MARGIN)
    }

    fn is_copper(&self, t: &Thing) -> bool {
        t.is_hole() || self.place(t).is_none_or(|i| i.is_on_copper(self.checker.board))
    }

    fn ask(&self, a: &Thing, b: &Thing) -> Nm {
        let edges = [a, b].map(|t| self.is_edge(t));
        let layers = match edges {
            [true, _] => b.layers(),
            [_, true] => a.layers(),
            _ => a.layers().shared(b.layers()),
        };
        let is_exempt = is_exempt(a, b);
        let is_same_net = a.net().is_some() && a.net() == b.net();
        let any_hole = a.is_hole() || b.is_hole();
        let mut kinds = Vec::with_capacity(5);
        if self.is_drilled(a) && self.is_drilled(b) {
            kinds.push(Kind::HoleToHole);
        } else if any_hole && !is_same_net {
            kinds.push(Kind::HoleClearance);
        }
        if !is_exempt && self.is_copper(a) && self.is_copper(b) {
            kinds.push(Kind::Clearance);
        }
        if edges.contains(&true) {
            kinds.push(Kind::EdgeClearance);
        }
        if any_hole {
            kinds.push(Kind::PhysicalHoleClearance);
        }
        kinds.push(Kind::PhysicalClearance);
        kinds.retain(|&k| {
            self.checker.rules.has(k) || matches!(k, Kind::Clearance | Kind::HoleClearance)
        });
        let mut most = 0;
        for layer in layers.iter().filter_map(|l| self.layers.layer(l)) {
            let (a, b) = (self.subject(a, layer), self.subject(b, layer));
            for &kind in &kinds {
                most = most.max(minimum(&self.checker, kind, a.item(), b.item(), layer));
            }
        }
        if is_exempt && most == 0 { -1 } else { most }
    }

    fn zones(&self) -> &[ZoneArea] {
        self.zones.get_or_init(|| {
            let all = self
                .checker
                .board
                .footprints
                .iter()
                .flat_map(|f| &f.zones)
                .chain(&self.checker.board.zones);
            let all = all.filter(|z| z.keepout.is_none() && z.teardrop.is_none());
            all.map(|z| {
                let area = Shape::Area(outline(&z.outline).into());
                ZoneArea { net: z.net, layers: z.layers, area }
            })
            .collect()
        })
    }
}

/// A track without length.
fn track_item(at: Pt, width: Nm, net: Net, layer: i16) -> crate::item::Item {
    crate::item::Item::segment(Segment { a: at, b: at }, width, net, layer)
}

/// Whether two things may touch as far as nets go.
fn is_exempt(a: &Thing, b: &Thing) -> bool {
    a.net().is_some() && a.net() == b.net() || a.item.traits.free_pad || b.item.traits.free_pad
}

fn minimum(checker: &Checker<'_>, kind: Kind, a: Item<'_>, b: Item<'_>, layer: Layer) -> Nm {
    let limit = checker.eval(kind, a, Some(b), Some(layer));
    limit.filter(|l| l.severity() != Severity::Ignore).map_or(0, |l| l.min())
}

impl Rules for BoardRules<'_> {
    fn clearance(&self, a: &Thing, b: &Thing, with_epsilon: bool) -> Nm {
        let key = [self.key(a), self.key(b)];
        let known = self.answers.borrow().get(&key).copied();
        let least = known.unwrap_or_else(|| {
            let least = self.ask(a, b);
            self.answers.borrow_mut().insert(key, least);
            least
        });
        if with_epsilon && least > 0 { (least - EPSILON).max(0) } else { least }
    }

    fn is_tied(&self, tie: &Thing, other: &Thing, at: Pt) -> bool {
        let Some(f) = self.place(tie).and_then(Item::footprint) else { return false };
        let theirs = self.place(other).and_then(Item::footprint);
        if theirs.is_some_and(|o| std::ptr::eq(o, f)) {
            return true;
        }
        let groups = self.checker.rules.net_ties(f);
        let net = NetId(other.net().code().unwrap_or(0));
        let is_tied = |p: &&Pad| p.net == net && groups.iter().any(|g| g.contains(&p.number));
        let (mut at, mut layer) = (at, other.layers().start);
        if let Some(pose) = &tie.item.pose {
            (at, layer) = (pose.back(at), pose.layer(layer, self.layers.count()));
        }
        let Some(layer) = self.layers.layer(layer) else { return false };
        let max_error = self.checker.rules.settings.setup.max_error;
        let spot = Shape::Circle { center: at, radius: 0 };
        f.pads.iter().filter(is_tied).any(|p| {
            let copper = pad_copper(p, p.stack.on(layer), max_error);
            p.layers.contains(layer) && copper.iter().any(|s| s.touches(&spot, EPSILON))
        })
    }

    fn touches_zone(&self, track: &Thing) -> bool {
        let Some(net) = track.net().code() else { return true };
        let layer = track.layers().start;
        let Some(layer) = self.layers.layer(layer) else { return true };
        let shape = track.shape(-1);
        let mut zones = self.zones().iter().filter(|z| z.net.0 == net && z.layers.contains(layer));
        zones.any(|z| z.area.touches(shape, 0))
    }

    fn islands(&self, net: Net, shape: &Shape, layer: i16, out: &mut Vec<u32>) {
        let (Some(net), Some(layer)) = (net.code(), self.layers.layer(layer)) else { return };
        let pours = self.pours.get_or_init(|| pours_of(self.checker.board, &self.layers));
        let Some(own) = pours.get(&(NetId(net), layer)) else { return };
        out.extend(own.iter().filter(|pour| pour.touches(shape)).map(|pour| pour.number));
    }

    fn is_plane(&self, net: Net, at: Pt, layer: i16) -> bool {
        let Some(layer) = self.layers.layer(layer) else { return false };
        let mut others = self.zones().iter().filter(|z| net != Net::new(z.net.0));
        others.any(|z| z.net != NetId::NONE && z.layers.contains(layer) && z.area.contains(at))
    }

    fn via_size(&self, net: Net) -> Option<(Nm, Nm)> {
        let setup = &self.checker.rules.settings.setup;
        let mut via = Via::new(self.checker.board.doc.root());
        via.net = NetId(net.code()?);
        let ruled = |kind| best(self.checker.eval(kind, Item::Via(&via), None, Some(Layer::F_CU)));
        let diameter = ruled(Kind::ViaDiameter).unwrap_or(0).max(setup.via_diameter);
        let drill = ruled(Kind::HoleSize).unwrap_or(0).max(setup.hole_size);
        (drill > 0 && diameter > drill).then_some((diameter, drill))
    }

    fn has_physical(&self) -> bool {
        self.has_physical
    }

    fn pair(&self, net: Net) -> Option<[Net; 2]> {
        self.pairs.get(&net).copied()
    }

    fn least_width(&self, net: Net, at: Pt, layer: i16) -> Nm {
        let least = self.checker.rules.settings.setup.track_width;
        let track = track_item(at, least, net, layer);
        let Some(layer) = self.layers.layer(layer) else { return least };
        let track = self.subject(&(&track).into(), layer);
        let limit = self.checker.eval(Kind::TrackWidth, track.item(), None, Some(layer));
        limit.map_or(0, |l| l.min()).max(least)
    }

    fn add_pairs(&mut self, pairs: &[[Net; 2]]) {
        for &pair in pairs {
            if pair.iter().all(|n| !self.pairs.contains_key(n)) {
                self.pairs.extend(pair.map(|n| (n, pair)));
            }
        }
    }
}
