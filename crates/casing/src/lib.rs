//! Makes the body of a part from the dimensions in its datasheet, as it looks in reality: moulded
//! plastic with its slopes and its seam, bent leads with their true thickness, cut copper where
//! the tin ends, the mark at the first pin and what the maker prints on it.
//!
//! All dimensions are in millimetres. The board is at height 0 and the first pin at the top left.

mod known;
mod mesh;
mod package;
mod power;
mod radio;
mod through;
mod words;

pub use known::{Footing, Land, Placed, recognize};
pub use package::footprint;
pub use power::{Back, Tab, Upright};
pub use radio::{Antenna, Mask, Radio};
pub use through::{Dual, Header, Strip};
pub use words::{FIELD, NotABody};

use ecad_geom::{Angle, Pt};
use ecad_solid::{Material, Solid};
use ecad_text::{Align, Style};
use mesh::{Mesh, Outline, P2, P3, Step, bend, edge};
use through::{notched, rise};

/// Pins at each side, and places without one.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Pins {
    /// At the left, and the same at the right.
    pub rows: u32,
    /// At the bottom, and the same at the top.
    pub columns: u32,
    pub pitch: f32,
    /// Counted from 1 around the part.
    pub gaps: Vec<u32>,
}

/// Leads that stand out at the sides: SOIC, TSSOP, SOT-23, QFP.
#[derive(Clone, PartialEq, Debug)]
pub struct GullWing {
    /// Width and height as seen from above.
    pub body: [f32; 2],
    /// From tip to tip, across and down.
    pub span: [f32; 2],
    pub height: f32,
    /// Between the board and the body.
    pub standoff: f32,
    pub lead_width: f32,
    /// What lies on the board.
    pub lead_length: f32,
    pub lead_thickness: f32,
    pub pins: Pins,
    /// The metal area under the part.
    pub middle: Option<[f32; 2]>,
    /// The width of the first lead where it is wider, and how much nearer to the middle it stands.
    pub first: Option<[f32; 2]>,
}

/// Contacts under the edge of a sawn body: QFN, DFN.
#[derive(Clone, PartialEq, Debug)]
pub struct NoLead {
    pub body: [f32; 2],
    pub height: f32,
    pub lead_width: f32,
    pub lead_length: f32,
    pub lead_thickness: f32,
    pub pins: Pins,
    pub middle: Option<[f32; 2]>,
    /// The metal is one with the contacts at the right, and starts where they end.
    pub is_joined: bool,
    /// The metal area is turned by 45°, and the contacts are cut to make room for it.
    pub is_turned: bool,
}

