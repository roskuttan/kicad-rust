//! Leads new wires past what they are not meant to join.

use crate::bends::{Nets, STEP, touch};
use crate::drag::on_segment;
use crate::maze;
use ecad_geom::{Pt, Rect};

/// What is on a page already, as far as a new wire could run into it.
pub struct Others {
    lines: Vec<(usize, [Pt; 2])>,
    places: Vec<(usize, Pt)>,
    /// Symbols, which wires had better not run through.
    bodies: Vec<Rect>,
}

impl Others {
    /// `places` are pins, labels and whatever else joins a wire that touches it.
    pub fn new(lines: Vec<[Pt; 2]>, places: Vec<Pt>, bodies: Vec<Rect>) -> Others {
        let mut nets = Nets::new(&lines, places.iter().copied());
        let lines = lines.into_iter().map(|l| (nets.of(l[0]), l)).collect();
        let places = places.into_iter().map(|p| (nets.of(p), p)).collect();
        Others { lines, places, bodies }
    }

    /// A way between two places that touches nothing which is not joined to one of them already:
    /// the first of the `simple` ones that will do, or else one that leads around. All go from
    /// the first place to the second. Gives `None` if there is no such way.
    pub fn way(&self, [a, b]: [Pt; 2], simple: &[Vec<Pt>]) -> Option<Vec<Pt>> {
        let nets: Vec<usize> = [a, b].into_iter().filter_map(|p| self.net_at(p)).collect();
        let lines = self.lines.iter().filter(|(n, _)| !nets.contains(n)).map(|(_, l)| *l);
        let lines: Vec<[Pt; 2]> = lines.collect();
        let places = self.places.iter().filter(|(n, _)| !nets.contains(n)).map(|(_, p)| *p);
        let places: Vec<Pt> = places.collect();
        // One that a wire starts or ends in cannot be kept out of.
        let around = |r: &&Rect| !inside(r, a) && !inside(r, b);
        let bodies: Vec<Rect> = self.bodies.iter().filter(around).copied().collect();

        let is_free = |way: &[Pt]| {
            way.windows(2).map(|w| [w[0], w[1]]).all(|part| {
                !lines.iter().any(|&l| touch(part, l)) && !places.iter().any(|&p| on_segment(part, p))
            })
        };
        let is_clear = |way: &[Pt]| {
            way.windows(2).all(|w| !bodies.iter().any(|r| runs_through(r, [w[0], w[1]])))
        };
        let free: Vec<&Vec<Pt>> = simple.iter().filter(|w| is_free(w)).collect();
        if let Some(way) = free.iter().find(|w| is_clear(w)) {
            return Some((*way).clone());
        }
        let find = |step, bodies: &[Rect]| {
            let (lines, places) = (lines.iter().copied(), places.iter().copied());
            maze::find([a, b], step, lines, places, bodies)
        };
        // Corners on the grid look better than those between.
        find(2 * STEP, &bodies)
            .or_else(|| free.first().map(|w| (*w).clone()))
            .or_else(|| find(STEP, &[]))
    }

    fn net_at(&self, p: Pt) -> Option<usize> {
        let place = self.places.iter().find(|(_, q)| *q == p).map(|(n, _)| *n);
        place.or_else(|| self.lines.iter().find(|(_, l)| on_segment(*l, p)).map(|(n, _)| *n))
    }
}

fn inside(r: &Rect, p: Pt) -> bool {
    r.min.x < p.x && p.x < r.max.x && r.min.y < p.y && p.y < r.max.y
}

/// Whether a level or upright line has a part inside of a box.
fn runs_through(r: &Rect, [a, b]: [Pt; 2]) -> bool {
    a.x.min(b.x) < r.max.x
        && a.x.max(b.x) > r.min.x
        && a.y.min(b.y) < r.max.y
        && a.y.max(b.y) > r.min.y
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    const G: i32 = 1_270_000;

    fn at(x: i32, y: i32) -> Pt {
        pt(x * G, y * G)
    }

    #[test]
    fn a_wire_leads_past_what_it_is_not_meant_to_join() {
        // From a pin on the right back to the lower pin of a connector, whose upper pin has a
        // wire that lies in the way.
        let (from, to) = (at(20, 0), at(0, 2));
        let others = Others::new(vec![[at(0, 0), at(10, 0)]], vec![from, to, at(0, 0)], Vec::new());
        let plain = vec![from, at(5, 0), at(5, 2), to];
        let way = others.way([from, to], std::slice::from_ref(&plain)).unwrap();
        assert_ne!(way, plain);
        assert_eq!((way[0], *way.last().unwrap()), (from, to));
        let touches = |w: &[Pt]| touch([w[0], w[1]], [at(0, 0), at(10, 0)]);
        assert!(!way.windows(2).any(touches), "{way:?}");
        // What is joined to one of its ends is no obstacle, and simple ways are kept.
        let end = at(10, 0);
        let plain = vec![from, end];
        assert_eq!(others.way([from, end], std::slice::from_ref(&plain)), Some(plain));
    }

    #[test]
    fn a_wire_leads_around_symbols_if_it_can() {
        let body = Rect { min: at(4, -2), max: at(6, 2) };
        let others = Others::new(Vec::new(), Vec::new(), vec![body]);
        let plain = vec![at(0, 0), at(10, 0)];
        let way = others.way([at(0, 0), at(10, 0)], std::slice::from_ref(&plain)).unwrap();
        assert!(way.len() > 2 && !way.windows(2).any(|w| runs_through(&body, [w[0], w[1]])));
    }

    #[test]
    fn a_place_that_is_shut_in_has_no_way() {
        let around = [at(1, 0), at(-1, 0), at(0, 1), at(0, -1)];
        let half = around.map(|p| pt(p.x / 2, p.y / 2));
        let others = Others::new(Vec::new(), half.to_vec(), Vec::new());
        let plain = vec![at(0, 0), at(5, 0)];
        assert_eq!(others.way([at(0, 0), at(5, 0)], &[plain]), None);
    }
}
