//! Solder masks of boards that ask for a smallest width. Where less than that would be left
//! between two openings they are joined, so the whole layer is one set of polygons.

use super::attribute::Meta;
use super::dash::dashes;
use super::hatch::hatching;
use super::layer::{Plot, over};
use super::pad::{corner_radius, corner_set, custom};
use super::shape::Drawing;
use super::solid::{CHAIN_ERROR, Detail, Form};
use super::text::{barcode_area, boxed_area, letters_area};
use super::writer::Path;
use ecad_board::{
    Barcode, Board, Fill, Footprint, Geometry, LineStyle, Pad, PadCopper, PadShape, Shape, Text,
    TextBox, Track,
};
use ecad_geom::{Chain, Nm, Pt, pt};
use ecad_poly::{CornerSet, Corners, Fit, PolySet, angle};
use ecad_scene::{mask_growth, shown};

/// What a pad's copper covers when all its sides move out by `grow`.
fn pad_area(c: &PadCopper, at: Pt, turn: f64, grow: Nm, detail: Detail) -> PolySet {
    let Detail { error, fit } = detail;
    let PadCopper { size, .. } = *c;
    let angle = ecad_geom::Angle(turn);
    let rect = |look: &CornerSet| ecad_poly::rect(at, size, angle, look, grow, error, fit).into();
    let trapezoid =
        |delta: Pt| ecad_poly::trapezoid(at, size, angle, delta, grow, error, fit).into();
    match &c.shape {
        PadShape::Circle | PadShape::Oval => {
            let (dx, dy) = (size.x / 2, size.y / 2);
            if matches!(c.shape, PadShape::Circle) || size.x == size.y {
                return ecad_poly::pad_circle(at, dx + grow, error, fit).into();
            }
            let half = dx.min(dy);
            let to = angle::rotated(pt(dx - half, dy - half), turn);
            ecad_poly::pad_oval(at - to, at + to, (half + grow) * 2, error, fit)
        }
        PadShape::Rect => trapezoid(Pt::default()),
        PadShape::Trapezoid { delta } => trapezoid(pt(delta.x / 2, delta.y / 2)),
        PadShape::RoundRect { radius_ratio } => {
            rect(&CornerSet { radius: corner_radius(size, *radius_ratio), ..CornerSet::default() })
        }
        PadShape::ChamferedRect { radius_ratio, chamfer_ratio, corners } => {
            rect(&corner_set(corner_radius(size, *radius_ratio), *chamfer_ratio, corners))
        }
        PadShape::Custom { round_anchor, shapes } => {
            let mut area = custom(size, *round_anchor, shapes, detail);
            area.map(|p| angle::rotated(p, turn) + at);
            area.inflate(grow + error, Corners::RoundAll, error);
            area.fracture();
            area
        }
    }
}

/// Everything on the mask, once as it is and once larger by `grow`.
struct Openings {
    exact: PolySet,
    grown: PolySet,
    grow: Nm,
    detail: Detail,
}

impl Openings {
    /// `area` gives what an item covers when all its sides move out by some length.
    fn add(&mut self, area: impl Fn(Nm) -> PolySet) {
        if self.grow != 0 {
            self.exact.append(area(0));
        }
        self.grown.append(area(self.grow));
    }

    fn pad(&mut self, plot: &Plot, p: &Pad, fp: &Footprint) {
        if !p.layers.contains(plot.layer) {
            return;
        }
        let form = p.stack.on(plot.layer);
        let margin = p.margins.or(fp.margins).or(plot.shared.board.margins).mask;
        let margin = mask_growth(p, margin, form).x;
        let turn = p.angle.normalized().0;
        let at = p.position + angle::rotated(form.offset, turn);
        let detail = self.detail;
        self.add(|grow| {
            let grow = margin + grow;
            if grow >= 0 || matches!(form.shape, PadShape::Custom { .. }) {
                return pad_area(form, at, turn, grow, detail);
            }
            let size = form.size + pt(2 * grow, 2 * grow);
            if size.x <= 0 || size.y <= 0 {
                return PolySet::new();
            }
            pad_area(&PadCopper { size, ..form.clone() }, at, turn, 0, detail)
        });
    }

    fn text(&mut self, board: &Board, t: &Text, fp: Option<&Footprint>) {
        let text = shown(&t.text, board, fp, &t.layer.name());
        let detail = self.detail;
        self.add(|grow| letters_area(t, &text, detail, grow));
    }

    fn drawing(&mut self, plot: &Plot, d: &Drawing) {
        let form = Form::from(d.geometry);
        let detail = self.detail;
        if d.style == LineStyle::Solid {
            return self.add(|grow| {
                let mut out = PolySet::new();
                detail.draw(&mut out, &form, d.width + 2 * grow, d.solid);
                out
            });
        }
        let tracks = plot.dash_tracks(&form, d.ends, d.width);
        self.add(|grow| {
            let mut out = PolySet::new();
            for track in &tracks {
                let dash = |a, b| detail.oval(&mut out, a, b, d.width + grow);
                dashes(track, d.style, d.width, dash);
            }
            out
        });
    }

