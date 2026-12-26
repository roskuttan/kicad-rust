//! Copper shapes and the distances between them. The results have KiCad's rounding, because
//! design rule checks compare them with a clearance and show them to the user.

mod arc;
mod area;
pub mod closed;
pub mod item;
mod line;
mod machining;
mod near;
mod places;
pub mod polygon;
mod push;
mod stack;
pub mod surface;
mod tree;

pub use arc::ArcLine;
pub use area::Area;
pub use line::{Round, crossing, nearest_points, nearest_to, side_by_side};
pub use machining::Machining;
pub use places::Places;
pub use push::push_off_line;
pub use stack::{Level, Stack};
pub use tree::Tree;

use ecad_geom::{Angle, Nm, Pt, Rect, pt};
use ecad_poly::angle::rotated;
use ecad_poly::{Ring, Segment, edges, ring_contains};
use line::{distance_sq, halfway};

#[derive(Clone, PartialEq, Debug)]
pub enum Shape {
    Circle { center: Pt, radius: Nm },
    /// A straight line drawn with a round pen.
    Track { line: Segment, width: Nm },
    Arc(ArcLine),
    Rect(Rect),
    /// A filled outline.
    Polygon(Ring),
    Area(Area),
    /// Several shapes that count as one.
    Group(Vec<Shape>),
}

/// Two shapes closer to each other than allowed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hit {
    /// 0 when they touch or overlap.
    pub distance: Nm,
    /// Where they are closest, for the marker.
    pub at: Pt,
}

impl Hit {
    fn less(self, half: Nm) -> Hit {
        Hit { distance: (self.distance - half).max(0), ..self }
    }
}

fn near_enough(distance_sq: i64, clearance: Nm) -> bool {
    distance_sq == 0 || distance_sq < (clearance as i64).pow(2)
}

fn rounded_down(distance_sq: i64, at: Pt) -> Hit {
    Hit { distance: (distance_sq as f64).sqrt() as Nm, at }
}

fn keep_nearest(best: &mut Option<Hit>, hit: Option<Hit>) {
    if let Some(hit) = hit
        && best.is_none_or(|b| hit.distance < b.distance)
    {
        *best = Some(hit);
    }
}

/// The nearest of many hits. Stops at the first where the shapes touch.
fn nearest(hits: impl IntoIterator<Item = Option<Hit>>) -> Option<Hit> {
    let mut best = None;
    for hit in hits {
        keep_nearest(&mut best, hit);
        if best.is_some_and(|b| b.distance == 0) {
            break;
        }
    }
    best
}

/// Leaves out what is only found because a line's width was added to the clearance.
fn within(hit: Option<Hit>, clearance: Nm) -> Option<Hit> {
    hit.filter(|h| h.distance == 0 || h.distance < clearance)
}

fn round_line(circle: &Round, s: &Segment, clearance: Nm) -> Option<Hit> {
    let near = s.nearest(circle.center);
    let d = distance_sq(near, circle.center);
    if !near_enough(d, clearance + circle.radius) {
        return None;
    }
    let on_line = (d == 0).then(|| circle.cross(s).next()).flatten();
    Some(rounded_down(d, on_line.unwrap_or(near)).less(circle.radius))
}

fn track_line(line: &Segment, width: Nm, s: &Segment, clearance: Nm) -> Option<Hit> {
    let half = (width + 1) / 2;
    if s.a == s.b {
        let d = line.distance_sq_to(s.a);
        let hit = near_enough(d, clearance + half);
        return hit.then(|| rounded_down(d, line.nearest(s.a)).less(half));
    }
    let d = line.distance_sq(s);
    let hit = near_enough(d, clearance + half);
    hit.then(|| rounded_down(d, nearest_to(line, s)).less(half))
}

/// The corners in the order KiCad measures the sides.
fn rect_sides(r: &Rect) -> [Segment; 4] {
    let corners = [r.min, pt(r.min.x, r.max.y), r.max, pt(r.max.x, r.min.y)];
    [0, 1, 2, 3].map(|i| Segment { a: corners[i], b: corners[(i + 1) % 4] })
}

fn rect_ring(r: &Rect) -> Ring {
    vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]
}

fn rect_line(r: &Rect, s: &Segment, clearance: Nm) -> Option<Hit> {
    if let Some(at) = [s.a, s.b].into_iter().find(|&p| r.contains(p)) {
        return Some(Hit { distance: 0, at });
    }
    let mut best = (i64::MAX, pt(0, 0));
    for side in rect_sides(r) {
        let d = side.distance_sq(s);
        if d > best.0 {
            continue;
        }
        let at = nearest_to(&side, s);
        if d < best.0 || distance_sq(at, s.a) < distance_sq(best.1, s.a) {
            best = (d, at);
        }
    }
    near_enough(best.0, clearance).then(|| rounded_down(best.0, best.1))
}