/// Balls in a grid: BGA, CSP.
#[derive(Clone, PartialEq, Debug)]
pub struct Balls {
    pub body: [f32; 2],
    pub height: f32,
    pub standoff: f32,
    pub ball: f32,
    pub pitch: [f32; 2],
    pub columns: u32,
    pub rows: u32,
    /// Column and row of places without a ball, from 0.
    pub without: Vec<(u32, u32)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChipKind {
    Resistor,
    Capacitor,
}

/// Two contacts at the ends.
#[derive(Clone, PartialEq, Debug)]
pub struct Chip {
    pub kind: ChipKind,
    pub length: f32,
    pub width: f32,
    pub height: f32,
    pub contact: f32,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Casing {
    GullWing(GullWing),
    NoLead(NoLead),
    Balls(Balls),
    Chip(Chip),
    Dual(Dual),
    Header(Header),
    Strip(Strip),
    Radio(Radio),
    Tab(Tab),
    Upright(Upright),
}

const fn plastic(color: P3, roughness: f32) -> Material {
    Material { color, opacity: 1.0, metal: false, roughness }
}

const fn metal(color: P3, roughness: f32) -> Material {
    Material { color, opacity: 1.0, metal: true, roughness }
}

/// Epoxy filled with quartz, from a mould that was made rough by sparks.
const MOULD: Material = plastic([0.150, 0.150, 0.155], 0.72);
/// The same where the mould is polished, as in the mark for the first pin.
const POLISHED: Material = plastic([0.125, 0.125, 0.130], 0.30);
/// Cut with a saw.
const SAWN: Material = plastic([0.185, 0.185, 0.190], 0.85);
/// Matt tin on leads.
const TIN: Material = metal([0.800, 0.795, 0.780], 0.42);
/// Where the lead was cut off after it got its tin.
const COPPER: Material = metal([0.850, 0.560, 0.400], 0.38);
const SOLDER: Material = metal([0.780, 0.780, 0.790], 0.27);
/// What a laser leaves on epoxy.
const LASER: Material = plastic([0.640, 0.635, 0.610], 0.90);
const SUBSTRATE: Material = plastic([0.050, 0.200, 0.120], 0.28);
const CORE: Material = plastic([0.520, 0.500, 0.330], 0.70);
const GOLD: Material = metal([0.930, 0.740, 0.420], 0.25);
const ALUMINA: Material = plastic([0.930, 0.925, 0.900], 0.45);
/// The glass over the film of a resistor.
const GLAZE: Material = plastic([0.085, 0.085, 0.095], 0.22);
const WHITE: Material = plastic([0.930, 0.930, 0.910], 0.60);
/// Of connectors, which are smoother than chips.
const BLACK: Material = plastic([0.060, 0.060, 0.063], 0.48);
const CERAMIC: Material = plastic([0.640, 0.520, 0.390], 0.38);

/// How far printing is above a surface. The eye does not see it, but the depth buffer does.
const ABOVE: f32 = 0.004;

impl Casing {
    /// The same, soldered to these pads, given by their middles and halves.
    pub fn soldered(&self, marking: &[&str], pads: &[[[f32; 2]; 2]]) -> Solid {
        let mut m = self.mesh(marking, pads);
        for (contact, high) in self.contacts(pads) {
            let [at, half] = contact;
            let on = |[p, h]: &&[P2; 2]| (0..2).all(|i| (at[i] - p[i]).abs() <= h[i]);
            let Some([p, h]) = pads.iter().find(on) else { continue };
            // Around a contact there is always a little of it.
            let edge = |i: usize, sign: f32| {
                let (inner, outer) = (at[i] + sign * half[i], p[i] + sign * (h[i] - 0.01));
                if sign > 0.0 { outer.max(inner + 0.01) } else { outer.min(inner - 0.01) }
            };
            let (low, high_at) = ([edge(0, -1.0), edge(1, -1.0)], [edge(0, 1.0), edge(1, 1.0)]);
            let middle = [0, 1].map(|i| (low[i] + high_at[i]) / 2.0);
            let around = [0, 1].map(|i| (high_at[i] - low[i]) / 2.0);
            m.fillet([middle, around], contact, high, SOLDER);
        }
        m.done()
    }

    /// What touches a pad, and how high solder climbs there.
    fn contacts(&self, pads: &[[P2; 2]]) -> Vec<([P2; 2], f32)> {
        let along = |pins: &Pins, ends: [f32; 2], long: f32, wide: f32, high: f32| {
            let one = |p: Place| {
                let end = ends[if p.is_at_side() { 0 } else { 1 }];
                let [x, y, _] = p.put([end - long / 2.0, 0.0, 0.0]);
                let half = [long / 2.0, wide / 2.0];
                let half = if p.is_at_side() { half } else { [half[1], half[0]] };
                ([[x, y], half], high)
            };
            pins.places().into_iter().map(one).collect::<Vec<_>>()
        };
        match self {
            Casing::GullWing(p) => {
                let ends = p.span.map(|s| s / 2.0);
                along(&p.pins, ends, p.lead_length * 0.95, p.lead_width, 0.7 * p.lead_thickness)
            }
            Casing::NoLead(p) => {
                let ends = p.body.map(|s| s / 2.0 + 0.004);
                along(&p.pins, ends, p.lead_length, p.lead_width, 0.8 * p.lead_thickness)
            }
            // Balls are solder themselves.
            Casing::Balls(_)
            | Casing::Dual(_)
            | Casing::Header(_)
            | Casing::Strip(_)
            | Casing::Upright(_) => Vec::new(),
            Casing::Tab(p) => p.contacts(),
            Casing::Radio(p) => p.contacts(pads),
            Casing::Chip(p) => [-1.0, 1.0]
                .map(|side| {
                    let x = side * (p.length - p.contact) / 2.0;
                    ([[x, 0.0], [p.contact / 2.0, p.width / 2.0]], (0.45 * p.height).min(0.4))
                })
                .to_vec(),
        }
    }

