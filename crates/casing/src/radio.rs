//! Radio modules: a small circuit board of their own, with a metal shield over the chips and an
//! antenna at one end. They are drawn with their middle at the origin and the antenna at the top.

use crate::mesh::{Mesh, Outline, P2, P3, bend, edge};
use crate::{ABOVE, CORE, GOLD, SOLDER, TIN, metal, plastic, print};
use crate::{Casing, Chip, ChipKind, NoLead, Pins};
use ecad_barcode::{Correction, Kind, encode};
use ecad_solid::Material;
use std::f32::consts::PI;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Antenna {
    /// A pin leads to it, or there is none.
    #[default]
    Pin,
    /// A line of copper on the board of the module.
    Printed,
    /// A small ceramic block that is soldered on.
    Chip,
    /// A ceramic plate over all of it, as satellites need.
    Patch,
    /// A socket for a cable.
    Socket,
}

/// The colour of the solder mask.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mask {
    #[default]
    Black,
    Blue,
    Green,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Radio {
    /// Across, and along to the antenna.
    pub body: [f32; 2],
    pub height: f32,
    /// The thickness of its own circuit board.
    pub board: f32,
    pub antenna: Antenna,
    /// How much of the length belongs to the antenna. Nothing covers it there.
    pub reach: f32,
    pub mask: Mask,
    /// Without a shield, so its chips are seen.
    pub is_open: bool,
}

/// Tin over steel, rolled and stamped.
const SHIELD: Material = metal([0.700, 0.700, 0.690], 0.40);
/// Where a laser burned the shield.
const BURNT: Material = plastic([0.135, 0.130, 0.125], 0.75);
const DARK: Material = plastic([0.015, 0.015, 0.016], 0.90);
/// The glass of black boards is dark all through.
const DARK_CORE: Material = plastic([0.085, 0.075, 0.060], 0.75);
const CERAMIC: Material = plastic([0.800, 0.790, 0.740], 0.35);
const PATCH: Material = plastic([0.690, 0.610, 0.480], 0.55);
const SILVER: Material = metal([0.870, 0.860, 0.830], 0.33);
const INSIDE: Material = plastic([0.880, 0.870, 0.830], 0.50);

/// Solder between the module and the board under it.
const LOW: f32 = 0.05;

impl Mask {
    fn material(self) -> Material {
        match self {
            Mask::Black => plastic([0.030, 0.031, 0.034], 0.34),
            Mask::Blue => plastic([0.020, 0.075, 0.260], 0.30),
            Mask::Green => plastic([0.030, 0.190, 0.095], 0.30),
        }
    }

    /// Copper that shines through.
    fn over_copper(self) -> Material {
        match self {
            Mask::Black => plastic([0.175, 0.130, 0.075], 0.36),
            Mask::Blue => plastic([0.060, 0.200, 0.460], 0.30),
            Mask::Green => plastic([0.090, 0.370, 0.160], 0.30),
        }
    }
}

/// One of the pads under or at the edge, as the module has it.
struct Contact {
    at: P2,
    half: P2,
    /// Quarter turns of the edge that it is cut by, from the right side against the clock.
    edge: Option<u8>,
}

/// Turns by quarters against the clock.
pub(crate) fn turned([x, y]: P2, turns: u8) -> P2 {
    match turns % 4 {
        0 => [x, y],
        1 => [-y, x],
        2 => [-x, -y],
        _ => [y, -x],
    }
}

impl Radio {
    fn end(&self, turns: u8) -> f32 {
        self.body[usize::from(turns % 2)] / 2.0
    }

    /// The pads of the board under it tell where it has contacts.
    fn touching(&self, pads: &[[P2; 2]]) -> Vec<Contact> {
        let half = self.body.map(|b| b / 2.0);
        let one = |[at, own]: &[P2; 2]| {
            let (mut low, mut high) = ([0.0; 2], [0.0; 2]);
            for i in 0..2 {
                low[i] = (at[i] - own[i]).max(-half[i]);
                high[i] = (at[i] + own[i]).min(half[i]);
            }
            if low[0] > high[0] - 0.05 || low[1] > high[1] - 0.05 {
                return None;
            }
            // A pad that goes on outside belongs to a contact that is cut through at the edge.
            let beyond = |turns: u8| {
                let i = usize::from(turns % 2);
                let sign = if turns < 2 { 1.0 } else { -1.0 };
                sign * at[i] + own[i] - half[i]
            };
            let edge = (0..4).max_by(|a, b| beyond(*a).total_cmp(&beyond(*b)));
            let edge = edge.filter(|t| beyond(*t) > 0.15);
            if let Some(t) = edge {
                // On the module itself they are never long.
                let (i, is_far) = (usize::from(t % 2), t < 2);
                if is_far {
                    low[i] = low[i].max(high[i] - 0.95)
                } else {
                    high[i] = high[i].min(low[i] + 0.95)
                }
            }
            Some(Contact {
                at: [0, 1].map(|i| (low[i] + high[i]) / 2.0),
                half: [0, 1].map(|i| (high[i] - low[i]) / 2.0),
                edge,
            })
        };
        pads.iter().filter_map(one).collect()
    }