fn rect_round(r: &Rect, circle: &Round, clearance: Nm) -> Option<Hit> {
    let c = circle.center;
    let sides = rect_sides(r).map(|s| s.nearest(c));
    let near = sides.into_iter().min_by_key(|&p| distance_sq(p, c))?;
    let d = distance_sq(near, c);
    let hit = r.contains(c) || near_enough(d, clearance + circle.radius);
    hit.then(|| rounded_down(d, near).less(circle.radius))
}

fn ring_line(ring: &Ring, s: &Segment, clearance: Nm) -> Option<Hit> {
    if ring_contains(ring, s.a) {
        return Some(Hit { distance: 0, at: s.a });
    }
    let (d, side) = edges(ring).map(|e| (e.distance_sq(s), e)).min_by_key(|n| n.0)?;
    near_enough(d, clearance).then(|| rounded_down(d, nearest_to(&side, s)))
}

fn ring_ring(a: &Ring, b: &Ring, clearance: Nm) -> Option<Hit> {
    let (&a0, &b0) = (a.first()?, b.first()?);
    let inside = if ring_contains(b, a0) { Some(a0) } else { None };
    if let Some(at) = inside.or_else(|| ring_contains(a, b0).then_some(b0)) {
        return Some(Hit { distance: 0, at });
    }
    // Several places can be equally close. KiCad takes the first one from the left.
    let sorted = |ring: &Ring| {
        let mut sides: Vec<Segment> = edges(ring).collect();
        sides.sort_by_key(|s| s.a);
        sides
    };
    let (a_sides, b_sides) = (sorted(a), sorted(b));
    let reach = Rect::of(b.iter().copied()).grown(clearance.max(0));
    let mut best: Option<(i64, Segment, Segment)> = None;
    for s in &a_sides {
        let bounds = Rect::of([s.a, s.b]);
        if !bounds.touches(&reach) {
            continue;
        }
        let bounds = bounds.grown(clearance.max(0));
        for t in b_sides.iter().filter(|t| bounds.touches(&Rect::of([t.a, t.b]))) {
            // Whole distances are compared, so that a tiny difference does not move the marker.
            let d = side_distance_sq(s, t).isqrt();
            if best.is_none_or(|b| d < b.0) && (d == 0 || d < clearance as i64) {
                best = Some((d, *s, *t));
            }
        }
    }
    best.map(|(d, s, t)| Hit { distance: d as Nm, at: nearest_to(&s, &t) })
}

/// The distance between two sides as KiCad's collision test measures it, to the ends without
/// rounding the nearest points.
fn side_distance_sq(s: &Segment, t: &Segment) -> i64 {
    if s.a == s.b {
        return t.distance_sq_to(s.a);
    }
    if t.a == t.b {
        return s.distance_sq_to(t.a);
    }
    if s.crosses(t) {
        return 0;
    }
    let to_s = s.distance_sq_to(t.a).min(s.distance_sq_to(t.b));
    to_s.min(t.distance_sq_to(s.a)).min(t.distance_sq_to(s.b))
}

impl Shape {
    pub fn track(a: Pt, b: Pt, width: Nm) -> Shape {
        Shape::Track { line: Segment { a, b }, width }
    }

    pub fn arc(arc: ecad_geom::Arc, width: Nm) -> Shape {
        Shape::Arc(ArcLine::new(arc, width))
    }

