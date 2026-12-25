//! Lines, areas, texts and pictures.

use super::super::row::Row;
use super::super::shape::{self, MIL, mil};
use super::Converter;
use super::layers::number;
use crate::board::content;
use crate::board::draw::{THIN, is_near, rims, solid, whole_circle};
use crate::path::Path;
use crate::record::Origin;
use ecad_geom::{Angle, Geometry, HAlign, Nm, Pt, VAlign, pt};
use ecad_import::Level;
use ecad_import::board::*;

use ecad_poly::PolySet;

/// How large letters are as a part of the size, across and up. Measured on the letters that files
/// have.
const LETTERS: (f64, f64) = (0.55, 0.6);

/// The same for other fonts, whose letters take more of it.
const OTHER_LETTERS: (f64, f64) = (0.6, 0.7);

/// Areas that are not filled, by the words of either version.
fn is_hollow(style: &str) -> bool {
    matches!(style, "NONE" | "HOLLOW")
}

impl Converter<'_> {
    /// The lines of something that is not filled.
    pub fn lines(&self, r: &Row) -> Vec<Geometry> {
        let point = |x: &str, y: &str| {
            let (x, y) = (r.number(x).unwrap_or(0.0), r.number(y).unwrap_or(0.0));
            ecad_geom::Vec2 { x: x * MIL, y: -y * MIL }
        };
        let width = r.number("width").map_or(0, mil);
        match r.kind.as_str() {
            "LINE" | "ARC" => {
                let (a, b) = (point("startX", "startY"), point("endX", "endY"));
                let angle = r.number("angle").filter(|_| r.kind == "ARC").unwrap_or(0.0);
                let step = shape::arc(a, b, angle);
                let run = crate::path::Run { start: a, steps: vec![step], closed: false };
                whole_circle(Path { runs: vec![run] }.lines(self.origin), width)
            }
            _ => shape::lines(&shape::path(r.get("path"), MIL), self.origin, width),
        }
    }

    /// A line or an area as drawings, in the places of the board or the footprint it is in.
    pub fn draw(&mut self, r: &Row) -> Vec<Drawing> {
        let layer = r.count("layerId").unwrap_or(0);
        let mut out = Vec::new();
        for l in self.on(r) {
            match r.kind.as_str() {
                "LINE" | "ARC" | "POLY" => {
                    let width = r.number("width").map(mil).filter(|w| *w > 0).unwrap_or(THIN);
                    out.extend(self.lines(r).into_iter().map(|g| Drawing::line(g, width, l)));
                }
                "FILL" => {
                    let path = shape::path(r.get("path"), MIL);
                    let on_part = (number::BODY..=number::FREE_LEADS).contains(&layer);
                    if l == Layer::EDGE {
                        let lines = shape::lines(&path, self.origin, 0);
                        out.extend(lines.into_iter().map(|g| Drawing::line(g, THIN, l)));
                    } else if on_part || is_hollow(&r.text("fillStyle")) {
                        out.extend(rims(&path.area(self.origin), l));
                    } else {
                        out.extend(round_or_solid(&path, self.origin, l));
                    }
                }
                _ => out.extend(solid(&self.picture(r, l), l)),
            }
        }
        let count = out.len();
        out.retain(|d| is_near(&d.geometry));
        if out.len() < count {
            let text = "Lines that lie more than a metre away from the board";
            self.report.item(Level::Lost, text, r.kind.as_str());
        }
        out
    }

    /// The area of a picture. It has a scale of its own.
    fn picture(&mut self, r: &Row, layer: Layer) -> PolySet {
        let mut area = shape::path(r.get("path"), MIL).area(Origin::default());
        let there = area.bounds();
        let (w, h) = there.size();
        if area.is_empty() || w <= 0 || h <= 0 {
            self.report.item(Level::Lost, "Pictures that nothing here reads", r.kind.as_str());
            return PolySet::new();
        }
        let get = |name: &str| r.number(name).unwrap_or(0.0) * MIL;
        let size = |name: &str, own: i64| match r.number(name) {
            Some(v) if v > 0.0 => f64::from(mil(v)) / own as f64,
            _ => 1.0,
        };
        let (sx, sy) = (size("width", w), size("height", h));
        let start = self.origin.place(get("startX"), -get("startY"));
        let turn = Angle(r.number("angle").unwrap_or(0.0));
        let mirror = layer.is_back() != r.yes("mirror");
        area.map(|p| {
            let p = p - there.min;
            let (x, y) = (f64::from(p.x) * sx, f64::from(p.y) * sy);
            let p = pt(ecad_geom::round(x), ecad_geom::round(y)).rotated(turn);
            pt(if mirror { -p.x } else { p.x }, p.y) + start
        });
        area
    }

    /// The letters of a text as the file has them, which it does for those with a font of their
    /// own. Not everybody has that font, so they become drawings. `t` says where they are.
    pub fn letters(&self, r: &Row, t: &Text) -> Option<PolySet> {
        if matches!(r.text("fontFamily").as_ref(), "" | "default") || t.knockout {
            return None;
        }
        let same = |f: &&&Row| {
            let size = |r: &Row, scale: f64| r.number("fontSize").unwrap_or(0.0) * scale;
            f.id == r.id && !r.id.is_empty()
                || ["text", "fontFamily"].iter().all(|n| f.text(n) == r.text(n))
                    && ["bold", "italic"].iter().all(|n| f.yes(n) == r.yes(n))
                    && (size(f, 10.0) - size(r, 1.0)).abs() < 0.01
        };
        let f = self.letters.iter().find(same)?;
        let (w, h) = (f.number("width").map_or(0, mil), f.number("height").map_or(0, mil));
        let mut area = shape::path(f.get("path"), shape::POURED).area(Origin::default());
        // They start at the top left of the text, and go down.
        let left = match t.h_align {
            HAlign::Left => 0,
            HAlign::Center => -w / 2,
            HAlign::Right => -w,
        };
        let top = match t.v_align {
            VAlign::Top => 0,
            VAlign::Center => -h / 2,
            VAlign::Bottom => -h,
        };
        let place = |p: Pt| {
            let p = pt(left, top) + pt(p.x, -p.y);
            pt(if t.mirror { -p.x } else { p.x }, p.y).rotated(t.angle) + t.position
        };
        area.map(place);
        Some(area).filter(|a| !a.is_empty())
    }

    /// A text of the board.
    pub fn free_text(&mut self, r: &Row) {
        for layer in self.text_layers(r) {
            let what = r.text("text");
            let had_fonts = self.has_fonts;
            let Some(text) = self.text(r, &what, layer) else { continue };
            let Some(letters) = self.letters(r, &text) else {
                self.board.texts.push(text);
                continue;
            };
            self.has_fonts = had_fonts;
            let words = "Texts in other fonts are drawings now, so that they look the same on every computer";
            self.report.item(Level::Changed, words, what.as_ref());
            self.group(&what, solid(&letters, layer));
        }
    }

    /// Adds drawings that belong together.
    pub fn group(&mut self, name: &str, all: impl IntoIterator<Item = Drawing>) {
        let group = Some(self.board.groups.len());
        self.board.groups.push(name.to_owned());
        let all = all.into_iter().map(|d| Drawing { group, ..d });
        self.board.drawings.extend(all);
    }

    /// A text by its row, which has its place. `what` is what it says.
    pub fn text(&mut self, r: &Row, what: &str, layer: Layer) -> Option<Text> {
        let content = content(what);
        if content.trim().is_empty() {
            return None;
        }
        let is_usual = matches!(r.text("fontFamily").as_ref(), "" | "default");
        self.has_fonts |= !is_usual;
        let own = r.number("fontSize").filter(|v| *v > 0.0).unwrap_or(45.0);
        let (wide, high) = if is_usual { LETTERS } else { OTHER_LETTERS };
        let letter = |part: f64| mil(own * part).clamp(50_000, 200_000_000);
        let size = pt(letter(wide), letter(high));
        let pen = r.number("strokeWidth").map(mil).filter(|w| *w > 0);
        let mirror = layer.is_back() != r.yes("mirror");
        let turn = Angle(r.number("angle").unwrap_or(0.0));
        let (h_align, v_align) = r.origin();
        let at = |name: &str| r.number(name).unwrap_or(0.0) * MIL;
        Some(Text {
            size,
            thickness: Some(pen.unwrap_or(size.x / 6).min(size.x.min(size.y) / 4)),
            angle: if mirror { -turn } else { turn }.normalized(),
            mirror,
            bold: r.yes("bold"),
            italic: r.yes("italic"),
            knockout: r.yes("reverse"),
            h_align,
            v_align,
            ..Text::new(content, self.origin.place(at("x"), -at("y")), layer)
        })
    }

    /// A dimension. Only straight ones have a match here.
    pub fn dimension(&mut self, r: &Row) {
        let points: Vec<f64> = r.list("points").iter().filter_map(|v| v.as_f64()).collect();
        let points: Vec<Pt> = points
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| self.origin.place(p[0] * MIL, -p[1] * MIL))
            .collect();
        let width = r.number("strokeWidth").or(r.number("width"));
        let width = width.map(mil).filter(|w| *w > 0).unwrap_or(THIN);
        for l in self.on(r) {
            let l = if l == Layer::EDGE { Layer::DWGS } else { l };
            let [a, over_a, .., b] = points[..] else {
                let text = "Dimensions of a kind that is not known here";
                self.report.item(Level::Lost, text, r.text("dimensionType"));
                return;
            };
            if r.text("dimensionType") != "LENGTH" || points.len() != 4 {
                let text = "Dimensions of angles and circles became lines, which do not follow what they measure";
                self.report.add(Level::Changed, text);
                let lines = points.windows(2).map(|p| Geometry::Line(p[0], p[1]));
                self.board.drawings.extend(lines.map(|g| Drawing::line(g, width, l)));
                continue;
            }
            let along = (b - a).vec();
            let off = (over_a - a).vec();
            // Positive heights lie to the right as one looks from the start to the end.
            let height = (along.x * off.y - along.y * off.x) / along.length().max(1.0);
            let units = if r.text("unit") == "mm" { Units::Mm } else { Units::Mils };
            let format = DimensionFormat {
                prefix: String::new(),
                suffix: String::new(),
                units,
                units_style: UnitsStyle::Bare,
                precision: r.count("precision").unwrap_or(2).clamp(0, 5) as usize,
                instead: None,
                trim_zeroes: false,
            };
            let text = Text { thickness: Some(width), ..Text::new("", over_a, l) };
            self.board.dimensions.push(Dimension {
                group: None,
                kind: DimensionKind::Aligned { height: height.round() as Nm },
                start: a,
                end: b,
                layer: l,
                text,
                text_place: TextPlace::Outside,
                text_aligned: true,
                format,
                line_width: width,
                arrow_length: 1_270_000,
                inward: false,
                extension_offset: 0,
                extension_height: 580_000,
                locked: r.yes("locked"),
            });
        }
    }
}

/// An area as drawings. A circle stays one.
fn round_or_solid(path: &Path, origin: Origin, layer: Layer) -> Vec<Drawing> {
    match shape::lines(path, origin, 0)[..] {
        [ref circle @ Geometry::Circle { .. }] => vec![Drawing::filled(circle.clone(), layer)],
        _ => solid(&path.area(origin), layer).collect(),
    }
}
