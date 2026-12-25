use crate::Surface;
use crate::sink::Sink;
use crate::stroke::{Dashes, Look, path, rounded};
use ecad_board::{Fill, Geometry, LineStyle, Pad, PadCopper, PadShape};
use ecad_geom::{Pt, Transform, Vec2, pt};

impl Sink {
    /// Draws a pad's copper, made larger by `grow` on each side in the pad's own directions.
    pub fn pad(&mut self, s: Surface, pad: &Pad, copper: &PadCopper, grow: Pt) {
        let center = pad.position.vec() + copper.offset.vec().rotated(pad.angle);
        let full = Vec2::new(
            copper.size.x as f64 + 2.0 * grow.x as f64,
            copper.size.y as f64 + 2.0 * grow.y as f64,
        );
        let even = grow.x == grow.y;
        let g = grow.x as f64;
        let short = copper.size.x.min(copper.size.y) as f64;
        match &copper.shape {
            PadShape::Circle => self.disc(s, center, full.x),
            PadShape::Oval => self.block(s, center, full, full.x.min(full.y) / 2.0, pad.angle),
            PadShape::Rect => self.block(s, center, full, g.max(0.0), pad.angle),
            PadShape::RoundRect { radius_ratio } => {
                let radius = if even {
                    short * radius_ratio + g
                } else {
                    full.x.min(full.y) * radius_ratio
                };
                self.block(s, center, full, radius, pad.angle);
            }
            PadShape::Trapezoid { delta } => {
                let (x, y) = (copper.size.x as f64 / 2.0, copper.size.y as f64 / 2.0);
                let (dx, dy) = (delta.x as f64 / 2.0, delta.y as f64 / 2.0);
                let corners = [
                    Vec2::new(-x - dy, y + dx),
                    Vec2::new(x + dy, y - dx),
                    Vec2::new(x - dy, -y + dx),
                    Vec2::new(-x + dy, -y - dx),
                ];
                self.outline(s, &corners, center, pad, g);
            }
            PadShape::ChamferedRect {
                radius_ratio,
                chamfer_ratio,
                corners,
            } => {
                // KiCad scales the shape when it shrinks and grows it evenly otherwise.
                let (size, g) = if even && g > 0.0 {
                    (copper.size.vec(), g)
                } else {
                    (full, 0.0)
                };
                let short = size.x.min(size.y);
                if short <= 0.0 {
                    return;
                }
                let (x, y) = (size.x / 2.0, size.y / 2.0);
                let (radius, cut) = (short * radius_ratio, short * chamfer_ratio);
                let mut points = Vec::new();
                let mut corner = |on: bool, px: f64, py: f64, first: Vec2, second: Vec2| {
                    let p = Vec2::new(px, py);
                    if on {
                        points.push((p + first.scaled(cut), 0.0));
                        points.push((p + second.scaled(cut), 0.0));
                    } else {
                        points.push((p, radius));
                    }
                };
                let (right, down) = (Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
                let (left, up) = (Vec2::new(-1.0, 0.0), Vec2::new(0.0, -1.0));
                corner(corners.top_left, -x, -y, down, right);
                corner(corners.top_right, x, -y, left, down);
                corner(corners.bottom_right, x, y, up, left);
                corner(corners.bottom_left, -x, y, right, up);
                points.dedup_by(|a, b| (a.0 - b.0).length() < 1.0);
                self.outline(s, &rounded(&points), center, pad, g);
            }
            PadShape::Custom {
                round_anchor,
                shapes,
            } => {
                if *round_anchor {
                    self.disc(s, center, full.x);
                } else {
                    self.block(s, center, full, g.max(0.0), pad.angle);
                }
                let place = Transform {
                    translate: center.round(),
                    rotate: pad.angle,
                    ..Transform::default()
                };
                for shape in shapes {
                    // Turned as points, so that every kind of drawing can be at any angle.
                    let (points, closed) = path(&shape.geometry);
                    let points: Vec<Pt> = points.into_iter().map(|p| place.apply(p)).collect();
                    let filled = closed && shape.fill != Fill::None;
                    let geometry = match shape.geometry {
                        Geometry::Circle { center, radius } => Geometry::Circle {
                            center: place.apply(center),
                            radius,
                        },
                        _ if closed => Geometry::Polygon(ecad_geom::Chain::from_points(points)),
                        _ => {
                            self.polyline(s, points, shape.width + 2 * grow.x);
                            continue;
                        }
                    };
                    let fill = if filled { Fill::Solid } else { Fill::None };
                    let dashes = Dashes {
                        dash: 0.0,
                        gap: 0.0,
                    };
                    let style = LineStyle::Solid;
                    self.drawing(
                        s,
                        &geometry,
                        Look {
                            width: shape.width,
                            style,
                            fill,
                            dashes,
                            grow: grow.x,
                        },
                    );
                }
            }
        }
    }

    /// A polygon around `center` turned with the pad and grown by `grow`.
    ///
    /// Shrinking is exact for convex outlines, which all callers have.
    fn outline(&mut self, s: Surface, corners: &[Vec2], center: Vec2, pad: &Pad, grow: f64) {
        let inset = if grow < 0.0 {
            shrink(corners, -grow)
        } else {
            corners.to_vec()
        };
        let points: Vec<Pt> = inset
            .iter()
            .map(|p| (p.rotated(pad.angle) + center).round())
            .collect();
        if points.is_empty() {
            return;
        }
        if grow > 0.0 {
            let closed = points.iter().copied().chain([points[0]]);
            self.polyline(s, closed, (2.0 * grow) as i32);
        }
        self.polygon(s, points);
    }

    /// The pad's hole.
    pub fn drill(&mut self, s: Surface, at: Pt, size: Pt, slot: bool, angle: ecad_geom::Angle) {
        if slot {
            let size = size.vec();
            self.block(s, at.vec(), size, size.x.min(size.y) / 2.0, angle);
        } else {
            self.disc(s, at.vec(), size.x as f64);
        }
    }
}

/// Cuts a convex outline back by `by` on each side.
fn shrink(corners: &[Vec2], by: f64) -> Vec<Vec2> {
    let area: f64 = (0..corners.len())
        .map(|i| corners[i].cross(corners[(i + 1) % corners.len()]))
        .sum();
    let turn = area.signum();
    let mut out = corners.to_vec();
    for i in 0..corners.len() {
        let (a, b) = (corners[i], corners[(i + 1) % corners.len()]);
        let d = b - a;
        if d.length() == 0.0 {
            continue;
        }
        let inward = Vec2::new(-d.y, d.x).scaled(turn / d.length());
        let depth = |p: Vec2| (p - a).dot(inward) - by;
        let mut kept = Vec::with_capacity(out.len() + 1);
        for k in 0..out.len() {
            let (p, q) = (out[k], out[(k + 1) % out.len()]);
            let (dp, dq) = (depth(p), depth(q));
            if dp >= 0.0 {
                kept.push(p);
            }
            if (dp >= 0.0) != (dq >= 0.0) {
                kept.push(p + (q - p).scaled(dp / (dp - dq)));
            }
        }
        out = kept;
    }
    out
}

/// How much larger than the copper the solder mask opening is.
pub(crate) fn mask_growth(pad: &Pad, margin: Option<i32>, copper: &PadCopper) -> Pt {
    if !pad.layers.iter().any(|l| l.is_copper()) {
        return Pt::default();
    }
    let least = -(copper.size.x.min(copper.size.y) / 2);
    let m = margin.unwrap_or(0).max(least);
    pt(m, m)
}

pub(crate) fn paste_growth(pad: &Pad, margins: &ecad_board::Margins, copper: &PadCopper) -> Pt {
    if !pad.layers.iter().any(|l| l.is_copper()) {
        return Pt::default();
    }
    let (base, ratio) = (
        margins.paste.unwrap_or(0),
        margins.paste_ratio.unwrap_or(0.0),
    );
    let grow = |size: i32| (base + ecad_geom::round(size as f64 * ratio)).max(-size / 2);
    pt(grow(copper.size.x), grow(copper.size.y))
}
