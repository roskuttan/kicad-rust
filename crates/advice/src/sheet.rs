//! The ground and supply areas of one layer, and where a track above them loses them.

use crate::mm;
use ecad_board::NetId;
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::PolySet;
use ecad_shape::Tree;
use std::ops::Range;

struct Ring {
    polygon: u32,
    points: Vec<Pt>,
}

pub struct Polygon {
    pub net: NetId,
    /// In square millimetres.
    pub area: f64,
}

/// A place on the brim of an area.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Brim {
    ring: u32,
    /// The side of the ring, by its first point.
    side: u32,
    pub at: Pt,
    pub net: NetId,
}

/// A part of a path without copper on this layer. Places are in millimetres from its start.
#[derive(Clone, PartialEq, Debug)]
pub struct Gap {
    pub along: Range<f64>,
    /// Where the path leaves the copper, unless it starts without.
    pub exit: Option<Brim>,
    pub entry: Option<Brim>,
}

impl Gap {
    pub fn length(&self) -> f64 {
        self.along.end - self.along.start
    }
}

/// The way that a current takes around a gap.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Detour {
    /// How far to the side of the straight way it goes, in millimetres.
    pub aside: f64,
    /// The farthest point.
    pub over: Pt,
}

/// All areas of a layer that hold their voltage: grounds and supplies.
#[derive(Default)]
pub struct Sheet {
    rings: Vec<Ring>,
    pub polygons: Vec<Polygon>,
    /// Ring and side.
    sides: Vec<(u32, u32)>,
    tree: Tree,
}

fn cross(a: Pt, b: Pt, c: Pt) -> i128 {
    let d = |p: i32, q: i32| i128::from(i64::from(p) - i64::from(q));
    d(b.x, a.x) * d(c.y, a.y) - d(b.y, a.y) * d(c.x, a.x)
}

impl Sheet {
    pub fn new(areas: impl IntoIterator<Item = (NetId, PolySet)>) -> Sheet {
        let mut sheet = Sheet::default();
        for (net, copper) in areas {
            for polygon in &copper.polygons {
                let number = sheet.polygons.len() as u32;
                let area = polygon.area().abs() / 1e12;
                sheet.polygons.push(Polygon { net, area });
                let rings = polygon.rings().filter(|r| r.len() > 2);
                sheet.rings.extend(rings.map(|r| Ring { polygon: number, points: r.to_vec() }));
            }
        }
        for (i, ring) in sheet.rings.iter().enumerate() {
            sheet.sides.extend((0..ring.points.len() as u32).map(|side| (i as u32, side)));
        }
        let boxes: Vec<Rect> = sheet.sides.iter().map(|&s| Rect::of(sheet.ends(s))).collect();
        sheet.tree = Tree::new(&boxes);
        sheet
    }

    pub fn is_empty(&self) -> bool {
        self.sides.is_empty()
    }

    pub fn area(&self) -> f64 {
        self.polygons.iter().map(|p| p.area).sum()
    }

    fn ends(&self, (ring, side): (u32, u32)) -> [Pt; 2] {
        let points = &self.rings[ring as usize].points;
        [points[side as usize], points[(side as usize + 1) % points.len()]]
    }

    fn brim(&self, side: usize, at: Pt) -> Brim {
        let (ring, side) = self.sides[side];
        let net = self.polygons[self.rings[ring as usize].polygon as usize].net;
        Brim { ring, side, at, net }
    }

    /// The polygons that a point lies in. It is more than one only where areas of a net overlap.
    fn polygons_at(&self, p: Pt) -> Vec<u32> {
        let mut odd: Vec<u32> = Vec::new();
        self.tree.visit(&Rect { min: p, max: pt(Nm::MAX, p.y) }, |i| {
            let [a, b] = self.ends(self.sides[i]);
            if (a.y > p.y) != (b.y > p.y) && (cross(a, b, p) > 0) == (b.y > a.y) {
                toggle(&mut odd, self.rings[self.sides[i].0 as usize].polygon);
            }
            true
        });
        odd
    }

    /// The net of the area that a point lies in.
    pub fn net_at(&self, p: Pt) -> Option<NetId> {
        self.polygons_at(p).first().map(|&i| self.polygons[i as usize].net)
    }

