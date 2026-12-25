//! Pads and the openings in solder mask and paste over them.

use super::aperture::{Kind, OutlineKind};
use super::attribute::{Function, Meta, Owner, PadName};
use super::layer::Plot;
use super::solid::{Detail, Form};
use super::writer::Path;
use ecad_board::{
    Corners as Cut, Fill, Footprint, NetId, Pad, PadCopper, PadKind, PadShape, Shape,
};
use ecad_geom::{Nm, Pt, pt, round};
use ecad_poly::{CornerSet, Corners, Fit, PolySet, angle};
use ecad_scene::{mask_growth, paste_growth};

/// Polygons with more corners than this do not fit into an aperture.
const MOST_CORNERS: usize = 4990;
/// Pads are turned into polygons this exactly, whatever the board says.
const PAD_ERROR: Nm = 5000;

pub fn corner_set(radius: Nm, chamfer: f64, cut: &Cut) -> CornerSet {
    let cut = [cut.top_left, cut.top_right, cut.bottom_right, cut.bottom_left];
    CornerSet { radius, chamfer, cut }
}

pub fn corner_radius(size: Pt, ratio: f64) -> Nm {
    round(size.x.min(size.y) as f64 * ratio)
}

/// The four corners of a trapezoid, from the lower left against the clock.
pub fn trapezoid(size: Pt, delta: Pt) -> [Pt; 4] {
    let (x, y) = (size.x / 2, size.y / 2);
    let (dx, dy) = (delta.x / 2, delta.y / 2);
    [pt(-x - dy, y + dx), pt(x + dy, y - dx), pt(x - dy, -y + dx), pt(-x + dy, -y - dx)]
}

/// Joins the drawings of a pad with the small pad in their middle.
pub fn join(anchor: Pt, round_anchor: bool, mut drawings: PolySet, detail: Detail) -> PolySet {
    let mut out = PolySet::new();
    if round_anchor {
        out.push(ecad_poly::circle(pt(0, 0), anchor.x / 2, detail.error, detail.fit));
    } else {
        let (x, y) = (-anchor.x / 2, -anchor.y / 2);
        let (right, bottom) = (x + anchor.x, y + anchor.y);
        out.push(vec![pt(x, y), pt(right, y), pt(right, bottom), pt(x, bottom)]);
    }
    drawings.simplify();
    if !drawings.is_empty() {
        out.union(&drawings);
        out.fracture();
    }
    out
}

/// A pad made of drawings, not turned and around 0, 0.
pub fn custom(size: Pt, round_anchor: bool, shapes: &[Shape], detail: Detail) -> PolySet {
    let mut drawings = PolySet::new();
    for s in shapes {
        detail.draw(&mut drawings, &Form::from(&s.geometry), s.width, s.fill != Fill::None);
    }
    join(size, round_anchor, drawings, detail)
}

