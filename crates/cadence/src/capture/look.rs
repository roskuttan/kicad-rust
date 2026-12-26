//! How things of OrCAD Capture look, and where they are.

use super::design::Settings;
use super::symbol::{Item, Shape as Drawn};
use ecad_geom::{Color, HAlign, LineStyle, Nm, Pt, VAlign, pt};
use ecad_import::letters::{self, plain};
use ecad_import::schematic::{Figure, Paint, Pen, Shape, Text, TextStyle};

/// 10 mil.
pub const UNIT: Nm = 254_000;

/// The place of the list of usual fonts where that of some texts is.
pub const PART: usize = 2;
pub const ALIAS: usize = 5;
pub const VALUE: usize = 9;
pub const PROPERTY: usize = 10;

pub fn place(p: Pt) -> Pt {
    pt(p.x.saturating_mul(UNIT), p.y.saturating_mul(UNIT))
}

/// Schematics have a grid of 100 nm.
fn step(v: f64) -> Nm {
    (v / 100.0).round().clamp(-2.0e7, 2.0e7) as Nm * 100
}

const PALETTE: [u32; 48] = [
    0x000000, 0xffff80, 0x80ff80, 0x00ff80, 0x80ffff, 0x0080ff, 0xff80c0, 0xff80ff, 0xff0000,
    0xffff00, 0x80ff00, 0x00ff40, 0x00ffff, 0x0080c0, 0x8080c0, 0xff00ff, 0x804040, 0xff8040,
    0x00ff00, 0x008080, 0x004080, 0x8080ff, 0x800040, 0xff0080, 0x800000, 0xff8000, 0x008000,
    0x008040, 0x0000ff, 0x0000a0, 0x800080, 0x8000ff, 0x400000, 0x804000, 0x004000, 0x004040,
    0x000080, 0x000040, 0x400040, 0x400080, 0x000000, 0x808000, 0x808040, 0x808080, 0x408080,
    0xc0c0c0, 0x400040, 0xffffff,
];

/// The color of a thing. Most have none of their own, and nobody would see white.
pub fn color(index: u8) -> Option<Color> {
    let rgb = PALETTE.get(usize::from(index)).filter(|c| index > 0 && **c != 0xffffff)?;
    Some(Color([(rgb >> 16) as u8, (rgb >> 8) as u8, *rgb as u8, 255]))
}

pub fn pen(style: u8, width: u8, color: Option<Color>) -> Pen {
    let style = match style {
        1 => LineStyle::Dash,
        2 => LineStyle::Dot,
        3 => LineStyle::DashDot,
        4 => LineStyle::DashDotDot,
        _ => LineStyle::Solid,
    };
    let width = match width {
        1 => 508_000,
        2 => 762_000,
        _ => 0,
    };
    Pen { width, style, color }
}

impl Settings {
    /// The style of a text with a font of its own, or else the usual one of its kind.
    pub fn style(&self, number: usize, usual: usize) -> TextStyle {
        let usual = [usual, 0].into_iter().filter_map(|i| self.usual_fonts.get(i));
        let usual = usual.map(|n| usize::from(*n)).find(|n| *n > 0).unwrap_or(1);
        let number = if number == 0 { usual } else { number };
        let Some(font) = number.checked_sub(1).and_then(|i| self.fonts.get(i)) else {
            return TextStyle::default();
        };
        // Positive heights have the space above the letters in them. 7 points become KiCad's
        // usual size, because its letters are wider.
        let height = f64::from(font.height);
        let height = if height > 0.0 { height / 1.15 } else { -height };
        let size = step(if height == 0.0 { 9.0 } else { height.min(2000.0) } * 1_270_000.0 / 9.0);
        TextStyle {
            size: pt(size, size),
            bold: font.bold,
            italic: font.italic,
            ..TextStyle::default()
        }
    }

    /// Whether a font stands upright, for texts in symbols.
    fn is_upright(&self, number: usize) -> bool {
        let font = number.checked_sub(1).and_then(|i| self.fonts.get(i));
        font.is_some_and(|f| (f.angle.rem_euclid(1800) - 900).abs() < 450)
    }
}

/// Where letters are if the text has its corner here. There is a space above them.
pub fn below(at: Pt, vertical: bool, style: &TextStyle) -> Pt {
    let by = style.size.y / 2;
    at + if vertical { pt(by, 0) } else { pt(0, by) }
}

/// The name of a net or a pin. A backslash follows each letter with a bar over it, or it is in
/// front of each if there is one in front of the first.
fn bars(name: &str) -> String {
    match name.trim().strip_prefix('\\') {
        Some(rest) if !rest.ends_with('\\') => letters::overbars(&format!("{rest}\\")),
        _ => letters::overbars(name.trim()),
    }
}

