//! Lays out text in KiCad's stroke font, down to the same rounding, so that text lands where
//! KiCad puts it.

mod font;
pub mod markup;
mod wrap;

pub use wrap::wrap;

use ecad_geom::{Angle, Nm, Pt, Rect, Vec2, pt, round};
use markup::Event;

const ITALIC_TILT: f64 = 1.0 / 8.0;
/// Distance between lines, times the letter height.
pub const LINE_PITCH: f64 = 1.68 * 0.9583;
const OVERBAR_HEIGHT: f64 = 1.23;
const SMALL_SIZE: f64 = 0.8;
const SUBSCRIPT_DROP: f64 = 0.15;
const SUPERSCRIPT_DROP: f64 = -0.35;
const TAB_COLUMNS: i32 = 4;
const BOLD: f64 = 1.6;
/// Room after each letter, times the letter width.
const LETTER_GAP: f64 = 0.2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    /// Left or top.
    Start,
    Center,
    /// Right or bottom.
    End,
}

#[derive(Clone, Copy, Debug)]
pub struct Style {
    /// Width and height of a letter.
    pub size: Pt,
    pub pen: Nm,
    pub angle: Angle,
    pub mirror: bool,
    pub italic: bool,
    pub h_align: Align,
    pub v_align: Align,
    pub line_spacing: f64,
}

/// The pen KiCad draws with. `thickness` is the one set by the user, if any; for bold text it is
/// that of the regular weight.
pub fn pen_width(size: Pt, thickness: Option<Nm>, bold: bool) -> Nm {
    let pen = match thickness {
        Some(t) if t > 1 && bold => round(t as f64 * BOLD),
        Some(t) if t > 1 => t,
        _ if bold => round(size.x as f64 / 5.0),
        _ => round(size.x as f64 / 8.0),
    };
    // Too thick a pen would fill small letters.
    pen.min(round(size.x.saturating_abs().min(size.y.saturating_abs()) as f64 * 0.25))
}

/// One line of a text in its place.
#[derive(Clone, PartialEq, Debug)]
pub struct Run {
    /// Without the marks for overbars and small letters.
    pub text: String,
    /// The left end of the baseline.
    pub start: Vec2,
    pub width: Nm,
}

/// The lines of a text that is not mirrored, where [`layout`] draws them.
pub fn lines(text: &str, at: Pt, style: &Style) -> Vec<Run> {
    let one = |(line, start): (&str, Pt)| {
        let words = markup::parse(line).into_iter().filter_map(|e| match e {
            Event::Text(t) => Some(t),
            _ => None,
        });
        Run {
            text: words.collect(),
            start: (start - at).vec().rotated(style.angle) + at.vec(),
            width: advance(line, style.size),
        }
    };
    starts(text, at, style).into_iter().map(one).collect()
}

/// Each line and the left end of its baseline, before it is turned.
fn starts<'a>(text: &'a str, at: Pt, style: &Style) -> Vec<(&'a str, Pt)> {
    let size = style.size;
    let pitch = (size.y as f64 * LINE_PITCH * style.line_spacing) as i32;
    // As in KiCad, a line break at the very end does not start another line.
    let lines: Vec<&str> = text.strip_suffix('\n').unwrap_or(text).split('\n').collect();

    // The constants here come from KiCad 6, whose text positions every later version keeps.
    let height = (size.y as f64 * 1.17) as i32
        + pitch.saturating_mul(i32::try_from(lines.len() - 1).unwrap_or(i32::MAX));
    let mut offset = pt((style.pen as f64 / 1.52) as i32, size.y);
    offset.y = (offset.y as f64 - style.pen as f64 * 0.052) as i32;
    match style.v_align {
        Align::Start => {}
        Align::Center => offset.y = offset.y.saturating_sub(height / 2),
        Align::End => offset.y = offset.y.saturating_sub(height),
    }
    let place = |(i, line): (usize, &'a str)| {
        let x = match style.h_align {
            Align::Start => offset.x,
            Align::Center => -(advance(line, size) / 2),
            Align::End => -(advance(line, size).saturating_add(offset.x)),
        };
        let y = offset.y.saturating_add(pitch.saturating_mul(i32::try_from(i).unwrap_or(i32::MAX)));
        (line, at + pt(x, y))
    };
    lines.into_iter().enumerate().map(place).collect()
}

/// Calls `stroke` with each pen stroke of `text`. A stroke of one point is a dot.
pub fn layout(text: &str, at: Pt, style: &Style, mut stroke: impl FnMut(&[Vec2])) {
    let mut buffer = Vec::new();
    let mut place = |points: &mut dyn Iterator<Item = Vec2>| {
        buffer.clear();
        for mut p in points {
            if style.mirror {
                p.x = at.x as f64 - (p.x - at.x as f64);
            }
            buffer.push((p - at.vec()).rotated(style.angle) + at.vec());
        }
        if !buffer.is_empty() {
            stroke(&buffer);
        }
    };
    for (line, start) in starts(text, at, style) {
        run(line, start, style.size, style.italic, Some(&mut place), None);
    }
}

