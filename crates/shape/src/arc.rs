use crate::Hit;
use crate::line::{Round, distance, distance_sq, halfway, nearest_on, nearest_points};
use ecad_geom::{Angle, Arc, Nm, Pt, Rect, Vec2, pt, round};
use ecad_poly::angle::{normalized, of, rotated, turned};
use ecad_poly::{Segment, arc_center, arc_points_about, arc_sweep, resized};

/// An arc drawn with a round pen. Angles are in degrees, in file axes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ArcLine {
    pub arc: Arc,
    pub width: Nm,
    pub center: Pt,
    pub radius: f64,
    start_angle: f64,
    sweep: f64,
    bounds: Rect,
}

/// Arcs with a larger radius are measured as two straight lines.
const MAX_RADIUS: f64 = i32::MAX as f64 / 2.0;

/// Arcs that share less than this, in degrees, do not run side by side.
const LEAST_SHARED: f64 = 0.001;

impl ArcLine {
    pub fn new(arc: Arc, width: Nm) -> ArcLine {
        let center = arc_center(arc.start, arc.mid, arc.end);
        let from_center = |p: Pt| {
            Vec2::new((p.x as i64 - center.x as i64) as f64, (p.y as i64 - center.y as i64) as f64)
        };
        let a = from_center(arc.start);
        let mut out = ArcLine {
            arc,
            width,
            center,
            radius: a.dot(a).sqrt(),
            start_angle: normalized(of(a)),
            sweep: arc_sweep(&arc),
            bounds: Rect::of([arc.start, arc.mid, arc.end]),
        };
        if out.radius < MAX_RADIUS {
            let r = round(out.radius);
            let (from, to) = (out.start_angle, out.start_angle + out.sweep);
            let first = (from.min(to) / 90.0).ceil() as i32;
            let last = (from.max(to) / 90.0).floor() as i32;
            for quarter in first..=last {
                let side = match quarter.rem_euclid(4) {
                    0 => pt(r, 0),
                    1 => pt(0, r),
                    2 => pt(-r, 0),
                    _ => pt(0, -r),
                };
                out.bounds.add(center + side);
            }
        }
        out
    }

    /// An arc as KiCad keeps it in a drawing: always clockwise, with its end calculated again
    /// from its centre.
    pub fn drawn(arc: Arc, width: Nm) -> ArcLine {
        let line = ArcLine::new(arc, width);
        if line.is_straight() {
            return line;
        }
        let (start, end) = if line.sweep < 0.0 { (arc.end, arc.start) } else { (arc.start, arc.end) };
        let angle = |p: Pt| of(p.vec() - line.center.vec());
        let mut sweep = angle(end) - angle(start);
        if sweep <= 0.0 {
            sweep += 360.0;
        }
        ArcLine::around(line.center, start, Angle(sweep), width)
    }

    /// The arc that starts at `start` and turns by `sweep` around `center`, clockwise on screen
    /// when positive.
    pub fn around(center: Pt, start: Pt, sweep: Angle, width: Nm) -> ArcLine {
        let from = start.vec() - center.vec();
        let at = |a: f64| (turned(from, a) + center.vec()).round();
        ArcLine::new(Arc { start, mid: at(-sweep.0 / 2.0), end: at(-sweep.0) }, width)
    }

    /// Signed, 360 degrees for a circle and 0 for a straight line.
    pub fn sweep(&self) -> Angle {
        Angle(self.sweep)
    }

    /// The same arc from its other end. The centre and the radius are not calculated again, as
    /// that could move them by a nanometre.
    pub fn reversed(&self) -> ArcLine {
        let Arc { start, mid, end } = self.arc;
        ArcLine {
            arc: Arc { start: end, mid, end: start },
            start_angle: normalized(of(end.vec() - self.center.vec())),
            sweep: if self.sweep == 360.0 { 360.0 } else { -self.sweep },
            ..*self
        }
    }