    /// Where solder climbs up from the pads.
    pub(crate) fn contacts(&self, pads: &[[P2; 2]]) -> Vec<([P2; 2], f32)> {
        let high = LOW + 0.55 * self.board;
        let all = self.touching(pads).into_iter().filter_map(|c| {
            let turns = c.edge?;
            let i = usize::from(turns % 2);
            let wide = c.half[1 - i];
            let deep = notch(wide);
            // Only in the round cut, so just at the edge.
            let mut at = c.at;
            at[i] = (if turns < 2 { 1.0 } else { -1.0 }) * (self.end(turns) - 0.45 * deep);
            let mut half = [0.75 * deep; 2];
            half[i] = 0.45 * deep;
            Some(([at, half], high))
        });
        all.collect()
    }

    pub(crate) fn build(&self, m: &mut Mesh, marking: &[&str], pads: &[[P2; 2]]) {
        let contacts = self.touching(pads);
        let mask = self.mask.material();
        let core = if self.mask == Mask::Black { DARK_CORE } else { CORE };
        let (low, top) = (LOW, LOW + self.board);
        let half = self.body.map(|b| b / 2.0);

        // The board, with a round cut at each contact on its edge.
        let mut line: Vec<P2> = Vec::new();
        for turns in 0..4u8 {
            let end = self.end(turns);
            let side = self.end(turns + 1);
            let mut own: Vec<(f32, f32)> = contacts
                .iter()
                .filter(|c| c.edge == Some(turns))
                .map(|c| {
                    let [_, along] = turned(c.at, 4 - turns);
                    (along, notch(c.half[1 - usize::from(turns % 2)]))
                })
                .collect();
            own.sort_by(|a, b| a.0.total_cmp(&b.0));
            line.push(turned([end, -side], turns));
            for (along, r) in own {
                line.extend(half_circle(end, along, r).map(|p| turned(p, turns)));
            }
        }
        let outline = Outline::polygon(&line);
        let skin = (0.06 * self.board).min(0.04);
        m.wall(&outline, &[edge(0.0, low), edge(0.0, low + skin)], mask);
        m.wall(&outline, &[edge(0.0, low + skin), edge(0.0, top - skin)], core);
        m.wall(&outline, &[edge(0.0, top - skin), edge(0.0, top)], mask);
        m.face(&outline, 0.0, &[], low, false, mask);
        m.face(&outline, 0.0, &[], top, true, mask);
        for c in &contacts {
            match c.edge {
                Some(turns) => self.cut_contact(m, c, turns, top),
                None => {
                    let r = 0.25 * c.half[0].min(c.half[1]);
                    let pad = Outline::rounded(c.at, c.half, r);
                    m.block(&pad, &[edge(0.0, 0.0), edge(0.0, LOW + 0.005)], SOLDER);
                }
            }
        }

        let shield = self.shield(&contacts);
        let [from, to] = shield;
        let roof = if self.antenna == Antenna::Patch {
            top + 0.38 * (self.height - top)
        } else {
            self.height
        };
        if self.is_open {
            self.chips(m, shield, top);
        } else {
            self.cover(m, shield, top, roof);
        }
        match self.antenna {
            Antenna::Printed => self.printed(m, top),
            Antenna::Chip => {
                let y = half[1] - self.reach / 2.0;
                let size = [(0.55 * half[0]).min(4.5), (0.28 * self.reach).clamp(0.4, 1.0)];
                block_antenna(m, [0.0, y], size, top);
            }
            Antenna::Patch => self.patch(m, roof),
            Antenna::Socket => {
                let c = self.corner();
                socket(m, [half[0] - 0.52 * c[0], half[1] - 0.50 * c[1] - 0.2], top);
            }
            Antenna::Pin => {}
        }
        if self.antenna != Antenna::Patch && !self.is_open {
            self.label(m, marking, from, to);
        }
    }

