//! A line as its corners, so that parts of it can be moved. A rounded corner is kept as the corner
//! that it rounds, and gets its arc back in the end.

use crate::chain::Chain;
use crate::circle::minor_arc;
use crate::seg::{Line as _, between, cross, distance, perpendicular, seg};
use ecad_geom::{Arc, Nm, Pt, Vec2, pt};
use ecad_poly::Segment;
use ecad_shape::ArcLine;

/// How far a point may be from where it should be, after all the rounding.
const OFF: Nm = 3;
/// Degrees that a straight part may be off and still run into an arc.
const BEND: f64 = 2.0;
/// Arcs that turn more degrees have no useful corner. They are never changed.
const LARGEST: f64 = 150.0;

/// The arc of a corner, and the corner that it was made for.
#[derive(Clone, Copy, Debug)]
struct Round {
    arc: ArcLine,
    corner: Pt,
}

#[derive(Clone, Debug, Default)]
pub struct Bent {
    points: Vec<Pt>,
    rounds: Vec<Option<Round>>,
    /// Sides that are arcs that can't be changed.
    stiff: Vec<Option<ArcLine>>,
}

#[derive(Clone, Copy)]
struct Piece {
    ends: Segment,
    arc: Option<ArcLine>,
}

fn unit(from: Pt, to: Pt) -> Vec2 {
    let v = to.vec() - from.vec();
    let long = v.length();
    if long > 0.0 { v.scaled(1.0 / long) } else { v }
}

fn shifted(arc: &ArcLine, by: Pt) -> ArcLine {
    let Arc { start, mid, end } = arc.arc;
    if by == pt(0, 0) {
        return *arc;
    }
    ArcLine::new(Arc { start: start + by, mid: mid + by, end: end + by }, arc.width)
}

impl Piece {
    fn all(chain: &Chain) -> Vec<Piece> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < chain.sides() {
            if !chain.is_arc_side(i) {
                out.push(Piece { ends: chain.side(i), arc: None });
                i += 1;
                continue;
            }
            let next = chain.next_shape(i).unwrap_or(chain.sides());
            let ends = seg(chain.points()[i], chain.points()[next]);
            let arc = chain.arc_at(i).copied().filter(|a| a.sweep().0.abs() > BEND);
            out.push(Piece { ends, arc });
            i = next;
        }
        out
    }

    /// A line in the direction in which the piece starts or ends.
    fn tangent(&self, at_end: bool) -> Segment {
        let Some(arc) = &self.arc else { return self.ends };
        let p = if at_end { self.ends.b } else { self.ends.a };
        let across = perpendicular(p - arc.center);
        // Forwards.
        let runs = if at_end { self.ends.a } else { self.ends.b };
        let ahead = if at_end { p - runs } else { runs - p };
        let is_ahead = ahead.vec().dot(across.vec()) > 0.0;
        seg(p, p + if is_ahead { across } else { pt(-across.x, -across.y) })
    }

    fn is_stiff(&self) -> bool {
        self.arc.is_some_and(|a| a.sweep().0.abs() > LARGEST)
    }

    /// Whether two pieces run on without a corner, where one of them is an arc.
    fn runs_into(&self, next: &Piece) -> bool {
        if (self.arc.is_none() && next.arc.is_none()) || self.is_stiff() || next.is_stiff() {
            return false;
        }
        let [u, v] = [self.tangent(true), next.tangent(false)].map(|s| unit(s.a, s.b));
        u.dot(v) > 0.0 && u.cross(v).abs() < BEND.to_radians().sin()
    }
}

impl Bent {
    pub fn of(chain: &Chain) -> Bent {
        let mut out = Bent::default();
        if chain.is_empty() {
            return out;
        }
        let pieces = Piece::all(chain);
        out.put(chain.first(), None);
        for (i, piece) in pieces.iter().enumerate() {
            let runs_from = i.checked_sub(1).map(|p| &pieces[p]).filter(|p| p.runs_into(piece));
            let runs_to = pieces.get(i + 1).filter(|n| piece.runs_into(n));
            if let Some(arc) = piece.arc {
                if piece.is_stiff() {
                    out.put(piece.ends.b, None);
                    let side = out.stiff.len() - 2;
                    out.stiff[side] = Some(arc);
                    continue;
                }
                let line = |other: Option<&Piece>, at_end| match other {
                    Some(p) if p.arc.is_none() => p.ends,
                    _ => piece.tangent(at_end),
                };
                let corner = line(runs_from, false).lines_meet(&line(runs_to, true));
                if let Some(corner) = corner {
                    out.put(corner, Some(Round { arc, corner }));
                }
            }
            if runs_to.is_none() {
                out.put(piece.ends.b, None);
            }
        }
        out.straighten();
        out
    }

    fn put(&mut self, p: Pt, round: Option<Round>) {
        self.points.push(p);
        self.rounds.push(round);
        self.stiff.push(None);
    }

