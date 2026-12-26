//! The shapes that make a track longer. They are given by their corners beside a straight line,
//! where `x` runs along it.

use super::Corners;
use super::room::{Base, Side};
use crate::chain::Chain;
use ecad_geom::{Arc, Nm, Vec2};
use ecad_shape::ArcLine;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, SQRT_2};

/// A part of the line that moves aside.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bump {
    pub from: f64,
    pub to: f64,
    pub side: Side,
    /// It can go no further than this.
    pub room: f64,
}

/// How the corners of a shape are cut.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Turns {
    pub corners: Corners,
    /// Of the middle of a pair.
    pub radius: f64,
}

/// Every straight part has at least this length. The copper before and after a shorter one
/// touches, and KiCad then leaves it out when it measures the way between two pads.
pub fn shortest(width: f64) -> f64 {
    1.05 * width
}

impl Turns {
    /// `share` is how much of what is possible the corners take, up to 1. `off` is how far the
    /// lines of a pair are from their middle.
    pub fn new(corners: Corners, share: f64, space: f64, off: f64, width: f64) -> Turns {
        // Both lines need some length in every part, also the one on the inside.
        let lost = 2.0 * off * (FRAC_PI_4 / 2.0).tan();
        let (least, most) = match corners {
            Corners::Round => (off + width / 2.0, space / 2.0),
            Corners::Chamfered => ((off + width / 2.0) * 0.6, (space - lost) / 2.0),
        };
        let radius = (share * space / 2.0).max(least).min(most);
        // A flat top so short that the corners at its ends touch is better none at all.
        let is_flat = 2.0 * (most - radius) > shortest(width);
        Turns { corners, radius: if is_flat { radius } else { most } }
    }
}

/// The corners of legs across the line, with each bump as high as it can but not higher than
/// `height`. Bumps that touch share a leg.
pub fn accordion(bumps: &[Bump], height: f64) -> Vec<Vec2> {
    let mut way: Vec<Vec2> = Vec::with_capacity(4 * bumps.len());
    let mut level = 0.0;
    for (i, bump) in bumps.iter().enumerate() {
        let y = bump.side.sign() * bump.room.min(height);
        way.extend([Vec2::new(bump.from, level), Vec2::new(bump.from, y)]);
        level = y;
        if bumps.get(i + 1).is_none_or(|next| next.from > bump.to + 1.0) {
            way.extend([Vec2::new(bump.to, y), Vec2::new(bump.to, 0.0)]);
            level = 0.0;
        }
    }
    way
}

/// The corners of a few legs along the line, one above another. `down` of them are on the right
/// side of the line, `up` on the left, and one is on it. `down + up` is even.
pub fn trombone(from: f64, to: f64, down: usize, up: usize, space: f64) -> Vec<Vec2> {
    let level = |i: usize| (i as f64 - down as f64) * space;
    // The legs keep away from those that lead to the first and from the last level.
    let left = if down > 0 { from + space } else { from };
    let right = if up > 0 { to - space } else { to };
    let last = down + up;
    let mut way = Vec::with_capacity(2 * last + 4);
    if down > 0 {
        way.extend([Vec2::new(from, 0.0), Vec2::new(from, level(0))]);
    }
    for i in 0..last {
        let x = if i % 2 == 0 { right } else { left };
        way.extend([Vec2::new(x, level(i)), Vec2::new(x, level(i + 1))]);
    }
    if up > 0 {
        way.extend([Vec2::new(to, level(last)), Vec2::new(to, 0.0)]);
    }
    way
}

/// The corners of teeth with sides at 45 degrees. Each has its flat top in the middle of a bump.
pub fn sawtooth(bumps: &[Bump], flat: f64, height: f64) -> Vec<Vec2> {
    let teeth = bumps.iter().flat_map(|b| {
        let (middle, y) = ((b.from + b.to) / 2.0, b.side.sign() * height);
        let (top, foot) = (flat / 2.0, flat / 2.0 + height);
        [(-foot, 0.0), (-top, y), (top, y), (foot, 0.0)].map(|(x, y)| Vec2::new(middle + x, y))
    });
    teeth.collect()
}

/// By how much a tooth makes the line longer, for its height.
pub const TOOTH: f64 = 2.0 * (SQRT_2 - 1.0);

/// By how much a corner makes the line shorter than its two sides.
pub fn cut(turns: &Turns) -> f64 {
    turns.radius
        * match turns.corners {
            Corners::Round => 2.0 - FRAC_PI_2,
            Corners::Chamfered => 2.0 - SQRT_2,
        }
}

/// How much longer the line gets with these corners in it. Right angles are cut.
pub fn gain(way: &[Vec2], turns: &Turns) -> f64 {
    let (Some(first), Some(last)) = (way.first(), way.last()) else { return 0.0 };
    let long: f64 = way.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    let with_ends = |i: usize| {
        let before = if i == 0 { *first - Vec2::new(1.0, 0.0) } else { way[i - 1] };
        let after = way.get(i + 1).copied().unwrap_or(*last + Vec2::new(1.0, 0.0));
        (before, way[i], after)
    };
    let corners = (0..way.len()).map(with_ends).filter(|&(a, b, c)| is_square(a, b, c)).count();
    long - (last.x - first.x) - corners as f64 * cut(turns)
}

fn is_square(a: Vec2, b: Vec2, c: Vec2) -> bool {
    let (u, v) = (b - a, c - b);
    u.dot(v).abs() < 1e-3 * u.length() * v.length()
}