    /// What such a module has: the radio itself, its crystal, and small parts around them. Where
    /// each one stands is only an example.
    fn chips(&self, m: &mut Mesh, [from, to]: [P2; 2], low: f32) {
        let size = [to[0] - from[0], to[1] - from[1]];
        let least = size[0].min(size[1]);
        let on = |x: f32, y: f32| [from[0] + x * size[0], from[1] + y * size[1]];
        let mut put = |casing: Casing, marking: &[&str], at: P2, is_upright: bool| {
            let turns = u8::from(is_upright);
            m.add(casing.mesh(marking, &[]), |[x, y, z]| {
                let [x, y] = turned([x, y], turns);
                [x + at[0], y + at[1], z + low]
            });
        };
        let side = (0.42 * least).clamp(3.0, 6.0);
        let high = self.height - self.board - LOW;
        let radio = NoLead {
            body: [side; 2],
            height: high.min(0.9),
            lead_width: 0.05 * side,
            lead_length: 0.09 * side,
            lead_thickness: 0.2,
            pins: Pins { rows: 7, columns: 7, pitch: 0.108 * side, gaps: vec![] },
            middle: None,
            is_joined: false,
            is_turned: false,
        };
        put(Casing::NoLead(radio), &[], on(0.42, 0.55), false);
        let small =
            |kind| Casing::Chip(Chip { kind, length: 1.0, width: 0.5, height: 0.5, contact: 0.25 });
        for i in 0..6 {
            let x = 0.10 + 0.16 * i as f32;
            let kind = if i % 3 == 1 { ChipKind::Resistor } else { ChipKind::Capacitor };
            put(small(kind), &[], on(x, 0.94), i % 2 == 0);
            put(small(ChipKind::Capacitor), &[], on(0.90, 0.10 + 0.13 * i as f32), i % 2 == 1);
        }
        let at = on(0.35, 0.13);
        let half = [(0.12 * least).clamp(1.0, 1.6), (0.095 * least).clamp(0.8, 1.25)];
        let can = Outline::rounded(at, half, 0.3);
        m.block(&can, &[edge(0.0, low), edge(0.0, low + 0.25)], CERAMIC);
        let lid = Outline::rounded(at, half.map(|h| h - 0.12), 0.25);
        m.block(&lid, &[edge(0.0, low + 0.25), edge(0.0, low + 0.62), edge(0.05, low + 0.68)], TIN);
    }

    /// Gold on the top and in the round cut.
    fn cut_contact(&self, m: &mut Mesh, c: &Contact, turns: u8, top: f32) {
        let i = usize::from(turns % 2);
        let (wide, long) = (c.half[1 - i], 2.0 * c.half[i]);
        let end = self.end(turns);
        let [_, along] = turned(c.at, 4 - turns);
        let r = notch(wide);
        let place = |p: P2| turned(p, turns);
        let mut face = vec![[end - long, along - wide], [end, along - wide]];
        face.extend(half_circle(end, along, r));
        face.extend([[end, along + wide], [end - long, along + wide]]);
        let face = Outline::polygon(&face.into_iter().map(place).collect::<Vec<_>>());
        m.face(&face, 0.0, &[], top + ABOVE, true, GOLD);
        let mut pipe: Vec<P2> = half_circle(end, along, r - 0.012).collect();
        pipe.reverse();
        pipe.extend(half_circle(end, along, r + 0.012));
        let pipe = Outline::polygon(&pipe.into_iter().map(place).collect::<Vec<_>>());
        m.block(&pipe, &[edge(0.0, LOW), edge(0.0, top + ABOVE)], GOLD);
    }

    /// What the shield covers, from the lower left to the upper right.
    fn shield(&self, contacts: &[Contact]) -> [P2; 2] {
        let half = self.body.map(|b| b / 2.0);
        let room = |turns: u8| {
            let at_edge = contacts.iter().filter(|c| c.edge == Some(turns));
            let deep = at_edge.map(|c| 2.0 * c.half[usize::from(turns % 2)]).fold(0.0, f32::max);
            if deep > 0.0 { deep + 0.15 } else { (0.035 * self.body[0]).clamp(0.2, 0.5) }
        };
        let side = room(0).max(room(2));
        let up = if self.reach > 0.0 { self.reach + 0.05 } else { room(1) };
        [[side - half[0], room(3) - half[1]], [half[0] - side, half[1] - up]]
    }

    /// The corner that the shield leaves free for the socket.
    fn corner(&self) -> P2 {
        [(0.27 * self.body[0]).clamp(3.4, 4.8), (0.22 * self.body[1]).clamp(3.2, 3.9)]
    }

