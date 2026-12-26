//! Parts whose leads go through the board. Their first pin is the origin, as in footprints.

use crate::mesh::{Mesh, Outline, P2, P3, bend, edge};
use crate::{BLACK, GOLD, LASER, TIN, bent, moulded, print};

/// How far leads reach below the board that they stand on.
const BELOW: f32 = 3.2;

/// A moulded body between two rows of leads: DIP.
#[derive(Clone, PartialEq, Debug)]
pub struct Dual {
    /// Across the rows and along them.
    pub body: [f32; 2],
    /// From one row to the other.
    pub between: f32,
    pub height: f32,
    pub standoff: f32,
    pub lead_width: f32,
    pub lead_thickness: f32,
    pub pitch: f32,
    /// Pins in one row.
    pub rows: u32,
}

/// Square pins in a strip of plastic.
#[derive(Clone, PartialEq, Debug)]
pub struct Header {
    /// To the tips of the pins.
    pub height: f32,
    /// The side of a pin.
    pub pin: f32,
    pub pitch: f32,
    /// Across and along: `2 x 5`.
    pub pins: [u32; 2],
}

/// What a pin header is put into: a strip of plastic with springs in it.
#[derive(Clone, PartialEq, Debug)]
pub struct Strip {
    pub height: f32,
    /// The side of the pins that go in.
    pub pin: f32,
    pub pitch: f32,
    /// Across and along: `1 x 6`.
    pub pins: [u32; 2],
}

impl Strip {
    pub(crate) fn build(&self, m: &mut Mesh) {
        let p = self.pitch / 2.0;
        let more = [0, 1].map(|i| (self.pins[i] as f32 - 1.0) * self.pitch);
        let middle = [more[0] / 2.0, -more[1] / 2.0];
        let half = [0, 1].map(|i| more[i] / 2.0 + p - 0.02);
        let shape = Outline::rounded(middle, half, 0.0);
        let steps = [edge(0.0, 0.0), edge(0.0, self.height - 0.1), edge(0.1, self.height)];
        m.wall(&shape, &steps, BLACK);
        m.face(&shape, 0.0, &[], 0.0, false, BLACK);
        // Wide at the top, so that a pin finds its way.
        let (wide, narrow) = (0.80 * self.pin, 0.62 * self.pin);
        let deep = self.height - 1.1 * self.pitch;
        let places = (0..self.pins[1]).flat_map(|r| (0..self.pins[0]).map(move |c| (c, r)));
        let at = |(c, r): (u32, u32)| [c as f32 * self.pitch, -(r as f32) * self.pitch];
        let holes: Vec<Outline> =
            places.clone().map(|p| Outline::rounded(at(p), [wide; 2], 0.0)).collect();
        m.face(&shape, 0.1, &holes.iter().collect::<Vec<_>>(), self.height, true, BLACK);
        let leg = 0.36 * self.pin;
        for place in places {
            let at = at(place);
            let mut hole = Mesh::default();
            let outer = Outline::rounded(at, [wide; 2], 0.0);
            let slope = wide - narrow;
            hole.wall(
                &outer,
                &[edge(slope, deep), edge(slope, self.height - 0.35), edge(0.0, self.height)],
                BLACK,
            );
            m.inside_out(hole);
            m.face(&outer, slope, &[], deep, true, BLACK);
            // Two springs that hold the pin between them.
            for side in [-1.0, 1.0] {
                let spring = Outline::rounded(
                    [at[0] + side * (narrow - 0.05), at[1]],
                    [0.045, 0.6 * narrow],
                    0.0,
                );
                m.block(&spring, &[edge(0.0, deep), edge(0.0, self.height - 0.55)], GOLD);
            }
            let pin = Outline::rounded(at, [0.7 * self.pin, leg], 0.0);
            m.block(&pin, &[edge(0.1, -BELOW), edge(0.0, 0.2 - BELOW), edge(0.0, 0.01)], GOLD);
        }
    }
}

