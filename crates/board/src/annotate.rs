//! Reads text boxes, tables and dimensions.

use crate::layer::Layer;
use crate::model::*;
use crate::read::{DEFAULT_TEXT_SIZE, Reader};
use ecad_geom::{Angle, MM, Nm, Pt, Rect, Transform, parse_mm, pt, round};
use ecad_sexpr::NodeId;

/// Before this date a border was there if its width was not negative.
const EXPLICIT_BORDER: u32 = 20230825;

fn plain_text(node: NodeId, text: String, layer: Layer) -> Text {
    Text {
        node,
        field: None,
        text,
        position: Pt::default(),
        angle: Angle::ZERO,
        keep_upright: false,
        layer,
        visible: true,
        knockout: false,
        size: pt(DEFAULT_TEXT_SIZE, DEFAULT_TEXT_SIZE),
        thickness: None,
        bold: false,
        italic: false,
        mirror: false,
        h_align: HAlign::Left,
        v_align: VAlign::Center,
        line_spacing: 1.0,
        font: None,
        drawn: Vec::new(),
    }
}

impl Reader<'_> {
    /// Its place is on the board, even in a footprint.
    pub fn barcode(&mut self, node: NodeId) -> Option<Barcode> {
        let doc = self.doc;
        let at = doc.find(node, "at")?;
        let word = |name| doc.find(node, name).map_or("", |n| self.word(n, 0));
        let level = match word("ecc_level") {
            "M" | "m" => Correction::Medium,
            "Q" | "q" => Correction::Quartile,
            "H" | "h" => Correction::High,
            _ => Correction::Low,
        };
        let kind = match word("type") {
            "code39" => BarcodeKind::Code39,
            "code128" => BarcodeKind::Code128,
            "datamatrix" | "data_matrix" => BarcodeKind::DataMatrix,
            "microqr" | "micro_qr" => BarcodeKind::MicroQr(level),
            "qr" | "qrcode" | "" => BarcodeKind::Qr(level),
            other => {
                self.warn(node, format!("'{other}' is not a known kind of barcode"));
                return None;
            }
        };
        let layer = self.layer(node).unwrap_or(Layer::DWGS);
        let content = doc
            .find(node, "text")
            .map_or(String::new(), |n| self.text(n, 0));
        let mut text = plain_text(node, content, layer);
        text.h_align = HAlign::Center;
        text.visible = !self.flag(node, "hide");
        if let Some(height) = self.length(node, "text_height") {
            text.size = pt(height.max(1), height.max(1));
        }
        let position = self.point(at);
        Some(Barcode {
            kind,
            text,
            position,
            angle: Angle(self.number(at, 2).unwrap_or(0.0)),
            size: doc
                .find(node, "size")
                .map_or(pt(40 * MM, 40 * MM), |n| self.point(n)),
            layer,
            knockout: self.flag(node, "knockout"),
            margin: doc
                .find(node, "margins")
                .map_or(Pt::default(), |n| self.point(n)),
            locked: self.flag(node, "locked"),
        })
    }

    /// `gr_text_box`, `fp_text_box` or `table_cell`.
    pub fn text_box(&mut self, node: NodeId, fp: Option<&Transform>) -> Option<TextBox> {
        let doc = self.doc;
        let mut args = doc.args(node).skip_while(|&a| doc.raw(a) == "locked");
        let content = args
            .next()
            .map_or(String::new(), |a| doc.text(a).into_owned());
        let angle = doc
            .find(node, "angle")
            .and_then(|n| self.number(n, 0))
            .unwrap_or(0.0);
        let angle = (Angle(angle) + fp.map_or(Angle::ZERO, |fp| fp.rotate)).normalized();
        let layer = self.layer(node).unwrap_or(Layer::F_SILK);
        let knockout = self.flag(node, "knockout");
        let mut text = Text {
            angle,
            knockout,
            ..plain_text(node, content, layer)
        };
        // Unlike other text it does not stretch with its footprint.
        self.text_style(node, None, &mut text);

        let mut point = |name| doc.find(node, name).map(|n| self.point(n));
        let corners = if let (Some(start), Some(end)) = (point("start"), point("end")) {
            upright_box(start, end, angle, fp)
        } else if let Some(pts) = doc.find(node, "pts") {
            let mut chain = self.chain(pts);
            if let Some(fp) = fp {
                chain.transform(fp);
            }
            let half = self.stroke(node).0.unwrap_or(0).max(0) / 2;
            sort_corners(chain.points(), angle, half)?
        } else {
            self.warn(node, "a text box needs two corners or an outline");
            return None;
        };

        let (width, style) = self.stroke(node);
        let border = match doc.find(node, "border") {
            Some(n) => self.word(n, 0) != "no",
            None => self.version >= EXPLICIT_BORDER || width.is_some_and(|w| w >= 0),
        };
        // Left, top, right and bottom.
        let margins: Vec<Nm> = doc
            .find(node, "margins")
            .into_iter()
            .flat_map(|m| doc.args(m))
            .filter_map(|a| parse_mm(doc.raw(a)))
            .collect();
        let margins: [Nm; 4] = margins.try_into().unwrap_or_else(|_| {
            let half = round(width.unwrap_or(-1) as f64 / 2.0);
            [half + round(text.size.y as f64 * 0.75); 4]
        });
        let [left, top, right, bottom] = margins;

        text.position = anchor(&text, &corners, margins);
        let sideways = if angle.0 % 180.0 == 0.0 {
            left + right
        } else {
            top + bottom
        };
        Some(TextBox {
            column: corners[0].distance(corners[1]) as Nm - sideways,
            text,
            corners,
            border: border.then_some(Stroke {
                width: width.unwrap_or(0).max(0),
                style,
            }),
            locked: self.flag(node, "locked"),
        })
    }

    pub fn table(&mut self, node: NodeId, fp: Option<&Transform>) -> Option<Table> {
        let doc = self.doc;
        let columns = doc
            .find(node, "column_count")
            .and_then(|n| self.word(n, 0).parse().ok())?;
        let mut cells = Vec::new();
        for c in doc
            .find(node, "cells")
            .into_iter()
            .flat_map(|c| doc.find_all(c, "table_cell"))
        {
            let span = doc.find(c, "span");
            let span = |i| span.and_then(|s| self.word(s, i).parse().ok()).unwrap_or(1);
            let span = (span(0), span(1));
            cells.push(Cell {
                content: self.text_box(c, fp)?,
                span,
            });
        }
        if columns == 0 || cells.is_empty() || cells.len() % columns != 0 {
            self.warn(
                node,
                format!("{} cells do not fill {columns} columns", cells.len()),
            );
            return None;
        }
        let mut lines = |part: &str| {
            let n = doc.find(node, part);
            let (width, style) = n.map_or((None, LineStyle::Solid), |n| self.stroke(n));
            let stroke = width
                .filter(|&w| w >= 0)
                .map(|width| Stroke { width, style });
            move |r: &Reader, name| {
                let off = n
                    .and_then(|n| doc.find(n, name))
                    .is_some_and(|f| r.word(f, 0) == "no");
                stroke.filter(|_| !off)
            }
        };
        let (border, separators) = (lines("border"), lines("separators"));
        Some(Table {
            node,
            layer: self.layer(node).unwrap_or(cells[0].content.text.layer),
            locked: self.flag(node, "locked"),
            columns,
            outline: border(self, "external"),
            header: border(self, "header"),
            row_lines: separators(self, "rows"),
            column_lines: separators(self, "cols"),
            cells,
        })
    }

    /// Its place is on the board, even in a footprint.
    pub fn dimension(&mut self, node: NodeId) -> Option<Dimension> {
        let doc = self.doc;
        let text = match doc.find(node, "gr_text") {
            Some(n) => self.text_item(n, None),
            None => Text {
                field: None,
                text: String::new(),
                layer: self.layer(node).unwrap_or(Layer::DWGS),
                ..self.text_item(node, None)
            },
        };
        let mut d = Dimension {
            node,
            kind: DimensionKind::Center,
            start: Pt::default(),
            end: Pt::default(),
            text,
            text_place: TextPlace::Outside,
            align_text: true,
            format: DimensionFormat {
                prefix: String::new(),
                suffix: String::new(),
                units: Units::Inch,
                units_style: UnitsStyle::Bare,
                precision: 4,
                instead: None,
                trim_zeroes: false,
            },
            line_width: 200_000,
            arrow_length: 1_270_000,
            inward: false,
            extension_offset: 0,
            extension_height: 586_419,
            locked: self.flag(node, "locked"),
        };
        if let Some(layer) = self.layer(node) {
            d.text.layer = layer;
        }
        let Some(kind) = doc.find(node, "type") else {
            return self.old_dimension(d);
        };
        let pts: Vec<Pt> = doc
            .find(node, "pts")
            .into_iter()
            .flat_map(|p| doc.find_all(p, "xy"))
            .map(|p| self.point(p))
            .collect();
        let &[start, end] = &pts[..] else {
            self.warn(node, "a dimension needs two points");
            return None;
        };
        (d.start, d.end) = (start, end);
        let height = self.length(node, "height").unwrap_or(0);
        let int = |r: &Self, n: NodeId, name| {
            doc.find(n, name)
                .and_then(|n| r.word(n, 0).parse::<i32>().ok())
        };
        d.kind = match self.word(kind, 0) {
            "aligned" => DimensionKind::Aligned { height },
            "orthogonal" => {
                let vertical = int(self, node, "orientation").unwrap_or(0) > 0;
                DimensionKind::Orthogonal { height, vertical }
            }
            "leader" => {
                d.format.units_style = UnitsStyle::None;
                d.format.instead = Some("Leader".into());
                d.align_text = false;
                DimensionKind::Leader {
                    frame: TextFrame::None,
                }
            }
            "radial" => {
                d.format.units_style = UnitsStyle::None;
                d.format.prefix = "R ".into();
                let leader = self.length(node, "leader_length").unwrap_or(3 * 1_270_000);
                DimensionKind::Radial { leader }
            }
            "center" => {
                d.format.units_style = UnitsStyle::None;
                d.format.instead = Some(String::new());
                DimensionKind::Center
            }
            other => {
                self.warn(node, format!("unknown dimension type '{other}'"));
                return None;
            }
        };
        if let Some(n) = doc.find(node, "format") {
            let text = |r: &Self, name| doc.find(n, name).map(|n| r.text(n, 0));
            let f = &mut d.format;
            f.prefix = text(self, "prefix").unwrap_or(std::mem::take(&mut f.prefix));
            f.suffix = text(self, "suffix").unwrap_or_default();
            f.instead = text(self, "override_value").or(f.instead.take());
            f.trim_zeroes = self.flag(n, "suppress_zeroes");
            match int(self, n, "units") {
                Some(0) => f.units = Units::Inch,
                Some(1) => f.units = Units::Mils,
                Some(_) => f.units = Units::Mm,
                None => {}
            }
            match int(self, n, "units_format") {
                Some(0) => f.units_style = UnitsStyle::None,
                Some(1) => f.units_style = UnitsStyle::Bare,
                Some(_) => f.units_style = UnitsStyle::Parentheses,
                None => {}
            }
            f.precision = match int(self, n, "precision").unwrap_or(4) {
                // From 6 on it means a sensible number for the unit, plus or minus some.
                p if p >= 6 => {
                    p - match f.units {
                        Units::Mils => 7,
                        Units::Mm => 5,
                        _ => 4,
                    }
                }
                p => p,
            }
            .clamp(0, 9) as usize;
        }
        if let Some(n) = doc.find(node, "style") {
            d.align_text = self.flag(n, "keep_text_aligned");
            d.line_width = self.length(n, "thickness").unwrap_or(d.line_width);
            d.arrow_length = self.length(n, "arrow_length").unwrap_or(d.arrow_length);
            d.extension_offset = self.length(n, "extension_offset").unwrap_or(0);
            d.extension_height = self
                .length(n, "extension_height")
                .unwrap_or(d.extension_height);
            d.inward = doc
                .find(n, "arrow_direction")
                .is_some_and(|a| self.word(a, 0) == "inward");
            d.text_place = match int(self, n, "text_position_mode").unwrap_or(0) {
                0 => TextPlace::Outside,
                1 => TextPlace::Inline,
                _ => TextPlace::Manual,
            };
            if let DimensionKind::Leader { frame } = &mut d.kind {
                *frame = match int(self, n, "text_frame") {
                    Some(1) => TextFrame::Rect,
                    Some(2) => TextFrame::Circle,
                    _ => TextFrame::None,
                };
            }
        }
        Some(d)
    }

    /// Before KiCad 6 a dimension was stored as the lines it is drawn with.
    fn old_dimension(&mut self, mut d: Dimension) -> Option<Dimension> {
        let (doc, node) = (self.doc, d.node);
        let mut points = |name| -> Option<(Pt, Pt)> {
            let pts = doc.find(doc.find(node, name)?, "pts")?;
            let mut xy = doc.find_all(pts, "xy").map(|p| self.point(p));
            Some((xy.next()?, xy.next()?))
        };
        let (Some(a), Some(b), Some(bar)) =
            (points("feature1"), points("feature2"), points("crossbar"))
        else {
            self.warn(node, "a dimension has no lines");
            return None;
        };
        (d.start, d.end) = (a.0, b.0);
        // The bar was stored from end to start.
        let up = (bar.1 - d.start).vec();
        let along = (bar.0 - bar.1).vec();
        let height = up.length() as Nm;
        d.kind = DimensionKind::Aligned {
            height: if up.cross(along) > 0.0 {
                -height
            } else {
                height
            },
        };
        d.line_width = self.length(node, "width").unwrap_or(d.line_width);
        d.format.units = units_of(&d.text.text);
        Some(d)
    }
}