    /// The body, with what is printed on it: one line for each.
    pub fn solid(&self, marking: &[&str]) -> Solid {
        self.mesh(marking, &[]).done()
    }

    /// Modules have their contacts where the pads under them are.
    fn mesh(&self, marking: &[&str], pads: &[[P2; 2]]) -> Mesh {
        let mut m = Mesh::default();
        match self {
            Casing::GullWing(p) => p.build(&mut m, marking),
            Casing::NoLead(p) => p.build(&mut m, marking),
            Casing::Balls(p) => p.build(&mut m, marking),
            Casing::Chip(p) => p.build(&mut m, marking),
            Casing::Dual(p) => p.build(&mut m, marking),
            Casing::Header(p) => p.build(&mut m),
            Casing::Strip(p) => p.build(&mut m),
            Casing::Radio(p) => p.build(&mut m, marking, pads),
            Casing::Tab(p) => p.build(&mut m, marking),
            Casing::Upright(p) => p.build(&mut m, marking),
        }
        m
    }
}

/// A pin at the edge: where it is along its side, and how its side is turned.
struct Place {
    along: f32,
    /// Quarter turns from the right side, against the clock.
    turns: u8,
}

impl Place {
    /// From outwards, sideways and up to the space.
    fn put(&self, [out, side, up]: P3) -> P3 {
        let [x, y] = [out, side + self.along];
        let [x, y] = match self.turns {
            0 => [x, y],
            1 => [-y, x],
            2 => [-x, -y],
            _ => [y, -x],
        };
        [x, y, up]
    }