    /// Leaves out corners that don't turn.
    fn straighten(&mut self) {
        let mut i = 1;
        while i + 1 < self.points.len() {
            let [a, b, c] = [i - 1, i, i + 1].map(|i| self.points[i]);
            let is_free = self.stiff[i - 1].is_none() && self.stiff[i].is_none();
            if is_free && self.rounds[i].is_none() && is_straight(a, b, c) {
                self.points.remove(i);
                self.rounds.remove(i);
                self.stiff.remove(i);
            } else {
                i += 1;
            }
        }
    }

    pub fn points(&self) -> &[Pt] {
        &self.points
    }

    pub fn sides(&self) -> usize {
        self.points.len().saturating_sub(1)
    }

    pub fn side(&self, i: usize) -> Segment {
        seg(self.points[i], self.points[i + 1])
    }

    pub fn is_stiff(&self, side: usize) -> bool {
        self.stiff[side].is_some()
    }

    /// Adds a corner on a side.
    pub fn split(&mut self, side: usize, p: Pt) {
        self.points.insert(side + 1, p);
        self.rounds.insert(side + 1, None);
        self.stiff.insert(side + 1, None);
    }

    /// The side that a track is a part of.
    pub fn side_with(&self, track: &Segment) -> Option<usize> {
        let sides = (0..self.sides()).filter(|&i| !self.is_stiff(i));
        let off = |i: &usize| {
            let side = self.side(*i);
            side.distance_sq_to(track.a).max(side.distance_sq_to(track.b))
        };
        let near = sides.map(|i| (off(&i), i)).min()?;
        (near.0 <= (4 * OFF * OFF) as i64).then_some(near.1)
    }

    /// The corner that an arc rounds.
    pub fn corner_with(&self, arc: &Arc) -> Option<usize> {
        let is_it = |r: &Round| {
            let own = r.arc.arc;
            (own.start == arc.start && own.end == arc.end)
                || (own.start == arc.end && own.end == arc.start)
        };
        self.rounds.iter().position(|r| r.as_ref().is_some_and(is_it))
    }

    /// The same line along other corners. New ones are rounded like the nearest one was that
    /// turned to the same side.
    pub fn along(&self, points: &[Pt]) -> Bent {
        let side = |p: &[Pt], i: usize| cross(between(p[i - 1], p[i]), between(p[i], p[i + 1])) > 0;
        let old: Vec<(usize, bool)> =
            (1..self.sides()).map(|i| (i, side(&self.points, i))).collect();
        let has_rounds = self.rounds.iter().any(Option::is_some);
        let round_at = |i: usize| {
            if !has_rounds || i == 0 || i + 1 >= points.len() {
                return None;
            }
            let turns = side(points, i);
            let far = |j: usize| distance(self.points[j], points[i]);
            let nearest = old.iter().min_by_key(|o| (far(o.0) > OFF && o.1 != turns, far(o.0)))?;
            self.rounds[nearest.0]
        };
        let stiff_from = |i: usize| {
            let next = *points.get(i + 1)?;
            let sides = (0..self.sides()).filter_map(|j| Some((j, self.stiff[j]?)));
            let mut same = sides.filter(|(j, _)| {
                let s = self.side(*j);
                s.b - s.a == next - points[i]
            });
            same.next().map(|(j, arc)| shifted(&arc, points[i] - self.points[j]))
        };
        Bent {
            points: points.to_vec(),
            rounds: (0..points.len()).map(round_at).collect(),
            stiff: (0..points.len()).map(stiff_from).collect(),
        }
    }

    /// The line with its rounded corners, for tracks of some width.
    pub fn chain(&self, width: Nm) -> Chain {
        let p = &self.points;
        let n = p.len();
        if self.rounds.iter().all(Option::is_none) && self.stiff.iter().all(Option::is_none) {
            return p.iter().copied().collect();
        }
        // How far from each corner its arc begins.
        let tangent = |i: usize| -> f64 {
            let Some(round) = &self.rounds[i] else { return 0.0 };
            let (u, v) = (unit(p[i - 1], p[i]), unit(p[i], p[i + 1]));
            let turn = u.cross(v).abs().atan2(u.dot(v));
            if turn < 1e-3 { 0.0 } else { round.arc.radius * (turn / 2.0).tan() }
        };
        let far: Vec<f64> = (0..n).map(tangent).collect();
        let width = width as f64;
        let mut part = vec![1.0f64; n];
        for i in 0..n.saturating_sub(1) {
            let (wanted, room) = (far[i] + far[i + 1], (p[i + 1] - p[i]).vec().length());
            if wanted > room + OFF as f64 {
                // An arc right at the end would hide in a pad or a via.
                let is_end = i == 0 || i + 2 == n;
                let room = if is_end { (room - width).max(0.0) } else { room };
                let fits = room / wanted;
                part[i] = part[i].min(fits);
                part[i + 1] = part[i + 1].min(fits);
            }
        }
        let mut out = Chain::from([p[0]]);
        for i in 0..n {
            match &self.rounds[i] {
                // One that is tighter than the line is wide is no use.
                Some(round)
                    if far[i] > 1000.0
                        && (part[i] == 1.0 || round.arc.radius * part[i] > width) =>
                {
                    let arc = round.fitted(p[i - 1], p[i], p[i + 1], far[i], part[i]);
                    let Arc { start, mid, end } = arc.arc;
                    // Without tiny pieces to the arc before, or to the end.
                    let before = out.last();
                    let start = if distance(before, start) <= OFF { before } else { start };
                    let next = p[i + 1];
                    let end = if distance(next, end) <= OFF { next } else { end };
                    if (start, end) == (arc.arc.start, arc.arc.end) {
                        out.push_arc(&arc);
                    } else {
                        out.push_arc(&ArcLine::new(Arc { start, mid, end }, arc.width));
                    }
                }
                _ => out.push(p[i]),
            }
            if let Some(arc) = &self.stiff[i] {
                out.push_arc(arc);
            }
        }
        out
    }
}