    /// Where the shapes are closest, if they touch or are closer than `clearance`.
    pub fn hit(&self, other: &Shape, clearance: Nm) -> Option<Hit> {
        use Shape::*;
        match (self, other) {
            (Group(a), _) => nearest(a.iter().map(|a| a.hit(other, clearance))),
            (_, Group(b)) => nearest(b.iter().map(|b| self.hit(b, clearance))),
            (Area(a), _) => a.hit(other, clearance),
            (_, Area(b)) => b.hit(self, clearance),
            (Circle { center: a, radius: r1 }, Circle { center: b, radius: r2 }) => {
                let d = distance_sq(*a, *b);
                let hit = near_enough(d, clearance + r1 + r2);
                hit.then(|| rounded_down(d, halfway(*a, *b)).less(r1 + r2))
            }
            (Circle { center, radius }, _) => {
                other.hit_round(&Round { center: *center, radius: *radius }, clearance)
            }
            (_, Circle { center, radius }) => {
                self.hit_round(&Round { center: *center, radius: *radius }, clearance)
            }
            (Arc(a), _) => other.hit_arc(a, clearance, false),
            (_, Arc(b)) => self.hit_arc(b, clearance, true),
            (Track { line, width }, Track { .. }) => {
                let Track { line: b, width: b_width } = other else { return None };
                let hit = track_line(line, *width, b, clearance + b_width / 2);
                hit.map(|h| h.less(b_width / 2))
            }
            (_, Track { line, width }) => self.hit_thick(line, *width, clearance),
            (Track { line, width }, _) => other.hit_thick(line, *width, clearance),
            (Rect(a), Rect(b)) => ring_ring(&rect_ring(a), &rect_ring(b), clearance),
            (Rect(r), Polygon(p)) | (Polygon(p), Rect(r)) => {
                let center = pt(
                    ((r.min.x as i64 + r.max.x as i64) / 2) as Nm,
                    ((r.min.y as i64 + r.max.y as i64) / 2) as Nm,
                );
                if ring_contains(p, center) {
                    return Some(Hit { distance: 0, at: center });
                }
                nearest(edges(p).map(|s| rect_line(r, &s, clearance)))
            }
            (Polygon(a), Polygon(b)) => ring_ring(a, b, clearance),
        }
    }

    fn hit_thick(&self, line: &Segment, width: Nm, clearance: Nm) -> Option<Hit> {
        let half = width / 2;
        let hit = match self {
            Shape::Rect(r) => rect_line(r, line, clearance + half),
            Shape::Polygon(p) => ring_line(p, line, clearance + half),
            _ => None,
        };
        hit.map(|h| h.less(half))
    }

    fn hit_round(&self, circle: &Round, clearance: Nm) -> Option<Hit> {
        match self {
            Shape::Track { line, width } => {
                let half = width / 2;
                round_line(circle, line, clearance + half).map(|h| h.less(half))
            }
            Shape::Arc(a) if a.is_straight() => {
                Shape::track(a.arc.start, a.arc.end, a.width).hit_round(circle, clearance)
            }
            Shape::Arc(a) => arc::between(a.nearest_to_round(circle), clearance),
            Shape::Rect(r) => rect_round(r, circle, clearance),
            Shape::Polygon(p) => {
                if ring_contains(p, circle.center) {
                    return Some(Hit { distance: 0, at: circle.center });
                }
                let hits = edges(p).map(|s| round_line(circle, &s, clearance));
                within(nearest(hits), clearance)
            }
            _ => None,
        }
    }

    /// `after`: whether the arc is the second of two shapes of the same kind.
    fn hit_arc(&self, arc: &ArcLine, clearance: Nm, after: bool) -> Option<Hit> {
        if let Shape::Arc(other) = self {
            let (a, b) = if after { (other, arc) } else { (arc, other) };
            return match (a.is_straight(), b.is_straight()) {
                (false, false) => arc::between(a.nearest_to_arc(b), clearance),
                (true, _) => {
                    let line = Shape::track(a.arc.start, a.arc.end, a.width);
                    line.hit_arc(b, clearance, true)
                }
                (false, true) => {
                    let line = Shape::track(b.arc.start, b.arc.end, b.width);
                    line.hit_arc(a, clearance, true)
                }
            };
        }
        if arc.is_straight() {
            return self.hit(&Shape::track(arc.arc.start, arc.arc.end, arc.width), clearance);
        }
        let start = arc.arc.start;
        match self {
            Shape::Track { line, width } => {
                let half = width / 2;
                arc.hit_line(line, clearance + half).map(|h| h.less(half))
            }
            Shape::Rect(r) if r.contains(start) => Some(Hit { distance: 0, at: start }),
            Shape::Rect(r) => {
                let ring = rect_ring(r);
                let near = edges(&ring).map(|s| arc.nearest_to_line(&s));
                let near = near.min_by_key(|n| n.2)?;
                // The rectangle lies on the other side of the pen's edge.
                let d = distance_sq(near.0, near.1);
                arc::between((near.0, near.1, d), clearance)
            }
            Shape::Polygon(p) if ring_contains(p, start) => Some(Hit { distance: 0, at: start }),
            Shape::Polygon(p) => {
                let near = arc.bounds().grown(clearance.max(0));
                let all = arc.acts_as_circle(clearance);
                let sides = edges(p).filter(|s| all || Rect::of([s.a, s.b]).touches(&near));
                within(nearest(sides.map(|s| arc.hit_line(&s, clearance))), clearance)
            }
            _ => None,
        }
    }

