//! Zones that are not solid: crossed lines, or dots that only even out the plating.
//!
//! The patterns are made while the copper is shrunk by half its smallest width, so holes are
//! larger and dots smaller here than in the end.

use crate::corners::smooth;
use crate::plot::Plot;
use crate::site::Site;
use crate::solid::SLACK;
use ecad_board::{Hatch, Layer, Thieving, ThievingPattern, Via, ZoneCorners};
use ecad_geom::{Angle, Nm, Pt, Rect, pt, round};
use ecad_poly::{Corners, Fit, PolySet, Ring, circle, edges, ring, ring_area, ring_contains, trapezoid};
use ecad_rules::Item;
use ecad_shape::Tree;

/// Corners smaller than this stay sharp, and those smaller than the second value are cut and not
/// rounded.
const SMALLEST_CORNER: Nm = 20_000;
const SMALLEST_ROUND_CORNER: Nm = 40_000;

fn square(corner: Pt, size: Nm) -> Ring {
    vec![corner, corner + pt(size, 0), corner + pt(size, size), corner + pt(0, size)]
}

fn turned(mut set: PolySet, angle: Angle) -> PolySet {
    if angle != Angle::ZERO {
        set.rotate(angle);
    }
    set
}

/// The last line of a grid through the origin that is not right of `at`, before negative numbers
/// are taken into account.
fn on_grid(at: Nm, step: Nm) -> Nm {
    at - at % step
}

/// Whether a hole goes all around a ring without touching it.
fn encloses(hole: &Ring, around: &Rect, ring: &Ring, r: &Rect) -> bool {
    let size = r.max - r.min;
    let center = pt(r.min.x + size.x / 2, r.min.y + size.y / 2);
    around.contains(r.min)
        && around.contains(r.max)
        && ring_contains(hole, center)
        && ring.first().is_some_and(|&p| ring_contains(hole, p))
        && !edges(ring).any(|a| edges(hole).any(|b| a.crosses(&b)))
}

impl<'a> Site<'a> {
    /// How far a pattern is shifted on a layer.
    fn pattern_offset(&self, plot: &Plot, layer: Layer) -> Pt {
        let all = plot.zone.pattern_offsets.iter().chain(&self.board.pattern_offsets);
        all.into_iter().find(|(l, _)| *l == layer).map_or(Pt::default(), |o| o.1)
    }