    fn is_at_side(&self) -> bool {
        self.turns % 2 == 0
    }
}

impl Pins {
    /// In the order of their numbers: down the left, along the bottom, up the right, back.
    fn places(&self) -> Vec<Place> {
        let mut out = Vec::new();
        let mut number = 0;
        for (turns, count) in [(2, self.rows), (3, self.columns), (0, self.rows), (1, self.columns)]
        {
            for i in 0..count {
                number += 1;
                if !self.gaps.contains(&number) {
                    let along = (i as f32 - (count as f32 - 1.0) / 2.0) * self.pitch;
                    out.push(Place { along, turns });
                }
            }
        }
        out
    }
}

/// How large the mark for the first pin is on a body of this size.
fn dot_for(body: [f32; 2]) -> f32 {
    (body[0].min(body[1]) * 0.075).clamp(0.09, 0.5)
}

/// The lines of the marking, in the middle of the space from `low` to `high`.
fn print(m: &mut Mesh, lines: &[&str], low: P2, high: P2, z: f32, material: Material) {
    let lines: Vec<&str> = lines.iter().copied().filter(|l| !l.is_empty()).collect();
    if lines.is_empty() {
        return;
    }
    const UNIT: f32 = 1e6;
    let unit = Pt { x: UNIT as i32, y: UNIT as i32 };
    let longest = lines.iter().map(|l| ecad_text::advance(l, unit) as f32 / UNIT);
    let longest = longest.fold(0.1, f32::max);
    let (wide, high_enough) = (high[0] - low[0], high[1] - low[1]);
    // Letters on parts are a little narrower than high.
    const NARROW: f32 = 0.86;
    let size = (wide / (longest * NARROW)).min(high_enough / (1.55 * lines.len() as f32 - 0.55));
    // Makers leave room around it.
    let size = (0.88 * size).min(1.5);
    if size < 0.15 {
        return;
    }
    let middle = [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0];
    let style = Style {
        size: Pt { x: (size * NARROW * UNIT) as i32, y: (size * UNIT) as i32 },
        pen: (size * 0.11 * UNIT) as i32,
        angle: Angle(0.0),
        mirror: false,
        italic: false,
        h_align: Align::Center,
        v_align: Align::Center,
        line_spacing: 1.0,
    };
    for (i, line) in lines.iter().enumerate() {
        let y = middle[1] + ((lines.len() as f32 - 1.0) / 2.0 - i as f32) * size * 1.55;
        ecad_text::layout(line, Pt::default(), &style, |points| {
            let on = |p: &ecad_geom::Vec2| [middle[0] + p.x as f32 / UNIT, y - p.y as f32 / UNIT];
            m.stroke(&points.iter().map(on).collect::<Vec<_>>(), size * 0.11, z + ABOVE, material);
        });
    }
}

/// The side of a bent lead, from inside the body to its tip on the board.
fn lead_side(from: f32, middle: f32, tip: f32, foot: f32, thick: f32) -> Vec<P2> {
    let half = thick / 2.0;
    // Down it leans outwards a little, so that it springs.
    let fall = middle - half;
    let lean = 0.10 * fall;
    let knee = (tip - foot + half).max(from + half);
    let shoulder = (knee - lean).max(from + 0.5 * half);
    let corners = [[from, middle], [shoulder, middle], [knee, half], [tip, half]];
    let radius =
        (thick * 1.1).min(fall * 0.45).min((shoulder - from) * 0.9).min((tip - knee) * 0.7);
    bent(&corners, radius, thick)
}

/// The side of a strip that follows these corners. Each bend is an arc around a point beside it.
fn bent(corners: &[P2], radius: f32, thick: f32) -> Vec<P2> {
    let half = thick / 2.0;
    let radius = radius.max(half * 1.05);
    let last = corners.len() - 1;
    let mut line: Vec<(P2, P2)> = Vec::new();
    let way = |a: P2, b: P2| {
        let d = [b[0] - a[0], b[1] - a[1]];
        let l = d[0].hypot(d[1]).max(1e-9);
        [d[0] / l, d[1] / l]
    };
    line.push((corners[0], way(corners[0], corners[1])));
    for i in 1..last {
        let (a, b) = (way(corners[i - 1], corners[i]), way(corners[i], corners[i + 1]));
        let turn = (a[0] * b[1] - a[1] * b[0]).atan2(a[0] * b[0] + a[1] * b[1]);
        let cut = radius * (turn.abs() / 2.0).tan();
        let start = [corners[i][0] - a[0] * cut, corners[i][1] - a[1] * cut];
        let side = turn.signum();
        let center = [start[0] - a[1] * side * radius, start[1] + a[0] * side * radius];
        const N: usize = 7;
        for k in 0..=N {
            let (sin, cos) = (turn * k as f32 / N as f32).sin_cos();
            let d = [a[0] * cos - a[1] * sin, a[0] * sin + a[1] * cos];
            line.push(([center[0] + d[1] * side * radius, center[1] - d[0] * side * radius], d));
        }
    }
    line.push((corners[last], way(corners[last - 1], corners[last])));
    let beside = |k: f32| move |(p, d): &(P2, P2)| [p[0] + d[1] * k * half, p[1] - d[0] * k * half];
    let mut out: Vec<P2> = line.iter().map(beside(1.0)).collect();
    out.extend(line.iter().rev().map(beside(-1.0)));
    out
}

/// A moulded body: two halves that lean inwards from the seam between them, with round edges, and
/// the mark for the first pin. Gives the smaller size of its top.
fn moulded(
    m: &mut Mesh,
    body: [f32; 2],
    low: f32,
    high: f32,
    seam: f32,
    has_mark: bool,
    notch: f32,
) -> [f32; 2] {
    // Tangent of the 7 degrees at which parts leave the mould.
    const LEAN: f32 = 0.123;
    let size = body[0].min(body[1]);
    let round = (0.12 * (high - low)).min(0.06 * size).clamp(0.01, 0.12);
    let half = body.map(|b| b / 2.0);
    let corner = if notch > 0.0 { 0.0 } else { (0.03 * size).min(0.12) };
    let outline = Outline::rounded([0.0; 2], half, corner);
    let below = LEAN * (seam - low);
    let above = LEAN * (high - seam);
    let mut steps = bend((below + round, low), (below * 0.98, low + round), false);
    steps.push(edge(0.0, seam));
    let upper = if notch > 0.0 {
        m.wall(&outline, &steps, MOULD);
        m.face(&outline, 0.0, &[], seam, true, MOULD);
        let upper = notched(half, notch);
        m.wall(&upper, &rise(seam, high, above, round), MOULD);
        upper
    } else {
        steps.extend(rise(seam, high, above, round));
        m.wall(&outline, &steps, MOULD);
        outline.clone()
    };
    let inset = above + round;
    m.face(&outline, below + round, &[], low, false, MOULD);
    let top = body.map(|b| b - 2.0 * inset);
    let radius = dot_for(top);
    let at = [-top[0] / 2.0 + 2.1 * radius, top[1] / 2.0 - 2.1 * radius];
    let hole = Outline::circle(at, radius, 32);
    if !has_mark {
        m.face(&upper, inset, &[], high, true, MOULD);
        return top;
    }
    m.face(&upper, inset, &[&hole], high, true, MOULD);
    // A shallow dish. Its wall is seen from inside, so it goes from the bottom of it outwards.
    let deep = (0.25 * radius).min(0.08);
    let mut dish = vec![edge(radius * 0.55, high - deep)];
    dish.extend((1..=5).map(|i| {
        let k = i as f32 / 5.0;
        Step { inset: radius * 0.55 * (1.0 - k), z: high - deep * (1.0 - k * k), is_smooth: i < 5 }
    }));
    let mut own = Mesh::default();
    own.wall(&hole, &dish, POLISHED);
    // From the inside of the dish.
    for p in own.piece(POLISHED).normals.iter_mut() {
        *p = p.map(|c| -c);
    }
    for t in own.piece(POLISHED).triangles.iter_mut() {
        t.swap(1, 2);
    }
    own.face(&hole, radius * 0.55, &[], high - deep, true, POLISHED);
    m.add(own, |p| p);
    top
}

impl GullWing {
    fn build(&self, m: &mut Mesh, marking: &[&str]) {
        let thick = self.lead_thickness;
        let low = self.standoff;
        let middle = low + 0.52 * (self.height - low);
        let all = self.pins.places();
        let top = moulded(m, self.body, low, self.height, middle, all.len() > 3, 0.0);
        for (n, p) in all.iter().enumerate() {
            let first = self.first.filter(|_| n == 0);
            let p = &Place { along: p.along + first.map_or(0.0, |f| f[1]), turns: p.turns };
            let i = if p.is_at_side() { 0 } else { 1 };
            let tip = self.span[i] / 2.0;
            let from = self.body[i] / 2.0 - 0.05;
            let side = Outline::polygon(&lead_side(from, middle, tip, self.lead_length, thick));
            let wide = first.map_or(self.lead_width, |f| f[0]);
            m.strip(&side, wide, 0.12 * thick, TIN, |q| p.put(q));
            // The cut end shows the copper inside.
            let mut end = Mesh::default();
            let half = [wide / 2.0 - 0.1 * thick, thick * 0.38];
            end.face(&Outline::rounded([0.0; 2], half, 0.0), 0.0, &[], 0.0, true, COPPER);
            m.add(end, |[a, b, c]| p.put([tip + 0.002 + c, a, thick / 2.0 + b]));
        }
        // What held the frame in the mould, cut off at the sides without pins.
        let ends: &[u8] = if self.pins.columns == 0 { &[1, 3] } else { &[] };
        for &turns in ends {
            let place = Place { along: 0.0, turns };
            let count = if self.body[0] > 3.0 { 2 } else { 1 };
            for i in 0..count {
                let at = (i as f32 - (count as f32 - 1.0) / 2.0) * self.body[0] * 0.45;
                let mut end = Mesh::default();
                let half = [(0.035 * self.body[0]).clamp(0.06, 0.14), thick * 0.45];
                end.face(&Outline::rounded([at, 0.0], half, 0.0), 0.0, &[], 0.0, true, COPPER);
                m.add(end, |[a, b, c]| place.put([self.body[1] / 2.0 + 0.002 + c, a, middle + b]));
            }
        }
        if let Some(pad) = self.middle {
            let outline = Outline::rounded([0.0; 2], pad.map(|p| p / 2.0), 0.05);
            m.block(&outline, &[edge(0.0, (low - 0.02).max(0.0)), edge(0.0, low + 0.05)], TIN);
        }
        let room = [0.80 * top[0] / 2.0, 0.72 * top[1] / 2.0];
        // Beside the mark if the body is long, below it if not.
        let shift = if all.len() > 3 { 1.2 * dot_for(top) } else { 0.0 };
        let (low, high) = ([-room[0], -room[1] - shift * 0.4], [room[0], room[1] - shift]);
        print(m, marking, low, high, self.height, LASER);
    }
}

impl NoLead {
    fn build(&self, m: &mut Mesh, marking: &[&str]) {
        // The contacts stand out a hair, so that tin gets under the part.
        const OUT: f32 = 0.02;
        let half = self.body.map(|b| b / 2.0);
        let outline = Outline::rounded([0.0; 2], half, 0.0);
        let high = self.height;
        m.wall(&outline, &[edge(0.0, OUT), edge(0.0, high - 0.008), edge(0.008, high)], SAWN);
        m.face(&outline, 0.0, &[], OUT, false, MOULD);
        m.face(&outline, 0.008, &[], high, true, MOULD);
        for p in self.pins.places() {
            let edge_at = half[if p.is_at_side() { 0 } else { 1 }];
            let (wide, long) = (self.lead_width, self.lead_length);
            // Under the part it is round at its inner end.
            let r = wide / 2.0;
            let mut corners: Vec<P2> = vec![[edge_at, -r], [edge_at, r]];
            if let Some(middle) = self.middle.filter(|_| self.is_turned) {
                // The corner at the turned metal is cut off.
                let reach = (middle[0].max(middle[1]) + 0.4) / 2f32.sqrt();
                let inner = edge_at - long + p.along.abs() - r;
                let cut = (reach - inner).clamp(0.0, 0.9 * wide.min(long));
                let rest = if p.along > 0.0 {
                    [[edge_at - long, r], [edge_at - long, cut - r], [edge_at - long + cut, -r]]
                } else {
                    [[edge_at - long + cut, r], [edge_at - long, r - cut], [edge_at - long, -r]]
                };
                corners.extend(rest);
            } else {
                corners.extend((0..=8).map(|i| {
                    let (sin, cos) = (i as f32 / 8.0 * std::f32::consts::PI).sin_cos();
                    [edge_at - long + r - r * sin, r * cos]
                }));
            }
            let mut own = Mesh::default();
            let shape = Outline::polygon(&corners);
            own.wall(&shape, &[edge(0.0, 0.0), edge(0.0, OUT + 0.01)], TIN);
            own.face(&shape, 0.0, &[], 0.0, false, TIN);
            m.add(own, |q| p.put(q));
            // Where the saw went through the copper.
            let mut cut = Mesh::default();
            let size = [wide / 2.0, self.lead_thickness / 2.0];
            cut.face(&Outline::rounded([0.0; 2], size, 0.02), 0.0, &[], 0.0, true, COPPER);
            m.add(cut, |[a, b, c]| p.put([edge_at + 0.003 + c, a, self.lead_thickness / 2.0 + b]));
        }
        if let Some(pad) = self.middle {
            let [x, y] = pad.map(|p| p / 2.0);
            // The corner at the first pin is cut off.
            let cut = if self.is_joined { 0.0 } else { 0.15 * x.min(y) };
            let to = if self.is_joined { half[0] - 0.9 * self.lead_length - x } else { 0.0 };
            let corners = [[x, -y], [x, y], [cut - x, y], [-x, y - cut], [-x, -y]];
            let corners = if self.is_joined {
                vec![corners[0], corners[1], corners[2], corners[4]]
            } else {
                corners.to_vec()
            };
            let half = std::f32::consts::FRAC_1_SQRT_2;
            let place = |[a, b]: P2| {
                if self.is_turned { [half * (a - b), half * (a + b)] } else { [a + to, b] }
            };
            let corners: Vec<P2> = corners.into_iter().map(place).collect();
            let shape = Outline::polygon(&corners);
            m.block(&shape, &[edge(0.0, 0.0), edge(0.0, OUT + 0.01)], TIN);
        }
        laser_dot(m, self.body, high);
        let room = [0.40 * self.body[0], 0.36 * self.body[1]];
        let shift = dot_for(self.body);
        print(
            m,
            marking,
            [-room[0], -room[1] - 0.4 * shift],
            [room[0], room[1] - shift],
            high,
            LASER,
        );
    }
}

fn laser_dot(m: &mut Mesh, body: [f32; 2], z: f32) {
    let r = dot_for(body) * 0.8;
    let at = [-body[0] / 2.0 + 2.4 * r, body[1] / 2.0 - 2.4 * r];
    let dot = Outline::circle(at, r, 32);
    m.face(&dot, 0.0, &[], z + ABOVE, true, LASER);
}

impl Balls {
    fn build(&self, m: &mut Mesh, marking: &[&str]) {
        let half = self.body.map(|b| b / 2.0);
        let outline = Outline::rounded([0.0; 2], half, 0.0);
        let (low, high) = (self.standoff, self.height);
        let board = (0.28 * (high - low)).clamp(0.10, 0.36);
        // A thin board with mask on both sides, and copper in it that ends at the cut.
        let mask = 0.025;
        let wall = |m: &mut Mesh, a: f32, b: f32, what| {
            m.wall(&outline, &[edge(0.0, a), edge(0.0, b)], what);
        };
        wall(m, low, low + mask, SUBSTRATE);
        wall(m, low + mask, low + board - mask, CORE);
        wall(m, low + board - mask, low + board, SUBSTRATE);
        m.face(&outline, 0.0, &[], low, false, SUBSTRATE);
        m.wall(&outline, &[edge(0.0, low + board), edge(0.0, high - 0.01), edge(0.01, high)], SAWN);
        m.face(&outline, 0.01, &[], high, true, MOULD);
        let r = self.ball / 2.0;
        for row in 0..self.rows {
            for column in 0..self.columns {
                if self.without.contains(&(column, row)) {
                    continue;
                }
                let x = (column as f32 - (self.columns as f32 - 1.0) / 2.0) * self.pitch[0];
                let y = ((self.rows as f32 - 1.0) / 2.0 - row as f32) * self.pitch[1];
                m.ball([x, y], r, low, SOLDER);
            }
        }
        // The gold corner below, by the first ball.
        let [x, y] = half;
        let k = (0.06 * self.body[0].min(self.body[1])).clamp(0.1, 0.6);
        let corner = Outline::polygon(&[
            [0.12 - x, y - 0.12],
            [0.12 - x, y - 0.12 - k],
            [0.12 - x + k, y - 0.12],
        ]);
        m.face(&corner, 0.0, &[], low - ABOVE, false, GOLD);
        laser_dot(m, self.body, high);
        let room = [0.38 * self.body[0], 0.30 * self.body[1]];
        print(m, marking, [-room[0], -room[1]], room, high, LASER);
    }
}

impl Chip {
    fn build(&self, m: &mut Mesh, marking: &[&str]) {
        let half = [self.length / 2.0, self.width / 2.0];
        let (h, c) = (self.height, self.contact);
        let size = self.width.min(h);
        let coat = (0.03 * size).clamp(0.008, 0.03);
        match self.kind {
            ChipKind::Resistor => {
                let r = 0.02;
                let inner = Outline::rounded([0.0; 2], [half[0] - coat, half[1] - 0.005], r);
                m.block(&inner, &[edge(0.0, coat), edge(0.0, h - coat)], ALUMINA);
                // The glass over the film, which ends just before the contacts.
                let glaze = [half[0] - c * 0.92, half[1] - 0.04 * self.width - 0.005];
                let glaze = Outline::rounded([0.0; 2], glaze, 0.06 * self.width);
                let mut steps = vec![edge(0.0, h - coat)];
                steps.extend(bend((0.0, h - coat), (0.05 * self.width, h - 0.2 * coat), true));
                m.block(&glaze, &steps[1..], GLAZE);
                let room = [half[0] - c * 1.1, 0.62 * half[1]];
                print(m, marking, [-room[0], -room[1]], room, h - 0.2 * coat, WHITE);
            }
            ChipKind::Capacitor => {
                let r = 0.10 * size;
                let inner = Outline::rounded([0.0; 2], [half[0] - coat, half[1] - coat], r);
                let mut steps = bend((r, coat), (0.0, coat + r), false);
                steps.extend(bend((0.0, h - coat - r), (r, h - coat), true));
                m.block(&inner, &steps, CERAMIC);
            }
        }
        // Dipped at the ends, so all edges are round there.
        let r = match self.kind {
            ChipKind::Resistor => 0.07 * size,
            ChipKind::Capacitor => 0.13 * size,
        };
        for side in [-1.0, 1.0] {
            let end = Outline::rounded([0.0; 2], [half[1], h / 2.0], r);
            // Seen from the end: across and up, and its height goes along the part.
            let mut steps = vec![edge(coat, half[0] - c), edge(0.0, half[0] - c + 0.6 * coat)];
            steps.extend(bend((0.0, half[0] - r), (r, half[0]), true));
            let mut own = Mesh::default();
            own.block(&end, &steps, TIN);
            m.add(own, |[a, b, along]| [side * along, a, b + h / 2.0]);
        }
    }
}

#[cfg(test)]
mod tests;
