//! The ways of small parts of a current, for eyes that want to follow it.

use crate::solve::{Amps, Copper};
use ecad_board::Layer;
use ecad_geom::Pt;
use std::collections::HashMap;

/// A place on the way.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Dot {
    pub at: Pt,
    pub layer: Layer,
}

/// How many ways there are.
const COUNT: usize = 48;
/// Over how many squares on both sides corners are made round.
const ROUND: usize = 3;

/// Numbers from 0 to 1 that look like chance, and are the same each time.
struct Chance(u64);

impl Chance {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) as f64 / u64::MAX as f64
    }
}

/// From where the current comes into the copper to where it leaves. At each square a way goes on to one of the
/// next, by chance, and the more often the more current goes there.
pub fn paths(copper: &Copper, amps: &Amps, from: (usize, usize), to: (usize, usize)) -> Vec<Vec<Dot>> {
    let wide = copper.grid.count[0];
    let mut joints: HashMap<(usize, usize), Vec<((usize, usize), f64)>> = HashMap::new();
    for (j, &a) in copper.joints.iter().zip(&amps.joints) {
        let [one, other] = j.ends;
        let (start, end) = if a > 0.0 { (one, other) } else { (other, one) };
        joints.entry(start).or_default().push((end, a.abs()));
    }
    let next = |(s, i): (usize, usize)| {
        let flat = &amps.flat[s];
        let mut out: Vec<((usize, usize), f64)> = Vec::with_capacity(6);
        out.push(((s, i + 1), flat[i].re));
        out.push(((s, i + wide), flat[i].im));
        if i % wide > 0 {
            out.push(((s, i - 1), -flat[i - 1].re));
        }
        if i >= wide {
            out.push(((s, i - wide), -flat[i - wide].im));
        }
        out.extend(joints.get(&(s, i)).into_iter().flatten().copied());
        out.retain(|o| o.1 > 0.0);
        out
    };
    let mut chance = Chance(1);
    let mut one = || {
        let mut way = vec![from];
        // Where on it each place is, so that turning in circles is left out.
        let mut known = HashMap::from([(from, 0)]);
        for _ in 0..100 * wide.max(copper.grid.count[1]) {
            let here = *way.last()?;
            if here == to {
                return Some(way);
            }
            let choice = next(here);
            let mut left = chance.next() * choice.iter().map(|c| c.1).sum::<f64>();
            let goes = choice.iter().find(|c| {
                left -= c.1;
                left <= 0.0
            });
            let there = goes.or(choice.last())?.0;
            if let Some(&at) = known.get(&there) {
                way.drain(at + 1..).for_each(|w| _ = known.remove(&w));
            } else {
                known.insert(there, way.len());
                way.push(there);
            }
        }
        None
    };
    let ways: Vec<Vec<(usize, usize)>> = (0..COUNT).filter_map(|_| one()).collect();
    ways.into_iter().map(|w| smooth(copper, &w)).collect()
}

fn smooth(copper: &Copper, way: &[(usize, usize)]) -> Vec<Dot> {
    let wide = copper.grid.count[0];
    let place = |i: usize| [(way[i].1 % wide) as f64, (way[i].1 / wide) as f64];
    let one = |i: usize| {
        // As far to both sides, so that the ends stay where they are.
        let reach = ROUND.min(i).min(way.len() - 1 - i);
        let near = (i - reach..=i + reach).map(place);
        let sum = near.fold([0.0; 2], |s, p| [s[0] + p[0], s[1] + p[1]]);
        let at = copper.grid.at(sum.map(|v| v / (2 * reach + 1) as f64));
        Dot { at, layer: copper.sheets[way[i].0].layer }
    };
    (0..way.len()).map(one).collect()
}
