//! Texts, dimensions, barcodes and tables.

use super::attribute::{Function, Meta};
use super::dash::{Track, dashes};
use super::layer::{Plot, part_meta};
use super::shape::Drawing;
use super::solid::Detail;
use super::writer::Path;
use ecad_board::{
    Barcode, Board, Dimension, Footprint, Geometry, Layer, LineStyle, Stroke, Table, Text, TextBox,
};
use ecad_geom::{Angle, Chain, MM, Nm, Pt, Rect, pt, round};
use ecad_poly::{Fit, PolySet, Polygon, angle};
use ecad_scene::{DimensionDrawing, shown, text_angle, text_pen, text_style};
use ecad_text::Align;

/// How exact the line through a text is placed.
const ROUGH: Nm = 20_000;
/// Room between a barcode and its text.
const BARCODE_GAP: Nm = MM;

/// The area that letters cover, before anything is cut out.
pub struct Letters(pub PolySet);

pub fn text_area(board: &Board, t: &Text, fp: Option<&Footprint>, detail: Detail) -> Letters {
    let letters = letters(t, &shown(&t.text, board, fp, &t.layer.name()), detail);
    Letters(letters.grown(0, detail))
}

/// What a text covers when it grows by `grow`.
pub fn letters_area(t: &Text, text: &str, detail: Detail, grow: Nm) -> PolySet {
    let letters = letters(t, text, detail);
    if t.knockout {
        let hull = letters.hull(t, knockout_margin(t) + grow);
        return letters.cut_from(hull);
    }
    letters.grown(grow, detail)
}

/// The text of a box when it grows by `grow`. When it is cut out, the box is part of it.
pub fn boxed_area(
    board: &Board,
    b: &TextBox,
    fp: Option<&Footprint>,
    detail: Detail,
    grow: Nm,
) -> PolySet {
    let letters = letters(&b.text, &wrapped(board, b, fp), detail);
    if !b.text.knockout {
        return letters.grown(grow, detail);
    }
    let mut area = PolySet::new();
    area.push(b.corners.to_vec());
    if let Some(width) = b.border.map(|s| s.width + 2 * grow).filter(|&w| w > 0) {
        detail.edges(&mut area, &b.corners, width);
    }
    letters.cut_out_of(area)
}

fn wrapped(board: &Board, b: &TextBox, fp: Option<&Footprint>) -> String {
    let t = &b.text;
    let text = shown(&t.text, board, fp, &t.layer.name());
    ecad_text::wrap(&text, b.column.saturating_sub(text_pen(t)), t.size)
}

fn cut(p: ecad_geom::Vec2) -> Pt {
    pt(p.x as Nm, p.y as Nm)
}

fn letters(t: &Text, text: &str, detail: Detail) -> Letters {
    let mut out = PolySet::new();
    if t.drawn.is_empty() {
        let style = text_style(t);
        // KiCad places such letters by the width in the file, not by the one it draws with.
        let place = ecad_text::Style { pen: t.thickness.unwrap_or(0), ..style };
        ecad_text::layout(text, t.position, &place, |stroke| {
            for w in stroke.windows(2) {
                detail.oval(&mut out, cut(w[0]), cut(w[1]), style.pen);
            }
        });
    } else {
        out.polygons.extend(t.drawn.iter().filter_map(|l| glyph(l)));
    }
    out.simplify();
    Letters(out)
}

fn glyph(outlines: &[Chain]) -> Option<Polygon> {
    let mut rings = outlines.iter().map(super::solid::flat).filter(|r| r.len() > 2);
    Some(Polygon { outline: rings.next()?, holes: rings.collect() })
}

impl Letters {
    fn grown(self, by: Nm, detail: Detail) -> PolySet {
        let mut out = self.0;
        let extra = if detail.fit == Fit::Inside { 0 } else { detail.error };
        if by + extra > 0 && !out.is_empty() {
            out.inflate(by + extra, ecad_poly::Corners::RoundAll, detail.error);
        }
        out
    }

