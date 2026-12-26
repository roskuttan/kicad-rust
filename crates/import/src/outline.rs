//! Where copper and drawings lie, as areas.

use crate::board::*;
use ecad_geom::{Angle, Arc, Chain, Fill, Geometry, Nm, Pt, pt};
use ecad_poly as shapes;
use ecad_poly::{CornerSet, Fit, PolySet, Polygon};

/// How far the sides of an area may be from the curve they stand for.
pub const ERROR: Nm = 2_000;

/// How far straight lines may be from the curves they stand for in areas that get holes.
const FINE: f64 = 5_000.0;

/// A line of some width along a drawing.
pub fn stroke(geometry: &Geometry, width: Nm) -> PolySet {
    let line = |a: Pt, b: Pt| {
        if a == b {
            shapes::circle(a, width / 2, ERROR, Fit::Inside).into()
        } else {
            shapes::oval(a, b, width, ERROR, Fit::Inside)
        }
    };
    let along = |points: &[Pt], closed: bool| {
        let mut out = PolySet::new();
        points.windows(2).for_each(|w| out.append(line(w[0], w[1])));
        if let (true, Some(a), Some(b)) = (closed, points.last(), points.first()) {
            out.append(line(*a, *b));
        }
        out.simplify();
        out
    };
    match geometry {
        Geometry::Line(a, b) => line(*a, *b),
        Geometry::Arc(a) => shapes::arc(a, width, ERROR, Fit::Inside),
        Geometry::Circle { center, radius } => {
            let mut p = shapes::ring(*center, *radius, width, ERROR, Fit::Inside);
            p.simplify();
            p
        }
        Geometry::Bezier(p) => {
            let points = ecad_poly::bezier(p.map(|p| p.vec()), ERROR);
            along(&points.iter().map(|p| p.round()).collect::<Vec<_>>(), false)
        }
        other => match filled(other).polygons.first() {
            Some(p) => along(&p.outline, true),
            None => PolySet::new(),
        },
    }
}

/// The area inside a closed drawing. Lines and arcs have none.
pub fn filled(geometry: &Geometry) -> PolySet {
    match geometry {
        Geometry::Rect { a, b, radius, angle } => {
            let corner = pt(a.x.min(b.x), a.y.min(b.y));
            let size = pt((a.x - b.x).abs(), (a.y - b.y).abs());
            let mut p = PolySet::from(shapes::round_rect(corner, size, *radius, ERROR));
            p.map(|p| (p - *a).rotated(*angle) + *a);
            p
        }
        Geometry::Circle { center, radius } => {
            shapes::circle(*center, *radius, ERROR, Fit::Inside).into()
        }
        Geometry::Polygon(c) => {
            let mut p = PolySet::from(c.flat(ERROR as f64));
            p.simplify();
            p
        }
        Geometry::Ellipse { center, major, minor, rotation, arc: None } => {
            const SIDES: u32 = 96;
            let at = |i: u32| {
                let (s, c) = (i as f64 / SIDES as f64 * std::f64::consts::TAU).sin_cos();
                let p = pt((*major as f64 * c).round() as Nm, (*minor as f64 * s).round() as Nm);
                p.rotated(*rotation) + *center
            };
            (0..SIDES).map(at).collect::<Vec<Pt>>().into()
        }
        _ => PolySet::new(),
    }
}

impl Drawing {
    pub fn area(&self) -> PolySet {
        let mut out = if self.fill == Fill::None { PolySet::new() } else { filled(&self.geometry) };
        if self.width > 0 || out.is_empty() {
            let line = stroke(&self.geometry, self.width.max(1));
            if out.is_empty() { out = line } else { out.union(&line) }
        }
        out
    }
}