impl Round {
    /// The arc for a corner that may have moved. It starts `far` before the corner, or a part of
    /// that if there is not enough room.
    fn fitted(&self, a: Pt, corner: Pt, b: Pt, far: f64, part: f64) -> ArcLine {
        let (u, v) = (unit(a, corner), unit(corner, b));
        if part > 0.999 {
            let old = shifted(&self.arc, corner - self.corner);
            let is_on = |p: Pt, q: Pt| distance(p, q) <= OFF;
            let (start, end) = (corner.vec() - u.scaled(far), corner.vec() + v.scaled(far));
            if is_on(start.round(), old.arc.start) && is_on(end.round(), old.arc.end) {
                return old;
            }
        }
        let far = far * part;
        let start = (corner.vec() - u.scaled(far)).round();
        let end = (corner.vec() + v.scaled(far)).round();
        let inside = if u.cross(v) > 0.0 { 1.0 } else { -1.0 };
        let across = Vec2::new(-u.y * inside, u.x * inside);
        let center = (start.vec() + across.scaled(self.arc.radius * part)).round();
        minor_arc(start, end, center, self.arc.width)
    }
}

/// Whether the way from `a` to `c` does not turn at `b`.
pub fn is_straight(a: Pt, b: Pt, c: Pt) -> bool {
    let (u, v) = (between(a, b), between(b, c));
    if a == b || b == c {
        return true;
    }
    seg(a, c).line_distance(b) <= 1 && crate::seg::dot(u, v) > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const MM: Nm = 1_000_000;

    fn rounded(points: &[(Nm, Nm)], radius: Nm) -> Chain {
        let points: Vec<Pt> = points.iter().map(|&(x, y)| pt(x * MM, y * MM)).collect();
        // Any arc does as a model. It is made to fit.
        let arc = ArcLine::new(
            Arc { start: pt(radius, 0), mid: pt(0, radius), end: pt(-radius, 0) },
            100,
        );
        let round = Some(Round { arc, corner: pt(0, 0) });
        let n = points.len();
        let is_corner = |i: usize| i > 0 && i + 1 < n;
        let rounds = (0..n).map(|i| round.filter(|_| is_corner(i))).collect();
        Bent { points, rounds, stiff: vec![None; n] }.chain(0)
    }

    #[test]
    fn arcs_become_corners_and_come_back() {
        let points = [(0, 0), (10, 0), (15, 5), (15, 20), (0, 20)];
        let chain = rounded(&points, 2 * MM);
        assert_eq!(chain.arcs().len(), 3);
        let bent = Bent::of(&chain);
        assert_eq!(bent.points().len(), 5);
        for (p, &(x, y)) in bent.points().iter().zip(&points) {
            assert!(distance(*p, pt(x * MM, y * MM)) <= OFF, "{p:?}");
        }
        assert!(bent.chain(0) == chain);
        // The same corners in another place have the same arcs there.
        let by = pt(MM, -3 * MM);
        let moved: Vec<Pt> = bent.points().iter().map(|&p| p + by).collect();
        let moved = bent.along(&moved).chain(0);
        for (a, b) in moved.arcs().iter().zip(chain.arcs()) {
            assert_eq!(a.arc.start, b.arc.start + by);
            assert_eq!(a.arc.mid, b.arc.mid + by);
        }
    }

    #[test]
    fn arcs_get_smaller_without_room() {
        let chain = rounded(&[(0, 0), (10, 0), (10, 1), (20, 1)], 3 * MM);
        assert_eq!(chain.arcs().len(), 2);
        assert_eq!((chain.first(), chain.last()), (pt(0, 0), pt(20 * MM, MM)));
        let radius = chain.arcs()[0].radius / MM as f64;
        assert!((radius - 0.5).abs() < 0.01, "{radius}");
        // They touch, so only the straight parts at the ends are left.
        assert_eq!(chain.shapes(), 4);
    }

    #[test]
    fn half_circles_stay() {
        let arc = ArcLine::new(
            Arc { start: pt(MM, 0), mid: pt(2 * MM, MM), end: pt(MM, 2 * MM) },
            100,
        );
        let mut chain = Chain::from([pt(0, 0), pt(MM, 0)]);
        chain.push_arc(&arc);
        chain.push(pt(0, 2 * MM));
        let bent = Bent::of(&chain);
        assert_eq!(bent.points().len(), 4);
        assert!(bent.is_stiff(1) && !bent.is_stiff(0));
        assert!(bent.chain(0) == chain);
    }
}
