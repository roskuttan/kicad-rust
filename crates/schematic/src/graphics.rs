//! What pages and symbols look like: figures, texts, boxes and tables.

use crate::read::Reader;
use ecad_geom::{
    Angle, Arc, Chain, Color, EndShape, Fill, Geometry, HAlign, LineEnd, LineStyle, Nm, Pt,
    VAlign, pt, round,
};
use ecad_sexpr::{Kind, NodeId};

#[derive(Debug, Clone)]
pub struct Drawing {
    pub node: NodeId,
    /// 0 means every unit, and every body style. Always 0 for drawings on a page.
    pub unit: u32,
    pub body: u32,
    /// Only shown in the symbol editor.
    pub private: bool,
    pub kind: DrawingKind,
}

#[derive(Debug, Clone)]
pub enum DrawingKind {
    Figure(Figure),
    Note(Note),
    Box(NoteBox),
    Table(Table),
    /// An area whose contents follow the rules of a directive label.
    RuleArea(Figure),
}

#[derive(Debug, Clone)]
pub struct Figure {
    pub geometry: Geometry,
    /// Whether a polygon has its last edge. Without it, it is only closed to be filled.
    pub closed: bool,
    pub pen: Pen,
    pub fill: Paint,
    pub ends: [Option<LineEnd>; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pen {
    /// `None` for the width of the project, and less than 0 for no line at all.
    pub width: Option<Nm>,
    /// `None` for the style of the net or of the project.
    pub style: Option<LineStyle>,
    pub color: Option<Color>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Paint {
    #[default]
    None,
    /// In the colour of the outline.
    Outline,
    /// In the usual colour of symbol bodies.
    Body,
    Color(Option<Color>),
    Hatch(Fill, Option<Color>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    /// Width and height of a letter.
    pub size: Pt,
    /// Of the regular weight, also when `bold`. `None` for the pen of the project.
    pub thickness: Option<Nm>,
    pub bold: bool,
    pub italic: bool,
    pub hidden: bool,
    pub h_align: HAlign,
    pub v_align: VAlign,
    pub line_spacing: f64,
    /// `None` for KiCad's own stroke font.
    pub font: Option<String>,
    pub color: Option<Color>,
}

#[derive(Debug, Clone)]
pub struct Note {
    pub text: String,
    pub at: Pt,
    pub vertical: bool,
    pub style: TextStyle,
}

/// Text that breaks its lines to fit into a box.
#[derive(Debug, Clone)]
pub struct NoteBox {
    pub node: NodeId,
    pub text: String,
    /// Opposite corners.
    pub from: Pt,
    pub to: Pt,
    pub vertical: bool,
    pub style: TextStyle,
    pub margins: Margins,
    pub pen: Pen,
    pub fill: Paint,
    /// How many columns and rows a cell of a table takes. 0 if another cell covers it.
    pub span: (u32, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Margins {
    pub left: Nm,
    pub top: Nm,
    pub right: Nm,
    pub bottom: Nm,
}

#[derive(Debug, Clone)]
pub struct Table {
    pub columns: usize,
    /// Row by row.
    pub cells: Vec<NoteBox>,
    pub outline: bool,
    /// The lines around the first row have the pen of the outline.
    pub header: bool,
    pub outline_pen: Pen,
    pub row_lines: bool,
    pub column_lines: bool,
    pub line_pen: Pen,
}

/// The size of texts that do not give one.
const TEXT_SIZE: Nm = 1_270_000;
const BOLD: f64 = 1.6;
/// Up to this format, the thickness of bold text was that of the bold strokes.
const LAST_BOLD_THICKNESS: u32 = 20260825;
/// Up to this format, lines without a style were dashed.
const LAST_DASHED: u32 = 20211123;

impl Reader<'_> {
    /// A drawing of a page or, with `lib`, of a symbol, where y points up.
    pub fn drawing(&self, n: NodeId, lib: bool) -> Option<Drawing> {
        let doc = self.doc;
        let kind = match doc.head(n)? {
            "text" => DrawingKind::Note(self.note(n, lib)),
            "text_box" => DrawingKind::Box(self.note_box(n, lib)),
            "table" => DrawingKind::Table(self.table(n)),
            "rule_area" => {
                let mut f = self.figure(doc.find(n, "polyline")?, lib)?;
                f.closed = true;
                DrawingKind::RuleArea(f)
            }
            _ => DrawingKind::Figure(self.figure(n, lib)?),
        };
        let private = doc.arg(n, 0).is_some_and(|a| doc.kind(a) == Kind::Atom && doc.raw(a) == "private");
        Some(Drawing { node: n, unit: 0, body: 0, private, kind })
    }

    fn point_of(&self, n: NodeId, head: &str, lib: bool) -> Option<Pt> {
        let p = self.point(self.doc.find(n, head)?);
        Some(if lib { pt(p.x, -p.y) } else { p })
    }

    fn length_of(&self, n: NodeId, head: &str) -> Option<Nm> {
        self.doc.find(n, head).map(|c| self.length(c, 0))
    }

    fn number(&self, n: NodeId, index: usize) -> Option<f64> {
        self.doc.raw(self.doc.arg(n, index)?).parse().ok()
    }

    fn figure(&self, n: NodeId, lib: bool) -> Option<Figure> {
        let doc = self.doc;
        let get = |head| self.point_of(n, head, lib);
        let points = || -> Option<Vec<Pt>> {
            let flip = |p: Pt| if lib { pt(p.x, -p.y) } else { p };
            Some(doc.find_all(doc.find(n, "pts")?, "xy").map(|p| flip(self.point(p))).collect())
        };
        let mut closed = true;
        let geometry = match doc.head(n)? {
            "polyline" => {
                let mut p = points()?;
                closed = p.len() > 3 && p.first() == p.last();
                if closed {
                    p.pop();
                }
                Geometry::Polygon(Chain::from_points(p))
            }
            "rectangle" => {
                let radius = self.length_of(n, "radius").unwrap_or(0);
                Geometry::Rect { a: get("start")?, b: get("end")?, radius, angle: Angle::ZERO }
            }
            "circle" => {
                Geometry::Circle { center: get("center")?, radius: self.length_of(n, "radius")? }
            }
            "arc" => self.arc(n, lib)?,
            "bezier" => Geometry::Bezier(points()?.get(..4)?.try_into().ok()?),
            "ellipse" | "ellipse_arc" => {
                let angle = |head| doc.find(n, head).and_then(|c| self.number(c, 0)).map(Angle);
                let arc = doc.head(n) == Some("ellipse_arc");
                Geometry::Ellipse {
                    center: get("center")?,
                    major: self.length_of(n, "major_radius")?,
                    minor: self.length_of(n, "minor_radius")?,
                    rotation: angle("rotation_angle").unwrap_or_default(),
                    arc: arc.then(|| Some((angle("start_angle")?, angle("end_angle")?))).flatten(),
                }
            }
            _ => return None,
        };
        let mut pen = self.pen(n);
        if !lib && doc.head(n) == Some("polyline") && self.version <= LAST_DASHED && doc.find(n, "stroke").is_some() {
            pen.style = pen.style.or(Some(LineStyle::Dash));
        }
        let ends = ["start_shape", "end_shape"].map(|head| self.line_end(n, head));
        Some(Figure { geometry, closed, pen, fill: self.paint(n, lib, pen), ends })
    }

    fn arc(&self, n: NodeId, lib: bool) -> Option<Geometry> {
        let (start, end) = (self.point_of(n, "start", lib)?, self.point_of(n, "end", lib)?);
        let arc = match self.point_of(n, "mid", lib) {
            Some(mid) => Arc { start, mid, end },
            // Early files give the centre instead. The arc is never more than half a circle.
            None => {
                let center = self.point_of(self.doc.find(n, "radius")?, "at", lib)?.vec();
                let (a, b) = (start.vec() - center, end.vec() - center);
                let across = a + b;
                let out = if across.length() < 1000.0 {
                    a.rotated(Angle(90.0))
                } else {
                    across.scaled(a.length() / across.length())
                };
                Arc { start, mid: (center + out).round(), end }
            }
        };
        let straight = arc.circle().is_none();
        Some(if straight { Geometry::Line(start, end) } else { Geometry::Arc(arc) })
    }

    pub fn color(&self, n: NodeId) -> Option<Color> {
        let c = self.doc.find(n, "color")?;
        let part = |i| self.number(c, i).unwrap_or(0.0);
        let alpha = (part(3).clamp(0.0, 1.0) * 255.0).round();
        let color = [part(0), part(1), part(2), alpha].map(|v| v as u8);
        (color != [0; 4]).then_some(Color(color))
    }

    pub fn pen(&self, n: NodeId) -> Pen {
        let Some(s) = self.doc.find(n, "stroke") else { return Pen::default() };
        let style = match self.text_of(s, "type").as_str() {
            "solid" => Some(LineStyle::Solid),
            "dash" => Some(LineStyle::Dash),
            "dot" => Some(LineStyle::Dot),
            "dash_dot" => Some(LineStyle::DashDot),
            "dash_dot_dot" => Some(LineStyle::DashDotDot),
            _ => None,
        };
        let width = self.length_of(s, "width").filter(|&w| w != 0);
        Pen { width, style, color: self.color(s) }
    }

    pub fn paint(&self, n: NodeId, lib: bool, pen: Pen) -> Paint {
        let Some(f) = self.doc.find(n, "fill") else { return Paint::None };
        let color = self.color(f);
        match self.text_of(f, "type").as_str() {
            "outline" if lib => Paint::Outline,
            "outline" => Paint::Color(pen.color),
            "background" => Paint::Body,
            "color" => Paint::Color(color),
            "hatch" => Paint::Hatch(Fill::Hatch, color),
            "reverse_hatch" => Paint::Hatch(Fill::ReverseHatch, color),
            "cross_hatch" => Paint::Hatch(Fill::CrossHatch, color),
            // Sheet symbols only have a colour.
            "" if color.is_some() => Paint::Color(color),
            _ => Paint::None,
        }
    }

    fn line_end(&self, n: NodeId, head: &str) -> Option<LineEnd> {
        let n = self.doc.find(n, head)?;
        let shape = match self.text(n, 0).as_str() {
            "arrow" => EndShape::Arrow,
            "arrow_open" => EndShape::OpenArrow,
            "circle" => EndShape::Circle,
            "square" => EndShape::Square,
            _ => return None,
        };
        let pen = self.doc.find(n, "stroke").and_then(|s| self.length_of(s, "width"));
        Some(LineEnd {
            shape,
            length: self.length_of(n, "length").unwrap_or(0),
            width: self.length_of(n, "width").unwrap_or(0),
            pen: pen.unwrap_or(0),
        })
    }

    pub fn text_style(&self, n: NodeId) -> TextStyle {
        let doc = self.doc;
        let mut t = TextStyle {
            size: pt(TEXT_SIZE, TEXT_SIZE),
            thickness: None,
            bold: false,
            italic: false,
            hidden: self.flag(n, "hide", false),
            h_align: HAlign::Center,
            v_align: VAlign::Center,
            line_spacing: 1.0,
            font: None,
            color: None,
        };
        let Some(e) = doc.find(n, "effects") else { return t };
        t.hidden |= self.flag(e, "hide", false);
        if let Some(f) = doc.find(e, "font") {
            if let Some(s) = doc.find(f, "size") {
                t.size = pt(self.length(s, 1), self.length(s, 0));
            }
            t.bold = self.flag(f, "bold", false);
            t.italic = self.flag(f, "italic", false);
            t.font = doc.find(f, "face").map(|c| self.text(c, 0));
            t.thickness = self.length_of(f, "thickness").filter(|&w| w > 100);
            if t.bold && t.font.is_none() && self.version <= LAST_BOLD_THICKNESS {
                t.thickness = t.thickness.map(|w| round(w as f64 / BOLD));
            }
            t.color = self.color(f);
            if let Some(v) = doc.find(f, "line_spacing").and_then(|c| self.number(c, 0)) {
                t.line_spacing = v;
            }
        }
        for a in doc.find(e, "justify").into_iter().flat_map(|j| doc.args(j)) {
            match doc.raw(a) {
                "left" => t.h_align = HAlign::Left,
                "right" => t.h_align = HAlign::Right,
                "top" => t.v_align = VAlign::Top,
                "bottom" => t.v_align = VAlign::Bottom,
                _ => {}
            }
        }
        t
    }

    /// The first text that is not a word such as `private`.
    fn own_text(&self, n: NodeId) -> String {
        let doc = self.doc;
        let private = doc.arg(n, 0).is_some_and(|a| doc.kind(a) == Kind::Atom && doc.raw(a) == "private");
        self.text(n, private as usize)
    }

    /// Whether text at this angle runs up the page. The other way round counts as the same.
    pub fn is_vertical(&self, n: NodeId) -> bool {
        self.degrees(n).rem_euclid(180) == 90
    }

    fn note(&self, n: NodeId, lib: bool) -> Note {
        // Only here, the library counts in tenths of a degree.
        let vertical = if lib { self.degrees(n) == 900 } else { self.is_vertical(n) };
        let at = self.point_of(n, "at", lib).unwrap_or_default();
        let text = self.overbars(self.own_text(n));
        Note { text, at, vertical, style: self.text_style(n) }
    }

    fn note_box(&self, n: NodeId, lib: bool) -> NoteBox {
        let doc = self.doc;
        let get = |head| self.point_of(n, head, lib);
        let from = get("at").or(get("start")).unwrap_or_default();
        let to = get("end").unwrap_or_else(|| from + get("size").unwrap_or_default());
        let (style, pen) = (self.text_style(n), self.pen(n));
        let margins = match doc.find(n, "margins") {
            Some(m) => Margins {
                left: self.length(m, 0),
                top: self.length(m, 1),
                right: self.length(m, 2),
                bottom: self.length(m, 3),
            },
            None => {
                let size = style.size.y as f64;
                let m = match lib {
                    true => round(size * 0.8),
                    false => round(pen.width.unwrap_or(0) as f64 / 2.0) + round(size * 0.75),
                };
                Margins { left: m, top: m, right: m, bottom: m }
            }
        };
        let span = doc.find(n, "span").map_or((1, 1), |s| {
            let get = |i| self.number(s, i).unwrap_or(1.0) as u32;
            (get(0), get(1))
        });
        NoteBox {
            node: n,
            text: self.own_text(n),
            from,
            to,
            vertical: self.is_vertical(n),
            style,
            margins,
            pen,
            fill: self.paint(n, lib, pen),
            span,
        }
    }

    fn table(&self, n: NodeId) -> Table {
        let doc = self.doc;
        let (border, lines) = (doc.find(n, "border"), doc.find(n, "separators"));
        let flag = |c: Option<NodeId>, head| c.is_some_and(|c| self.flag(c, head, false));
        let cells = doc.find(n, "cells");
        Table {
            columns: self.int(n, "column_count").unwrap_or(1).max(1) as usize,
            cells: cells
                .into_iter()
                .flat_map(|c| doc.find_all(c, "table_cell"))
                .map(|c| self.note_box(c, false))
                .collect(),
            outline: flag(border, "external"),
            header: flag(border, "header"),
            outline_pen: border.map_or(Pen::default(), |c| self.pen(c)),
            row_lines: flag(lines, "rows"),
            column_lines: flag(lines, "cols"),
            line_pen: lines.map_or(Pen::default(), |c| self.pen(c)),
        }
    }
}
