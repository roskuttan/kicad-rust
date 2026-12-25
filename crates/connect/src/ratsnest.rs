//! The connections a board still needs, chosen as KiCad does: the shortest set of straight lines
//! that would join everything of a net.

use crate::delaunay::sides;
use crate::sort::sort_as_kicad;
use crate::{Groups, Network, Part};
use ecad_board::{LayerSet, NetId};
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::{Ring, Segment, edges, length};
use rayon::prelude::*;

/// A connection that a net still needs.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Gap {
    pub net: NetId,
    pub ends: [GapEnd; 2],
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GapEnd {
    pub part: Part,
    pub at: Pt,
}

/// A point where connections may start.
#[derive(Clone, Copy)]
struct Node {
    at: Pt,
    item: u32,
    cluster: u32,
}

/// A line between two nodes. Lighter ones are chosen first.
type Edge = (u32, [usize; 2]);

impl Network<'_> {
    /// The connections that are missing, net by net.
    pub fn gaps(&self) -> Vec<Gap> {
        let mut clusters: Vec<(NetId, usize)> = Vec::new();
        let parts = self.clusters();
        clusters.extend(parts.iter().enumerate().map(|(i, c)| (self.net(c[0]), i)));
        sort_as_kicad(&mut clusters, |a, b| a.0 < b.0);
        let nets: Vec<&[(NetId, usize)]> = clusters.chunk_by(|a, b| a.0 == b.0).collect();
        let of_net = |net: &&[(NetId, usize)]| {
            let nodes = self.nodes(net.iter().map(|c| &parts[c.1]));
            let lines = lines(&nodes, |n| self.contacts.items[n.item as usize].layers);
            lines.into_iter().map(|[a, b]| self.gap(net[0].0, nodes[a], nodes[b])).collect::<Vec<_>>()
        };
        nets.par_iter().flat_map_iter(of_net).collect()
    }

    fn nodes<'b>(&self, clusters: impl Iterator<Item = &'b Vec<Part>>) -> Vec<Node> {
        let mut nodes = Vec::new();
        for (cluster, parts) in (0..).zip(clusters) {
            for &part in parts {
                if let Part::Item(item) = part {
                    let points = self.anchors(part).into_iter();
                    nodes.extend(points.map(|at| Node { at, item, cluster }));
                }
            }
        }
        nodes.sort_by_key(|n| (n.at.x, n.at.y));
        nodes
    }

    /// Moves ends to the nearest edge of the zones that they are connected to.
    fn gap(&self, net: NetId, a: Node, b: Node) -> Gap {
        let end = |n: Node| GapEnd { part: Part::Item(n.item), at: n.at };
        let mut ends = [end(a), end(b)];
        if !self.is_reached(a.item, a.at) {
            ends[1] = self.nearest_corner(a, b).unwrap_or(ends[1]);
        } else if !self.is_reached(b.item, b.at) {
            ends[0] = self.nearest_corner(b, a).unwrap_or(ends[0]);
        } else if let Some(between) = self.between_zones(a, b) {
            ends = between;
        }
        Gap { net, ends }
    }

    fn outline(&self, piece: u32) -> &Ring {
        &self.pieces[piece as usize].copper.polygons().polygons[0].outline
    }

    /// The corner nearest to `from` of the zones around `to`, if it is nearer than `to` itself.
    fn nearest_corner(&self, from: Node, to: Node) -> Option<GapEnd> {
        let items = &self.contacts.items;
        let layers = items[from.item as usize].layers;
        let own = |&&i: &&u32| {
            let p = &self.pieces[i as usize];
            p.net == items[to.item as usize].net && layers.contains(p.layer)
        };
        let far = |p: Pt| p.distance_sq(from.at);
        let near = self.around[to.item as usize].iter().filter(own);
        let corners = near.flat_map(|&i| self.outline(i).iter().map(move |&at| (at, i)));
        let best = corners.min_by_key(|&(p, _)| (far(p), p.x, p.y))?;
        (far(best.0) < far(to.at)).then_some(GapEnd { part: Part::Piece(best.1), at: best.0 })
    }

    /// The shortest way between the zones around two items.
    fn between_zones(&self, a: Node, b: Node) -> Option<[GapEnd; 2]> {
        let of = |n: Node| {
            let center = |&i: &u32| (i, crate::center_of(&self.pieces[i as usize].copper.bounds()));
            self.around[n.item as usize].iter().map(center).collect::<Vec<_>>()
        };
        let (of_a, of_b) = (of(a), of(b));
        let pairs = of_a.iter().flat_map(|a| of_b.iter().map(move |b| (a.1.distance_sq(b.1), a.0, b.0)));
        let mut pairs: Vec<(i128, u32, u32)> = pairs.collect();
        let id = |i: u32| {
            let p = &self.pieces[i as usize];
            (self.zone_id(p.zone), p.layer.copper_depth(), p.index)
        };
        pairs.sort_by(|p, q| p.0.cmp(&q.0).then_with(|| (id(p.1), id(p.2)).cmp(&(id(q.1), id(q.2)))));
        let mut best: Option<(i128, [GapEnd; 2])> = None;
        for &(_, a, b) in pairs.iter().take(MOST_ZONES).filter(|p| p.1 != p.2) {
            let Some((p, q)) = closest(self.outline(a), self.outline(b)) else { continue };
            let far = p.distance_sq(q);
            if best.is_none_or(|b| far < b.0) {
                best = Some((far, [GapEnd { part: Part::Piece(a), at: p }, GapEnd { part: Part::Piece(b), at: q }]));
            }
        }
        best.map(|b| b.1)
    }

    fn zone_id(&self, zone: usize) -> String {
        let board = self.contacts.outlines.board;
        let id = ecad_rules::Item::Zone(None, &board.zones[zone]).id(board);
        id.map_or(String::new(), |id| id.to_ascii_lowercase())
    }
}