    fn cover(&self, m: &mut Mesh, [from, to]: [P2; 2], low: f32, high: f32) {
        let round = (0.16 * (high - low)).clamp(0.08, 0.30);
        let steps: Vec<_> = [edge(0.0, low)]
            .into_iter()
            .chain(bend((0.0, high - round), (round, high), true))
            .collect();
        let half = [0, 1].map(|i| (to[i] - from[i]) / 2.0);
        let middle = [0, 1].map(|i| (to[i] + from[i]) / 2.0);
        if half[0] < 0.5 || half[1] < 0.5 {
            return;
        }
        if self.antenna == Antenna::Socket {
            let c = self.corner();
            let inner = [self.body[0] / 2.0 - c[0], self.body[1] / 2.0 - c[1]];
            let shape = [
                from,
                [to[0], from[1]],
                [to[0], inner[1]],
                inner,
                [inner[0], to[1]],
                [from[0], to[1]],
            ];
            m.block(&Outline::polygon(&shape), &steps, SHIELD);
        } else {
            m.block(&Outline::rounded(middle, half, 0.35), &steps, SHIELD);
        }
        // Openings along its foot, through which air gets out when it is soldered.
        let up = (0.22 * (high - low)).min(0.45);
        for turns in 0..4u8 {
            let i = usize::from(turns % 2);
            let long = if turns == 0 && self.antenna == Antenna::Socket { 0.6 } else { 1.0 };
            let count = (long * half[1 - i] * 2.0 / 4.2) as i32;
            for k in 0..count {
                let along = (k as f32 + 0.5) / count as f32 * 2.0 - 1.0;
                let along = along * half[1 - i] * long * 0.94
                    - if long < 1.0 { half[1 - i] * (1.0 - long) } else { 0.0 };
                if turns == 1 && self.antenna == Antenna::Socket && along < 0.0 {
                    continue;
                }
                let mut slot = Mesh::default();
                let size = [0.55, up / 2.0];
                let shape = Outline::rounded([0.0; 2], size, 0.8 * up / 2.0);
                slot.face(&shape, 0.0, &[], 0.0, true, DARK);
                m.add(slot, |[a, b, c]: P3| {
                    let [x, y] = turned([half[i] + 0.004 + c, along + a], turns);
                    [x + middle[0], y + middle[1], low + up / 2.0 + b]
                });
            }
        }
    }

    /// A line that goes up and down, fed near one end and connected to the ground at the other.
    fn printed(&self, m: &mut Mesh, top: f32) {
        let half = self.body.map(|b| b / 2.0);
        let copper = self.mask.over_copper();
        let pen = (0.030 * self.body[0]).clamp(0.25, 0.60);
        let edge_of = |k: f32| k + pen / 2.0;
        let (left, right) = (edge_of(0.6) - half[0], half[0] - edge_of(0.6));
        let high = half[1] - edge_of(0.35);
        let low = half[1] - self.reach + pen;
        let deep = high - 0.72 * (high - low);
        let foot = half[1] - self.reach - 0.3;
        let ground = left + 0.07 * (right - left);
        let feed = ground + (3.4 * pen).min(0.14 * (right - left));
        m.stroke(&[[ground, foot], [ground, high], [feed, high]], pen, top + ABOVE, copper);
        m.stroke(&[[feed, foot], [feed, high]], pen, top + ABOVE, copper);
        // As many turns as fit with a gap about twice as wide as the line.
        let turns = (((right - feed) / (3.1 * pen)) as i32).max(3);
        let step = (right - feed) / turns as f32;
        let mut line = vec![[feed, high]];
        for i in 0..turns {
            let x = feed + (i + 1) as f32 * step;
            let y = if i % 2 == 0 { high } else { deep };
            line.push([x, y]);
            if i + 1 < turns {
                line.push([x, high + deep - y]);
            }
        }
        m.stroke(&line, pen, top + ABOVE, copper);
    }

    fn patch(&self, m: &mut Mesh, low: f32) {
        let side = 0.485 * self.body[0].min(self.body[1]);
        let plate = Outline::rounded([0.0; 2], [side; 2], 0.25);
        m.block(&plate, &[edge(0.0, low), edge(0.0, self.height - 0.02)], PATCH);
        let face = Outline::rounded([0.0; 2], [0.82 * side; 2], 0.12 * side);
        m.block(&face, &[edge(0.0, self.height - 0.02), edge(0.0, self.height)], SILVER);
        let pin = Outline::circle([0.0, 0.22 * side], 0.09 * side, 28);
        m.block(&pin, &[edge(0.0, self.height), edge(0.1, self.height + 0.12)], SOLDER);
    }