impl<'a> Plot<'a> {
    /// The word a pad's part plays in the board's making, such as `pad_prop_bga`.
    fn property(&self, p: &Pad) -> &'a str {
        let doc = &self.shared.board.doc;
        let node = doc.find(p.node, "property").and_then(|n| doc.arg(n, 0));
        node.map_or("", |n| doc.raw(n))
    }

    fn pad_function(&self, p: &Pad) -> Function {
        let outer = self.layer.is_outer_copper();
        if !self.layer.is_copper() {
            return Function::None;
        }
        if p.kind == PadKind::Mechanical {
            return Function::WasherPad;
        }
        match self.property(p) {
            "pad_prop_bga" if outer => return Function::BgaPad,
            "pad_prop_testpoint" if outer => return Function::TestPad,
            "pad_prop_fiducial_glob" => return Function::GlobalFiducial,
            "pad_prop_fiducial_loc" => return Function::LocalFiducial,
            "pad_prop_heatsink" => return Function::HeatsinkPad,
            "pad_prop_castellated" => return Function::CastellatedPad,
            _ => {}
        }
        match p.kind {
            PadKind::ThroughHole => Function::ComponentPad,
            PadKind::Connector if outer => Function::ConnectorPad,
            PadKind::Smd if outer => Function::SmdPad,
            _ => Function::Conductor,
        }
    }

    fn pad_meta(&self, p: &'a Pad, fp: &'a Footprint, pin: &'a str) -> Meta<'a> {
        let part = fp.reference();
        let mut owner = Owner { part: Some(part), ..Owner::default() };
        if self.layer.is_copper() {
            let net = if p.net == NetId::NONE { "" } else { self.net(p.net) };
            let outside = p.kind == PadKind::Mechanical || p.number.is_empty();
            owner.net = Some(match net {
                "" if outside => "",
                "" => "N/C",
                net => net,
            });
            if self.layer.is_outer_copper() {
                owner.pad = Some(PadName { part, number: &p.number, pin });
            }
        }
        Meta { function: self.pad_function(p), owner }
    }

    pub fn pad(&mut self, p: &'a Pad, fp: &'a Footprint, index: u32) {
        let layer = self.layer;
        let copper = layer.is_copper();
        if !p.layers.contains(layer) || (copper && !self.shared.copper.has_pad(index, p, layer)) {
            return;
        }
        let pin = self.shared.pin_function(p);
        let meta = self.pad_meta(p, fp, &pin);
        let form = p.stack.on(layer);
        let margins = p.margins.or(fp.margins).or(self.shared.board.margins);
        let grow = if self.is_mask() {
            mask_growth(p, margins.mask, form)
        } else if self.is_paste() {
            paste_growth(p, &margins, form)
        } else {
            Pt::default()
        };
        let turn = p.angle.normalized().0;
        let at = p.position + angle::rotated(form.offset, turn);
        self.grown_pad(p, form, grow, at, turn, &meta);
    }

    fn grown_pad(&mut self, p: &Pad, c: &PadCopper, grow: Pt, at: Pt, turn: f64, meta: &Meta) {
        let size = c.size + grow + grow;
        let error = self.shared.max_error;
        let inside = Detail { error: PAD_ERROR, fit: Fit::Inside };
        if !matches!(c.shape, PadShape::Custom { .. }) && (size.x <= 0 || size.y <= 0) {
            return;
        }
        match &c.shape {
            PadShape::Circle | PadShape::Oval => {
                let hole = p.drill.map_or(Pt::default(), |d| d.size);
                if self.layer.is_copper() && p.kind == PadKind::Mechanical && hole == size {
                    return;
                }
                if matches!(c.shape, PadShape::Circle) {
                    self.writer.flash(at, Kind::Circle, pt(size.x, size.x), 0, 0.0, meta);
                } else {
                    self.flash_long(at, size, turn, [Kind::Oval, Kind::TurnedOval], meta);
                }
            }
            PadShape::Rect if grow.x > 0 => {
                let radius = corner_radius(size, ratio_of(grow.x, size));
                self.writer.flash(at, Kind::RoundRect, size, radius, turn, meta);
            }
            PadShape::Rect => {
                self.flash_long(at, size, turn, [Kind::Rect, Kind::TurnedRect], meta);
            }
            PadShape::RoundRect { radius_ratio } => {
                let radius = if grow.x == grow.y {
                    let radius = (corner_radius(c.size, *radius_ratio) + grow.x).max(0);
                    corner_radius(size, ratio_of(radius, size))
                } else {
                    corner_radius(size, *radius_ratio)
                };
                self.writer.flash(at, Kind::RoundRect, size, radius, turn, meta);
            }
            PadShape::Trapezoid { delta } => {
                let corners = trapezoid(c.size, *delta).to_vec();
                if grow.x == 0 {
                    return self.writer.flash_outline(at, OutlineKind::Simple, corners, turn, meta);
                }
                let mut area = PolySet::new();
                area.push(corners);
                area.inflate_fractured(grow.x, Corners::RoundAll, error);
                self.flash_area(at, join(pt(0, 0), true, area, inside), turn, meta);
            }
            PadShape::ChamferedRect { radius_ratio, chamfer_ratio, corners } => {
                if grow.x <= 0 {
                    let radius = corner_radius(size, *radius_ratio);
                    let look = corner_set(radius, *chamfer_ratio, corners);
                    return self.flash_chamfered(at, size, &look, turn, meta);
                }
                let even = grow.x == grow.y;
                let size = if even { c.size } else { size };
                let look = corner_set(corner_radius(size, *radius_ratio), *chamfer_ratio, corners);
                let angle = ecad_geom::Angle::ZERO;
                let mut area = PolySet::new();
                area.push(ecad_poly::rect(pt(0, 0), size, angle, &look, 0, error, Fit::Inside));
                if even {
                    area.inflate_fractured(grow.x, Corners::RoundAll, error);
                }
                self.flash_area(at, join(pt(0, 0), true, area, inside), turn, meta);
            }
            PadShape::Custom { round_anchor, shapes } => {
                let mut area = custom(c.size, *round_anchor, shapes, inside);
                area.inflate_fractured(grow.x, Corners::RoundAll, error);
                let anchor = if grow.x < 0 { pt(size.x.max(0), size.y.max(0)) } else { c.size };
                self.flash_area(at, join(anchor, *round_anchor, area, inside), turn, meta);
            }
        }
    }

    /// `kinds` are for pads along the axes and for all others.
    fn flash_long(&mut self, at: Pt, size: Pt, turn: f64, kinds: [Kind; 2], meta: &Meta) {
        let [straight, turned] = kinds;
        if turn == 0.0 || turn == 180.0 {
            return self.writer.flash(at, straight, size, 0, 0.0, meta);
        }
        if turn == 90.0 || turn == 270.0 {
            return self.writer.flash(at, straight, pt(size.y, size.x), 0, 0.0, meta);
        }
        let (mut size, mut turn) = (size, turn);
        if turned == Kind::TurnedOval {
            if size.x < size.y {
                size = pt(size.y, size.x);
                turn += 90.0;
            }
            if turn > 180.0 {
                turn -= 180.0;
            }
        }
        self.writer.flash(at, turned, size, 0, turn, meta);
    }

    fn flash_chamfered(&mut self, at: Pt, size: Pt, look: &CornerSet, turn: f64, meta: &Meta) {
        if look.radius == 0 || look.cut == [true; 4] {
            let look = CornerSet { radius: 0, ..*look };
            let angle = ecad_geom::Angle::ZERO;
            let corners = ecad_poly::rect(pt(0, 0), size, angle, &look, 0, PAD_ERROR, Fit::Inside);
            return self.writer.flash_outline(at, OutlineKind::Simple, corners, turn, meta);
        }
        let angle = ecad_geom::Angle(turn);
        let corners = ecad_poly::rect(at, size, angle, look, 0, PAD_ERROR, Fit::Inside);
        let mut corners: Vec<Pt> =
            corners.into_iter().map(|p| angle::rotated(p - at, -turn)).collect();
        let first = corners[0];
        corners.push(first);
        // Twice where the last round corner runs into the first one.
        if !look.cut[0] && !look.cut[3] && look.radius >= size.y / 2 {
            corners.push(first);
        }
        self.writer.flash_outline(at, OutlineKind::Free, corners, turn, meta);
    }

    /// `area` is not turned and around 0, 0.
    fn flash_area(&mut self, at: Pt, area: PolySet, turn: f64, meta: &Meta) {
        for p in area.polygons {
            let mut placed: Vec<Pt> =
                p.outline.iter().map(|&p| angle::rotated(p, turn) + at).collect();
            // KiCad repeats the first corner here.
            placed.extend(placed.first().copied());
            if placed.len() >= MOST_CORNERS {
                self.writer.region(Path::closed(&placed), meta);
                continue;
            }
            let corners = placed.into_iter().map(|p| angle::rotated(p - at, -turn)).collect();
            self.writer.flash_outline(at, OutlineKind::Free, corners, turn, meta);
        }
    }
}

/// KiCad keeps a radius as a part of the shorter side, which may round it.
fn ratio_of(radius: Nm, size: Pt) -> f64 {
    let short = size.x.min(size.y) as f64;
    (radius as f64 / short).clamp(0.0, 0.5)
}