impl Copper {
    /// The copper of a pad that lies at `at` and is turned by `angle`.
    pub fn area(&self, at: Pt, angle: Angle) -> PolySet {
        let center = at + self.offset.rotated(angle);
        let short = self.size.x.min(self.size.y);
        let rect = |look: &CornerSet| {
            PolySet::from(shapes::rect(center, self.size, angle, look, 0, ERROR, Fit::Inside))
        };
        match &self.shape {
            PadShape::Circle => shapes::circle(center, self.size.x / 2, ERROR, Fit::Inside).into(),
            PadShape::Rect => rect(&CornerSet::default()),
            PadShape::Oval => {
                let reach = pt((self.size.x - short) / 2, (self.size.y - short) / 2).rotated(angle);
                stroke(&Geometry::Line(center - reach, center + reach), short)
            }
            PadShape::Trapezoid { delta } => {
                let half = pt(delta.x / 2, delta.y / 2);
                shapes::trapezoid(center, self.size, angle, half, 0, ERROR, Fit::Inside).into()
            }
            PadShape::RoundRect { radius } => {
                rect(&CornerSet { radius: (short as f64 * radius) as Nm, ..CornerSet::default() })
            }
            PadShape::Chamfered { radius, chamfer, corners: c } => rect(&CornerSet {
                radius: (short as f64 * radius) as Nm,
                chamfer: *chamfer,
                cut: [c.top_left, c.top_right, c.bottom_right, c.bottom_left],
            }),
            PadShape::Custom { round_anchor, shapes } => {
                let shape = if *round_anchor { PadShape::Circle } else { PadShape::Rect };
                let mut out = Copper { shape, ..self.clone() }.area(at, angle);
                for s in shapes {
                    let mut a = s.area();
                    a.map(|p| p.rotated(angle) + center);
                    out.union(&a);
                }
                out
            }
        }
    }
}

impl Pad {
    /// Its copper on a layer. `None` if it has none there.
    pub fn copper_on(&self, layer: Layer) -> Option<&Copper> {
        if !self.layers.contains(layer) || !layer.is_copper() {
            return None;
        }
        Some(match &self.copper {
            Stack::Same(c) => c,
            Stack::FrontInnerBack { front, .. } if layer == Layer::F_CU => front,
            Stack::FrontInnerBack { back, .. } if layer == Layer::B_CU => back,
            Stack::FrontInnerBack { inner, .. } => inner,
            Stack::Custom(all) => &all.iter().find(|(l, _)| *l == layer).or(all.first())?.1,
        })
    }

    /// Its copper on a layer in the footprint's own frame.
    pub fn area_on(&self, layer: Layer) -> PolySet {
        self.copper_on(layer).map_or_else(PolySet::new, |c| c.area(self.position, self.angle))
    }
}

/// The place inside a polygon with the most room around it, and how much there is. It is exact
/// to a few micrometres.
pub fn deepest(p: &Polygon) -> (Pt, Nm) {
    let edges: Vec<(Pt, Pt)> =
        p.rings().flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()]))).collect();
    let depth = |at: Pt| {
        let near = |(a, b): &(Pt, Pt)| {
            let (d, v) = ((*b - *a).vec(), (at - *a).vec());
            let along = (v.dot(d) / d.dot(d).max(1.0)).clamp(0.0, 1.0);
            (v - d.scaled(along)).length()
        };
        let d = edges.iter().map(near).fold(f64::INFINITY, f64::min);
        if p.contains(at) { d } else { -d }
    };
    let ps = PolySet { polygons: vec![p.clone()] };
    let bounds = ps.bounds();
    let (w, h) = bounds.size();
    let cell = w.min(h).max(1) as f64 / 2.0;
    // Cells: how deep a point in one could lie at best, how deep its middle lies, where it is.
    let one = |x: f64, y: f64, half: f64| {
        let at = pt(x.round() as Nm, y.round() as Nm);
        let d = depth(at);
        (d + half * std::f64::consts::SQRT_2, d, at, half)
    };
    let mut open = Vec::new();
    let (nx, ny) = ((w as f64 / cell / 2.0).ceil() as i32, (h as f64 / cell / 2.0).ceil() as i32);
    for i in 0..nx.clamp(1, 200) {
        for j in 0..ny.clamp(1, 200) {
            let at = |low: Nm, i: i32| low as f64 + cell * (2 * i + 1) as f64;
            open.push(one(at(bounds.min.x, i), at(bounds.min.y, j), cell));
        }
    }
    let mut best =
        open.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or(one(0.0, 0.0, 1.0));
    for _ in 0..2_000 {
        let Some(i) = (0..open.len()).max_by(|a, b| open[*a].0.total_cmp(&open[*b].0)) else {
            break;
        };
        let (most, d, at, half) = open.swap_remove(i);
        if d > best.1 {
            best = (most, d, at, half);
        }
        if most - best.1 < 2_000.0 {
            break;
        }
        let q = half / 2.0;
        let v = at.vec();
        open.extend([(-q, -q), (q, -q), (-q, q), (q, q)].map(|(x, y)| one(v.x + x, v.y + y, q)));
    }
    (best.2, best.1.max(0.0) as Nm)
}