    /// A box around the letters that is turned like them.
    pub fn hull(&self, t: &Text, margin: Nm) -> [Pt; 4] {
        let turn = text_angle(t).0;
        let flat = |p: &Pt| angle::rotated(*p - t.position, -turn) + t.position;
        let points = self.0.polygons.iter().flat_map(|p| &p.outline).map(flat);
        let r = Rect::of(points).grown(margin);
        corners(r).map(|p| angle::rotated(p - t.position, turn) + t.position)
    }

    pub fn cut_from(self, corners: [Pt; 4]) -> PolySet {
        let mut area = PolySet::new();
        area.push(corners.to_vec());
        self.cut_out_of(area)
    }

    pub fn cut_out_of(self, mut out: PolySet) -> PolySet {
        out.subtract(&self.0);
        out
    }
}

fn corners(r: Rect) -> [Pt; 4] {
    [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]
}

/// The dark area around letters that are cut out.
pub fn knockout_margin(t: &Text) -> Nm {
    round(text_pen(t) as f64 / 2.0).max(round(t.size.y as f64 / 9.0))
}

/// What a barcode covers. Nothing if this kind of barcode cannot hold its text.
pub fn barcode_area(board: &Board, b: &Barcode, fp: Option<&Footprint>, error: Nm) -> PolySet {
    let text = shown(&b.text.text, board, fp, &b.layer.name());
    let mut out = PolySet::new();
    let Some(code) = ecad_barcode::encode(b.kind, &text) else { return out };
    let origin = b.position - pt(b.size.x / 2, b.size.y / 2);
    let edge =
        |cell: usize, cells: usize, size: Nm| round(size as f64 * cell as f64 / cells as f64);
    for block in code.blocks() {
        let at =
            |x, y| origin + pt(edge(x, code.width, b.size.x), edge(y, code.height(), b.size.y));
        let r = Rect { min: at(block.x.0, block.y.0), max: at(block.x.1, block.y.1) };
        out.push(corners(r).to_vec());
    }
    if b.text.visible {
        let mut letters = letters(&b.text, &text, Detail { error, fit: Fit::Inside }).0;
        let (code, area) = (out.bounds(), letters.bounds());
        if !area.is_empty() {
            let middle = |r: Rect| r.min.x + (r.max.x - r.min.x) / 2;
            let y = code.max.y - area.min.y + BARCODE_GAP;
            letters.shift(pt(middle(code) - middle(area), y));
            out.append(letters);
        }
    }
    out.fracture();
    if b.knockout && !out.is_empty() {
        // A dark border at least a tenth of the code wide, rounded up to a tenth of a millimetre.
        let step = MM / 10;
        let least = ((b.size.x.min(b.size.y) + 9) / 10 + step - 1) / step * step;
        let by = pt(b.margin.x.max(least), b.margin.y.max(least));
        let r = out.bounds();
        let frame = corners(Rect { min: r.min - by, max: r.max + by });
        out = Letters(out).cut_from(frame);
        out.fracture();
    }
    if b.layer.is_back() {
        out.map(|p| pt(2 * b.position.x - p.x, p.y));
    }
    if b.angle != Angle::ZERO {
        out.map(|p| angle::rotated(p - b.position, b.angle.0) + b.position);
    }
    out
}

