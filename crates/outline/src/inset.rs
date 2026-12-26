//! A smaller edge, everywhere this far within another one.

use crate::fit::{circle, closed};
use crate::path::{Path, Piece};
use ecad_geom::{Arc, MM, Nm, Pt, Vec2};
use ecad_poly::{Corners, PolySet};

/// How far straight pieces may be off from an arc.
const FINE: Nm = 1000;

/// A line that goes on, by a point and a direction, or the circle of an arc.
#[derive(Clone, Copy)]
enum Track {
    Line(Vec2, Vec2),
    /// With the middle of the arc.
    Circle(Vec2, f64, Vec2),
}

/// `None` if nothing is left. Straight pieces stay straight and arcs keep their centres. Only where
/// pieces vanish or a corner cannot stay sharp is the edge drawn anew around what is left.
pub(crate) fn inset(path: &Path, gap: Nm) -> Option<Path> {
    if let [Piece::Circle(c, r)] = path.0[..] {
        return (r > gap).then(|| Path::circle(c, r - gap));
    }
    let mut area = PolySet::from(path.ring_within(FINE));
    area.inflate(-gap, Corners::RoundAcute, FINE);
    let sizes = |a: &PolySet| a.polygons.iter().map(|p| p.area().abs()).collect::<Vec<_>>();
    let largest = area.polygons.iter().max_by(|a, b| a.area().abs().total_cmp(&b.area().abs()))?;
    if let Some(exact) = moved(path, f64::from(gap)) {
        let mut off = PolySet::from(exact.ring_within(FINE));
        off.xor(&area);
        // The two may differ by what the arcs are off.
        let around: f64 = path.ring_within(FINE).windows(2).map(|w| w[0].distance(w[1])).sum();
        if sizes(&off).iter().sum::<f64>() < around * 3.0 * f64::from(FINE) {
            return Some(exact);
        }
    }
    Some(Path(closed(&largest.outline)))
}

/// Moves each piece by itself and lets neighbours meet again.
fn moved(path: &Path, gap: f64) -> Option<Path> {
    // To the inside, seen along the way.
    let ring = path.ring_within(FINE);
    let inward = ecad_poly::ring_area(&ring).signum();
    let left = |v: Vec2| Vec2::new(-v.y, v.x).scaled(inward / v.length());
    let track = |p: &Piece| match p {
        Piece::Line(a, b) => {
            let way = b.vec() - a.vec();
            Some(Track::Line(a.vec() + left(way).scaled(gap), way.scaled(1.0 / way.length())))
        }
        Piece::Arc(a) => {
            let (s, m, e) = (a.start.vec(), a.mid.vec(), a.end.vec());
            let (c, r) = circle(s, m, e)?;
            // Whether the centre is on the inner side.
            let is_round = (m - s).cross(e - s) * inward > 0.0;
            let new = if is_round { r - gap } else { r + gap };
            (new > 1000.0).then(|| Track::Circle(c, new, c + (m - c).scaled(new / r)))
        }
        Piece::Circle(..) => None,
    };
    let tracks: Vec<Track> = path.0.iter().map(track).collect::<Option<_>>()?;
    let n = tracks.len();
    let start = |i: usize| match path.0[i] {
        Piece::Line(a, _) => a,
        Piece::Arc(a) => a.start,
        Piece::Circle(c, _) => c,
    };
    // The corner before each piece.
    let corner = |i: usize| -> Option<Pt> {
        let (a, b, old) = (tracks[(i + n - 1) % n], tracks[i], start(i).vec());
        let (p, q) = (foot(a, old), foot(b, old));
        // One goes over into the other.
        if (p - q).length() < 100.0 {
            return Some((p + q).scaled(0.5).round());
        }
        let near = |all: Vec<Vec2>| {
            all.into_iter().min_by(|x, y| (*x - old).length().total_cmp(&(*y - old).length()))
        };
        let new = near(meet(a, b))?;
        ((new - old).length() < 2.0 * gap + f64::from(MM / 100)).then(|| new.round())
    };
    let corners: Vec<Pt> = (0..n).map(corner).collect::<Option<_>>()?;
    let piece = |(i, t): (usize, &Track)| {
        let (start, end) = (corners[i], corners[(i + 1) % n]);
        match t {
            Track::Line(..) => Piece::Line(start, end),
            Track::Circle(_, _, mid) => Piece::Arc(Arc { start, mid: mid.round(), end }),
        }
    };
    Some(Path(tracks.iter().enumerate().map(piece).collect()))
}

/// The nearest place on a track.
fn foot(t: Track, p: Vec2) -> Vec2 {
    match t {
        Track::Line(a, way) => a + way.scaled((p - a).dot(way)),
        Track::Circle(c, r, _) => c + (p - c).scaled(r / (p - c).length().max(1.0)),
    }
}

/// Where two tracks meet.
fn meet(a: Track, b: Track) -> Vec<Vec2> {
    match (a, b) {
        (Track::Line(p, u), Track::Line(q, v)) => {
            let d = u.cross(v);
            if d.abs() < 1e-6 { Vec::new() } else { vec![p + u.scaled((q - p).cross(v) / d)] }
        }
        (Track::Line(p, u), Track::Circle(c, r, _)) | (Track::Circle(c, r, _), Track::Line(p, u)) => {
            let foot = p + u.scaled((c - p).dot(u));
            let left = r * r - (foot - c).dot(foot - c);
            if left < 0.0 {
                return Vec::new();
            }
            vec![foot + u.scaled(left.sqrt()), foot - u.scaled(left.sqrt())]
        }
        (Track::Circle(c, r, _), Track::Circle(d, s, _)) => {
            let way = d - c;
            let far = way.length();
            let along = (far * far + r * r - s * s) / (2.0 * far);
            let left = r * r - along * along;
            if far < 1.0 || left < 0.0 {
                return Vec::new();
            }
            let u = way.scaled(1.0 / far);
            let side = Vec2::new(-u.y, u.x).scaled(left.sqrt());
            let foot = c + u.scaled(along);
            vec![foot + side, foot - side]
        }
    }
}