/// Outline and holes of an area as chains without curves.
pub fn chains(p: &Polygon) -> Vec<Chain> {
    p.rings().map(|r| Chain::from_points(r.clone())).collect()
}

/// A drawing of a filled polygon. Its holes are joined to the outside, as drawings have none.
pub fn solid(p: &Polygon, layer: Layer) -> Vec<Drawing> {
    let mut set = PolySet { polygons: vec![p.clone()] };
    if !p.holes.is_empty() {
        set.fracture();
    }
    let one = |p: Polygon| Drawing::filled(Geometry::Polygon(Chain::from_points(p.outline)), layer);
    set.polygons.into_iter().map(one).collect()
}

/// An area without its holes. It is nowhere larger than with its curves, so that it stays as far
/// away from everything as it was.
pub fn area(chains: &[Chain]) -> PolySet {
    let mut all = PolySet::new();
    let Some((outer, holes_in)) = chains.split_first() else { return all };
    all.push(flat(outer, false));
    all.simplify();
    let mut holes = PolySet::new();
    holes_in.iter().for_each(|r| holes.push(flat(r, true)));
    if !holes.is_empty() {
        holes.simplify();
        all.subtract(&holes);
    }
    all
}

/// The ring with straight lines instead of curves, which is nowhere smaller or nowhere larger.
fn flat(ring: &Chain, larger: bool) -> Vec<Pt> {
    let points = ring.points();
    let turn = ecad_poly::ring_area(&ring.flat(FINE));
    let mut out = Vec::with_capacity(points.len());
    let mut arcs = ring.arcs().iter().peekable();
    for (i, p) in points.iter().enumerate() {
        out.push(*p);
        let Some((_, mid)) = arcs.next_if(|a| a.0 as usize == i) else { continue };
        let arc = Arc { start: *p, mid: *mid, end: points[(i + 1) % points.len()] };
        let own = arc.points(FINE);
        let Some(c) = arc.circle() else { continue };
        let is_bulge = (c.sweep > 0.0) == (turn > 0.0);
        if is_bulge != larger {
            out.extend(&own[1..own.len() - 1]);
            continue;
        }
        // The corners of the lines that touch the arc.
        let steps = own.len() as f64;
        let step = c.sweep / steps;
        let far = c.radius / (step / 2.0).cos();
        out.extend((0..own.len()).map(|i| {
            let (sin, cos) = (c.start_angle + step * (i as f64 + 0.5)).sin_cos();
            pt((c.center.x + far * cos).round() as Nm, (c.center.y + far * sin).round() as Nm)
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::MM;

    fn copper(shape: PadShape) -> Copper {
        Copper { shape, size: pt(4 * MM, 2 * MM), offset: pt(MM, 0) }
    }

    #[test]
    fn areas_of_pads() {
        let area = |s: PadShape| copper(s).area(pt(0, 0), Angle(90.0)).area() / 1e12;
        assert!((area(PadShape::Rect) - 8.0).abs() < 1e-6);
        assert!((area(PadShape::Oval) - (4.0 + std::f64::consts::PI)).abs() < 0.02);
        let c = Corners { top_left: true, ..Corners::default() };
        assert!(
            (area(PadShape::Chamfered { radius: 0.0, chamfer: 0.25, corners: c }) - 7.875).abs()
                < 1e-6
        );
        // Turned a quarter, what was to the right is now above.
        let b = copper(PadShape::Rect).area(pt(0, 0), Angle(90.0)).bounds();
        assert_eq!((b.min, b.max), (pt(-MM, -3 * MM), pt(MM, MM)));
    }

    #[test]
    fn deepest_place() {
        let l = vec![
            pt(0, 0),
            pt(10 * MM, 0),
            pt(10 * MM, MM),
            pt(4 * MM, MM),
            pt(4 * MM, 4 * MM),
            pt(0, 4 * MM),
        ];
        let (at, room) = deepest(&Polygon::new(l));
        assert!((room - 2 * MM).abs() < 60_000, "{at:?} {room}");
        let thin =
            Polygon::new(vec![pt(0, 0), pt(100 * MM, 0), pt(100 * MM, 200_000), pt(0, 200_000)]);
        assert!(deepest(&thin).1 >= 98_000);
    }
}