pub fn pin_name(name: &str) -> String {
    // Names that were made up say nothing.
    let made_up = name
        .strip_prefix("$PIN")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if made_up { String::new() } else { bars(name).replace(' ', "_") }
}

/// `D[0:7]`, `D[0-7]` and `D[0..7]` are the same.
fn range(name: &str) -> Option<String> {
    let (start, rest) = name.split_once('[')?;
    let (inside, end) = rest.split_once(']')?;
    let (a, b) =
        inside.split_once("..").or_else(|| inside.split_once(':')).or(inside.split_once('-'))?;
    let is_number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (a, b) = (a.trim(), b.trim());
    (is_number(a) && is_number(b)).then(|| format!("{start}[{a}..{b}]{end}"))
}

pub fn net_name(name: &str) -> String {
    let name = letters::net(&bars(name));
    range(&name).unwrap_or(name)
}

/// The names of nets that Capture made up: `N` and a number.
pub fn is_made_up(name: &str) -> bool {
    name.strip_prefix('N').is_some_and(|n| n.len() > 1 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What drawings consist of here.
pub enum Thing {
    Figure(Figure),
    Text(Text),
    /// With its corners.
    Picture(Pt, Pt, Vec<u8>),
}

pub struct Drawing<'a> {
    pub settings: &'a Settings,
    pub color: Option<Color>,
    /// Texts stand upright.
    pub upright: bool,
    pub things: Vec<Thing>,
}

impl Drawing<'_> {
    /// Draws things that are measured from `from`.
    pub fn add(&mut self, items: &[Item], from: Pt) {
        for item in items {
            self.item(item, from);
        }
    }

    fn item(&mut self, item: &Item, from: Pt) {
        let to = |p: &Pt| place(*p + from);
        let line = |a: &Pt, b: &Pt| Shape::Lines(vec![to(a), to(b)]);
        let shape = match &item.shape {
            Drawn::Line(a, b) => line(a, b),
            Drawn::Rect(a, b) if a.x == b.x || a.y == b.y => line(a, b),
            Drawn::Rect(a, b) => Shape::Rect { a: to(a), b: to(b), radius: 0 },
            Drawn::Ellipse(a, b) => ellipse(to(a), to(b), None),
            Drawn::Arc { from: start, to: end, .. } if start == end => return,
            Drawn::Arc { corners: (a, b), from: start, to: end } => {
                ellipse(to(a), to(b), Some((to(start), to(end))))
            }
            Drawn::Polygon(all) | Drawn::Lines(all) | Drawn::Bezier(all) if all.len() < 2 => return,
            Drawn::Polygon(all) => Shape::Lines(all.iter().chain(all.first()).map(to).collect()),
            Drawn::Bezier(all) if all.len() % 3 == 1 => {
                for four in all.windows(4).step_by(3) {
                    let shape = Shape::Bezier([0, 1, 2, 3].map(|i| to(&four[i])));
                    self.figure(shape, item);
                }
                return;
            }
            Drawn::Lines(all) | Drawn::Bezier(all) => Shape::Lines(all.iter().map(to).collect()),
            Drawn::Text { corners: (a, b), font, text, .. } => {
                self.text(to(a), to(b), *font, text);
                return;
            }
            Drawn::Bitmap { corners: (a, b), data } | Drawn::Embedded { corners: (a, b), data } => {
                self.things.push(Thing::Picture(to(a), to(b), data.clone()));
                return;
            }
            Drawn::Group(at, all) => {
                self.add(all, from + *at);
                return;
            }
        };
        self.figure(shape, item);
    }

    fn figure(&mut self, shape: Shape, item: &Item) {
        let is_closed =
            !matches!(item.shape, Drawn::Line(..) | Drawn::Lines(_) | Drawn::Arc { .. });
        let paint = if is_closed && item.fill == 0 { Paint::Outline } else { Paint::None };
        let pen = pen(item.style, item.width, self.color);
        self.things.push(Thing::Figure(Figure { shape, pen, paint }));
    }

    fn text(&mut self, a: Pt, b: Pt, font: usize, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let text = text.trim_end();
        if text.is_empty() {
            return;
        }
        let mut style = self.settings.style(font, 0);
        (style.color, style.v_align) = (self.color, VAlign::Top);
        let vertical = self.upright != self.settings.is_upright(font);
        // It was measured with its own letters, which can be narrower than ours.
        let room = if vertical { b.y - a.y } else { b.x - a.x };
        let needed = text.lines().map(|l| ecad_text::advance(l, style.size)).max().unwrap_or(0);
        if room > 0 && needed > room {
            let part = (f64::from(room) / f64::from(needed)).max(0.7);
            style.size.x = step(f64::from(style.size.x) * part);
        }
        let start = if vertical { pt(a.x, b.y) } else { a };
        let at = below(start, vertical, &style);
        self.things.push(Thing::Text(Text { text: plain(text), at, vertical, style }));
    }
}

