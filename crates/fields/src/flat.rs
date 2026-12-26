//! A board in the air: from the shapes of its copper to a grid that is fine where it has to be.

use crate::grid::{Axis, Fine};
use crate::scene::{Feed, Post, Scene, Sheet, Solid};
use rayon::prelude::*;

/// A shape with holes, in millimetres.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Area {
    pub outline: Vec<[f64; 2]>,
    pub holes: Vec<Vec<[f64; 2]>>,
}

impl Area {
    pub fn rectangle(from: [f64; 2], to: [f64; 2]) -> Area {
        Area { outline: vec![from, [to[0], from[1]], to, [from[0], to[1]]], holes: vec![] }
    }

    pub fn holds(&self, x: f64, y: f64) -> bool {
        holds(&self.outline, x, y) && !self.holes.iter().any(|h| holds(h, x, y))
    }
}

fn holds(ring: &[[f64; 2]], x: f64, y: f64) -> bool {
    let sides = ring.iter().zip(ring.iter().cycle().skip(1));
    sides.filter(|(a, b)| (a[1] > y) != (b[1] > y) && x < a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0])).count() % 2 == 1
}

/// Something between two heights, all over the board or beside it, such as its insulation or a case.
#[derive(Clone, PartialEq, Debug)]
pub struct Layer {
    pub shape: Vec<Area>,
    pub from: f64,
    pub to: f64,
    pub permittivity: f64,
    pub loss: f64,
}

/// Copper at one height.
#[derive(Clone, PartialEq, Debug)]
pub struct Copper {
    pub height: f64,
    pub areas: Vec<Area>,
}

/// All that a grid is made from. Lengths in millimetres.
#[derive(Clone, PartialEq, Debug)]
pub struct Flat {
    pub layers: Vec<Layer>,
    pub copper: Vec<Copper>,
    pub posts: Vec<Post>,
    pub feeds: Vec<Feed>,
    /// Where the copper matters the most, from one corner to the other: the antenna.
    pub near: [[f64; 2]; 2],
    /// Steps there, and on the rest of the copper.
    pub steps: [f64; 2],
    /// The frequencies of interest, from the lowest to the highest one, in hertz.
    pub hertz: [f64; 2],
    /// The resistance of a square of the copper in ohms.
    pub square: f64,
}

const LIGHT: f64 = 2.997_924_58e11;
/// Steps in a wave in the air, and in the air around the board a part of a wave.
const IN_A_WAVE: f64 = 16.0;
const AROUND: f64 = 0.17;

impl Flat {
    /// The corners around everything there is.
    fn around(&self) -> [[f64; 3]; 2] {
        let mut out = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        let mut add = |p: [f64; 3]| {
            for d in 0..3 {
                out[0][d] = out[0][d].min(p[d]);
                out[1][d] = out[1][d].max(p[d]);
            }
        };
        for l in &self.layers {
            l.shape.iter().flat_map(|a| &a.outline).for_each(|p| add([p[0], p[1], l.from]));
            l.shape.iter().flat_map(|a| &a.outline).for_each(|p| add([p[0], p[1], l.to]));
        }
        for c in &self.copper {
            c.areas.iter().flat_map(|a| &a.outline).for_each(|p| add([p[0], p[1], c.height]));
        }
        out
    }