/// Width of one line of text.
pub fn advance(line: &str, size: Pt) -> Nm {
    run(line, Pt::default(), size, false, None, None).x
}

/// The box KiCad keeps free around `text`, before it is turned by the style's angle. It is not
/// the tightest one: there is always room for the pen and for letters below the line.
pub fn bounds(text: &str, at: Pt, style: &Style) -> Rect {
    let lines: Vec<&str> = text.strip_suffix('\n').unwrap_or(text).split('\n').collect();
    let height = style.size.y;
    let limits = |line: &str| {
        let mut r = Rect::EMPTY;
        run(line, Pt::default(), style.size, style.italic, None, Some(&mut r));
        let (w, h) = r.size();
        let pen = 2 * round(style.pen as f64 * 1.5);
        pt((w as Nm).saturating_add(pen), (h as Nm).saturating_add(pen))
    };
    let first = limits(lines[0]);
    let below = round(first.y as f64 * 0.17);
    let mut size = pt(first.x, first.y + below);
    for line in &lines[1..] {
        size.x = size.x.max(limits(line).x);
    }
    let pitch = round(height as f64 * LINE_PITCH * style.line_spacing);
    size.y = size.y.saturating_add(pitch.saturating_mul(lines.len() as Nm - 1));
    if lines[0].contains("~{") {
        size.y += first.y / 6;
    }
    let slant = if style.italic { round(height as f64 * ITALIC_TILT) } else { 0 };
    let mut corner = at;
    corner.x -= match (style.h_align, style.mirror) {
        (Align::Start, false) | (Align::End, true) => 0,
        (Align::Center, _) => (size.x - slant) / 2,
        _ => size.x - slant,
    };
    corner.y -= match style.v_align {
        Align::Start => below,
        Align::Center => size.y / 2,
        Align::End => size.y - below,
    };
    Rect { min: corner, max: corner + size }
}

type Place<'a> = &'a mut dyn FnMut(&mut dyn Iterator<Item = Vec2>);

/// Draws one line from `start`, the left end of its baseline, and returns where it ends.
fn run(line: &str, start: Pt, size: Pt, italic: bool, mut place: Option<Place>, mut extent: Option<&mut Rect>) -> Pt {
    let font = font::get();
    let mut cursor = start;
    let mut open: Vec<(markup::Kind, Pt)> = Vec::new();
    for event in markup::parse(line) {
        match event {
            Event::Open(kind) => open.push((kind, cursor)),
            Event::Close => {
                let Some((kind, from)) = open.pop() else { continue };
                if let (markup::Kind::Overbar, Some(place)) = (kind, place.as_mut()) {
                    let trim = size.x as f64 * 0.1;
                    let up = size.y as f64 * OVERBAR_HEIGHT;
                    let bar = [
                        Vec2::new(from.x as f64 + trim, from.y as f64 - up),
                        Vec2::new(cursor.x as f64 - trim, cursor.y as f64 - up),
                    ];
                    place(&mut bar.into_iter());
                }
            }
            Event::Text(text) => {
                let is = |k| open.iter().any(|o| o.0 == k);
                let drop = if is(markup::Kind::Subscript) {
                    Some(SUBSCRIPT_DROP)
                } else if is(markup::Kind::Superscript) {
                    Some(SUPERSCRIPT_DROP)
                } else {
                    None
                };
                let mut letter = size.vec();
                let mut pen = cursor;
                if let Some(drop) = drop {
                    letter = letter.scaled(SMALL_SIZE);
                    pen.y = (pen.y as f64 + letter.y * drop) as i32;
                }
                let mut column = 0i32;
                for c in text.chars() {
                    match c {
                        '\t' => {
                            column = (column / TAB_COLUMNS + 1) * TAB_COLUMNS - 1;
                            let stop = |column: i32| {
                                let w = size.x as f64;
                                round(cursor.x as f64 + w * column as f64 + w * font.space)
                            };
                            while size.x > 0 && stop(column) <= pen.x && column < i32::MAX - 8 {
                                column += TAB_COLUMNS;
                            }
                            pen.x = stop(column);
                        }
                        ' ' => pen.x = pen.x.saturating_add(round(letter.x * font.space)),
                        c => {
                            let glyph = font.glyph(c);
                            if let Some(place) = place.as_mut() {
                                let origin = pen.vec();
                                let tilt = if italic { ITALIC_TILT } else { 0.0 };
                                for s in glyph.strokes() {
                                    place(&mut s.map(|p| {
                                        let y = p.y * letter.y;
                                        Vec2::new(p.x * letter.x - y * tilt, y) + origin
                                    }));
                                }
                            }
                            pen.x = pen.x.saturating_add(round(glyph.width() * letter.x));
                        }
                    }
                    column = column.saturating_add(1);
                }
                if let Some(extent) = extent.as_mut() {
                    extent.add(cursor);
                    extent.add(pt(pen.x - round(letter.x * LETTER_GAP), pen.y - round(letter.y)));
                }
                cursor.x = pen.x;
            }
        }
    }
    cursor - start
}