/// An ellipse between two corners, or its part from one place to another against the clock.
fn ellipse(a: Pt, b: Pt, part: Option<(Pt, Pt)>) -> Shape {
    let half = |a: Nm, b: Nm| (f64::from(a) + f64::from(b)) / 2.0;
    let (x, y) = (half(a.x, b.x), half(a.y, b.y));
    let size = |a: Nm, b: Nm| ((f64::from(a) - f64::from(b)).abs() / 2.0).max(1.0);
    let (w, h) = (size(a.x, b.x), size(a.y, b.y));
    let angle = |p: Pt| ((f64::from(p.y) - y) / h).atan2((f64::from(p.x) - x) / w);
    let at = |angle: f64| pt(step(x + w * angle.cos()), step(y + h * angle.sin()));
    let turn = std::f64::consts::TAU;
    let (start, mut end) = part.map_or((0.0, -turn), |(from, to)| (angle(from), angle(to)));
    if end >= start {
        end -= turn;
    }
    if (w - h).abs() <= f64::from(UNIT) / 2.0 {
        return match part {
            None => Shape::Circle { center: pt(step(x), step(y)), radius: step(w) },
            Some(_) => {
                Shape::Arc { start: at(start), mid: at(f64::midpoint(start, end)), end: at(end) }
            }
        };
    }
    let steps = ((start - end) / turn * 48.0).ceil().max(4.0) as i32;
    let along = |i| start + (end - start) * f64::from(i) / f64::from(steps);
    Shape::Lines((0..=steps).map(|i| at(along(i))).collect())
}

/// A text beside its owner, whose corner is at `at`: where it is, whether it stands upright, and
/// its style.
pub fn beside(
    settings: &Settings,
    shown: &super::records::Shown,
    at: Pt,
    usual: usize,
) -> (Pt, bool, TextStyle) {
    let mut style = settings.style(shown.font, usual);
    style.color = color(shown.color);
    let vertical = shown.quarters & 1 == 1;
    let at = below(below(place(shown.at + at), vertical, &style), vertical, &style);
    (style.h_align, style.v_align) = (HAlign::Left, VAlign::Center);
    (at, vertical, style)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::design::Font;

    #[test]
    fn names() {
        assert_eq!(net_name("D[7:0]"), "D[7..0]");
        assert_eq!(net_name("D[0-7]"), "D[0..7]");
        assert_eq!(net_name("D[3]"), "D[3]");
        assert_eq!(net_name("A/B"), "A{slash}B");
        assert_eq!(pin_name("\\R\\S\\T"), "~{RST}");
        assert_eq!(pin_name("R\\S\\T\\"), "~{RST}");
        assert_eq!(pin_name("$PIN12"), "");
        assert!(is_made_up("N00230"));
        assert!(!is_made_up("N1") && !is_made_up("NRST"));
    }

    #[test]
    fn fonts() {
        let font = |height, angle| Font { height, angle, ..Font::default() };
        let fonts = vec![font(-9, 0), font(-18, 900)];
        let s = Settings { fonts, usual_fonts: vec![1, 0, 2], ..Settings::default() };
        assert_eq!(s.style(0, 1).size.y, 1_270_000);
        assert_eq!(s.style(0, 2).size.y, 2_540_000);
        assert_eq!(s.style(7, 0).size.y, 1_270_000);
        assert!(s.is_upright(2) && !s.is_upright(1));
    }

    #[test]
    fn arcs() {
        let (a, b) = (pt(0, 0), pt(2_000_000, 2_000_000));
        // From the right to the top, which is a quarter.
        let part = Some((pt(2_000_000, 1_000_000), pt(1_000_000, 0)));
        let Shape::Arc { start, mid, end } = ellipse(a, b, part) else { panic!("round") };
        assert_eq!((start, end), part.unwrap());
        assert!(mid.x > 1_500_000 && mid.y < 500_000);
        let Shape::Lines(all) = ellipse(a, pt(4_000_000, 2_000_000), None) else { panic!("long") };
        assert_eq!(all.first(), all.last());
    }
}