    /// Rings of copper around pads that spokes join to a hatched zone. The spokes end there,
    /// because the lines may be far away.
    pub fn relief_rings(&self, plot: &Plot<'a>, layer: Layer, items: &[Item<'a>], wide: &PolySet, fill: &mut PolySet) -> PolySet {
        let mut rings = PolySet::new();
        for &item in items.iter().filter(|i| i.layers(self.board).contains(layer)) {
            let gap = self.relief_gap(plot, item, layer);
            let Some(width) = self.ring_width(plot, item, layer) else { continue };
            let around = |center: Pt, radius: Nm| {
                ring(center, radius + gap + width / 2, width, self.max_error, Fit::Outside)
            };
            let mut ring = match item {
                Item::Via(v) => around(v.position, v.size_on(layer) / 2),
                Item::Pad(_, p) => {
                    let copper = p.stack.on(layer);
                    if crate::spokes::is_round(copper) {
                        let center = ecad_shape::item::pad_center(p, copper);
                        around(center, copper.size.x.max(copper.size.y) / 2)
                    } else {
                        let mut ring = self.curves().pad(p, copper, gap + width);
                        ring.subtract(&self.curves().pad(p, copper, gap));
                        ring
                    }
                }
                _ => continue,
            };
            ring.intersect(wide);
            fill.union(&ring);
            rings.union(&ring);
        }
        rings
    }

    /// Adds the area of a via that lies in a zone, so that no hole of a pattern goes around it.
    pub fn add_via(&self, v: &Via, layer: Layer, wide: &PolySet, rings: &mut PolySet) {
        let mut disc: PolySet = circle(v.position, v.size_on(layer) / 2, self.max_error, Fit::Outside).into();
        disc.intersect(wide);
        rings.union(&disc);
    }

    /// Cuts the holes between the lines out of a zone. None goes all around one of the `rings`.
    pub fn hatch(&self, plot: &Plot, hatch: &Hatch, layer: Layer, fill: &mut PolySet, rings: &PolySet) {
        let min_thickness = plot.zone.min_thickness;
        let step = hatch.line_width.max(min_thickness + SLACK) + hatch.gap;
        let mut max_error = self.max_error;
        let bounds = turned(fill.clone(), Angle(-hatch.angle.0)).bounds();

        let size = hatch.gap + min_thickness;
        let mut hole = PolySet::from(square(pt(0, 0), size));
        let least = hole.area() * hatch.min_hole_ratio;
        let corner = round(hatch.gap as f64 * hatch.smoothing_ratio / 2.0);
        if hatch.smoothing > 0 && corner > SMALLEST_CORNER {
            let is_cut = hatch.smoothing == 1 || corner < SMALLEST_ROUND_CORNER;
            let corner = (corner + min_thickness / 2).min(hatch.gap / 2);
            max_error = (max_error * 2).max(corner / 20);
            if is_cut {
                smooth(&mut hole, ZoneCorners::Cut(corner), max_error);
            } else {
                if hatch.smoothing > 2 {
                    max_error /= 2;
                }
                smooth(&mut hole, ZoneCorners::Round(corner), max_error);
            }
        }
        let hole = hole.polygons.swap_remove(0).outline;

        let offset = self.pattern_offset(plot, layer);
        let offset = pt(offset.x % step, offset.y % step);
        let mut holes = PolySet::new();
        if !fill.is_empty() {
            let steps = |from: Nm, to: Nm| (on_grid(from, step) - step..=to).step_by(step as usize);
            for x in steps(bounds.min.x, bounds.max.x) {
                for y in steps(bounds.min.y, bounds.max.y) {
                    let at = |&p: &Pt| {
                        let p = p + pt(x, y);
                        let p = if hatch.angle == Angle::ZERO { p } else { ecad_poly::angle::rotated(p, hatch.angle.0) };
                        p + offset
                    };
                    holes.push(hole.iter().map(at).collect());
                }
            }
        }

        // The copper is already shrunk for its smallest width, but lines may be wider.
        let border = (hatch.line_width - min_thickness).max(max_error * 2);
        let mut inside = fill.clone();
        inside.inflate(-border, Corners::ChamferAll, max_error);
        holes.intersect(&inside);
        let mut inside = plot.outline.clone();
        inside.inflate(-min_thickness, Corners::ChamferAll, max_error);
        holes.intersect(&inside);
        holes.polygons.retain(|p| ring_area(&p.outline).abs() >= least);

        let boxes = |set: &PolySet| -> Vec<Rect> {
            set.polygons.iter().map(|p| Rect::of(p.outline.iter().copied())).collect()
        };
        let ring_boxes = boxes(rings);
        let tree = Tree::new(&ring_boxes);
        holes.polygons.retain(|hole| {
            let around = Rect::of(hole.outline.iter().copied());
            let near = tree.find(&around);
            !near.into_iter().any(|i| encloses(&hole.outline, &around, &rings.polygons[i].outline, &ring_boxes[i]))
        });
        fill.subtract(&holes);
    }

    /// Replaces the copper of a zone by dots or squares, or cuts holes for crossed lines.
    pub fn thieve(&self, plot: &Plot, look: &Thieving, layer: Layer, fill: &mut PolySet) {
        let Thieving { pattern, size, gap, line_width, stagger, angle } = *look;
        let is_lines = pattern == ThievingPattern::Lines;
        if gap <= 0 || (if is_lines { line_width } else { size }) <= 0 || fill.is_empty() {
            *fill = PolySet::new();
            return;
        }
        let min_thickness = plot.zone.min_thickness;
        let back = Angle(-angle.0);
        let mut region = turned(fill.clone(), back);
        let bounds = region.bounds();
        let offset = self.pattern_offset(plot, layer);
        let offset = if angle == Angle::ZERO { offset } else { ecad_poly::angle::rotated(offset, back.0) };
        // The first place in a row that is not right of `limit`.
        let first = |at: Nm, limit: Nm, step: Nm| at - ((at - limit).max(0) + step - 1) / step * step;

        if is_lines {
            let hole = gap + min_thickness;
            let step = line_width + gap;
            let mut inside = fill.clone();
            inside.inflate(-line_width, Corners::ChamferAll, self.max_error);
            if inside.is_empty() {
                return;
            }
            let steps = |from: Nm, to: Nm, shift: Nm| {
                let start = on_grid(from, step) + shift + step / 2;
                (first(start, from + hole / 2, step)..=to + hole).step_by(step as usize)
            };
            let mut holes = PolySet::new();
            for y in steps(bounds.min.y, bounds.max.y, offset.y) {
                for x in steps(bounds.min.x, bounds.max.x, offset.x) {
                    let (a, b) = (hole / 2, hole / 2);
                    holes.push(vec![pt(x - a, y - a), pt(x + b, y - a), pt(x + b, y + b), pt(x - a, y + b)]);
                }
            }
            let mut holes = turned(holes, angle);
            holes.intersect(&inside);
            fill.subtract(&holes);
            return;
        }

        let radius = (size / 2 - min_thickness / 2).max(1);
        let side = (size - min_thickness).max(1);
        let is_square = pattern == ThievingPattern::Squares;
        // Where the middle of a dot may be, so that all of it is in the zone.
        region.inflate(-(if is_square { side / 2 } else { radius } + 1), Corners::ChamferAll, self.max_error);
        let region = ecad_shape::Area::from(region);
        let step = size + gap;
        let start = |from: Nm, shift: Nm| first(on_grid(from, step) + shift, from, step);
        let mut dots = PolySet::new();
        for (row, y) in (start(bounds.min.y, offset.y)..=bounds.max.y + radius).step_by(step as usize).enumerate() {
            let shift = if stagger && row % 2 == 1 { step / 2 } else { 0 };
            for x in (start(bounds.min.x, offset.x) + shift..=bounds.max.x + radius).step_by(step as usize) {
                let center = pt(x, y);
                if !region.contains(center) {
                    continue;
                }
                dots.push(if is_square {
                    trapezoid(center, pt(side, side), Angle::ZERO, pt(0, 0), 0, self.max_error, Fit::Outside)
                } else {
                    circle(center, radius, self.max_error, Fit::Outside)
                });
            }
        }
        *fill = turned(dots, angle);
    }
}