/// The points of a line beside another one, at the same distance everywhere.
fn beside(way: &[Vec2], off: f64) -> Vec<Vec2> {
    let left = |a: Vec2, b: Vec2| {
        let v = b - a;
        Vec2::new(-v.y, v.x).scaled(1.0 / v.length())
    };
    let shifted = |i: usize| {
        let before = i.checked_sub(1).map(|j| left(way[j], way[i]));
        let after = way.get(i + 1).map(|&next| left(way[i], next));
        let by = match (before, after) {
            (Some(m), Some(n)) => (m + n).scaled(1.0 / (1.0 + m.dot(n))),
            (one, other) => one.or(other).unwrap_or(Vec2::new(0.0, 0.0)),
        };
        way[i] + by.scaled(off)
    };
    (0..way.len()).map(shifted).collect()
}

/// Draws the whole line on the board, `off` to the left of the base.
pub fn draw(base: &Base, way: &[Vec2], off: f64, turns: &Turns, width: Nm) -> Chain {
    let mut all = vec![Vec2::new(0.0, 0.0)];
    all.extend(way);
    all.push(Vec2::new(base.length, 0.0));
    all.dedup_by(|a, b| (*a - *b).length() < 1.0);
    if turns.corners == Corners::Chamfered {
        let old = std::mem::take(&mut all);
        for i in 0..old.len() {
            let is_corner = i > 0 && i + 1 < old.len() && is_square(old[i - 1], old[i], old[i + 1]);
            if !is_corner {
                all.push(old[i]);
                continue;
            }
            let towards =
                |to: Vec2| old[i] + (to - old[i]).scaled(turns.radius / (to - old[i]).length());
            all.extend([towards(old[i - 1]), towards(old[i + 1])]);
        }
        all.dedup_by(|a, b| (*a - *b).length() < 1.0);
    }
    let on_board = |p: Vec2| base.point(p).round();
    let all = beside(&all, off);
    let mut chain = Chain::default();
    for i in 0..all.len() {
        let is_corner = turns.corners == Corners::Round
            && i > 0
            && i + 1 < all.len()
            && is_square(all[i - 1], all[i], all[i + 1]);
        if !is_corner {
            chain.push(on_board(all[i]));
            continue;
        }
        let (u, v) = (all[i] - all[i - 1], all[i + 1] - all[i]);
        let (u, v) = (u.scaled(1.0 / u.length()), v.scaled(1.0 / v.length()));
        // The arcs of both lines of a pair have the same centre.
        let radius = turns.radius - off * u.cross(v).signum();
        if radius < 1.0 {
            chain.push(on_board(all[i]));
            continue;
        }
        let (start, end) = (all[i] - u.scaled(radius), all[i] + v.scaled(radius));
        let mid = all[i] + (v - u).scaled(radius * (1.0 - std::f64::consts::FRAC_1_SQRT_2));
        let arc = Arc { start: on_board(start), mid: on_board(mid), end: on_board(end) };
        chain.push(arc.start);
        chain.push_arc(&ArcLine::new(arc, width));
    }
    chain
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seg::seg;
    use ecad_geom::pt;

    fn base() -> Base {
        Base::new(&seg(pt(0, 0), pt(20_000_000, 0)))
    }

    fn bumps(sides: &[Side]) -> Vec<Bump> {
        let bump = |(i, &side): (usize, &Side)| {
            let from = 1_000_000.0 + 500_000.0 * i as f64;
            Bump { from, to: from + 500_000.0, side, room: 1_500_000.0 }
        };
        sides.iter().enumerate().map(bump).collect()
    }

    /// What was planned is what is drawn, for each kind and for both lines of a pair.
    #[test]
    fn lengths_are_as_planned() {
        use Side::{Left, Right};
        let ways = [
            accordion(&bumps(&[Left, Right, Left, Right, Left]), 1_200_000.0),
            accordion(&bumps(&[Right]), 2_000_000.0),
            trombone(2e6, 9e6, 1, 1, 600_000.0),
            trombone(2e6, 9e6, 0, 2, 600_000.0),
            trombone(2e6, 9e6, 4, 0, 600_000.0),
            sawtooth(&bumps(&[Left])[..1], 300_000.0, 90_000.0),
        ];
        for way in &ways {
            for corners in [Corners::Round, Corners::Chamfered] {
                for off in [0.0_f64, 150_000.0, -150_000.0] {
                    let turns = Turns::new(corners, 0.8, 5e5, off.abs(), 1e5);
                    let chain = draw(&base(), way, off, &turns, 100_000);
                    let gain = gain(way, &turns);
                    let real = chain.length() as f64 - 20e6;
                    assert!((gain - real).abs() < 100.0, "{gain} {real} {off} {corners:?} {way:?}");
                    assert_eq!(chain.self_crossing(), None);
                    assert_eq!(chain.first(), pt(0, -off as Nm));
                    assert_eq!(chain.last(), pt(20_000_000, -off as Nm));
                }
            }
        }
        let turns = Turns::new(Corners::Round, 0.8, 5e5, 0.0, 1e5);
        assert!((gain(&ways[5], &turns) - TOOTH * 90_000.0).abs() < 1e-3);
    }

    #[test]
    fn bumps_that_touch_share_a_leg() {
        let way = accordion(&bumps(&[Side::Left, Side::Right]), 1e6);
        let y: Vec<f64> = way.iter().map(|p| p.y).collect();
        assert_eq!(y, [0.0, 1e6, 1e6, -1e6, -1e6, 0.0]);
    }
}
