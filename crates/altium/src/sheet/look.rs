//! Where things are on a sheet and how they look: units, colors, fonts, lines.

use crate::props::Props;
use ecad_geom::{Nm, Pt, pt};
use ecad_import::schematic::{Color, HAlign, LineStyle, Paint, Pen, TextStyle, VAlign, Way};

/// 10 mil, the unit of sheets, in the units everything is counted in here: 1/10000 mil.
pub const STEP: f64 = 100_000.0;

/// A length or a coordinate. Its fraction is in a key of its own.
pub fn raw(p: &Props, key: &str) -> f64 {
    let fraction = p.number(&format!("{key}_FRAC")).unwrap_or(0.0);
    p.number(key).unwrap_or(0.0) * STEP + fraction
}

/// The distance of an entry from the top of its box is counted in ten times larger steps.
pub fn from_top(p: &Props) -> f64 {
    let fraction = p.number("DISTANCEFROMTOP_FRAC1").unwrap_or(0.0);
    p.number("DISTANCEFROMTOP").unwrap_or(0.0) * 10.0 * STEP + fraction
}

/// Schematics have a grid of 100 nm.
pub fn nm(units: f64) -> Nm {
    let v = (units * 2.54 / 100.0).round() * 100.0;
    if v.is_nan() { 0 } else { v.clamp(-2.0e9, 2.0e9) as Nm }
}

pub fn size(p: &Props, x: &str, y: &str) -> (f64, f64) {
    (raw(p, x), raw(p, y))
}

/// The corners of a line, `X1`, `Y1` and so on.
pub fn points(p: &Props) -> Vec<(f64, f64)> {
    let count = p.int("LOCATIONCOUNT").unwrap_or(0).clamp(0, 100_000);
    (1..=count).map(|i| (raw(p, &format!("X{i}")), raw(p, &format!("Y{i}")))).collect()
}

/// The way a thing points on the page: 0 is right, and then on against the clock.
pub fn way(p: &Props) -> Way {
    Way::ALL[p.int("ORIENTATION").unwrap_or(0).rem_euclid(4) as usize]
}

/// Turns coordinates of a sheet, with y pointing up, into places on the page.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// Everything is measured from here, so that equal things are rounded alike wherever they are.
    pub origin: (f64, f64),
    pub at: Pt,
}

impl Frame {
    /// For a sheet of this height. The grid of KiCad starts at the top.
    pub fn of_sheet(height: f64) -> Frame {
        let grid = 5.0 * STEP;
        Frame { origin: (0.0, (height / grid).floor() * grid), at: Pt::default() }
    }

    pub fn pt(&self, (x, y): (f64, f64)) -> Pt {
        self.at + pt(nm(x - self.origin.0), nm(self.origin.1 - y))
    }

    pub fn location(&self, p: &Props) -> Pt {
        self.pt(size(p, "LOCATION.X", "LOCATION.Y"))
    }

    /// The same page, measured from one of its things.
    pub fn around(&self, origin: (f64, f64)) -> Frame {
        Frame { origin, at: self.pt(origin) }
    }
}

/// The colors Altium takes when nobody chose one. Here they are up to the reader's theme.
const USUAL: [i64; 4] = [0, 0x80, 0x80_0000, 0xff_0000];

pub fn color(p: &Props, key: &str) -> Option<Color> {
    let v = p.int(key).unwrap_or(0);
    (!USUAL.contains(&v)).then(|| rgb(v))
}

/// Blue comes first there.
pub fn rgb(v: i64) -> Color {
    Color([v as u8, (v >> 8) as u8, (v >> 16) as u8, 255])
}

pub fn pen(p: &Props) -> Pen {
    let width = match raw(p, "LINEWIDTH") {
        // The thinnest there is.
        0.0 => 25_400,
        STEP => 0,
        w => nm(w),
    };
    Pen { width, style: line_style(p), color: color(p, "COLOR") }
}

fn line_style(p: &Props) -> LineStyle {
    let style = p.int("LINESTYLE").or_else(|| p.int("LINESTYLEEXT"));
    match style {
        Some(1) => LineStyle::Dash,
        Some(2) => LineStyle::Dot,
        Some(3) => LineStyle::DashDot,
        _ => LineStyle::Solid,
    }
}

