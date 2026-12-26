//! How much room the tracks of a board need, and how much its layers have.

use ecad_board::{Board, Layer, NetId, PadKind};
use ecad_geom::{MM, Nm, Pt};
use ecad_roles::{NetKind, Roles};
use ecad_rules::{Rules, Size};
use ecad_shape::closed::{board_area, courtyard};

/// How much larger than its parts a new board becomes.
const LARGER: f64 = 1.6;
/// The length of a connection, as a part of the side of a square board. It is 0.14 to 0.31 on 14
/// finished boards.
const LENGTH: f64 = 0.2;
/// How much of the free room tracks and vias may take on boards of two layers, of four, and of more.
/// With the parts where people put them, the autorouter connected boards on two layers that were
/// 0.14 to 0.17 full and one of 0.30, and left some open on three of 0.20 to 0.35. With four layers it did
/// those of up to 0.23, and not one of 0.29.
const FULL: [f64; 3] = [0.17, 0.23, 0.15];
/// How much more room fast signals take, as they keep away from others.
const APART: f64 = 2.0;
/// How much larger than usual a board becomes before it gets more layers instead: more than two,
/// more than four, and even more, which costs the most.
const GROWTH: [f64; 3] = [1.25, 1.6, 2.0];
/// Vias for each connection, where there are two layers with tracks or more.
const VIAS: f64 = 0.5;

/// What takes room, in millimetres.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    /// In square millimetres: what is drawn, or what a new board will have.
    pub area: f64,
    /// Whether that is drawn, and so can't grow.
    pub is_drawn: bool,
    /// Connections between the pins of signals.
    pub signals: usize,
    /// Those of them that have to keep away from others.
    pub fast: usize,
    /// The same of supplies, which need tracks too as long as they have no layer.
    pub supplies: usize,
    /// How much of the front and of the back the pads take, in square millimetres.
    pub pads: [f64; 2],
    /// From the middle of one track to the next.
    pub pitch: f64,
    /// The side of the square that a via blocks.
    pub via: f64,
}

impl Room {
    pub fn of(board: &Board, roles: &Roles, rules: &Rules, is_fast: impl Fn(usize) -> bool) -> Room {
        let mm = |nm: Nm| nm as f64 / f64::from(MM);
        let square = |nm: f64| nm / (f64::from(MM) * f64::from(MM));
        let drawn = board.shapes.iter().any(|s| s.layers.contains(Layer::EDGE));
        let drawn = if drawn { square(board_area(board, MM / 10).area.area()) } else { 0.0 };
        let courtyards = board.footprints.iter().map(|f| {
            let side = if f.side == Layer::B_CU { Layer::B_COURTYARD } else { Layer::F_COURTYARD };
            // Some have no courtyard, but they need at least the room between their pads.
            let size = |of: fn(&Pt) -> Nm| {
                let all = || f.pads.iter().map(|p| of(&p.position));
                mm(all().max().unwrap_or(0) - all().min().unwrap_or(0))
            };
            square(courtyard(f, side).area.area()).max(size(|p| p.x) * size(|p| p.y))
        });
        let is_drawn = drawn > 1.0;
        let area = if is_drawn { drawn } else { (courtyards.sum::<f64>() * LARGER).max(100.0) };

        let count = |kind: NetKind, fits: &dyn Fn(usize) -> bool| -> usize {
            let nets = roles.nets.iter().enumerate().filter(|(i, n)| n.kind == kind && fits(*i));
            nets.map(|(_, n)| n.pads.len().saturating_sub(1)).sum()
        };
        // The sizes of most signals.
        let mut sizes: Vec<[Nm; 3]> = (0..board.nets.len() as u32)
            .map(NetId)
            .filter(|&n| roles.kind(n) == NetKind::Signal)
            .map(|n| rules.net_class(n))
            .map(|c| [Size::TrackWidth, Size::Clearance, Size::ViaDiameter].map(|s| c.get(s).unwrap_or(0)))
            .collect();
        sizes.sort_unstable();
        let [width, gap, via] = sizes.get(sizes.len() / 2).copied().unwrap_or([200_000, 200_000, 600_000]);
        let on = |side: Layer| {
            let pads = board.footprints.iter().flat_map(|f| &f.pads);
            let pads = pads.filter(|p| p.layers.contains(side) && p.kind != PadKind::Mechanical);
            let sizes = pads.map(|p| p.stack.on(side).size);
            sizes.map(|s| mm(s.x + gap) * mm(s.y + gap)).sum::<f64>()
        };
        Room {
            area,
            is_drawn,
            signals: count(NetKind::Signal, &|_| true),
            fast: count(NetKind::Signal, &is_fast),
            supplies: count(NetKind::Supply, &|_| true),
            pads: [on(Layer::F_CU), on(Layer::B_CU)],
            pitch: mm(width + gap),
            via: mm(via + gap),
        }
    }

    /// How many of so many copper layers usually have tracks.
    pub fn tracks(layers: usize) -> usize {
        (layers / 2).max(2)
    }

    /// Which part of the free room the tracks take on a board of so many copper layers.
    pub fn filled(&self, layers: usize) -> f64 {
        self.filled_on(self.area, layers)
    }

    fn filled_on(&self, area: f64, layers: usize) -> f64 {
        // From four layers on, supplies have a layer or areas of their own.
        let connections = (self.signals + if layers < 4 { self.supplies } else { 0 }) as f64;
        let length = LENGTH * area.sqrt() * (connections + self.fast as f64 * (APART - 1.0));
        let taken = length * self.pitch + VIAS * connections * self.via * self.via;
        let outer = self.pads.iter().map(|p| (area - p).max(0.1 * area)).sum::<f64>();
        taken / (outer + area * (Room::tracks(layers) - 2) as f64)
    }

    /// The least size, in square millimetres, on which everything can be connected with so many
    /// copper layers. Not less than what the parts take.
    pub fn least_area(&self, layers: usize) -> f64 {
        let most = FULL[Room::step(layers)];
        let sizes = std::iter::successors(Some(self.area), |a| Some(a * 1.02));
        sizes.take(300).find(|a| self.filled_on(*a, layers) <= most).unwrap_or(f64::INFINITY)
    }

    /// Whether everything can be connected with so many copper layers.
    pub fn is_enough(&self, layers: usize) -> bool {
        let growth = if self.is_drawn { 1.0 } else { GROWTH[Room::step(layers)] };
        self.least_area(layers) <= self.area * growth
    }

    /// Boards of two layers, of four, and of more.
    fn step(layers: usize) -> usize {
        (layers / 2).clamp(1, 3) - 1
    }
}
