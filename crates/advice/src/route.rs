//! How long the way of a signal is from one part to another.

use crate::mm;
use crate::run::{length, points};
use ecad_board::{Board, LayerSet, Track};
use ecad_geom::{MM, Nm, Pt};
use ecad_roles::{Kind, Roles};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

/// A pad that a signal can start from or end at.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct End {
    pub part: u32,
    pub at: Pt,
    pub layers: LayerSet,
    /// Half of its longer side.
    pub reach: Nm,
    /// From the pad to the chip inside, in millimetres, if the footprint tells.
    pub inside: f64,
}

/// The pads of each net.
pub fn ends(board: &Board, roles: &Roles) -> Vec<Vec<End>> {
    let doc = &board.doc;
    let one = |r: &ecad_roles::PadRef| {
        let p = &board.footprints[r.part as usize].pads[r.pad as usize];
        let size = p.stack.on(ecad_board::Layer::F_CU).size;
        let inside = doc.find(p.node, "die_length").and_then(|n| doc.arg(n, 0));
        let inside = inside.and_then(|a| doc.text(a).parse().ok()).unwrap_or(0.0);
        End {
            part: r.part,
            at: p.position,
            layers: p.layers,
            reach: size.x.max(size.y) / 2,
            inside,
        }
    };
    roles.nets.iter().map(|n| n.pads.iter().map(one).collect()).collect()
}

#[derive(PartialEq)]
struct Reached(f64, Pt);

impl Eq for Reached {}

impl Ord for Reached {
    fn cmp(&self, o: &Reached) -> Ordering {
        o.0.total_cmp(&self.0).then_with(|| (self.1.x, self.1.y).cmp(&(o.1.x, o.1.y)))
    }
}

impl PartialOrd for Reached {
    fn partial_cmp(&self, o: &Reached) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// A way from one pad to another.
pub struct Way {
    /// In millimetres.
    pub length: f64,
    /// The ends of its tracks.
    pub points: Vec<Pt>,
}

/// Tracks of one net, as ways between their ends. Holes join all layers where they are.
pub struct Web {
    ways: HashMap<Pt, Vec<(Pt, f64)>>,
}

impl Web {
    pub fn of(tracks: &[Track], ends: &[End]) -> Web {
        let mut ways: HashMap<Pt, Vec<(Pt, f64)>> = HashMap::new();
        let mut add = |a: Pt, b: Pt, length: f64| {
            ways.entry(a).or_default().push((b, length));
            ways.entry(b).or_default().push((a, length));
        };
        for t in tracks {
            add(t.start, t.end, length(&points(t)));
        }
        // Tracks often end somewhere in a pad rather than in its middle.
        for end in ends {
            for p in tracks
                .iter()
                .filter(|t| end.layers.contains(t.layer))
                .flat_map(|t| [t.start, t.end])
            {
                let d = mm(p, end.at);
                if p != end.at && d * f64::from(MM) <= f64::from(end.reach) {
                    add(p, end.at, d);
                }
            }
        }
        Web { ways }
    }

    /// The shortest way from any of some pads to any of others.
    pub fn way(&self, from: &[&End], to: &[&End]) -> Option<Way> {
        // Each place with how far it is and where one comes from.
        let mut best: HashMap<Pt, (f64, Pt)> = HashMap::new();
        let mut open: BinaryHeap<(Reached, Reached)> =
            from.iter().map(|e| (Reached(0.0, e.at), Reached(0.0, e.at))).collect();
        while let Some((Reached(d, p), Reached(_, before))) = open.pop() {
            if best.contains_key(&p) {
                continue;
            }
            best.insert(p, (d, before));
            if to.iter().any(|e| e.at == p) {
                let mut points = vec![p];
                while let Some(&(_, before)) = best.get(points.last()?) {
                    if points.last() == Some(&before) {
                        break;
                    }
                    points.push(before);
                }
                points.reverse();
                return Some(Way { length: d, points });
            }
            for &(q, length) in self.ways.get(&p).into_iter().flatten() {
                open.push((Reached(d + length, q), Reached(d, p)));
            }
        }
        None
    }

    /// The shortest way between any of the pads of one part and any of another, in millimetres.
    pub fn between(&self, from: &[&End], to: &[&End]) -> Option<f64> {
        let mut best: HashMap<Pt, f64> = HashMap::new();
        let mut open: BinaryHeap<Reached> = from.iter().map(|e| Reached(e.inside, e.at)).collect();
        while let Some(Reached(d, p)) = open.pop() {
            if best.get(&p).is_some_and(|&b| b <= d) {
                continue;
            }
            best.insert(p, d);
            for &(q, length) in self.ways.get(&p).into_iter().flatten() {
                open.push(Reached(d + length, q));
            }
        }
        let done = to.iter().filter_map(|e| Some(best.get(&e.at)? + e.inside));
        done.min_by(f64::total_cmp)
    }
}

/// The two parts that a pair of nets runs between, the most telling ones first.
pub fn common_parts(roles: &Roles, a: &[End], b: &[End]) -> Option<(u32, u32)> {
    let weight = |part: u32| match roles.parts[part as usize].kind {
        Kind::Chip | Kind::Connector => 0,
        Kind::Capacitor | Kind::Resistor | Kind::Ferrite | Kind::Transformer | Kind::Inductor => 1,
        _ => 2,
    };
    let mut parts: Vec<u32> =
        a.iter().map(|e| e.part).filter(|p| b.iter().any(|e| e.part == *p)).collect();
    parts.sort_unstable_by_key(|&p| (weight(p), p));
    parts.dedup();
    match parts.as_slice() {
        [a, b, ..] if weight(*b) < 2 => Some((*a, *b)),
        _ => None,
    }
}

/// How much longer the way is on the first net than on the second, in millimetres.
pub fn longer(roles: &Roles, a: (&[Track], &[End]), b: (&[Track], &[End])) -> Option<f64> {
    let (from, to) = common_parts(roles, a.1, b.1)?;
    let way = |(tracks, ends): (&[Track], &[End])| {
        let of = |part: u32| ends.iter().filter(move |e| e.part == part).collect::<Vec<_>>();
        Web::of(tracks, ends).between(&of(from), &of(to))
    };
    Some(way(a)? - way(b)?)
}