    /// Lines beside the straight edges of the copper. The field at an edge is as if the copper went on for
    /// a third of a step beyond its last line, so that is how far inside of it that line goes.
    fn lines(&self, d: usize) -> (Vec<f64>, Vec<Fine>) {
        let e = 1 - d;
        let [fine, coarse] = self.steps;
        // Where edges are, how long they are, and on which side the copper is.
        let mut edges: Vec<(f64, f64, f64, bool)> = Vec::new();
        for area in self.copper.iter().flat_map(|c| &c.areas) {
            for ring in std::iter::once(&area.outline).chain(&area.holes) {
                for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                    let long = (a[e] - b[e]).abs();
                    if (a[d] - b[d]).abs() > 0.02 * long || long < 0.5 * fine {
                        continue;
                    }
                    let middle = (a[e] + b[e]) / 2.0;
                    let at = (a[d] + b[d]) / 2.0;
                    let test = |by: f64| {
                        let (x, y) = if d == 0 { (at + by, middle) } else { (middle, at + by) };
                        area.holds(x, y)
                    };
                    let side = if test(0.01) { 1.0 } else { -1.0 };
                    let (low, high) = (a[e].min(b[e]), a[e].max(b[e]));
                    let is_near = at > self.near[0][d] - fine && at < self.near[1][d] + fine
                        && high > self.near[0][e] && low < self.near[1][e];
                    edges.push((at, long, side, is_near));
                }
            }
        }
        // The longest ones first, as those carry the most.
        edges.sort_by(|a, b| b.3.cmp(&a.3).then(b.1.total_cmp(&a.1)));
        let mut lines: Vec<f64> = Vec::new();
        let [low, high] = self.around();
        let mut zones = vec![
            Fine { from: self.near[0][d], to: self.near[1][d], step: fine },
            Fine { from: low[d], to: high[d], step: coarse },
        ];
        // What a feed joins must not run into each other.
        zones.extend(self.feeds.iter().map(|f| Fine {
            from: f.from[d].min(f.to[d]) - 3.0 * fine,
            to: f.from[d].max(f.to[d]) + 3.0 * fine,
            step: fine,
        }));
        let step = |at: f64| {
            zones.iter().map(|z| z.step + 0.26 * (z.from - at).max(at - z.to).max(0.0)).fold(coarse, f64::min)
        };
        for &(at, _, side, _) in &edges {
            let step = step(at);
            for line in [at + side * step / 3.0, at - side * step * 2.0 / 3.0] {
                if lines.iter().all(|l| (l - line).abs() > 0.45 * step) {
                    lines.push(line);
                }
            }
        }
        for f in &self.feeds {
            if (f.from[d] - f.to[d]).abs() > 1e-6 {
                lines.extend([f.from[d], f.to[d]]);
            }
        }
        (lines, zones)
    }

    /// Lines up and down: through each sheet of copper, with some steps in the insulation between.
    fn heights(&self) -> (Vec<f64>, Vec<Fine>) {
        let mut lines: Vec<f64> = self.copper.iter().map(|c| c.height).collect();
        lines.extend(self.layers.iter().flat_map(|l| [l.from, l.to]));
        lines.sort_by(f64::total_cmp);
        lines.dedup_by(|b, a| *b - *a < 1e-3);
        let copper = self.copper.iter().map(|c| c.height);
        let (low, high) = (copper.clone().fold(f64::INFINITY, f64::min), copper.fold(f64::NEG_INFINITY, f64::max));
        let step = self.steps[0].max((high - low) / 6.0);
        (lines, vec![Fine { from: low, to: high, step }])
    }

    /// Everything on a grid, in enough air that nothing notices its end.
    pub fn scene(&self) -> Scene<'_> {
        let [low, high] = self.around();
        let widest = LIGHT / self.hertz[1] / IN_A_WAVE;
        let air = AROUND * LIGHT / self.hertz[0] + 8.0 * widest;
        let axis = |d: usize| {
            let (lines, fine) = if d == 2 { self.heights() } else { self.lines(d) };
            Axis::new(low[d] - air, high[d] + air, widest, &fine, &lines)
        };
        let shape = |areas: &'_ [Area]| -> Vec<([f64; 4], usize)> {
            let bounds = |a: &Area| {
                a.outline.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| {
                    [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]
                })
            };
            areas.iter().map(bounds).zip(0..).collect()
        };
        let inside = |areas: &'_ [Area]| {
            let boxes = shape(areas);
            let areas = areas.to_vec();
            Box::new(move |x: f64, y: f64| {
                let near = boxes.iter().filter(|(b, _)| x >= b[0] && y >= b[1] && x <= b[2] && y <= b[3]);
                near.into_iter().any(|&(_, i)| areas[i].holds(x, y))
            })
        };
        let solids = self.layers.par_iter().map(|l| Solid {
            shape: inside(&l.shape), from: l.from, to: l.to, permittivity: l.permittivity, loss: l.loss,
        });
        let sheets = self.copper.par_iter().map(|c| Sheet { shape: inside(&c.areas), height: c.height, square: self.square });
        Scene {
            axes: [axis(0), axis(1), axis(2)],
            solids: solids.collect(),
            sheets: sheets.collect(),
            posts: self.posts.clone(),
            feeds: self.feeds.clone(),
            hertz: (self.hertz[0] * self.hertz[1]).sqrt(),
            is_open: true,
        }
    }
}
