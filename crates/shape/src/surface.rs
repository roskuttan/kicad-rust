//! The board's surface with its slots and holes, and where ways along it can go.

use ecad_board::{Board, PadKind};
use ecad_geom::{Nm, Pt, Rect, Vec2};
use ecad_poly::{Corners, Fit, PolySet, Segment, edges, ring_area};
use ecad_rules::Item;
use crate::closed::board_outline;
use crate::polygon::Curves;
use crate::{Area, Shape, Tree, item::hole};
use rayon::prelude::*;

/// Curves have pieces so short that a way around a slot is right to a few times this.
pub const FINE: Curves = Curves { max_error: 25, fit: Fit::Inside };

/// How deep a way may cut into the edge. Points are rounded, so ways along the edge would
/// sometimes be blocked otherwise.
const SLACK: Nm = 25;

/// Long ways look for walls in several small boxes.
const STEP: f64 = 500_000.0;

/// A corner that points into the board. Only there can the shortest way between two things bend.
pub struct Corner {
    pub at: Pt,
    /// The directions of the two sides, of length 1.
    sides: [Vec2; 2],
}

/// Where ways can go. Anywhere, if the board has no outline.
#[derive(Default)]
pub struct Surface {
    pub area: Area,
    walls: Vec<Segment>,
    tree: Tree,
    pub corners: Vec<Corner>,
}

impl Corner {
    /// Whether the shortest way can bend here and go on in this direction. It then runs along both
    /// sides or past the corner, not away from it.
    pub fn bends(&self, way: Vec2) -> bool {
        let [a, b] = self.sides_of(way);
        a * b >= 0.0
    }

    /// Whether the shortest way cannot bend here and go on into a box.
    pub fn turns_from(&self, r: &Rect) -> bool {
        let corners = [r.min, Pt { x: r.min.x, y: r.max.y }, r.max, Pt { x: r.max.x, y: r.min.y }];
        let sides = corners.map(|p| self.sides_of(p.vec() - self.at.vec()));
        sides.iter().all(|s| s[0] > 0.0 && s[1] < 0.0) || sides.iter().all(|s| s[0] < 0.0 && s[1] > 0.0)
    }

    /// On which side of a direction the two sides are. 0 if that is too close to tell.
    fn sides_of(&self, way: Vec2) -> [f64; 2] {
        let slack = way.length() * 1e-3 + 2.0;
        self.sides.map(|s| s.cross(way)).map(|far| if far.abs() <= slack { 0.0 } else { far })
    }
}

fn is_wall(a: Vec2, b: Vec2, wall: &Segment) -> bool {
    let (c, d) = (wall.a.vec(), wall.b.vec());
    let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    side(a, b, c) * side(a, b, d) <= 0.0 && side(c, d, a) * side(c, d, b) <= 0.0
}

impl Surface {
    /// Slots and notches less wide than `narrowest` count as closed.
    pub fn new(board: &Board, curves: Curves, narrowest: Nm) -> Surface {
        let outline = board_outline(board, curves.max_error);
        if !outline.is_good || outline.area.is_empty() {
            return Surface::default();
        }
        let mut area = outline.area;
        let mut holes = PolySet::new();
        let pads = board.footprints.iter().flat_map(|f| f.pads.iter().map(move |p| Item::Pad(f, p)));
        for pad in pads.filter(|i| matches!(i, Item::Pad(_, p) if p.kind == PadKind::Mechanical)) {
            if let Some((line, width)) = hole(pad) {
                holes.append(curves.track(line.a, line.b, width));
            }
        }
        holes.simplify();
        area.subtract(&holes);
        if narrowest > 1 {
            let mut closed = area.clone();
            closed.inflate(narrowest / 2 - 1, Corners::AllowAcute, curves.max_error);
            closed.inflate(1 - narrowest / 2, Corners::AllowAcute, curves.max_error);
            area.append(closed);
            area.simplify();
        }
        let mut wider = area.clone();
        wider.inflate(SLACK, Corners::AllowAcute, curves.max_error);
        let walls: Vec<Segment> = wider.rings().flat_map(|r| edges(r)).collect();
        let boxes: Vec<Rect> = walls.iter().map(|w| Rect::of([w.a, w.b])).collect();
        Surface { corners: corners(&area), area: area.into(), tree: Tree::new(&boxes), walls }
    }

    /// Whether the edge of the board, a slot or a hole is in or near a box.
    pub fn has_wall(&self, near: &Rect) -> bool {
        let mut has_wall = false;
        self.tree.visit(near, |_| {
            has_wall = true;
            false
        });
        has_wall
    }

