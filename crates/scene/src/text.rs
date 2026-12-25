use crate::sink::Sink;
use crate::{Surface, TOLERANCE};
use ecad_board::{Board, Footprint, HAlign, Text, VAlign};
use ecad_geom::Angle;
use ecad_text::{Align, Style};

/// Fills in `${NAME}`. Unknown names stay as they are, as in KiCad.
pub(crate) fn resolve(text: &str, board: &Board, fp: Option<&Footprint>, layer: &str) -> String {
    let mut out = text.to_owned();
    // A value can hold more names, but not for ever.
    for _ in 0..8 {
        if !out.contains("${") {
            break;
        }
        let mut next = String::with_capacity(out.len());
        let mut rest = out.as_str();
        let mut changed = false;
        while let Some(start) = rest.find("${") {
            next.push_str(&rest[..start]);
            let after = &rest[start + 2..];
            let Some(end) = after.find('}') else {
                rest = &rest[start..];
                break;
            };
            match lookup(&after[..end], board, fp, layer) {
                Some(value) => {
                    next.push_str(&value);
                    changed = true;
                }
                None => next.push_str(&rest[start..start + end + 3]),
            }
            rest = &after[end + 1..];
        }
        next.push_str(rest);
        out = next;
        if !changed {
            break;
        }
    }
    out
}

fn lookup(name: &str, board: &Board, fp: Option<&Footprint>, layer: &str) -> Option<String> {
    let same = |a: &str| a.eq_ignore_ascii_case(name);
    if let Some(fp) = fp {
        let field = fp.texts.iter().find(|t| t.field.as_deref().is_some_and(same));
        if let Some(t) = field {
            return Some(t.text.clone());
        }
        match name {
            "LAYER" => return Some(layer.to_owned()),
            "FOOTPRINT_LIBRARY" => return fp.lib_id.split_once(':').map(|(l, _)| l.to_owned()),
            "FOOTPRINT_NAME" => return fp.lib_id.rsplit(':').next().map(str::to_owned),
            _ => {}
        }
    }
    match name {
        "LAYER" => Some(layer.to_owned()),
        "TITLE" => Some(board.title.clone()),
        _ => board.properties.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()),
    }
}

impl Sink {
    pub fn text(&mut self, s: Surface, t: &Text, text: &str, dx: ecad_geom::Pt) {
        if !t.drawn.is_empty() {
            for letter in &t.drawn {
                let mut points = Vec::new();
                let mut holes = Vec::new();
                for chain in letter {
                    if !points.is_empty() {
                        holes.push(points.len() as u32);
                    }
                    chain.flatten(TOLERANCE, |p| points.push(p + dx));
                }
                self.polygon_with_holes(s, points, holes);
            }
            return;
        }
        let pen = ecad_text::pen_width(t.size, t.thickness, t.bold);
        let style = Style {
            size: t.size,
            pen,
            angle: drawn_angle(t),
            mirror: t.mirror,
            italic: t.italic,
            h_align: match t.h_align {
                HAlign::Left => Align::Start,
                HAlign::Center => Align::Center,
                HAlign::Right => Align::End,
            },
            v_align: match t.v_align {
                VAlign::Top => Align::Start,
                VAlign::Center => Align::Center,
                VAlign::Bottom => Align::End,
            },
            line_spacing: t.line_spacing,
        };
        ecad_text::layout(text, t.position + dx, &style, |stroke| {
            if let [p] = stroke {
                self.disc(s, *p, pen as f64);
            }
            for w in stroke.windows(2) {
                self.line(s, w[0], w[1], pen as f64);
            }
        });
    }
}

fn drawn_angle(t: &Text) -> Angle {
    let mut a = t.angle.normalized().0;
    if t.keep_upright && a > 90.0 && a <= 270.0 {
        a -= 180.0;
    }
    Angle(a)
}
