//! Joins openings of the solder mask that would leave too little mask between them.

use crate::sink::{Outline, Sink};
use crate::{Bar, Surface};
use ecad_board::Layer;
use ecad_geom::{Nm, Pt, Rect, Vec2, pt};
use ecad_poly::{Corners, PolySet, Polygon, segments_for};
use rayon::prelude::*;

const ERROR: Nm = 2_000;

/// A shape on the mask: which part of the scene it is in, its item there, and how far it reaches.
struct Opening<'a> {
    part: usize,
    item: u32,
    bounds: Rect,
    shape: Shape<'a>,
}

enum Shape<'a> {
    Bar(&'a Bar),
    Outline(&'a Outline),
}

/// Adds what lies between openings of both masks that are less than `web` apart. A bridge
/// belongs to the first item it touches.
pub fn join(parts: &mut [Sink], web: Nm) {
    // One less, so that openings exactly as far apart as allowed stay apart.
    let grow = web / 2 - 1;
    if grow <= 0 {
        return;
    }
    for layer in [Layer::F_MASK, Layer::B_MASK] {
        let surface = layer.index();
        let mut all = Vec::new();
        for (part, sink) in parts.iter().enumerate() {
            let bars = sink.bars[surface].iter();
            let bars = bars.map(|b| (b.item, b.bounds(), Shape::Bar(b)));
            let outlines = sink.outlines.iter().filter(|o| o.surface == surface);
            let outlines =
                outlines.map(|o| (o.item, Rect::of(o.points.iter().copied()), Shape::Outline(o)));
            all.extend(bars.chain(outlines).map(|(item, bounds, shape)| Opening {
                part,
                item,
                bounds: bounds.grown(grow),
                shape,
            }));
        }
        let bridges: Vec<(usize, Outline)> = groups(&mut all)
            .into_par_iter()
            .flat_map_iter(|group| {
                let first = group.iter().map(|&i| (all[i].part, all[i].item)).min();
                let (part, item) = first.unwrap_or_default();
                let mut area = PolySet::new();
                group.iter().for_each(|&i| area.append(all[i].shape.grown(grow)));
                let apart = area.polygons.len();
                area.simplify();
                if area.polygons.len() == apart {
                    // Near each other, but none touch.
                    area = PolySet::new();
                }
                area.inflate(-grow, Corners::ChamferAll, ERROR);
                area.polygons.into_iter().map(move |p| {
                    let (points, holes) = one_list(p);
                    (part, Outline { surface, item, points, holes })
                })
            })
            .collect();
        for (part, outline) in bridges {
            parts[part].outlines.push(outline);
        }
    }
    // Shapes stay in the order of their items.
    parts.par_iter_mut().for_each(|p| p.outlines.sort_by_key(|o| o.item));
}

impl Sink {
    /// Joins what is on `surface` and moves its edges in by `by`. Gives outlines, and where each
    /// hole starts in them.
    pub fn shrunk(&self, surface: Surface, by: Nm) -> Vec<(Vec<Pt>, Vec<u32>)> {
        let Surface::Layer(layer) = surface else { return Vec::new() };
        let bars = self.bars[layer.index()].iter().map(Shape::Bar);
        let outlines = self.outlines.iter().filter(|o| o.surface == layer.index());
        let mut area = PolySet::new();
        bars.chain(outlines.map(Shape::Outline)).for_each(|s| area.append(s.grown(0)));
        area.simplify();
        area.inflate(-by, Corners::RoundAll, ERROR);
        area.polygons.into_iter().map(one_list).collect()
    }
}

/// Sets of openings that reach each other, directly or through others. One that stands alone is
/// left out.
fn groups(all: &mut [Opening]) -> Vec<Vec<usize>> {
    fn root(of: &mut [usize], mut i: usize) -> usize {
        while of[i] != i {
            of[i] = of[of[i]];
            i = of[i];
        }
        i
    }
    all.sort_by_key(|o| o.bounds.min.x);
    let mut of: Vec<usize> = (0..all.len()).collect();
    let mut open: Vec<usize> = Vec::new();
    for (i, o) in all.iter().enumerate() {
        open.retain(|&j| all[j].bounds.max.x >= o.bounds.min.x);
        for &j in &open {
            let (a, b) = (&all[j].bounds, &o.bounds);
            if a.min.y <= b.max.y && b.min.y <= a.max.y {
                let (a, b) = (root(&mut of, i), root(&mut of, j));
                of[a.max(b)] = a.min(b);
            }
        }
        open.push(i);
    }
    let mut sets: Vec<Vec<usize>> = vec![Vec::new(); all.len()];
    for i in 0..all.len() {
        sets[root(&mut of, i)].push(i);
    }
    sets.retain(|s| s.len() > 1);
    sets
}

impl Shape<'_> {
    fn grown(&self, grow: Nm) -> PolySet {
        match self {
            Shape::Bar(b) => PolySet { polygons: vec![Polygon::new(bar(b, grow as f64))] },
            Shape::Outline(o) => {
                let ends = o.holes.iter().map(|&h| h as usize).chain([o.points.len()]);
                let mut start = 0;
                let mut rings = ends.map(|end| {
                    let ring = o.points[start..end].to_vec();
                    start = end;
                    ring
                });
                let mut p = Polygon::new(rings.next().unwrap_or_default());
                p.holes = rings.collect();
                let mut area = PolySet { polygons: vec![p] };
                area.simplify();
                area.inflate(grow, Corners::RoundAll, ERROR);
                area
            }
        }
    }
}

/// The outline of a bar whose sides moved out by `grow`.
fn bar(b: &Bar, grow: f64) -> Vec<Pt> {
    let along = Vec2::new(b.along[0] as f64, b.along[1] as f64);
    let length = along.length();
    let x = if length > 0.0 { along.scaled(1.0 / length) } else { Vec2::new(1.0, 0.0) };
    let y = Vec2::new(-x.y, x.x);
    let radius = b.radius as f64 + grow;
    // The middles of the corners' circles.
    let (w, h) = (length - b.radius as f64, (b.across - b.radius) as f64);
    let count = (segments_for(ecad_geom::round(radius), ERROR, 90.0).max(4)) as usize;
    let center = pt(b.center[0], b.center[1]).vec();
    let mut out = Vec::with_capacity(4 * (count + 1));
    for (quarter, (sx, sy)) in
        [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)].into_iter().enumerate()
    {
        for i in 0..=count {
            let angle = (quarter as f64 + i as f64 / count as f64) * std::f64::consts::FRAC_PI_2;
            let (dx, dy) = (sx * w + radius * angle.cos(), sy * h + radius * angle.sin());
            out.push((center + x.scaled(dx) + y.scaled(dy)).round());
        }
    }
    out.dedup();
    out
}

/// Outline and holes behind each other, and where each hole starts.
fn one_list(p: Polygon) -> (Vec<Pt>, Vec<u32>) {
    let mut points = p.outline;
    let mut holes = Vec::new();
    for h in p.holes {
        holes.push(points.len() as u32);
        points.extend(h);
    }
    (points, holes)
}