impl Dual {
    pub(crate) fn build(&self, m: &mut Mesh, marking: &[&str]) {
        let (thick, low) = (self.lead_thickness, self.standoff);
        let middle = low + 0.5 * (self.height - low);
        let mut own = Mesh::default();
        let notch = (0.12 * self.body[0]).min(0.12 * self.body[1]);
        let top = moulded(&mut own, self.body, low, self.height, middle, true, notch);
        let end = self.between / 2.0;
        let from = (self.body[0] / 2.0 - 0.05).min(end - thick);
        // It is wide down to the board and rests on it there.
        let wide = (3.2 * self.lead_width).min(0.62 * self.pitch).max(self.lead_width);
        let upper = [[from, middle], [end, middle], [end, 0.0]];
        let upper = Outline::polygon(&bent(&upper, thick * 1.2, thick));
        let half = thick / 2.0;
        let lower =
            [[end - half, -BELOW], [end + half, -BELOW], [end + half, 0.02], [end - half, 0.02]];
        let lower = Outline::polygon(&lower);
        for i in 0..self.rows {
            let along = (i as f32 - (self.rows as f32 - 1.0) / 2.0) * self.pitch;
            for side in [-1.0, 1.0] {
                // A half turn, so that nothing is mirrored.
                let put = |[x, y, z]: P3| [side * x, side * (y + side * along), z];
                own.strip(&upper, wide, 0.1 * thick, TIN, put);
                own.strip(&lower, self.lead_width, 0.1 * thick, TIN, put);
            }
        }
        let room = [0.40 * top[0], 0.34 * top[1]];
        // The text of these parts goes along them.
        let mut text = Mesh::default();
        let (low, high) = ([-room[1] * 0.9, -room[0] * 0.75], [room[1], room[0] * 0.75]);
        print(&mut text, marking, low, high, self.height, LASER);
        own.add(text, |[x, y, z]| [-y, x, z]);
        let shift = [end, -(self.rows as f32 - 1.0) / 2.0 * self.pitch];
        m.add(own, |[x, y, z]| [x + shift[0], y + shift[1], z]);
    }
}

impl Header {
    pub(crate) fn build(&self, m: &mut Mesh) {
        let p = self.pitch / 2.0;
        // A corner of each square is cut off, so that single ones break apart well.
        let cut = 0.2 * self.pitch;
        let wide = p + (self.pins[0] as f32 - 1.0) * self.pitch;
        let shape: [P2; 8] = [
            [wide, cut - p],
            [wide, p - cut],
            [wide - cut, p],
            [cut - p, p],
            [-p, p - cut],
            [-p, cut - p],
            [cut - p, -p],
            [wide - cut, -p],
        ];
        let half = self.pin / 2.0;
        let point = 0.35 * self.pin;
        for row in 0..self.pins[1] {
            let y = -(row as f32) * self.pitch;
            let block = Outline::polygon(&shape.map(|[a, b]| [a, b + y]));
            m.block(&block, &[edge(0.0, 0.0), edge(0.0, self.pitch)], BLACK);
            for column in 0..self.pins[0] {
                let at = [column as f32 * self.pitch, y];
                let pin = Outline::rounded(at, [half; 2], 0.0);
                let mut steps = vec![edge(0.3 * self.pin, -BELOW), edge(0.0, point - BELOW)];
                steps.extend([edge(0.0, self.height - point), edge(0.3 * self.pin, self.height)]);
                m.block(&pin, &steps, GOLD);
            }
        }
    }
}

/// The line around the upper half of a body with a round notch in the side of its first pin.
pub(crate) fn notched(half: P2, radius: f32) -> Outline {
    let [x, y] = half;
    let mut line = vec![[x, -y], [x, y]];
    // Its sides are straight first, so that they stay clear of the round edge above.
    let deep = y - 0.55 * radius;
    line.push([radius, y]);
    const N: usize = 14;
    line.extend((0..=N).map(|i| {
        let (sin, cos) = (i as f32 / N as f32 * std::f32::consts::PI).sin_cos();
        [radius * cos, deep - radius * sin]
    }));
    line.push([-radius, y]);
    line.extend([[-x, y], [-x, -y]]);
    Outline::polygon(&line)
}

/// The steps of the upper half of a moulded body.
pub(crate) fn rise(seam: f32, high: f32, lean: f32, round: f32) -> Vec<crate::mesh::Step> {
    let mut steps = vec![edge(0.004, seam)];
    steps.extend(bend((lean * 0.98, high - round), (lean + round, high), true));
    steps
}