/// Pairs of zones that are looked at, by the distance of their middles.
const MOST_ZONES: usize = 3;

/// The lines that join all clusters, each as the places of its ends among the nodes, which are
/// sorted by their points.
fn lines(nodes: &[Node], layers: impl Fn(&Node) -> LayerSet) -> Vec<[usize; 2]> {
    if let [a, b] = nodes {
        return if a.cluster == b.cluster { Vec::new() } else { vec![[0, 1]] };
    }
    let mut edges = neighbours(nodes, layers);
    edges.sort_unstable_by_key(|&(weight, [a, b])| (weight, a.min(b), a.max(b)));
    let clusters = nodes.iter().map(|n| n.cluster as usize + 1).max().unwrap_or(0);
    let mut joined = Groups::new(clusters);
    let mut out = Vec::new();
    for (_, [a, b]) in edges {
        let (of_a, of_b) = (nodes[a].cluster as usize, nodes[b].cluster as usize);
        if joined.of(of_a) != joined.of(of_b) {
            joined.join(of_a, of_b);
            out.push([a, b]);
        }
    }
    out
}

/// Lines between nodes that are next to each other.
fn neighbours(nodes: &[Node], layers: impl Fn(&Node) -> LayerSet) -> Vec<Edge> {
    let mut stacks: Vec<Vec<usize>> = Vec::new();
    for i in 0..nodes.len() {
        match stacks.last_mut() {
            Some(stack) if nodes[stack[0]].at == nodes[i].at => stack.push(i),
            _ => stacks.push(vec![i]),
        }
    }
    let points: Vec<Pt> = stacks.iter().map(|s| nodes[s[0]].at).collect();
    let line = |a: usize, b: usize| (length(points[a] - points[b]) as u32, [stacks[a][0], stacks[b][0]]);
    let mut edges: Vec<Edge> = match points.len() {
        0 => return Vec::new(),
        1 => {
            // Things above each other that share no layer.
            let next = (1..nodes.len()).filter(|&i| (layers(&nodes[i - 1]) & layers(&nodes[i])).is_empty());
            return next.map(|i| (1, [i - 1, i])).collect();
        }
        n if are_in_line(&points) => (1..n).map(|i| line(i - 1, i)).collect(),
        _ => sides(&points).into_iter().map(|(a, b)| line(a, b)).collect(),
    };
    for mut stack in stacks {
        let mut order: Vec<u32> = Vec::new();
        for &i in &stack {
            if !order.contains(&nodes[i].cluster) {
                order.push(nodes[i].cluster);
            }
        }
        stack.sort_by_key(|&i| order.iter().position(|&c| c == nodes[i].cluster));
        let next = stack.windows(2).filter(|w| nodes[w[0]].cluster != nodes[w[1]].cluster);
        edges.extend(next.map(|w| (1, [w[0], w[1]])));
    }
    edges
}

