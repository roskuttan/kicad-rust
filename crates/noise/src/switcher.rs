//! Switching regulators: a pin that jumps between the supply and ground, and the loop of its capacitor, in which
//! the current jumps.

use crate::body::{Driver, FARADS};
use crate::source::{Beat, Known, Source};
use ecad_advice::Advisor;
use ecad_board::{Board, NetId};
use ecad_channel::Traffic;
use ecad_geom::{MM, Pt, Rect};
use ecad_intent::{Bus, regulator_amps};
use ecad_roles::{BondKind, PadRef};
use ecad_poly::{Fit, PolySet};
use ecad_rules::Item;
use ecad_shape::item::Outlines;
use ecad_sim::Complex;

/// Where neither the board nor a data sheet tells: hertz, volts, amperes.
const USUAL: (f64, f64, f64) = (1e6, 5.0, 1.0);
/// From 10 % to 90 %, in seconds. Newer chips are quicker, older ones slower.
const EDGE: f64 = 4e-9;
/// How high the current goes over the pads, inside of chips and capacitors, in metres.
const INSIDE: f64 = 0.4e-3;

/// A switching regulator with what makes noise.
pub struct Switcher {
    pub chip: u32,
    pub net: NetId,
    pub source: Source,
    /// In amperes, and whether the board or a data sheet tells it.
    pub amps: f64,
    pub is_known: bool,
    /// The capacitor that carries the current on, or the diode.
    pub with: Option<u32>,
    /// All around, in millimetres.
    pub around: f64,
    /// For one step from off to on.
    pub drivers: Vec<Driver>,
    /// How high the loop is over the next plane where that is the farthest, in millimetres.
    pub height: f64,
}

fn metres(p: Pt) -> [f64; 2] {
    [p.x, p.y].map(|v| f64::from(v) / f64::from(MM) * 1e-3)
}

/// How high an outer layer is over the next area of ground or supply there, in metres, with what is between.
fn over(advisor: &Advisor, is_front: bool, at: Pt) -> (f64, f64) {
    let stack = &advisor.lines.stack;
    let count = stack.copper.len();
    let (mut height, mut thin) = (0.0, 0.0);
    for i in 1..count {
        let between = if is_front { i - 1 } else { count - 1 - i };
        let sheets = &stack.between[between].sheets;
        height += sheets.iter().map(|s| s.height).sum::<f64>();
        thin += sheets.iter().map(|s| s.height / s.permittivity).sum::<f64>();
        if advisor.is_filled(if is_front { i } else { count - 1 - i }, at) {
            break;
        }
    }
    (height.max(0.01) * 1e-3, if thin > 0.0 { height / thin } else { 4.0 })
}

