//! Lays out text in KiCad's stroke font, down to the same rounding, so that text lands where
//! KiCad puts it.

mod font;
mod markup;

use ecad_geom::{Angle, Nm, Pt, Vec2, pt, round};
use markup::Event;

const ITALIC_TILT: f64 = 1.0 / 8.0;
/// Distance between lines, times the letter height.
const LINE_PITCH: f64 = 1.68 * 0.9583;
const OVERBAR_HEIGHT: f64 = 1.23;
const SMALL_SIZE: f64 = 0.8;
const SUBSCRIPT_DROP: f64 = 0.15;
const SUPERSCRIPT_DROP: f64 = -0.35;
const TAB_COLUMNS: i32 = 4;
const BOLD: f64 = 1.6;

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

/// Calls `stroke` with each pen stroke of `text`. A stroke of one point is a dot.
pub fn layout(text: &str, at: Pt, style: &Style, mut stroke: impl FnMut(&[Vec2])) {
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

    let mut buffer = Vec::new();
    let mut place = |points: &mut dyn Iterator<Item = Vec2>| {
        buffer.clear();
        for mut p in points {
            if style.mirror {
                p.x = 2.0 * at.x as f64 - p.x;
            }
            buffer.push((p - at.vec()).rotated(style.angle) + at.vec());
        }
        if !buffer.is_empty() {
            stroke(&buffer);
        }
    };
    for (i, line) in lines.iter().enumerate() {
        let x = match style.h_align {
            Align::Start => offset.x,
            Align::Center => -(advance(line, size) / 2),
            Align::End => -(advance(line, size).saturating_add(offset.x)),
        };
        let y = offset.y.saturating_add(pitch.saturating_mul(i32::try_from(i).unwrap_or(i32::MAX)));
        run(line, at + pt(x, y), size, style.italic, Some(&mut place));
    }
}

/// Width of one line of text.
pub fn advance(line: &str, size: Pt) -> Nm {
    run(line, Pt::default(), size, false, None).x
}

type Place<'a> = &'a mut dyn FnMut(&mut dyn Iterator<Item = Vec2>);

/// Draws one line from `start`, the left end of its baseline, and returns where it ends.
fn run(line: &str, start: Pt, size: Pt, italic: bool, mut place: Option<Place>) -> Pt {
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
                cursor.x = pen.x;
            }
        }
    }
    cursor - start
}
