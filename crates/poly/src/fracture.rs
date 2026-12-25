//! Cutting holes open: a polygon with holes becomes one ring that visits each hole along a
//! bridge, walked there and back. Gerber regions and many old tools know no holes.

use crate::{PolySet, Polygon, Ring, ring_area, segment::rescale, simplify_ring};
use ecad_geom::{Pt, pt};
use std::collections::HashMap;

#[derive(Clone, Copy, Default)]
struct Edge {
    a: Pt,
    b: Pt,
    next: u32,
}

impl Edge {
    /// Where the edge meets the horizontal line at `y`, its rightmost point if it runs along it.
    fn x_at(&self, y: i32) -> Option<i32> {
        let (a, b) = (self.a, self.b);
        if y < a.y.min(b.y) || y > a.y.max(b.y) {
            return None;
        }
        if a.y == b.y {
            return Some(a.x.max(b.x));
        }
        let (dx, dy) = (b.x as i64 - a.x as i64, b.y as i64 - a.y as i64);
        Some(a.x + rescale(dx, y as i64 - a.y as i64, dy) as i32)
    }
}

/// The edges by height, so a horizontal line meets only a few of them.
struct Stripes {
    top: i64,
    height: i64,
    stripes: Vec<Vec<u32>>,
    /// Edges that would be in too many stripes.
    tall: Vec<u32>,
}

impl Stripes {
    const TALL: usize = 8;

    fn new(rings: &[&Ring], count: usize) -> Stripes {
        let ys = || rings.iter().flat_map(|r| r.iter()).map(|p| p.y as i64);
        let (top, bottom) = (ys().min().unwrap_or(0), ys().max().unwrap_or(0));
        let stripes = count.isqrt().clamp(1, 1 << 16);
        let height = (bottom - top) / stripes as i64 + 1;
        Stripes { top, height, stripes: vec![Vec::new(); stripes], tall: Vec::new() }
    }

    fn at(&self, y: i32) -> usize {
        ((y as i64 - self.top) / self.height) as usize
    }

    fn add(&mut self, index: u32, e: &Edge) {
        let (first, last) = (self.at(e.a.y.min(e.b.y)), self.at(e.a.y.max(e.b.y)));
        if last - first >= Self::TALL {
            self.tall.push(index);
        } else {
            self.stripes[first..=last].iter_mut().for_each(|s| s.push(index));
        }
    }

    fn near(&self, y: i32) -> impl Iterator<Item = u32> + '_ {
        self.stripes[self.at(y)].iter().chain(&self.tall).copied()
    }
}

fn add_ring(edges: &mut Vec<Edge>, ring: &[Pt]) {
    let first = edges.len() as u32;
    let next = ring.iter().cycle().skip(1);
    edges.extend(ring.iter().zip(next).zip(first + 1..).map(|((&a, &b), next)| Edge {
        a,
        b,
        next,
    }));
    if let Some(last) = edges.last_mut() {
        last.next = first;
    }
}