    /// Whether the shapes touch or are closer than `clearance`.
    ///
    /// The same as asking [`Shape::hit`], but without looking for the place, which is much faster.
    pub fn touches(&self, other: &Shape, clearance: Nm) -> bool {
        use Shape::*;
        match (self, other) {
            (Group(a), _) => a.iter().any(|a| a.touches(other, clearance)),
            (_, Group(b)) => b.iter().any(|b| self.touches(b, clearance)),
            (Track { line, width }, Track { line: b, width: b_width }) => {
                near::lines(line, b, clearance + b_width / 2 + (width + 1) / 2)
            }
            (Rect(r), Track { line, width }) | (Track { line, width }, Rect(r)) => {
                near::rect_line(r, line, clearance + width / 2)
            }
            (Polygon(p), Track { line, width }) | (Track { line, width }, Polygon(p)) => {
                near::ring_line(p, line, clearance + width / 2)
            }
            (Rect(a), Rect(b)) => near::rects(a, b, clearance.max(0)),
            (Polygon(a), Polygon(b)) => near::rings(a, b, clearance.max(0)),
            _ => self.hit(other, clearance).is_some(),
        }
    }

    /// Whether a point lies in the shape or on its edge.
    pub fn contains(&self, p: Pt) -> bool {
        match self {
            // The general way finds nothing at the very ends.
            Shape::Arc(a) if !a.is_straight() => a.hit_point(p, 0).is_some(),
            Shape::Group(shapes) => shapes.iter().any(|s| s.contains(p)),
            _ => self.touches(&Shape::Circle { center: p, radius: 0 }, 0),
        }
    }