    /// The part from one of its points to another one further on.
    pub fn part(&self, start: Pt, end: Pt) -> ArcLine {
        let angle = |p: Pt| of(p.vec() - self.center.vec());
        let forward = normalized(angle(end) - angle(start));
        let sweep = if self.sweep < 0.0 { forward - 360.0 } else { forward };
        let mid = (turned(start.vec() - self.center.vec(), -sweep / 2.0) + self.center.vec()).round();
        ArcLine::new(Arc { start, mid, end }, self.width)
    }

    /// The parts of two arcs around nearly the same centre that run side by side, without widths.
    pub fn side_by_side(&self, other: &ArcLine) -> Option<[ArcLine; 2]> {
        let largest = self.radius.max(other.radius);
        let is_alike = (self.radius - other.radius).abs() <= largest * 0.5
            && self.center.distance(other.center) <= largest * 0.5;
        if !is_alike || self.is_straight() || other.is_straight() {
            return None;
        }
        // Each from the end where it starts if it turns in the positive direction.
        let start = |a: &ArcLine| if a.sweep < 0.0 { a.start_angle + a.sweep } else { a.start_angle };
        let from = start(self);
        let ahead = normalized(start(other) - from);
        let spans = [ahead, ahead - 360.0].map(|s| (s.max(0.0), (s + other.sweep.abs()).min(self.sweep.abs())));
        let (low, high) = spans.into_iter().max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))?;
        if high - low <= LEAST_SHARED {
            return None;
        }
        let part = |a: &ArcLine| {
            let (at, sweep) = if a.sweep < 0.0 { (from + high, low - high) } else { (from + low, high - low) };
            let (sin, cos) = at.to_radians().sin_cos();
            let start = a.center + pt(round(a.radius * cos), round(a.radius * sin));
            ArcLine::around(a.center, start, Angle(sweep), 0)
        };
        let parts = [part(self), part(other)];
        parts.iter().all(|p| p.length() >= 1.0).then_some(parts)
    }

    /// Where the endless line through two points crosses it.
    pub fn cross_line(&self, line: &Segment) -> impl Iterator<Item = Pt> + '_ {
        let all = (line.a != line.b).then(|| self.round().cross_line(line));
        all.into_iter().flatten().flatten().filter(|&p| self.faces(p))
    }

    /// Points on the arc, ends included.
    pub fn points(&self, max_error: Nm) -> Vec<Pt> {
        arc_points_about(&self.arc, self.center, self.radius, self.width, max_error)
    }

    /// Whether the three points are so nearly on a line that KiCad takes the arc for one.
    pub fn is_straight(&self) -> bool {
        self.sweep == 0.0
    }

    pub fn bounds(&self) -> Rect {
        if self.width == 0 {
            return self.bounds;
        }
        self.bounds.grown(round(self.width as f64 / 2.0) + 1)
    }

    pub(crate) fn round(&self) -> Round {
        Round { center: self.center, radius: self.radius as i32 }
    }

    /// Whether the direction from the centre to a point lies within the arc.
    fn faces(&self, p: Pt) -> bool {
        let phi = normalized(of(p.vec() - self.center.vec()));
        let (from, to) = (self.start_angle, self.start_angle + self.sweep);
        if self.sweep >= 0.0 {
            let phi = if phi < from { phi + 360.0 } else { phi };
            phi <= to
        } else {
            let phi = if phi > from { phi - 360.0 } else { phi };
            phi >= to
        }
    }

    /// Whether a bare arc that is almost closed counts as a full circle.
    pub(crate) fn acts_as_circle(&self, clearance: Nm) -> bool {
        let gap = distance_sq(self.arc.start, self.arc.end);
        self.width == 0 && self.sweep > 180.0 && gap < (clearance as i64).pow(2)
    }

    pub fn hit_point(&self, p: Pt, clearance: Nm) -> Option<Hit> {
        let limit = clearance as i64 + (self.width / 2) as i64;
        let near = self.bounds().grown(limit as Nm);
        if !near.contains(p) {
            return None;
        }
        let hit = |distance: i64, at: Pt| {
            let distance = (distance - (self.width / 2) as i64).max(0) as Nm;
            Some(Hit { distance, at })
        };
        let Arc { start, mid, end } = self.arc;
        if self.radius >= MAX_RADIUS {
            let halves = [Segment { a: start, b: mid }, Segment { a: mid, b: end }];
            let [d1, d2] = halves.map(|s| s.distance_to(p) as i64);
            let at = halves[(d1 > d2) as usize].nearest(p);
            return if d1.min(d2) <= limit { hit(d1.min(d2), at) } else { None };
        }
        let center = self.center.vec();
        let mut nearest = nearest_on(center, self.radius.trunc(), p.vec());
        let mut d = round((nearest - p.vec()).length()) as i64;
        let angle = of(p.vec() - center);
        if d == 0 {
            let to_center = (distance_sq(p, self.center) as f64).sqrt();
            d = round(self.radius - to_center) as i64;
            nearest = turned(Vec2::new(self.radius.trunc(), 0.0), -angle) + center;
        }
        let mut at = pt(nearest.x as i32, nearest.y as i32);
        if start != end {
            let end_angle = normalized(of(end.vec() - center));
            let p_angle = normalized(normalized(angle) - self.start_angle);
            let end_angle = normalized(end_angle - self.start_angle);
            let beyond = if self.sweep > 0.0 { p_angle > end_angle } else { p_angle < end_angle };
            if beyond {
                let (to_start, to_end) = (distance(p, start), distance(p, end));
                (d, at) = if to_start < to_end { (to_start, start) } else { (to_end, end) };
            }
        }
        if d <= limit { hit(d, at) } else { None }
    }

    pub fn hit_line(&self, s: &Segment, clearance: Nm) -> Option<Hit> {
        if self.radius >= MAX_RADIUS {
            return self.hit_line_flat(s, clearance);
        }
        let circle = self.round();
        if self.acts_as_circle(clearance) {
            let inner = (self.radius - clearance as f64) as i64;
            let within = |p| distance_sq(p, self.center) < inner * inner;
            if within(s.a) && within(s.b) {
                return None;
            }
            return crate::round_line(&circle, s, clearance);
        }
        let near = [
            s.nearest(self.center),
            s.nearest(self.arc.start),
            s.nearest(self.arc.end),
            s.a,
            s.b,
        ];
        let mut best: Option<Hit> = None;
        for p in circle.cross(s).chain(near) {
            if let Some(hit) = self.hit_point(p, clearance)
                && best.is_none_or(|b| hit.distance < b.distance)
            {
                best = Some(hit);
                if hit.distance == 0 {
                    break;
                }
            }
        }
        best
    }

    /// For an arc so flat that its circle does not fit the coordinates.
    fn hit_line_flat(&self, s: &Segment, clearance: Nm) -> Option<Hit> {
        let Arc { start, mid, end } = self.arc;
        let chords = [Segment { a: start, b: mid }, Segment { a: mid, b: end }];
        let near = chords.map(|c| nearest_points(&c, s));
        let (at, _, d) = if near[1].2 < near[0].2 { near[1] } else { near[0] };
        let longest = chords.iter().map(|c| distance_sq(c.a, c.b)).max().unwrap_or(0);
        let half_sq = longest as f64 / 4.0;
        let to_center = (self.radius * self.radius - half_sq).max(0.0).sqrt();
        let bulge = half_sq / (self.radius + to_center);
        let extra = bulge.ceil() as i64 + (self.width / 2) as i64;
        let limit = clearance as i64 + extra;
        let distance = (round((d as f64).sqrt()) as i64 - extra).max(0) as Nm;
        (d <= limit * limit).then_some(Hit { distance, at })
    }

    /// The point in the middle of the pen stroke that is nearest to another one. Next to an end it
    /// is that end.
    pub fn nearest(&self, p: Pt) -> Pt {
        let Arc { start, end, .. } = self.arc;
        let on_circle = self.round().nearest(p);
        let is_near = |end: &Pt| distance_sq(on_circle, *end) <= 8;
        match [start, end].into_iter().find(is_near) {
            Some(end) => end,
            None if self.faces(on_circle) => on_circle,
            None if distance_sq(p, start) <= distance_sq(p, end) => start,
            None => end,
        }
    }

    /// The nearest point in the middle of the pen stroke.
    pub(crate) fn nearest_on_line(&self, p: Pt) -> Pt {
        let on_circle = Some(self.round().nearest(p)).filter(|&q| self.faces(q));
        let all = [Some(self.arc.start), Some(self.arc.end), on_circle].into_iter().flatten();
        all.min_by_key(|&q| distance_sq(p, q)).unwrap_or(self.arc.start)
    }

    /// The point on this arc's edge nearest to a circle, the point on the circle, and their
    /// squared distance.
    pub(crate) fn nearest_to_round(&self, other: &Round) -> (Pt, Pt, i64) {
        if self.center == other.center && self.radius == other.radius as f64 {
            return (self.arc.start, self.arc.start, 0);
        }
        let own = self.round();
        if let Some(p) = own.cross_round(other).find(|&p| self.faces(p)) {
            return (p, p, 0);
        }
        let mut best = (pt(0, 0), pt(0, 0), i64::MAX);
        for p in [self.arc.start, self.arc.end, own.nearest(other.center)] {
            if self.faces(p) {
                closer(&mut best, p, other.nearest(p));
            }
        }
        let (a, b, d) = best;
        let half = self.width / 2;
        let a = a + resized(b - a, half);
        (a, b, if d < (half as i64).pow(2) { 0 } else { distance_sq(a, b) })
    }

    /// The same for a straight line.
    pub(crate) fn nearest_to_line(&self, s: &Segment) -> (Pt, Pt, i64) {
        let circle = self.round();
        if let Some(p) = circle.cross(s).find(|&p| self.faces(p)) {
            return (p, p, 0);
        }
        let mut best = (pt(0, 0), pt(0, 0), i64::MAX);
        for p in [s.a, s.b] {
            if self.faces(p) {
                closer(&mut best, circle.nearest(p), p);
            }
        }
        for p in [self.arc.start, self.arc.end] {
            closer(&mut best, p, s.nearest(p));
        }
        let p = s.nearest(self.center);
        if self.faces(p) {
            closer(&mut best, circle.nearest(p), p);
        }
        let (a, b, d) = best;
        let half = self.width / 2;
        if d < (half as i64).pow(2) {
            return (b, b, 0);
        }
        let a = a + resized(b - a, half);
        (a, b, distance_sq(a, b))
    }

    /// The points of two arcs that are nearest to each other, and their squared distance.
    pub fn nearest_to_arc(&self, other: &ArcLine) -> (Pt, Pt, i64) {
        let (half1, half2) = (self.width / 2, other.width / 2);
        let less_widths = |(a, b, d): (Pt, Pt, i64)| {
            let a = a + resized(b - a, half1);
            let b = b + resized(a - b, half2);
            let touch = d < (half1 as i64 + half2 as i64).pow(2);
            (a, b, if touch { 0 } else { distance_sq(a, b) })
        };
        let near = round(self.radius.min(other.radius) / 1000.0) as i64;
        let same_center = distance_sq(self.center, other.center) < near * near;
        let ends = [self.arc.start, self.arc.end];
        let other_ends = [other.arc.start, other.arc.end];
        let (circle1, circle2) = (self.round(), other.round());

        let mut best = (pt(0, 0), pt(0, 0), i64::MAX);
        for a in ends {
            for b in other_ends {
                closer(&mut best, a, b);
                if best.2 == 0 {
                    return best;
                }
            }
        }
        // KiCad does not compare these with the best so far.
        for a in ends.into_iter().filter(|&p| other.faces(p)) {
            let b = circle2.nearest(a);
            best = (a, b, distance_sq(a, b));
            if best.2 == 0 {
                return best;
            }
            if same_center {
                return less_widths(best);
            }
        }
        for b in other_ends.into_iter().filter(|&p| self.faces(p)) {
            let a = circle1.nearest(b);
            best = (a, b, distance_sq(a, b));
            if best.2 == 0 {
                return best;
            }
            if same_center {
                return less_widths(best);
            }
        }
        if same_center {
            return best;
        }
        let both = |&p: &Pt| self.faces(p) && other.faces(p);
        if let Some(p) = circle1.cross_round(&circle2).find(both) {
            return (p, p, 0);
        }
        let (r1, r2) = (self.radius, other.radius);
        let between = distance_sq(self.center, other.center) as f64;
        let contained = between < (r1 - r2) * (r1 - r2);
        let p1 = if contained && r1 <= r2 {
            circle1.furthest(other.center)
        } else {
            circle1.nearest(other.center)
        };
        let p2 = if contained && r1 > r2 {
            circle2.furthest(self.center)
        } else {
            circle2.nearest(self.center)
        };
        match (self.faces(p1), other.faces(p2)) {
            (true, true) => closer(&mut best, p1, p2),
            (false, true) => ends.into_iter().for_each(|a| closer(&mut best, a, p2)),
            (true, false) => other_ends.into_iter().for_each(|b| closer(&mut best, p1, b)),
            _ => {}
        }
        less_widths(best)
    }

    /// Turned around the origin, then moved.
    pub fn placed(&self, turn: Angle, by: Pt) -> ArcLine {
        let at = |p: Pt| rotated(p, turn.0) + by;
        let Arc { start, mid, end } = self.arc;
        ArcLine::new(Arc { start: at(start), mid: at(mid), end: at(end) }, self.width)
    }

    /// The length of the middle line.
    pub fn length(&self) -> f64 {
        if self.is_straight() {
            return distance(self.arc.start, self.arc.end) as f64;
        }
        (self.radius * self.sweep.to_radians()).abs()
    }
}