    /// Burned into the shield: what it is, and the same as a code for a phone.
    fn label(&self, m: &mut Mesh, marking: &[&str], from: P2, to: P2) {
        let lines: Vec<&str> = marking.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
        if lines.is_empty() {
            return;
        }
        let z = self.height;
        let (wide, long) = (to[0] - from[0], to[1] - from[1]);
        let top = if self.antenna == Antenna::Socket {
            to[1].min(self.body[1] / 2.0 - self.corner()[1])
        } else {
            to[1]
        };
        let edge_room = 0.08 * wide;
        let size = 0.30 * wide.min(long);
        let code = encode(Kind::Qr(Correction::Low), &lines.join("\n"));
        let code = code.filter(|c| size > 1.8 && size / c.width as f32 > 0.06);
        let mut low = from[1] + 0.12 * long;
        if let Some(code) = &code {
            let cell = size / code.width as f32;
            let corner = [to[0] - edge_room - size, from[1] + edge_room + size];
            for b in code.blocks() {
                let at =
                    |x: usize, y: usize| [corner[0] + x as f32 * cell, corner[1] - y as f32 * cell];
                let (a, b) = (at(b.x.0, b.y.1), at(b.x.1, b.y.0));
                let shape = Outline::polygon(&[a, [b[0], a[1]], b, [a[0], b[1]]]);
                m.face(&shape, 0.0, &[], z + ABOVE, true, BURNT);
            }
            low = from[1] + edge_room + size;
        }
        let high = [to[0] - edge_room, top - 0.10 * long];
        print(m, &lines, [from[0] + edge_room, low], high, z, BURNT);
    }
}

/// The radius of the round cut in a contact.
fn notch(half_wide: f32) -> f32 {
    (0.62 * half_wide).clamp(0.10, 0.45)
}

/// Into the board from its right edge, upwards.
fn half_circle(end: f32, along: f32, r: f32) -> impl Iterator<Item = P2> {
    const N: usize = 10;
    (0..=N).map(move |i| {
        let (sin, cos) = (i as f32 / N as f32 * PI).sin_cos();
        [end - r * sin, along - r * cos]
    })
}

fn block_antenna(m: &mut Mesh, at: P2, half: P2, low: f32) {
    let high = low + (1.1 * half[1]).clamp(0.5, 1.2);
    let round = 0.06;
    let steps = |r: f32| {
        let mut all = vec![edge(0.0, low)];
        all.extend(bend((0.0, high - r), (r, high), true));
        all
    };
    m.block(&Outline::rounded(at, half, 0.05), &steps(round), CERAMIC);
    for side in [-1.0, 1.0] {
        let end = [at[0] + side * (half[0] - 0.12 * half[0]), at[1]];
        let cap = Outline::rounded(end, [0.12 * half[0] + 0.015, half[1] + 0.015], 0.05);
        let mut all = vec![edge(0.0, low)];
        all.extend(bend((0.0, high + 0.015 - round), (round, high + 0.015), true));
        m.block(&cap, &all, TIN);
    }
}

/// The usual small socket for a cable to an antenna: 2.6 mm square and 1.25 mm high.
fn socket(m: &mut Mesh, at: P2, low: f32) {
    let foot = Outline::rounded(at, [1.3, 1.3], 0.08);
    m.block(&foot, &[edge(0.0, low), edge(0.0, low + 0.35)], INSIDE);
    for (x, y, a, b) in [(-1.3, 0.0, 0.3, 1.0), (1.3, 0.0, 0.3, 1.0), (0.0, -1.35, 0.3, 0.25)] {
        let tab = Outline::rounded([at[0] + x, at[1] + y], [a, b], 0.03);
        m.block(&tab, &[edge(0.0, low), edge(0.0, low + 0.15)], GOLD);
    }
    let (base, high) = (low + 0.35, low + 1.25);
    let (outer, inner) = (Outline::circle(at, 1.0, 40), Outline::circle(at, 0.80, 40));
    m.wall(
        &outer,
        &[
            edge(0.0, base),
            edge(0.0, base + 0.35),
            edge(0.06, base + 0.45),
            edge(0.0, base + 0.55),
            edge(0.0, high),
        ],
        GOLD,
    );
    m.face(&outer, 0.0, &[&inner], high, true, GOLD);
    // From inside one sees the back of the ring.
    let mut ring = Mesh::default();
    ring.wall(&inner, &[edge(0.0, base), edge(0.0, high)], GOLD);
    m.inside_out(ring);
    m.face(&inner, 0.0, &[], base + 0.01, true, INSIDE);
    let pin = Outline::circle(at, 0.22, 20);
    m.block(&pin, &[edge(0.0, base), edge(0.0, high - 0.25), edge(0.10, high - 0.15)], GOLD);
}