    /// Whether the straight way between two points stays on the board.
    pub fn is_open(&self, a: Pt, b: Pt) -> bool {
        let (from, to) = (a.vec(), b.vec());
        let way = to - from;
        let steps = (way.length() / STEP).ceil().clamp(1.0, 64.0);
        let mut is_open = true;
        for i in 0..steps as u32 {
            let ends = [i, i + 1].map(|k| (from + way.scaled(f64::from(k) / steps)).round());
            self.tree.visit(&Rect::of(ends).grown(1), |w| {
                is_open = !is_wall(from, to, &self.walls[w]);
                is_open
            });
            if !is_open {
                break;
            }
        }
        is_open
    }

    /// The part of a shape that is on the board.
    pub fn cut(&self, shape: &Shape) -> Option<Shape> {
        if self.area.is_empty() {
            return Some(shape.clone());
        }
        let bounds = shape.bounds();
        let mut near = self.area.edges_near(&bounds, 0);
        if near.any(|e| shape.touches(&Shape::track(e.a, e.b, 0), 0)) {
            let mut part = filled(shape);
            part.simplify();
            part.intersect(self.area.polygons());
            return (!part.is_empty()).then(|| Shape::Area(part.into()));
        }
        // Each part is entirely on the board or entirely off it.
        match shape {
            Shape::Area(area) => {
                let is_on = |p: &&ecad_poly::Polygon| p.outline.first().is_some_and(|&c| self.area.contains(c));
                let polygons: Vec<_> = area.polygons().polygons.iter().filter(is_on).cloned().collect();
                (!polygons.is_empty()).then(|| Shape::Area(PolySet { polygons }.into()))
            }
            Shape::Group(parts) => {
                let parts: Vec<Shape> = parts.iter().filter_map(|p| self.cut(p)).collect();
                (!parts.is_empty()).then_some(Shape::Group(parts))
            }
            _ => some_point(shape).filter(|&p| self.area.contains(p)).map(|_| shape.clone()),
        }
    }

    /// For each corner, the corners that the shortest way can go on to, and how far they are.
    pub fn ways(&self, reach: f64) -> Vec<Vec<(u32, f64)>> {
        let boxes: Vec<Rect> = self.corners.iter().map(|c| Rect::of([c.at])).collect();
        let tree = Tree::new(&boxes);
        let near = |i: usize| {
            let from = &self.corners[i];
            let mut found = Vec::new();
            tree.visit(&boxes[i].grown(reach.ceil() as Nm), |j| {
                let to = &self.corners[j];
                let way = to.at.vec() - from.at.vec();
                let far = way.length();
                if j > i && far < reach && from.bends(way) && to.bends(way) && self.is_open(from.at, to.at) {
                    found.push((j as u32, far));
                }
                true
            });
            found
        };
        let ahead: Vec<Vec<(u32, f64)>> = (0..self.corners.len()).into_par_iter().map(near).collect();
        let mut ways = ahead.clone();
        for (i, found) in (0..).zip(&ahead) {
            found.iter().for_each(|&(j, far)| ways[j as usize].push((i, far)));
        }
        ways
    }

}

fn some_point(shape: &Shape) -> Option<Pt> {
    match shape {
        Shape::Circle { center, .. } => Some(*center),
        Shape::Track { line, .. } => Some(line.a),
        Shape::Arc(arc) => Some(arc.arc.start),
        Shape::Rect(r) => Some(r.min),
        Shape::Polygon(ring) => ring.first().copied(),
        Shape::Area(_) | Shape::Group(_) => None,
    }
}

fn filled(shape: &Shape) -> PolySet {
    match shape {
        Shape::Circle { center, radius } => FINE.circle(*center, *radius),
        Shape::Track { line, width } => FINE.track(line.a, line.b, *width),
        Shape::Arc(arc) => FINE.arc(&arc.arc, arc.width),
        Shape::Rect(r) => vec![r.min, Pt { x: r.min.x, y: r.max.y }, r.max, Pt { x: r.max.x, y: r.min.y }].into(),
        Shape::Polygon(ring) => ring.clone().into(),
        Shape::Area(area) => area.polygons().clone(),
        Shape::Group(parts) => {
            let mut all = PolySet::new();
            parts.iter().for_each(|p| all.append(filled(p)));
            all
        }
    }
}

fn corners(area: &PolySet) -> Vec<Corner> {
    let mut all = Vec::new();
    for polygon in &area.polygons {
        for (i, ring) in polygon.rings().enumerate() {
            // Holes point into the board where they are round.
            let inward = if i == 0 { -ring_area(ring) } else { ring_area(ring) };
            let n = ring.len();
            for (k, &at) in ring.iter().enumerate() {
                let [before, after] = [ring[(k + n - 1) % n], ring[(k + 1) % n]].map(|p| p.vec() - at.vec());
                let turn = after.cross(before);
                if turn * inward > 0.0 {
                    let sides = [before, after].map(|s| s.scaled(1.0 / s.length()));
                    all.push(Corner { at, sides });
                }
            }
        }
    }
    all
}