    /// The parts of a path that have none of the areas over or under them.
    pub fn gaps(&self, path: &[Pt]) -> Vec<Gap> {
        let mut gaps: Vec<Gap> = Vec::new();
        let mut open: Option<Gap> = None;
        let mut done = 0.0;
        for (i, ends) in path.windows(2).enumerate() {
            let (a, b) = (ends[0], ends[1]);
            let length = mm(a, b);
            if length == 0.0 {
                continue;
            }
            // Looked up anew for each part, so that a corner right on a brim does no lasting harm.
            let mut inside = self.polygons_at(a);
            if inside.is_empty() && open.is_none() {
                let exit = if i == 0 { None } else { self.nearest_brim(a) };
                open = Some(Gap { along: done..done, exit, entry: None });
            } else if !inside.is_empty() {
                gaps.extend(open.take().map(|g| Gap {
                    along: g.along.start..done,
                    entry: g.entry.or_else(|| self.nearest_brim(a)),
                    ..g
                }));
            }
            for (t, side) in self.crossings(a, b) {
                let was_inside = !inside.is_empty();
                toggle(&mut inside, self.rings[self.sides[side].0 as usize].polygon);
                let here = done + t * length;
                let brim = || self.brim(side, between(a, b, t));
                match (was_inside, !inside.is_empty()) {
                    (true, false) => {
                        open = Some(Gap { along: here..here, exit: Some(brim()), entry: None })
                    }
                    (false, true) => {
                        gaps.extend(open.take().map(|g| Gap {
                            along: g.along.start..here,
                            entry: Some(brim()),
                            ..g
                        }));
                    }
                    _ => {}
                }
            }
            done += length;
        }
        gaps.extend(open.map(|g| Gap { along: g.along.start..done, ..g }));
        gaps.retain(|g| g.length() > 1e-6);
        gaps
    }

    fn nearest_brim(&self, p: Pt) -> Option<Brim> {
        let mut best: Option<(f64, usize)> = None;
        self.tree.visit(&Rect::of([p]).grown(10_000), |i| {
            let [a, b] = self.ends(self.sides[i]);
            let d = distance_to_line(p, a, b);
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, i));
            }
            true
        });
        best.map(|(_, side)| self.brim(side, p))
    }

    /// Where a line crosses brims, as parts of its length, in order.
    fn crossings(&self, a: Pt, b: Pt) -> Vec<(f64, usize)> {
        let mut found: Vec<(f64, usize)> = Vec::new();
        self.tree.visit(&Rect::of([a, b]), |i| {
            let [c, d] = self.ends(self.sides[i]);
            let (of_c, of_d) = (cross(a, b, c), cross(a, b, d));
            let (of_a, of_b) = (cross(c, d, a), cross(c, d, b));
            // A corner on the line belongs to one side of it only.
            if (of_c > 0) != (of_d > 0) && (of_a > 0) != (of_b > 0) {
                found.push((of_a as f64 / (of_a - of_b) as f64, i));
            }
            true
        });
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found
    }

    /// The shortest way for a current from one brim to the other around the hole or notch between
    /// them. `None` if they are brims of different areas.
    pub fn around(&self, from: &Brim, to: &Brim) -> Option<Detour> {
        if from.ring != to.ring {
            return None;
        }
        let points = &self.rings[from.ring as usize].points;
        let count = points.len();
        let straight = mm(from.at, to.at);
        // The farthest point on the way along the ring, unless it is farther than `limit`.
        let walk = |from_side: u32, to_side: u32, start: Pt, limit: f64| {
            let steps = (to_side as usize + count - from_side as usize) % count;
            let mut far = (straight, start);
            for i in 1..=steps {
                let p = points[(from_side as usize + i) % count];
                let length = mm(from.at, p) + mm(p, to.at);
                if length > far.0 {
                    far = (length, p);
                }
                if length > limit {
                    return None;
                }
            }
            Some(far)
        };
        let (length, over) = if from.side == to.side {
            (straight, from.at)
        } else {
            // The way with fewer points first, as it is likely the shorter one.
            let mut ways = [(from.side, to.side, from.at), (to.side, from.side, to.at)];
            ways.sort_by_key(|w| (w.1 as usize + count - w.0 as usize) % count);
            let first = walk(ways[0].0, ways[0].1, ways[0].2, f64::MAX)?;
            walk(ways[1].0, ways[1].1, ways[1].2, first.0).unwrap_or(first)
        };
        Some(Detour { aside: (length - straight) / 2.0, over })
    }
}