/// How the inside of a figure is filled.
pub fn paint(p: &Props, in_symbol: bool) -> Paint {
    /// Yellow and grey, which symbols have by themselves.
    const BODY: [i64; 2] = [0xb0_ffff, 0xc0_c0c0];
    if !p.yes("ISSOLID") {
        return Paint::None;
    }
    let area = p.int("AREACOLOR").unwrap_or(0);
    if area == p.int("COLOR").unwrap_or(0) {
        return Paint::Outline;
    }
    if in_symbol && BODY.contains(&area) {
        return Paint::Body;
    }
    Paint::Color(solid(p))
}

/// The color of an area.
pub fn solid(p: &Props) -> Color {
    let Color([r, g, b, _]) = rgb(p.int("AREACOLOR").unwrap_or(0));
    Color([r, g, b, if p.yes("TRANSPARENT") { 128 } else { 255 }])
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Font {
    /// In points.
    size: f64,
    bold: bool,
    italic: bool,
}

const FONT: Font = Font { size: 10.0, bold: false, italic: false };

/// The fonts of a sheet or a library, which its texts name by their numbers.
#[derive(Clone, Debug, Default)]
pub struct Fonts(Vec<Font>);

impl Fonts {
    pub fn read(p: &Props) -> Fonts {
        let count = p.int("FONTIDCOUNT").unwrap_or(0).clamp(0, 10_000);
        let font = |i: i64| Font {
            size: p.number(&format!("SIZE{i}")).filter(|s| *s > 0.0).unwrap_or(FONT.size),
            bold: p.yes(&format!("BOLD{i}")),
            italic: p.yes(&format!("ITALIC{i}")),
        };
        Fonts((1..=count).map(font).collect())
    }

    /// The style of a text by the number of its font.
    pub fn style(&self, id: Option<i64>) -> TextStyle {
        let i = id.and_then(|i| usize::try_from(i - 1).ok());
        let font = i.and_then(|i| self.0.get(i)).unwrap_or(&FONT);
        // KiCad's letters are wider, so they have to be lower to need the same room. 10 points
        // become its usual size, 50 mil.
        let height = nm(font.size * 0.5 * STEP);
        TextStyle {
            size: pt(height, height),
            bold: font.bold,
            italic: font.italic,
            ..TextStyle::default()
        }
    }

    /// A text with an orientation and a side at which it is held.
    pub fn placed(&self, p: &Props) -> (bool, TextStyle) {
        let held = p.int("JUSTIFICATION").unwrap_or(0).clamp(0, 8);
        let mut h = [HAlign::Left, HAlign::Center, HAlign::Right][held as usize % 3];
        let mut v = [VAlign::Bottom, VAlign::Center, VAlign::Top][held as usize / 3];
        let way = way(p);
        // Texts never stand on their heads. They go to the other side instead.
        if matches!(way, Way::Left | Way::Down) {
            h = [HAlign::Right, HAlign::Center, HAlign::Left][h as usize];
            v = [VAlign::Bottom, VAlign::Center, VAlign::Top][v as usize];
        }
        let style = self.style(p.int("FONTID"));
        let style = TextStyle { color: color(p, "COLOR"), h_align: h, v_align: v, ..style };
        (way.is_vertical(), style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units() {
        let p = Props::parse(b"|X=3|X_FRAC=93701|DISTANCEFROMTOP=2|DISTANCEFROMTOP_FRAC1=50000");
        assert_eq!(nm(raw(&p, "X")), 1_000_000);
        assert_eq!(nm(from_top(&p)), 5_207_000);
        let frame = Frame::of_sheet(1111.0 * STEP);
        assert_eq!(frame.pt((10.0 * STEP, 1000.0 * STEP)), pt(2_540_000, 27_940_000));
    }

    #[test]
    fn colors() {
        let p = Props::parse(b"|COLOR=128|AREACOLOR=11599871|ISSOLID=T|LINEWIDTH=1");
        assert_eq!(pen(&p), Pen::default());
        assert_eq!(paint(&p, true), Paint::Body);
        assert_eq!(paint(&p, false), Paint::Color(Color([255, 255, 176, 255])));
    }

    #[test]
    fn upside_down_text() {
        let p = Props::parse(b"|ORIENTATION=2|JUSTIFICATION=0");
        let (vertical, s) = Fonts::default().placed(&p);
        assert!(!vertical);
        assert_eq!((s.h_align, s.v_align), (HAlign::Right, VAlign::Top));
    }
}
