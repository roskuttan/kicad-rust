//! Texts. The file has the lines of every letter, so ours can take the same space.

use crate::path::Path;
use crate::record::{Origin, Record, plain};
use ecad_geom::{Angle, Nm, Pt, Rect, Vec2, pt};
use ecad_import::board::{Layer, Text};
use ecad_import::geometry_bounds;

/// The height of capital letters as a part of the size.
const CAPITALS: f64 = 0.8;

/// How much wider or narrower our letters may become.
const STRETCH: std::ops::RangeInclusive<f64> = 0.6..=1.6;

/// What texts say, in our way of writing them.
pub fn content(text: &str) -> String {
    plain(text).replace("\\n", "\n").replace("${", "\\${").replace("@{", "\\@{")
}

/// The space the lines of a text take with letters of this size, when its middle is at zero.
fn space(text: &str, size: Pt) -> Rect {
    let style = ecad_text::Style {
        size,
        pen: 0,
        angle: Angle::ZERO,
        mirror: false,
        italic: false,
        h_align: ecad_text::Align::Center,
        v_align: ecad_text::Align::Center,
        line_spacing: 1.0,
    };
    let mut r = Rect::EMPTY;
    ecad_text::layout(text, Pt::default(), &style, |line: &[Vec2]| {
        line.iter().for_each(|p| r.add(p.round()));
    });
    r
}

/// A text of the board. Its own type of letter is not kept. `None` if it says nothing.
pub fn text(r: &Record, origin: Origin, layer: Layer) -> Option<Text> {
    let content = content(r.text(10));
    if content.trim().is_empty() {
        return None;
    }
    let mirror = layer.is_back();
    let angle = r.angle(5);
    let nominal = (r.length(9).unwrap_or(2_032_000).clamp(100_000, 200_000_000) as f64 * CAPITALS)
        .round() as Nm;
    let mut size = pt(nominal, nominal);
    let mut position = origin.at(r, 2);
    // What was drawn, turned back so that one can read it.
    let drawn = Path::read(r.text(11)).lines(origin);
    let back = |p: Pt| {
        let p = (p - position).rotated(-angle);
        if mirror { pt(-p.x, p.y) } else { p }
    };
    let there = drawn.iter().map(|g| geometry_bounds(&ecad_import::map_geometry(g, &back)));
    let there = there.fold(Rect::EMPTY, Rect::union);
    let ours = space(&content, size);
    let middle = |r: &Rect| pt(r.min.x / 2 + r.max.x / 2, r.min.y / 2 + r.max.y / 2);
    let front = |p: Pt| (if mirror { pt(-p.x, p.y) } else { p }).rotated(angle);
    if !there.is_empty() && !ours.is_empty() {
        let ((w, h), (ow, oh)) = (there.size(), ours.size());
        // Of a minus or a dot one can't tell how large its letters are.
        if oh > i64::from(nominal) / 2 && h > 0 {
            size.y = (f64::from(nominal) * h as f64 / oh as f64).round() as Nm;
        }
        if ow > i64::from(nominal) / 4 && w > 0 {
            let wide = f64::from(nominal) * w as f64 / ow as f64 / f64::from(size.y.max(1));
            size.x =
                (f64::from(size.y) * wide.clamp(*STRETCH.start(), *STRETCH.end())).round() as Nm;
        } else {
            size.x = size.y;
        }
        size = pt(size.x.max(50_000), size.y.max(50_000));
        let ours = space(&content, size);
        position += front(middle(&there) - middle(&ours));
    } else {
        // Where it begins is all that is known.
        let begin = pt(ours.min.x, ours.max.y);
        position = position - front(begin);
    }
    let pen = r.length(4).unwrap_or(0).max(0);
    let thickest = size.x.min(size.y) / 4;
    Some(Text {
        size,
        thickness: Some(if pen == 0 { thickest / 2 } else { pen.min(thickest) }),
        angle,
        mirror,
        visible: r.text(12) != "none",
        ..Text::new(content, position, layer)
    })
}

/// Whether the letters are not those that EasyEDA draws with lines.
pub fn has_font(r: &Record) -> bool {
    r.text(11).contains(['C', 'Z', 'Q'])
}