fn are_in_line(points: &[Pt]) -> bool {
    let step = |p: Pt| (p.x as i128 - points[0].x as i128, p.y as i128 - points[0].y as i128);
    let first = points.get(1).map_or((0, 0), |&p| step(p));
    points.iter().skip(2).all(|&p| first.0 * step(p).1 == first.1 * step(p).0)
}

/// How many boxes an outline is split into at most, and how many points a box has at least.
const MOST_BOXES: usize = 100;
const LEAST_POINTS: usize = 20;
/// Pairs of boxes that are looked at.
const MOST_PAIRS: usize = 5;

/// Nearly the closest points of two outlines. Only the parts that seem nearest are looked at.
fn closest(a: &Ring, b: &Ring) -> Option<(Pt, Pt)> {
    // The points of each part, with the middle and the radius of the box around them.
    let parts = |ring: &Ring| {
        let each = LEAST_POINTS.max(ring.len() / MOST_BOXES + 1);
        let part = move |(i, points): (usize, &[Pt])| {
            let r = Rect::of(points.iter().copied());
            let middle = |a: Nm, b: Nm| ((a as i64 + b as i64) / 2) as i32;
            let size = (r.max.x as f64 - r.min.x as f64).hypot(r.max.y as f64 - r.min.y as f64);
            let center = Pt { x: middle(r.min.x, r.max.x), y: middle(r.min.y, r.max.y) };
            (i * each, points.len(), center, (size / 2.0) as i64)
        };
        ring.chunks(each).enumerate().map(part).collect::<Vec<_>>()
    };
    let (of_a, of_b) = (parts(a), parts(b));
    let mut pairs: Vec<(i64, usize, usize)> = Vec::with_capacity(of_a.len() * of_b.len());
    for (i, p) in of_a.iter().enumerate() {
        pairs.extend(of_b.iter().enumerate().map(|(j, q)| (length(q.2 - p.2) as i64 - p.3 - q.3, i, j)));
    }
    sort_as_kicad(&mut pairs, |p, q| p.0 < q.0);
    // The side that leads to each point.
    let sides = |ring: &Ring| {
        let mut sides: Vec<Segment> = edges(ring).collect();
        sides.rotate_right(1);
        sides
    };
    let (sides_a, sides_b) = (sides(a), sides(b));
    let mut best = (i64::MAX, None);
    for &(_, i, j) in pairs.iter().take(MOST_PAIRS) {
        let (p, q) = (&of_a[i], &of_b[j]);
        for s in &sides_a[p.0..p.0 + p.1] {
            for t in &sides_b[q.0..q.0 + q.1] {
                if room_between(s, t) >= best.0 {
                    continue;
                }
                let (from, to, far) = ecad_shape::nearest_points(s, t);
                if far < best.0 {
                    best = (far, Some((from, to)));
                }
            }
        }
    }
    best.1
}

/// The squared distance between the boxes around two lines.
fn room_between(s: &Segment, t: &Segment) -> i64 {
    let room = |a: (Nm, Nm), b: (Nm, Nm)| {
        let gap = a.0.min(a.1).max(b.0.min(b.1)) as i64 - a.0.max(a.1).min(b.0.max(b.1)) as i64;
        gap.max(0)
    };
    let (dx, dy) = (room((s.a.x, s.b.x), (t.a.x, t.b.x)), room((s.a.y, s.b.y), (t.a.y, t.b.y)));
    dx * dx + dy * dy
}