pub fn find(advisor: &Advisor, board: &Board, told: &(impl Fn(NetId) -> Option<f64> + Sync)) -> Vec<Switcher> {
    let roles = &advisor.roles;
    let outlines = Outlines::without_rules(board, 20_000);
    let mut out: Vec<Switcher> = Vec::new();
    for bond in roles.bonds.iter().filter(|b| b.kind == BondKind::Switching) {
        let (net, chip) = (roles.pad(bond.to).net, bond.to.part);
        if advisor.intent.net(net).bus != Bus::Switching || out.iter().any(|s| s.net == net) {
            continue;
        }
        let at = |p: PadRef| board.footprints[p.part as usize].pads[p.pad as usize].position;
        let f = &board.footprints[chip as usize];
        let value = f.field("Value").unwrap_or_default();
        let facts = ecad_library::facts(value);
        let figure = |key: &str| facts.and_then(|f| f.usual(key).or_else(|| f.most(key)));
        let hot = roles.bonds.iter().filter(|b| b.kind == BondKind::HotLoop && b.to.part == chip);
        let hot = hot.min_by(|a, b| at(a.from).distance(at(bond.to)).total_cmp(&at(b.from).distance(at(bond.to))));
        // What the pin jumps to is what the capacitor of the loop holds.
        let volts = hot.and_then(|h| advisor.intent.net(roles.pad(h.to).net).volts);
        let hertz = told(net).map(|h| (h, Known::Told)).or_else(|| Some((figure("fsw")?, Known::Named)));
        let (hertz, known) = hertz.unwrap_or((USUAL.0, Known::Guessed));
        let amps = figure("iout").or_else(|| regulator_amps(f));
        let traffic = Traffic {
            speed: 2.0 * hertz,
            edge: EDGE,
            ohms: 1.0,
            volts: volts.unwrap_or(USUAL.1),
            again: 1.0,
            end: None,
            pin: (0.0, 0.0),
            limit: None,
        };
        let source = Source { beat: Beat::Clock(hertz), traffic, known };

        // The copper of the pin, and the coil, whose turns are at half of its voltage in the mean.
        let mut drivers = Vec::new();
        let layers = advisor.layers();
        for (is_front, layer) in [(true, layers.first()), (false, layers.last())] {
            let Some(&layer) = layer else { continue };
            let mut all = PolySet::default();
            let mut pieces: Vec<(Pt, f64)> = Vec::new();
            for item in outlines.on(layer) {
                let own = match item {
                    Item::Pad(_, p) => p.net,
                    Item::Track(t) => t.net,
                    Item::Zone(_, z) => z.net,
                    _ => continue,
                };
                if own == net {
                    let copper = outlines.polygons(item, layer, 0, Fit::Inside);
                    pieces.push((middle(copper.bounds()), copper.area()));
                    all.union(&copper);
                }
            }
            // Pads lie on the copper of their area, which is there only once.
            let sum: f64 = pieces.iter().map(|p| p.1).sum();
            let once = all.area() / sum.max(1.0) / f64::from(MM).powi(2) * 1e-6;
            for (at, area) in pieces {
                let (height, permittivity) = over(advisor, is_front, at);
                drivers.extend(charged(area * once, height, permittivity, at, is_front, traffic.volts));
            }
        }
        let coil = &board.footprints[bond.from.part as usize];
        let pads = Rect::of(coil.pads.iter().map(|p| p.position));
        let long = f64::from((pads.max.x - pads.min.x).max(pads.max.y - pads.min.y)) / f64::from(MM) * 1e-3;
        // About half as high as it is long.
        drivers.extend(charged(long * long, long / 2.0, 1.0, middle(pads), !coil.side.is_back(), traffic.volts / 2.0));

        // The current goes through the capacitor and the chip, and back in the ground of the same layer, or else
        // in the plane, where all currents come back.
        let is_front = !f.side.is_back();
        let (mut around, mut highest) = (0.0, 0.0f64);
        if let Some(h) = hot {
            let mut way = vec![at(h.from), at(h.to)];
            if let Some((own, chip)) = h.back {
                way.insert(0, at(own));
                way.push(at(chip));
            }
            let current = Complex::from(amps.unwrap_or(USUAL.2));
            let mut flow = |a: Pt, b: Pt, more: f64| {
                let (ends, charge) = ([metres(a), metres(b)], Complex::from(0.0));
                let (height, _) = over(advisor, is_front, middle(Rect::of([a, b])));
                highest = highest.max(height);
                let height = height + more;
                drivers.push(Driver { ends, height, permittivity: 1.0, is_front, current, charge });
            };
            for w in way.windows(2) {
                around += w[0].distance(w[1]) / f64::from(MM);
                flow(w[0], w[1], INSIDE);
            }
            let (first, last) = (way[0], way[way.len() - 1]);
            around += first.distance(last) / f64::from(MM);
            let layer = if is_front { 0 } else { layers.len() - 1 };
            if h.back.is_some() && advisor.is_filled(layer, middle(Rect::of([first, last]))) {
                flow(last, first, 0.0);
            }
        }
        out.push(Switcher {
            chip,
            net,
            source,
            amps: amps.unwrap_or(USUAL.2),
            is_known: amps.is_some(),
            with: hot.map(|h| h.from.part),
            around,
            drivers,
            height: highest * 1e3,
        });
    }
    out
}

/// An area of so many square metres that jumps by some volts.
fn charged(area: f64, height: f64, permittivity: f64, at: Pt, is_front: bool, volts: f64) -> Option<Driver> {
    // The field at the brim reaches out for about the height.
    let farads = FARADS * permittivity * (area.sqrt() + height).powi(2) / height;
    let current = Complex::from(0.0);
    let driver = Driver { ends: [metres(at); 2], height, permittivity, is_front, current, charge: Complex::from(farads * volts) };
    (area > 0.0).then_some(driver)
}

fn middle(r: Rect) -> Pt {
    Pt { x: (r.min.x + r.max.x) / 2, y: (r.min.y + r.max.y) / 2 }
}