fn toggle(all: &mut Vec<u32>, one: u32) {
    match all.iter().position(|&o| o == one) {
        Some(i) => drop(all.swap_remove(i)),
        None => all.push(one),
    }
}

pub fn between(a: Pt, b: Pt, t: f64) -> Pt {
    let part = |a: i32, b: i32| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as Nm;
    pt(part(a.x, b.x), part(a.y, b.y))
}

/// In nanometres.
pub fn distance_to_line(p: Pt, a: Pt, b: Pt) -> f64 {
    let (px, py) = (f64::from(p.x) - f64::from(a.x), f64::from(p.y) - f64::from(a.y));
    let (dx, dy) = (f64::from(b.x) - f64::from(a.x), f64::from(b.y) - f64::from(a.y));
    let square = dx * dx + dy * dy;
    let t = if square > 0.0 { ((px * dx + py * dy) / square).clamp(0.0, 1.0) } else { 0.0 };
    (px - t * dx).hypot(py - t * dy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_poly::Polygon as Poly;

    fn ring(points: &[(i32, i32)]) -> Vec<Pt> {
        points.iter().map(|&(x, y)| pt(x * 1_000_000, y * 1_000_000)).collect()
    }

    fn square(x: i32, y: i32, w: i32, h: i32) -> Vec<Pt> {
        ring(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)])
    }

    fn sheet(polygons: Vec<Poly>) -> Sheet {
        Sheet::new([(NetId(1), PolySet { polygons })])
    }

    #[test]
    fn finds_a_slot_and_the_way_around() {
        // A plane of 40 x 20 mm with a slot from 5 to 17 mm across, 2 mm wide.
        let mut plane = Poly::new(square(0, 0, 40, 20));
        plane.holes.push(square(19, 5, 2, 12));
        let sheet = sheet(vec![plane]);
        assert_eq!(sheet.net_at(pt(1_000_000, 1_000_000)), Some(NetId(1)));
        assert_eq!(sheet.net_at(pt(20_000_000, 10_000_000)), None);
        let gaps = sheet.gaps(&ring(&[(5, 10), (12, 10), (35, 10)]));
        assert_eq!(gaps.len(), 1);
        let gap = &gaps[0];
        assert!((gap.along.start - 14.0).abs() < 1e-6 && (gap.length() - 2.0).abs() < 1e-6);
        // The near end is 5 mm away: 5.1 mm there and 5.4 mm back.
        let detour = sheet.around(gap.exit.as_ref().unwrap(), gap.entry.as_ref().unwrap()).unwrap();
        assert!((detour.aside - 4.19).abs() < 0.02, "{detour:?}");
        assert_eq!(detour.over.y, 5_000_000);
    }

    #[test]
    fn finds_a_split() {
        let sheet = sheet(vec![
            Poly::new(square(0, 0, 10, 20)),
            Poly::new(square(11, 0, 10, 20)),
        ]);
        let gaps = sheet.gaps(&ring(&[(5, 10), (15, 10)]));
        assert_eq!(gaps.len(), 1);
        assert!((gaps[0].length() - 1.0).abs() < 1e-6);
        assert_eq!(
            sheet.around(gaps[0].exit.as_ref().unwrap(), gaps[0].entry.as_ref().unwrap()),
            None
        );
    }

    #[test]
    fn knows_ends_without_copper() {
        let sheet = sheet(vec![Poly::new(square(0, 0, 10, 20))]);
        let gaps = sheet.gaps(&ring(&[(5, 10), (15, 10), (15, 12), (5, 12)]));
        assert_eq!(gaps.len(), 1);
        assert!((gaps[0].length() - 12.0).abs() < 1e-6);
        let gaps = sheet.gaps(&ring(&[(15, 10), (5, 10)]));
        assert!(gaps[0].exit.is_none() && gaps[0].entry.is_some());
        // Right on corners of the copper.
        assert!(sheet.gaps(&ring(&[(2, 10), (8, 10), (8, 15)])).is_empty());
        assert_eq!(sheet.gaps(&ring(&[(0, 0), (10, 20), (12, 20)])).len(), 1);
    }
}