/// The unit a value such as `12,5 mm` was written with.
fn units_of(text: &str) -> Units {
    let number = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+');
    let unit = text
        .trim()
        .trim_start_matches(number)
        .trim_start()
        .to_lowercase();
    let unit: String = unit.chars().take(2).collect();
    match unit.as_str() {
        "in" | "\"" => Units::Inch,
        "mi" | "th" => Units::Mils,
        "cm" => Units::Cm,
        "um" | "\u{b5}m" | "\u{3bc}m" => Units::Um,
        _ => Units::Mm,
    }
}

/// Corners of a box that is stored as if its text were level, and turned around its middle.
fn upright_box(start: Pt, end: Pt, angle: Angle, fp: Option<&Transform>) -> [Pt; 4] {
    let mut r = Rect::of([start, end]);
    if let Some(fp) = fp {
        let middle = pt((start.x + end.x) / 2, (start.y + end.y) / 2);
        let half = |a: Nm, b: Nm, scale: f64| round(((b - a).abs() / 2) as f64 * scale).abs();
        let half = pt(
            half(start.x, end.x, fp.scale.0),
            half(start.y, end.y, fp.scale.1),
        );
        let middle = fp.apply(middle);
        r = Rect {
            min: middle - half,
            max: middle + half,
        };
    }
    let center = pt((r.min.x + r.max.x) / 2, (r.min.y + r.max.y) / 2);
    [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]
        .map(|p| (p - center).rotated(angle) + center)
}