fn closer(best: &mut (Pt, Pt, i64), a: Pt, b: Pt) {
    let d = distance_sq(a, b);
    if d < best.2 {
        *best = (a, b, d);
    }
}

/// What KiCad reports for the nearest points of an arc and something else.
pub(crate) fn between((a, b, d): (Pt, Pt, i64), clearance: Nm) -> Option<Hit> {
    let hit = d == 0 || d < (clearance as i64).pow(2);
    hit.then(|| Hit { distance: round((d as f64).sqrt()), at: halfway(a, b) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter of a circle or less, from the right downwards.
    fn arc(radius: f64, degrees: f64) -> ArcLine {
        let at = |angle: f64| {
            let (sin, cos) = angle.to_radians().sin_cos();
            pt(round(radius * cos), round(radius * sin))
        };
        ArcLine::new(Arc { start: at(0.0), mid: at(degrees / 2.0), end: at(degrees) }, 0)
    }

    #[test]
    fn nearly_straight_arcs_have_centres_far_apart() {
        let bent = |y: Nm, by: Nm| {
            ArcLine::new(Arc { start: pt(0, y), mid: pt(5_000_000, y + by), end: pt(10_000_000, y) }, 200)
        };
        let (a, b) = (bent(0, 1), bent(1_000_000, -1));
        assert_eq!(distance_sq(a.center, b.center), i64::MAX);
        let (_, _, near) = a.nearest_to_arc(&b);
        // Coordinates end at 2.1 m, so the centres are nearer than they should be, as in KiCad.
        assert!((near.isqrt() - 999_800).abs() < 10_000, "{near}");
    }

    #[test]
    fn arcs_around_one_centre_run_side_by_side() {
        let (outer, inner) = (arc(1e7, 90.0), arc(9e6, 45.0));
        let [own, other] = outer.side_by_side(&inner).unwrap();
        assert!((own.sweep.abs() - 45.0).abs() < 1e-3 && (other.sweep.abs() - 45.0).abs() < 1e-3);
        assert!((own.length() - 45f64.to_radians() * 1e7).abs() < 2.0);
        // Too different in size.
        assert!(outer.side_by_side(&arc(4e6, 90.0)).is_none());
    }

    #[test]
    fn parts_of_arcs_keep_their_direction() {
        let whole = arc(1e7, 90.0);
        let back = ArcLine::new(Arc { start: whole.arc.end, mid: whole.arc.mid, end: whole.arc.start }, 0);
        for arc in [whole, back] {
            let part = arc.part(arc.arc.start, arc.arc.mid);
            assert!((part.sweep - arc.sweep / 2.0).abs() < 1e-3, "{part:?}");
        }
    }
}
