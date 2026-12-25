//! How far a round shape has to move to keep its distance from another one.

use crate::arc::ArcLine;
use crate::line::{Round, distance_sq};
use crate::{Shape, near_enough};
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::{Segment, edges, length, resized, ring_contains};

fn away_from_side(circle: &Round, side: &Segment, clearance: Nm) -> Pt {
    let nearest = side.nearest(circle.center);
    let least = clearance + circle.radius;
    let distance = length(nearest - circle.center);
    let mut by = Pt::default();
    if distance < least {
        for more in 0..5 {
            by = resized(circle.center - nearest, least - distance + more);
            if side.distance_to(circle.center + by) >= least {
                break;
            }
        }
    }
    by
}

fn is_near(circle: &Round, side: &Segment, clearance: Nm) -> bool {
    let nearest = side.nearest(circle.center);
    near_enough(distance_sq(nearest, circle.center), clearance + circle.radius)
}

/// Away from one side after the other. If the center is inside, it first leaves by the shortest
/// way.
fn away_from_sides(
    circle: &Round,
    sides: &[Segment],
    is_inside: bool,
    clearance: Nm,
) -> Option<Pt> {
    let mut moved = *circle;
    if is_inside {
        let nearest = sides.iter().min_by_key(|s| s.distance_to(circle.center));
        let out = nearest?.nearest(circle.center) - circle.center;
        moved.center = moved.center + out + resized(out, circle.radius);
    } else if !sides.iter().any(|s| is_near(circle, s, clearance)) {
        return None;
    }
    for side in sides {
        moved.center += away_from_side(&moved, side, clearance);
    }
    Some(moved.center - circle.center)
}

fn away_from_rect(circle: &Round, r: &Rect, clearance: Nm) -> Option<Pt> {
    let c = circle.center;
    let least = clearance + circle.radius;
    let corners = [r.min, pt(r.min.x, r.max.y), r.max, pt(r.max.x, r.min.y), r.min];
    let sides = corners.windows(2).map(|w| Segment { a: w[0], b: w[1] }.nearest(c));
    let nearest = sides.min_by_key(|&p| distance_sq(p, c))?;
    let d = distance_sq(nearest, c);
    let (reach, root) = (least as f64 + 1.0, (d as f64).sqrt());
    let out = c - nearest;
    if r.contains(c) {
        Some(Pt::default() - resized(out, ((reach + root).abs() + 1.0) as Nm))
    } else {
        near_enough(d, least).then(|| resized(out, ((reach - root).abs() + 1.0) as Nm))
    }
}

fn away_from_arc(circle: &Round, arc: &ArcLine, clearance: Nm) -> Option<Pt> {
    if arc.is_straight() {
        return Shape::track(arc.arc.start, arc.arc.end, arc.width)
            .push_off(circle.center, circle.radius, clearance);
    }
    let (a, b, d) = arc.nearest_to_round(circle);
    if d > 0 {
        let by = clearance as f64 - (d as f64).sqrt() + 3.0;
        return near_enough(d, clearance).then(|| resized(b - a, by as Nm));
    }
    // KiCad pulls the circle further in when they overlap.
    let out = circle.center - arc.nearest_on_line(circle.center);
    let gap = clearance + circle.radius + arc.width / 2 - length(out);
    Some(resized(out, gap + 3))
}

impl Shape {
    /// The way that a circle has to go to get `clearance` away from the shape. `None` if it is far
    /// enough already.
    pub fn push_off(&self, center: Pt, radius: Nm, clearance: Nm) -> Option<Pt> {
        let circle = Round { center, radius };
        match self {
            Shape::Circle { center: own, radius: r } => {
                let least = clearance + r + radius;
                let d = distance_sq(*own, center);
                let by = least as f64 - (d as f64).sqrt() + 3.0;
                near_enough(d, least).then(|| resized(center - *own, by as Nm))
            }
            Shape::Track { line, width } => {
                let clearance = clearance + width / 2;
                let is_near = is_near(&circle, line, clearance);
                is_near.then(|| away_from_side(&circle, line, clearance))
            }
            Shape::Arc(arc) => away_from_arc(&circle, arc, clearance),
            Shape::Rect(r) => away_from_rect(&circle, r, clearance),
            Shape::Polygon(p) => {
                away_from_sides(&circle, &edges(p).collect::<Vec<_>>(), ring_contains(p, center), clearance)
            }
            Shape::Area(a) => {
                let sides: Vec<Segment> = a.polygons().rings().flat_map(|r| edges(r)).collect();
                away_from_sides(&circle, &sides, a.contains(center), clearance)
            }
            Shape::Group(shapes) => {
                let all = shapes.iter().filter_map(|s| s.push_off(center, radius, clearance));
                let size = |p: Pt| distance_sq(p, Pt::default());
                all.reduce(|a, b| if size(b) > size(a) { b } else { a })
            }
        }
    }
}

/// The same for a line without width that has several sides.
pub fn push_off_line(sides: &[Segment], center: Pt, radius: Nm, clearance: Nm) -> Option<Pt> {
    away_from_sides(&Round { center, radius }, sides, false, clearance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pushed_circle_is_far_enough() {
        let square = vec![pt(0, 0), pt(1000, 0), pt(1000, 1000), pt(0, 1000)];
        let bow = ecad_geom::Arc { start: pt(0, 0), mid: pt(500, 500), end: pt(1000, 0) };
        let shapes = [
            Shape::Circle { center: pt(500, 500), radius: 400 },
            Shape::track(pt(0, 500), pt(1000, 520), 300),
            Shape::Rect(Rect { min: pt(0, 0), max: pt(1000, 1000) }),
            Shape::Polygon(square),
            Shape::arc(bow, 200),
        ];
        for shape in &shapes {
            for (x, y) in [(-150, 300), (450, 1100), (420, 700), (1150, 1130)] {
                let Some(by) = shape.push_off(pt(x, y), 200, 100) else { continue };
                let moved = Shape::Circle { center: pt(x, y) + by, radius: 200 };
                assert!(!shape.touches(&moved, 100), "{shape:?} from {x},{y} by {by:?}");
                assert!(shape.touches(&moved, 130), "{shape:?} from {x},{y} by {by:?}");
            }
            assert_eq!(shape.push_off(pt(5000, 0), 200, 100), None);
        }
    }
}