impl<'a> Plot<'a> {
    fn text_meta(&self) -> Meta<'a> {
        let copper = self.layer.is_copper();
        Meta::of(if copper { Function::NonConductor } else { Function::None })
    }

    pub fn text(&mut self, t: &Text, fp: Option<&Footprint>) {
        if t.layer != self.layer {
            return;
        }
        let text = shown(&t.text, self.shared.board, fp, &t.layer.name());
        if text.is_empty() {
            return;
        }
        if t.knockout {
            let detail = Detail { error: self.shared.max_error, fit: Fit::Inside };
            self.cut_out(t, letters_area(t, &text, detail, 0));
        } else {
            self.letters(t, &text);
        }
        if self.crossed_out(t, fp) && text.lines().count() == 1 {
            self.strike(t, &text);
        }
    }

    fn cut_out(&mut self, t: &Text, mut area: PolySet) {
        let meta = self.text_meta();
        self.writer.pen(text_pen(t), Function::None);
        area.fracture();
        for p in &area.polygons {
            self.writer.area(Path::closed(&p.outline), &meta);
        }
    }

    fn letters(&mut self, t: &Text, text: &str) {
        let meta = self.text_meta();
        let style = text_style(t);
        self.writer.pen(style.pen, Function::None);
        if !t.drawn.is_empty() {
            for glyph in t.drawn.iter().filter_map(|l| glyph(l)) {
                let mut set = PolySet::from(glyph);
                if !set.polygons[0].holes.is_empty() {
                    set.fracture();
                }
                for p in &set.polygons {
                    self.writer.area(Path::closed(&p.outline), &meta);
                }
            }
            return;
        }
        self.writer.pen(style.pen, meta.function);
        // Every line on its own, as KiCad's plotter does it.
        let lines: Vec<&str> = text.strip_suffix('\n').unwrap_or(text).split('\n').collect();
        let pitch = round(style.size.y as f64 * ecad_text::LINE_PITCH * style.line_spacing);
        let above = match style.v_align {
            Align::Start => 0,
            Align::Center => (lines.len() as Nm - 1) * pitch / 2,
            Align::End => (lines.len() as Nm - 1) * pitch,
        };
        let turn = style.angle.0;
        let mut at = angle::rotated(pt(0, -above), turn) + t.position;
        let next = angle::rotated(pt(0, pitch), turn);
        for line in lines {
            ecad_text::layout(line, at, &style, |stroke| {
                for w in stroke.windows(2) {
                    self.writer.stroke(cut(w[0]), cut(w[1]));
                }
            });
            at += next;
        }
    }

    /// Whether the text names a part that is not to be placed.
    fn crossed_out(&self, t: &Text, fp: Option<&Footprint>) -> bool {
        let reference = t.field.as_deref() == Some("Reference") || t.text == "${REFERENCE}";
        let fab = matches!(self.layer, Layer::F_FAB | Layer::B_FAB);
        self.shared.options.cross_out_dnp
            && fab
            && reference
            && fp.is_some_and(|fp| fp.has_attribute("dnp"))
    }

    fn strike(&mut self, t: &Text, text: &str) {
        let letters = letters(t, text, Detail { error: ROUGH, fit: Fit::Inside });
        let turn = text_angle(t).0;
        let mut area = letters.0;
        area.map(|p| angle::rotated(p - t.position, -turn) + t.position);
        let (r, pen) = (area.bounds(), text_pen(t));
        if r.is_empty() {
            return;
        }
        let y = (r.min.y + r.max.y) / 2;
        let [a, b] = [pt(r.min.x - pen, y), pt(r.max.x + pen, y)]
            .map(|p| angle::rotated(p - t.position, turn) + t.position);
        let meta = self.text_meta();
        self.writer.segment(a, b, pen, &meta);
    }

    /// The text of a box or a table cell, without the border.
    fn boxed_text(&mut self, b: &TextBox, fp: Option<&Footprint>) {
        let t = &b.text;
        if t.layer != self.layer {
            return;
        }
        if t.knockout {
            let detail = Detail { error: self.shared.max_error, fit: Fit::Inside };
            self.cut_out(t, boxed_area(self.shared.board, b, fp, detail, 0));
            return;
        }
        let text = wrapped(self.shared.board, b, fp);
        if !text.is_empty() {
            self.letters(t, &text);
        }
    }

    pub fn text_box(&mut self, b: &TextBox, fp: Option<&'a Footprint>) {
        self.boxed_text(b, fp);
        let Some(Stroke { width, style }) = b.border.filter(|_| b.text.layer == self.layer) else {
            return;
        };
        let geometry = Geometry::Polygon(Chain::from_points(b.corners.to_vec()));
        self.draw(
            &Drawing { style, ..Drawing::line(&geometry, width) },
            &self.shape_meta(fp, None),
        );
    }

    pub fn table(&mut self, t: &Table, fp: Option<&'a Footprint>) {
        for c in &t.cells {
            self.boxed_text(&c.content, fp);
        }
        if t.layer != self.layer {
            return;
        }
        let meta = part_meta(fp);
        let mut line = |a: Pt, b: Pt, stroke: Stroke| {
            if stroke.style == LineStyle::Solid {
                return self.writer.segment(a, b, stroke.width, &meta);
            }
            dashes(&Track::Line(a, b), stroke.style, stroke.width, |a, b| {
                self.writer.segment(a, b, stroke.width, &meta);
            });
        };
        let rows = t.cells.len() / t.columns;
        let cell = |row: usize, column: usize| &t.cells[row * t.columns + column];
        for column in 0..t.columns {
            for row in 0..rows {
                let c = cell(row, column);
                let stroke = t.header.filter(|_| row == 0).or(t.column_lines);
                if c.span.0 > 0 && c.span.1 > 0 && column + c.span.0 < t.columns {
                    let [_, a, b, _] = c.content.corners;
                    stroke.into_iter().for_each(|s| line(a, b, s));
                }
            }
        }
        for row in 0..rows {
            for column in 0..t.columns {
                let c = cell(row, column);
                let stroke = t.header.filter(|_| row == 0).or(t.row_lines);
                if c.span.0 > 0 && c.span.1 > 0 && row + c.span.1 < rows {
                    let [_, _, a, b] = c.content.corners;
                    stroke.into_iter().for_each(|s| line(a, b, s));
                }
            }
        }
        if let Some(stroke) = t.outline {
            let last = (rows - 1, t.columns - 1);
            let a = cell(0, 0).content.corners[0];
            let b = cell(0, last.1).content.corners[1];
            let c = cell(last.0, last.1).content.corners[2];
            let d = cell(last.0, 0).content.corners[3];
            [(a, b), (b, c), (c, d), (d, a)].into_iter().for_each(|(a, b)| line(a, b, stroke));
        }
    }

    /// Nothing if the dimension is on another layer.
    pub fn dimension_text(
        &mut self,
        d: &Dimension,
        fp: Option<&Footprint>,
    ) -> Option<DimensionDrawing> {
        if d.text.layer != self.layer {
            return None;
        }
        let board = self.shared.board;
        let drawing = DimensionDrawing::new(d, |t| shown(t, board, fp, &self.layer.name()));
        if !drawing.text.text.is_empty() {
            self.letters(&drawing.text, &drawing.text.text);
        }
        Some(drawing)
    }

    pub fn dimension(&mut self, d: &Dimension, fp: Option<&Footprint>) {
        let Some(drawing) = self.dimension_text(d, fp) else { return };
        let meta = self.shape_meta(None, None);
        for (a, b) in drawing.lines {
            self.writer.segment(a, b, d.line_width, &meta);
        }
        if let Some((center, radius)) = drawing.circle {
            self.writer.ring(center, 2 * radius, d.line_width, &meta);
        }
    }

    pub fn barcode(&mut self, b: &Barcode, fp: Option<&'a Footprint>) {
        if b.layer != self.layer {
            return;
        }
        let mut area = barcode_area(self.shared.board, b, fp, self.shared.max_error);
        if area.is_empty() {
            return;
        }
        let meta = self.shape_meta(fp, None);
        self.writer.pen(0, meta.function);
        area.fracture();
        area.polygons.iter().for_each(|p| self.writer.region(Path::closed(&p.outline), &meta));
    }
}