/// Puts the corners of an outline in order, seen along the text.
fn sort_corners(points: &[Pt], angle: Angle, half: Nm) -> Option<[Pt; 4]> {
    let turns = (angle.0 / 90.0) as usize;
    // Clockwise from the left, or from the top left for a level box.
    let mut corners = if angle.0 % 90.0 == 0.0 {
        // KiCad counts the border's width here, but not for a box at another angle.
        let r = Rect::of(points.iter().copied()).grown(half);
        [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]
    } else {
        [
            *points.iter().min_by_key(|p| p.x)?,
            *points.iter().min_by_key(|p| p.y)?,
            *points.iter().rev().max_by_key(|p| p.x)?,
            *points.iter().rev().max_by_key(|p| p.y)?,
        ]
    };
    corners.rotate_right(turns % 4);
    Some(corners)
}

fn anchor(t: &Text, c: &[Pt; 4], [left, top, right, bottom]: [Nm; 4]) -> Pt {
    let h = match (t.h_align, t.mirror) {
        (HAlign::Left, true) => HAlign::Right,
        (HAlign::Right, true) => HAlign::Left,
        (h, _) => h,
    };
    let mean = |a: Pt, b: Pt| pt((a.x + b.x) / 2, (a.y + b.y) / 2);
    let along = |a: Pt, b: Pt| match h {
        HAlign::Left => a,
        HAlign::Center => mean(a, b),
        HAlign::Right => b,
    };
    let at = match t.v_align {
        VAlign::Top => along(c[0], c[1]),
        VAlign::Center => mean(along(c[0], c[1]), along(c[3], c[2])),
        VAlign::Bottom => along(c[3], c[2]),
    };
    let x = match h {
        HAlign::Left => left,
        HAlign::Center => 0,
        HAlign::Right => -right,
    };
    let y = match t.v_align {
        VAlign::Top => top,
        VAlign::Center => 0,
        VAlign::Bottom => -bottom,
    };
    at + pt(x, y).rotated(t.angle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Board;

    fn board(items: &str) -> Board {
        let layers = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (17 "Dwgs.User" user))"#;
        Board::parse(format!("(kicad_pcb (version 20250901) {layers} {items})")).unwrap()
    }

    #[test]
    fn turned_box_keeps_its_middle() {
        let b = board(
            r#"(gr_text_box "x" (start 0 0) (end 10 4) (angle 90) (margins 1 1 1 1)
                (layer "Dwgs.User") (border yes) (stroke (width 0.1) (type solid))
                (effects (font (size 1 1)) (justify left top)))"#,
        );
        let t = &b.text_boxes[0];
        let mm = |x, y| pt(x * 1_000_000, y * 1_000_000);
        // Read from below, the text starts at the bottom left.
        assert_eq!(t.corners, [mm(3, 7), mm(3, -3), mm(7, -3), mm(7, 7)]);
        assert_eq!(t.text.position, mm(4, 6));
        assert_eq!(t.column, 8_000_000);
    }

    #[test]
    fn old_dimensions_know_their_height() {
        let b = board(
            r#"(dimension 10 (width 0.15) (layer Dwgs.User)
                (gr_text "10,000 mm" (at 5 -3) (layer Dwgs.User) (effects (font (size 1 1))))
                (feature1 (pts (xy 0 0) (xy 0 -3))) (feature2 (pts (xy 10 0) (xy 10 -3)))
                (crossbar (pts (xy 10 -2) (xy 0 -2))))"#,
        );
        let d = &b.dimensions[0];
        assert_eq!(d.kind, DimensionKind::Aligned { height: -2_000_000 });
        assert_eq!((d.start, d.end), (pt(0, 0), pt(10_000_000, 0)));
        assert_eq!(d.format.units, Units::Mm);
    }
}
