//! How many layers the parts of a board ask for, and why.

use crate::fields::{Field, fields};
use ecad_board::{Board, Layer};
use ecad_geom::MM;
use ecad_intent::{Bus, Intent, MemoryKind};
use ecad_roles::{NetKind, Roles};
use ecad_rules::Rules;
use ecad_shape::Places;
use ecad_shape::closed::{board_area, courtyard};

/// Pairs with edges faster than this, in picoseconds, need ground right beside them. On two layers
/// it is a whole board's thickness away.
const FAST_PAIR: f64 = 300.0;
/// The same for lines on their own that have to have an impedance. On two layers they would be
/// 3 mm wide. The impedance of slower ones is hardly seen on a track that fits on a board.
pub(crate) const FAST_LINE: f64 = 800.0;
/// A chip with a field of so many pins has more supply pins than tracks can feed.
const MANY: usize = 100;
/// How much larger than its parts a new board becomes.
const ROOM: f64 = 1.6;
/// How far a layer with tracks can be filled, in millimetres of track on each square millimetre.
/// On finished boards of professionals it is 0.1 to 0.6.
const FILLED: f64 = 0.6;
/// The length of a connection between signal pins, as a part of the side of a square board. It is
/// 0.14 to 0.31 on 14 finished boards.
const LENGTH: f64 = 0.2;
/// A supply with fewer pads than this gets along without a layer.
const PADS: usize = 12;

/// One thing that asks for layers.
#[derive(Clone, PartialEq, Debug)]
pub struct Need {
    /// Copper layers in all.
    pub layers: usize,
    /// Those of them that have tracks.
    pub tracks: usize,
    /// The end of a sentence that starts with "because".
    pub why: String,
}

/// What a board asks of its layers.
#[derive(Clone, Debug)]
pub struct Needs {
    /// The one that asks for the most comes first.
    pub all: Vec<Need>,
    /// The impedances that tracks should have.
    pub buses: Vec<Bus>,
    pub fields: Vec<Field>,
    /// How many supplies are large enough for a layer of their own.
    pub supplies: usize,
    /// A chip has so many supply pins that it cannot do without such a layer.
    pub is_hungry: bool,
    /// Whether signals are so fast that the way of their currents counts.
    pub is_fast: bool,
}

impl Needs {
    pub fn of(board: &Board, roles: &Roles) -> Needs {
        let rules = Rules::load(board, &Places::new(board));
        let intent = Intent::of(board, roles, &rules);
        let mut buses: Vec<Bus> = intent.nets.iter().map(|n| n.bus).collect();
        buses.sort_by(|a, b| a.needs().edge.total_cmp(&b.needs().edge).then(a.cmp(b)));
        buses.dedup();
        let paired: Vec<Bus> = intent.pairs().map(|(net, _)| intent.net(net).bus).collect();

        let mut all = Vec::new();
        let mut need = |layers, tracks, why| all.push(Need { layers, tracks, why });
        let memory = buses.iter().find(|b| is_ddr(b));
        if let Some(memory) = memory {
            let name = memory.needs().name;
            need(6, 3, format!("{name} needs ground beside its tracks and a layer between two planes"));
        }
        let is_quick = |b: &&Bus| {
            let needs = b.needs();
            needs.edge <= FAST_PAIR && paired.contains(b)
                || needs.edge <= FAST_LINE && needs.single.is_some()
        };
        if let Some(bus) = buses.iter().find(|b| !is_ddr(b) && is_quick(b)) {
            need(4, 2, format!("{} needs ground right beside its tracks", bus.needs().name));
        }
        let fields = fields(board, roles);
        if let Some(f) = fields.first().filter(|f| f.layers > 1) {
            let why = format!("the {} pins below {} need {} layers of tracks to get out", f.pads, f.reference, f.layers);
            need(2 * f.layers, f.layers, why);
        }
        if let Some(f) = fields.iter().max_by_key(|f| f.pads).filter(|f| f.pads >= MANY) {
            need(4, 2, format!("{} has {} pins that only whole layers can supply", f.reference, f.pads));
        }
        let (connections, area) = (connections(roles), area(board));
        let track = LENGTH * area.sqrt() * connections as f64;
        // A little too much still fits.
        let full = (track / area / FILLED - 0.2).ceil() as usize;
        if full > 2 {
            let area = area / 100.0;
            let why = format!("{connections} signals on {area:.0} cm² fill {full} layers with tracks");
            need(2 * full, full, why);
        }
        all.sort_by_key(|n| std::cmp::Reverse((n.layers, n.tracks)));

        let supplies = roles.nets.iter().filter(|n| n.kind == NetKind::Supply && n.pads.len() >= PADS);
        let (supplies, is_fast) = (supplies.count(), buses.iter().any(|b| b.is_fast()));
        let is_hungry = fields.iter().any(|f| f.pads >= MANY);
        Needs { all, fields, supplies, is_hungry, is_fast, buses }
    }

    /// The fewest layers that are enough for everything.
    pub fn layers(&self) -> usize {
        self.all.iter().map(|n| n.layers).max().unwrap_or(2)
    }

    /// Whether there are signals fast enough for the impedance of their tracks to count.
    pub fn has_ohms(&self) -> bool {
        let needs = self.buses.iter().map(|b| b.needs());
        let mut fast = needs.filter(|n| n.edge <= FAST_LINE);
        fast.any(|n| n.pair.is_some() || n.single.is_some()) || self.buses.iter().any(is_ddr)
    }

    /// How many of `layers` get tracks.
    pub fn tracks(&self, layers: usize) -> usize {
        let wanted = self.all.iter().map(|n| n.tracks).max().unwrap_or(2);
        if layers < 4 { layers } else { wanted.min(layers * 2 / 3).max(layers / 2) }
    }
}

/// Memory that sends twice in each clock. The older ones get along with less.
fn is_ddr(bus: &Bus) -> bool {
    matches!(bus, Bus::Memory(kind) if !matches!(kind, MemoryKind::Sdram | MemoryKind::Octal))
}

/// Between the pins of signals. Ground and supplies have layers or poured areas.
fn connections(roles: &Roles) -> usize {
    let nets = roles.nets.iter().filter(|n| n.kind == NetKind::Signal);
    nets.map(|n| n.pads.len().saturating_sub(1)).sum()
}

/// In square millimetres: what is drawn, or what a new board will have.
fn area(board: &Board) -> f64 {
    let square = |nm: f64| nm / (f64::from(MM) * f64::from(MM));
    if board.shapes.iter().any(|s| s.layers.contains(Layer::EDGE)) {
        let drawn = square(board_area(board, MM / 10).area.area());
        if drawn > 1.0 {
            return drawn;
        }
    }
    let parts = board.footprints.iter();
    let parts = parts.map(|f| square(courtyard(f, side(f)).area.area())).sum::<f64>();
    (parts * ROOM).max(100.0)
}

fn side(f: &ecad_board::Footprint) -> Layer {
    if f.side == Layer::B_CU { Layer::B_COURTYARD } else { Layer::F_COURTYARD }
}