    /// `None` for an empty shape.
    fn any_point(&self) -> Option<Pt> {
        match self {
            Shape::Circle { center, .. } => Some(*center),
            Shape::Track { line, .. } => Some(line.a),
            Shape::Arc(a) => Some(a.arc.start),
            Shape::Rect(r) => Some(r.min),
            Shape::Polygon(p) => p.first().copied(),
            Shape::Area(a) => a.polygons().rings().find_map(|r| r.first()).copied(),
            Shape::Group(shapes) => shapes.iter().find_map(Shape::any_point),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.any_point().is_none()
    }

    pub fn bounds(&self) -> Rect {
        match self {
            Shape::Circle { center, radius } => Rect::of([*center]).grown(*radius),
            Shape::Track { line, width } => Rect::of([line.a, line.b]).grown((width + 1) / 2),
            Shape::Arc(a) => a.bounds(),
            Shape::Rect(r) => *r,
            Shape::Polygon(p) => Rect::of(p.iter().copied()),
            Shape::Area(a) => a.bounds(),
            Shape::Group(shapes) => shapes.iter().map(Shape::bounds).fold(Rect::EMPTY, Rect::union),
        }
    }

    /// The shape seen from the other side: left is right.
    pub fn mirrored(&self) -> Shape {
        let at = |p: Pt| pt(-p.x, p.y);
        match self {
            Shape::Circle { center, radius } => {
                Shape::Circle { center: at(*center), radius: *radius }
            }
            Shape::Track { line, width } => Shape::track(at(line.a), at(line.b), *width),
            Shape::Arc(a) => {
                let ecad_geom::Arc { start, mid, end } = a.arc;
                Shape::arc(ecad_geom::Arc { start: at(start), mid: at(mid), end: at(end) }, a.width)
            }
            Shape::Rect(r) => Shape::Rect(Rect::of([at(r.min), at(r.max)])),
            // Backwards, so that it still runs the same way round.
            Shape::Polygon(p) => Shape::Polygon(p.iter().rev().map(|&p| at(p)).collect()),
            Shape::Area(a) => {
                let mut set = a.polygons().clone();
                set.map(at);
                Shape::Area(set.into())
            }
            Shape::Group(shapes) => Shape::Group(shapes.iter().map(Shape::mirrored).collect()),
        }
    }

    /// Turned around the origin, then moved.
    pub fn placed(&self, turn: Angle, by: Pt) -> Shape {
        let at = |p: Pt| rotated(p, turn.0) + by;
        let ring = |p: &Ring| Shape::Polygon(p.iter().map(|&p| at(p)).collect());
        match self {
            Shape::Circle { center, radius } => {
                Shape::Circle { center: at(*center), radius: *radius }
            }
            Shape::Track { line, width } => Shape::track(at(line.a), at(line.b), *width),
            Shape::Arc(a) => Shape::Arc(a.placed(turn, by)),
            Shape::Rect(r) => {
                let quarter = turn.0.rem_euclid(90.0) == 0.0;
                if quarter { Shape::Rect(Rect::of([at(r.min), at(r.max)])) } else { ring(&rect_ring(r)) }
            }
            Shape::Polygon(p) => ring(p),
            Shape::Area(a) => {
                let mut set = a.polygons().clone();
                set.map(at);
                Shape::Area(set.into())
            }
            Shape::Group(shapes) => {
                Shape::Group(shapes.iter().map(|s| s.placed(turn, by)).collect())
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::Arc;
    use ecad_poly::{Polygon, PolySet};

    const MM: Nm = ecad_geom::MM;

    fn disc(x: Nm, y: Nm, radius: Nm) -> Shape {
        Shape::Circle { center: pt(x, y), radius }
    }

    fn block(x: Nm, y: Nm, w: Nm, h: Nm) -> Shape {
        Shape::Rect(Rect { min: pt(x, y), max: pt(x + w, y + h) })
    }

    /// A little of everything around the origin.
    fn samples() -> Vec<Shape> {
        let half = Arc { start: pt(-MM, 0), mid: pt(0, -MM), end: pt(MM, 0) };
        let ring = |s: Nm| vec![pt(-s, -s), pt(s, -s), pt(s, s), pt(-s, s)];
        let frame = Polygon { outline: ring(3 * MM), holes: vec![ring(2 * MM)] };
        vec![
            disc(0, 0, MM / 2),
            Shape::track(pt(-MM, -MM / 3), pt(MM, MM), MM / 5),
            Shape::track(pt(0, 0), pt(0, 0), MM / 5),
            Shape::arc(half, MM / 4),
            Shape::arc(half, 0),
            block(-MM, -MM / 2, 2 * MM, MM),
            Shape::Polygon(vec![pt(0, -MM), pt(MM, MM), pt(-MM, MM / 2)]),
            Shape::Area(PolySet::from(frame).into()),
            Shape::Group(vec![disc(0, 0, MM / 3), block(MM / 2, 0, MM, MM)]),
        ]
    }

    #[test]
    fn known_distances() {
        let hit = |a: &Shape, b: &Shape| a.hit(b, 10 * MM).unwrap().distance;
        let a = disc(0, 0, 100);
        assert_eq!(hit(&a, &disc(1000, 0, 300)), 600);
        assert_eq!(hit(&a, &block(500, -50, 100, 100)), 400);
        assert_eq!(hit(&a, &Shape::track(pt(-500, 700), pt(500, 700), 200)), 500);
        assert_eq!(hit(&block(0, 0, 100, 100), &block(400, 500, 9, 9)), 500);
        // The clearance itself is allowed.
        assert!(!a.touches(&disc(1000, 0, 300), 600));
        assert!(a.touches(&disc(1000, 0, 300), 601));
    }

    #[test]
    fn a_hole_is_outside() {
        let frame = &samples()[7];
        let hit = frame.hit(&disc(0, 0, MM), 5 * MM).unwrap();
        assert_eq!(hit.distance, MM);
        assert_eq!(frame.hit(&block(-MM, -MM, 2 * MM, 2 * MM), 5 * MM).unwrap().distance, MM);
        assert!(frame.contains(pt(5 * MM / 2, 0)) && !frame.contains(pt(0, 0)));
    }

    #[test]
    fn distances_do_not_depend_on_the_order() {
        for a in samples() {
            for b in samples() {
                for (x, y, turn) in [(3, 1, 0.0), (5, -4, 30.0), (0, 6, 90.0), (-4, 0, 200.0)] {
                    let b = b.placed(Angle(turn), pt(x * MM, y * MM));
                    let there = a.hit(&b, 20 * MM).unwrap().distance;
                    let back = b.hit(&a, 20 * MM).unwrap().distance;
                    assert!((there - back).abs() <= 2, "{a:?}\n{b:?}\n{there} {back}");
                    if there > 0 {
                        assert!(!a.touches(&b, there - 1) && a.touches(&b, there + 3));
                    }
                }
            }
        }
    }

    #[test]
    fn far_apart_shapes_do_not_touch() {
        for a in samples() {
            for b in samples() {
                assert!(!a.touches(&b.placed(Angle(15.0), pt(30 * MM, 0)), 20 * MM));
            }
        }
    }
}