    fn shape(&mut self, plot: &Plot, s: &Shape, fp: Option<&Footprint>) {
        let solid = s.fill == Fill::Solid;
        let line = Drawing::line(&s.geometry, s.width.max(0));
        self.drawing(plot, &Drawing { style: s.style, solid, ends: &s.ends, ..line });
        if !solid && s.fill != Fill::None {
            self.add(|_| hatching(plot.shared, s, fp, plot.layer));
        }
    }

    fn text_box(&mut self, plot: &Plot, b: &TextBox, fp: Option<&Footprint>) {
        let board = plot.shared.board;
        let detail = self.detail;
        self.add(|grow| boxed_area(board, b, fp, detail, grow));
        if let Some(border) = b.border.filter(|_| !b.text.knockout) {
            let geometry = Geometry::Polygon(Chain::from_points(b.corners.to_vec()));
            let line = Drawing::line(&geometry, border.width);
            self.drawing(plot, &Drawing { style: border.style, ..line });
        }
    }

    fn barcode(&mut self, board: &Board, b: &Barcode, fp: Option<&Footprint>) {
        let detail = self.detail;
        let area = barcode_area(board, b, fp, detail.error);
        self.add(|grow| {
            let mut area = area.clone();
            area.inflate(grow, Corners::ChamferAll, detail.error);
            area
        });
    }

    fn track(&mut self, t: &Track, margin: Nm) {
        let Detail { error, fit } = self.detail;
        self.add(|grow| {
            let width = t.width + 2 * (margin + grow);
            match t.arc() {
                Some(arc) => ecad_poly::arc(&arc, width, error, fit),
                None => ecad_poly::oval(t.start, t.end, width, error, fit),
            }
        });
    }

    /// Joins openings that are too close, and gives the others back their own shape.
    fn joined(self) -> PolySet {
        let mut out = self.grown;
        out.simplify();
        if self.grow != 0 {
            out.inflate(-self.grow, Corners::ChamferAll, self.detail.error);
            out.union(&self.exact);
        }
        out.fracture();
        out
    }
}

impl<'a> Plot<'a> {
    pub fn joined_mask(&mut self, board: &'a Board) {
        let layer = self.layer;
        let mut all = Openings {
            exact: PolySet::new(),
            grown: PolySet::new(),
            // One less, so that openings exactly as far apart as allowed stay apart.
            grow: board.mask_min_width / 2 - 1,
            detail: Detail { error: self.shared.max_error, fit: Fit::OnCurve },
        };
        for fp in &board.footprints {
            let owner = Some(fp);
            fp.pads.iter().for_each(|p| all.pad(self, p, fp));
            let texts = fp.texts.iter().filter(|t| t.visible && t.layer == layer);
            texts.for_each(|t| all.text(board, t, owner));
            let shapes = fp.shapes.iter().filter(|s| s.layers.contains(layer));
            shapes.for_each(|s| all.shape(self, s, owner));
            let boxes = fp.text_boxes.iter().filter(|b| b.text.layer == layer);
            boxes.for_each(|b| all.text_box(self, b, owner));
            let codes = fp.barcodes.iter().filter(|b| b.layer == layer);
            codes.for_each(|b| all.barcode(board, b, owner));
        }
        for t in &board.tracks {
            if t.mask_opening && over(t.layer) == Some(layer) {
                all.track(t, self.track_margin(t));
            }
        }
        for v in &board.vias {
            if let Some((size, margin)) = self.via_opening(v) {
                let Detail { error, fit } = all.detail;
                all.add(|grow| {
                    ecad_poly::circle(v.position, size / 2 + margin + grow, error, fit).into()
                });
            }
        }
        let shapes = board.shapes.iter().filter(|s| s.layers.contains(layer));
        shapes.for_each(|s| all.shape(self, s, None));
        board.texts.iter().filter(|t| t.layer == layer).for_each(|t| all.text(board, t, None));
        let boxes = board.text_boxes.iter().filter(|b| b.text.layer == layer);
        boxes.for_each(|b| all.text_box(self, b, None));
        let codes = board.barcodes.iter().filter(|b| b.layer == layer);
        codes.for_each(|b| all.barcode(board, b, None));
        for z in board.zones.iter().filter(|z| z.keepout.is_none()) {
            let error = all.detail.error;
            let mut fills = PolySet::new();
            for f in z.fills.iter().filter(|f| f.layer == layer) {
                fills.push(f.outline.flat(CHAIN_ERROR));
            }
            all.add(|grow| {
                let mut area = fills.clone();
                if grow != 0 {
                    area.inflate(grow, Corners::ChamferAll, error);
                }
                area
            });
        }
        self.writer.forget_owner();
        for p in &all.joined().polygons {
            self.writer.region(Path::closed(&p.outline), &Meta::default());
        }
        self.writer.forget_owner();
    }
}
