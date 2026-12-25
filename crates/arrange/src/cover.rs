//! Covers outlines with upright boxes, so that whether parts are in each other's way is a matter of
//! a few comparisons.

use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::Ring;

/// Curved outlines are cut into this many strips.
const STRIPS: usize = 8;
/// More corners than this at different heights make an outline a curved one.
const FEW: usize = 9;

/// How much larger than the outline the boxes may be if that makes them fewer.
const SPARE: f64 = 0.06;

fn area(r: &Rect) -> f64 {
    let (w, h) = r.size();
    w as f64 * h as f64
}

/// Boxes that together hold the whole outline, and little more.
pub fn cover(ring: &Ring) -> Vec<Rect> {
    fewer(strips(ring))
}

/// Joins boxes as long as that adds little.
fn fewer(mut boxes: Vec<Rect>) -> Vec<Rect> {
    let mut spare = boxes.iter().map(area).sum::<f64>() * SPARE;
    loop {
        let mut best: Option<(f64, usize, usize)> = None;
        for i in 0..boxes.len() {
            for j in i + 1..boxes.len() {
                let added = area(&boxes[i].union(boxes[j])) - area(&boxes[i]) - area(&boxes[j]);
                if added <= best.map_or(spare, |b| b.0) {
                    best = Some((added, i, j));
                }
            }
        }
        let Some((added, i, j)) = best else { return boxes };
        spare -= added.max(0.0);
        let other = boxes.swap_remove(j);
        boxes[i] = boxes[i].union(other);
    }
}

fn strips(ring: &Ring) -> Vec<Rect> {
    let bounds = Rect::of(ring.iter().copied());
    if bounds.is_empty() || is_box(ring, &bounds) {
        return if bounds.is_empty() { Vec::new() } else { vec![bounds] };
    }
    let mut cuts: Vec<Nm> = ring.iter().map(|p| p.y).collect();
    cuts.sort_unstable();
    cuts.dedup_by(|a, b| *a - *b < 2_000);
    if cuts.len() > FEW {
        let height = i64::from(bounds.max.y) - i64::from(bounds.min.y);
        let at = |i: usize| (i64::from(bounds.min.y) + height * i as i64 / STRIPS as i64) as Nm;
        cuts = (0..=STRIPS).map(at).collect();
    }
    // The heights that were left out for being too close to another.
    cuts[0] = bounds.min.y;
    *cuts.last_mut().expect("an outline has a height") = bounds.max.y;
    let mut out: Vec<Rect> = Vec::new();
    for c in cuts.windows(2) {
        for (x0, x1) in spans(ring, c[0], c[1]) {
            let same = out.iter_mut().find(|r| r.max.y == c[0] && r.min.x == x0 && r.max.x == x1);
            match same {
                Some(r) => r.max.y = c[1],
                None => out.push(Rect { min: pt(x0, c[0]), max: pt(x1, c[1]) }),
            }
        }
    }
    out
}

fn is_box(ring: &Ring, bounds: &Rect) -> bool {
    let near = |a: Nm, b: Nm| (a - b).abs() < 2_000;
    let on_side = |p: &Pt| {
        let (x, y) = (near(p.x, bounds.min.x) || near(p.x, bounds.max.x), near(p.y, bounds.min.y) || near(p.y, bounds.max.y));
        x && y
    };
    ring.iter().all(on_side)
}

/// The ranges of x that an outline covers somewhere between two heights.
fn spans(ring: &Ring, top: Nm, bottom: Nm) -> Vec<(Nm, Nm)> {
    let middle = f64::from(top) / 2.0 + f64::from(bottom) / 2.0;
    let mut out: Vec<(Nm, Nm)> = Vec::new();
    let mut crossings: Vec<f64> = Vec::new();
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        let (a, b) = if a.y <= b.y { (a, b) } else { (b, a) };
        if (f64::from(a.y) <= middle) != (f64::from(b.y) <= middle) {
            crossings.push(x_at(a, b, middle));
        }
        // Sides along the edge of the strip belong to the next one.
        if b.y <= top || a.y >= bottom {
            continue;
        }
        let (from, to) = (x_at(a, b, f64::from(a.y.max(top))), x_at(a, b, f64::from(b.y.min(bottom))));
        let (from, to) = if a.y == b.y { (f64::from(a.x), f64::from(b.x)) } else { (from, to) };
        out.push((from.min(to).floor() as Nm, from.max(to).ceil() as Nm));
    }
    crossings.sort_unstable_by(f64::total_cmp);
    out.extend(crossings.as_chunks::<2>().0.iter().map(|c| (c[0].floor() as Nm, c[1].ceil() as Nm)));
    out.sort_unstable();
    let mut joined: Vec<(Nm, Nm)> = Vec::new();
    for s in out {
        match joined.last_mut() {
            Some(last) if s.0 <= last.1 => last.1 = last.1.max(s.1),
            _ => joined.push(s),
        }
    }
    joined
}

fn x_at(a: Pt, b: Pt, y: f64) -> f64 {
    if a.y == b.y {
        return f64::from(a.x);
    }
    let part = (y - f64::from(a.y)) / (f64::from(b.y) - f64::from(a.y));
    f64::from(a.x) + part * (f64::from(b.x) - f64::from(a.x))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::MM;

    fn area(boxes: &[Rect]) -> f64 {
        let one = |r: &Rect| r.size().0 as f64 * r.size().1 as f64;
        boxes.iter().map(one).sum::<f64>() / (MM as f64).powi(2)
    }

    #[test]
    fn boxes_hold_the_outline() {
        let plus = [(1, 0), (2, 0), (2, 1), (3, 1), (3, 2), (2, 2), (2, 3), (1, 3), (1, 2), (0, 2), (0, 1), (1, 1)];
        let plus: Ring = plus.iter().map(|&(x, y)| pt(x * MM, y * MM)).collect();
        assert_eq!(area(&cover(&plus)), 5.0);
        let round = ecad_poly::pad_circle(pt(0, 0), 4 * MM, 5_000, ecad_poly::Fit::Outside);
        let boxes = cover(&round);
        assert!(area(&boxes) < 1.23 * std::f64::consts::PI * 16.0, "{}", area(&boxes));
        for i in 0..360 {
            let p = ecad_geom::Vec2::new(3.99 * MM as f64, 0.0).rotated(ecad_geom::Angle(f64::from(i))).round();
            assert!(boxes.iter().any(|b| b.contains(p)), "{i}");
        }
    }
}