/// `None` when a hole has nothing to its left, so it is not inside the outline.
fn fracture(p: &Polygon) -> Option<Ring> {
    struct Hole<'a> {
        ring: &'a Ring,
        /// The first of its leftmost points.
        start: usize,
        x: i32,
        y: i32,
    }
    let mut holes: Vec<Hole> = p
        .holes
        .iter()
        .map(|ring| {
            let x = ring.iter().map(|p| p.x).min().unwrap_or(i32::MAX);
            let start = ring.iter().position(|p| p.x == x).unwrap_or(0);
            Hole { ring, start, x, y: ring.iter().map(|p| p.y).min().unwrap_or(i32::MAX) }
        })
        .collect();
    // From left to right, so a hole can only be joined to what is already joined.
    holes.sort_by_key(|h| (h.x, h.y));

    let rings: Vec<&Ring> = p.rings().collect();
    let count = rings.iter().map(|r| r.len()).sum::<usize>() + 3 * holes.len();
    let mut edges = Vec::with_capacity(count);
    let mut stripes = Stripes::new(&rings, count);
    add_ring(&mut edges, &p.outline);
    for (i, e) in edges.iter().enumerate() {
        stripes.add(i as u32, e);
    }

    for hole in &holes {
        let first = edges.len() as u32;
        add_ring(&mut edges, hole.ring);
        let start = first + hole.start as u32;
        let from = edges[start as usize].a;
        // The closest edge to the left, the earliest one when several are as close.
        let (_, near) = stripes
            .near(from.y)
            .filter_map(|i| {
                let gap = from.x as i64 - edges[i as usize].x_at(from.y)? as i64;
                (gap >= 0).then_some((gap, i))
            })
            .min()?;
        let near = near as usize;
        let to = pt(edges[near].x_at(from.y)?, from.y);

        let bridge = edges.len() as u32;
        let (there, back, rest) = (bridge, bridge + 1, bridge + 2);
        edges.push(Edge { a: to, b: from, next: start });
        edges.push(Edge { a: from, b: to, next: rest });
        edges.push(Edge { a: to, b: edges[near].b, next: edges[near].next });
        edges[near].b = to;
        edges[near].next = there;
        // The hole's last edge, the one before its leftmost point, leads back.
        let last = if hole.start == 0 { bridge - 1 } else { start - 1 };
        edges[last as usize].next = back;
        for i in first..bridge + 3 {
            stripes.add(i, &edges[i as usize]);
        }
    }

    let mut ring = Vec::with_capacity(count);
    let mut at = 0;
    loop {
        let e = &edges[at as usize];
        if ring.last() != Some(&e.a) {
            ring.push(e.a);
        }
        at = e.next;
        if at == 0 {
            return Some(ring);
        }
    }
}

/// The rings that are left when bridges, which are sides walked both ways, are taken out.
/// `None` when there are no bridges.
pub(crate) fn split_at_bridges(ring: &[Pt]) -> Option<Vec<Ring>> {
    let n = ring.len();
    let mut open: HashMap<(Pt, Pt), Vec<usize>> = HashMap::with_capacity(n);
    let mut partner = vec![None; n];
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if a == b {
            continue;
        }
        if let Some(j) = open.get_mut(&(b, a)).and_then(Vec::pop) {
            partner[i] = Some(j);
            partner[j] = Some(i);
        } else {
            open.entry((a, b)).or_default().push(i);
        }
    }
    if partner.iter().all(Option::is_none) {
        return None;
    }
    let after = |i: usize| {
        let mut next = (i + 1) % n;
        for _ in 0..=n + 1 {
            match partner[next] {
                Some(p) => next = (p + 1) % n,
                None => return Some(next),
            }
        }
        None
    };
    let mut visited = vec![false; n];
    let mut rings = Vec::new();
    for start in 0..n {
        if visited[start] || partner[start].is_some() {
            continue;
        }
        let mut out = Vec::new();
        let mut at = start;
        loop {
            if std::mem::replace(&mut visited[at], true) {
                return None;
            }
            out.push(ring[at]);
            at = after(at)?;
            if at == start {
                break;
            }
        }
        if out.len() >= 3 {
            rings.push(out);
        }
    }
    Some(rings)
}

impl PolySet {
    /// Joins everything that touches, then cuts all holes open.
    pub fn fracture(&mut self) {
        self.simplify();
        self.fracture_only();
    }

    /// Cuts all holes open, for a set that is already simple.
    pub fn fracture_only(&mut self) {
        for p in self.polygons.iter_mut().filter(|p| !p.holes.is_empty()) {
            if let Some(ring) = fracture(p) {
                *p = Polygon::new(ring);
            }
        }
    }

    /// Turns cut open polygons back into ones with holes.
    pub fn unfracture(&mut self) {
        for p in &mut self.polygons {
            let ring = simplify_ring(&p.outline, 0);
            let mut rings = split_at_bridges(&ring).unwrap_or_default();
            // The largest is the outline, the first one of equals.
            let mut largest = 0;
            for i in 1..rings.len() {
                if ring_area(&rings[i]).abs() > ring_area(&rings[largest]).abs() {
                    largest = i;
                }
            }
            if rings.is_empty() {
                p.outline = ring;
            } else {
                rings.swap(0, largest);
                p.outline = rings.remove(0);
                p.holes = rings;
            }
        }
        self.simplify();
    }
}
