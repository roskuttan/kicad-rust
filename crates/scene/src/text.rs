use std::borrow::Cow;
use crate::sink::Sink;
use crate::{PageNames, Surface, TOLERANCE};
use ecad_board::{Board, Footprint, HAlign, Text, VAlign};
use ecad_geom::{Angle, Nm};
use ecad_project::{expand, has_variable};
use ecad_sexpr::markup::unescape;
use ecad_text::{Align, Style};

/// The text as it is drawn: escaped characters, `${NAME}` and formulas filled in. `fp` is the
/// footprint it belongs to, if any. Unknown names stay as they are, as in KiCad.
pub fn shown(text: &str, board: &Board, fp: Option<&Footprint>, layer: &str) -> String {
    let text = unescape(text);
    if !has_variable(&text) {
        return text;
    }
    Names { board, layer }.fill_in(&text, fp, 0)
}

struct Names<'a> {
    board: &'a Board,
    layer: &'a str,
}

impl Names<'_> {
    fn fill_in(&self, text: &str, fp: Option<&Footprint>, depth: u32) -> String {
        expand(text, depth, &|name, depth| match name {
            "LAYER" => Some(self.layer.to_owned()),
            _ => fp.and_then(|fp| self.of_footprint(name, fp, depth)).or_else(|| self.of_board(name, depth)),
        })
    }

    fn of_footprint(&self, name: &str, fp: &Footprint, depth: u32) -> Option<String> {
        let when = |attribute, text: &str| {
            Some(if fp.has_attribute(attribute) { text.to_owned() } else { String::new() })
        };
        match name {
            "FOOTPRINT_LIBRARY" => {
                return Some(fp.lib_id.split_once(':').map_or("", |(l, _)| l).to_owned());
            }
            "FOOTPRINT_NAME" => return fp.lib_id.rsplit(':').next().map(str::to_owned),
            "DNP" => return when("dnp", "DNP"),
            "EXCLUDE_FROM_BOM" => return when("exclude_from_bom", "Excluded from BOM"),
            "EXCLUDE_FROM_POS_FILES" => {
                return when("exclude_from_pos_files", "Excluded from position files");
            }
            "EXCLUDE_FROM_SIM" => return when("exclude_from_sim", "Excluded from simulation"),
            "EXCLUDE_FROM_BOARD" => return Some(String::new()),
            _ => {}
        }
        if let Some((what, number)) = name.strip_suffix(')').and_then(|n| n.split_once('('))
            && let Some(pad) = fp.pads.iter().find(|p| p.number == number)
        {
            let net = &self.board.nets[pad.net.0 as usize];
            match what {
                "NET_NAME" => return Some(net.clone()),
                "PIN_NAME" => {
                    let doc = &self.board.doc;
                    let name = doc.find(pad.node, "pinfunction").and_then(|n| doc.arg(n, 0));
                    return Some(name.map(|n| doc.text(n).into_owned()).unwrap_or_default());
                }
                "SHORT_NET_NAME" => return net.rsplit('/').next().map(str::to_owned),
                _ => {}
            }
        }
        let same = |t: &&Text| t.field.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(name));
        let field = fp.texts.iter().find(same)?;
        Some(self.fill_in(&unescape(&field.text), Some(fp), depth))
    }

    fn of_board(&self, name: &str, depth: u32) -> Option<String> {
        let board = self.board;
        if let Some((owner, name)) = name.split_once(':') {
            let fp = board.footprint(owner);
            let known = fp.and_then(|fp| {
                self.of_footprint(name, fp, depth).or_else(|| self.of_board(name, depth))
            });
            let owner = fp.map_or(owner, |fp| fp.reference());
            return Some(known.unwrap_or_else(|| format!("<Unresolved: {owner}:{name}>")));
        }
        match name {
            "FILENAME" => {
                return Some(board.path.file_name().unwrap_or_default().to_string_lossy().into_owned());
            }
            "FILEPATH" => return Some(board.path.to_string_lossy().into_owned()),
            "VARIANT" => return Some(board.variant().to_owned()),
            "VARIANT_DESC" => return Some(board.variant_description().to_owned()),
            _ => {}
        }
        let find = |list: &'_ [(String, String)]| {
            list.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
        };
        let title_block = || match name {
            "TITLE" | "ISSUE_DATE" | "REVISION" | "COMPANY" => Some(String::new()),
            _ => None,
        };
        let value = find(&board.title_block)
            .or_else(title_block)
            .or_else(|| board.project.variable(name).map(Cow::into_owned))
            .or_else(|| find(&board.properties))?;
        Some(self.fill_in(&value, None, depth))
    }
}

impl Sink {
    pub fn text(&mut self, s: Surface, t: &Text, text: &str) {
        if !t.drawn.is_empty() {
            for letter in &t.drawn {
                let mut points = Vec::new();
                let mut holes = Vec::new();
                for chain in letter {
                    if !points.is_empty() {
                        holes.push(points.len() as u32);
                    }
                    chain.flatten(TOLERANCE, |p| points.push(p));
                }
                self.polygon_with_holes(s, points, holes);
            }
            return;
        }
        let style = text_style(t);
        ecad_text::layout(text, t.position, &style, |stroke| {
            if let [p] = stroke {
                self.disc(s, *p, style.pen as f64);
            }
            for w in stroke.windows(2) {
                self.line(s, w[0], w[1], style.pen as f64);
            }
        });
    }
}

/// The angle a text is drawn at.
pub fn text_angle(t: &Text) -> Angle {
    let mut a = t.angle.normalized().0;
    if t.keep_upright && a > 90.0 && a <= 270.0 {
        a -= 180.0;
    }
    Angle(a)
}

/// The pen a text is drawn with.
pub fn text_pen(t: &Text) -> Nm {
    // Only KiCad's own letters get a wider pen when bold. Other fonts have bold letters.
    let bold = t.bold && (t.font.is_none() || t.thickness.is_none());
    ecad_text::pen_width(t.size, t.thickness, bold)
}

/// How the letters of a text are placed.
pub fn text_style(t: &Text) -> Style {
    Style {
        size: t.size,
        pen: text_pen(t),
        angle: text_angle(t),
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
    }
}

/// `text` as it reads in the frame around the board.
pub(crate) fn frame_value(board: &Board, text: &str, page: PageNames) -> String {
    frame_value_at(board, text, page, 0, true)
}

fn frame_value_at(board: &Board, text: &str, page: PageNames, depth: u32, titles: bool) -> String {
    let names = Names { board, layer: page.layer };
    let project = |name: &str| board.project.variable(name).map(Cow::into_owned);
    expand(text, depth, &|name, depth| {
        let known = match name {
            "KICAD_VERSION" => project(name).unwrap_or(concat!("ecad ", env!("CARGO_PKG_VERSION")).to_owned()),
            "#" => page.number.to_string(),
            "##" => page.count.to_string(),
            "SHEETNAME" | "LAYER" => page.layer.to_owned(),
            "SHEETPATH" => page.sheet.to_owned(),
            "PAPER" => board.paper.name.clone(),
            "FILENAME" | "FILEPATH" | "VARIANT" | "VARIANT_DESC" => names.of_board(name, depth)?,
            _ => {
                let is_title = matches!(name, "ISSUE_DATE" | "REVISION" | "TITLE" | "COMPANY")
                    || name.strip_prefix("COMMENT").is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']));
                let find = |list: &'_ [(String, String)]| {
                    list.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
                };
                if !(is_title && titles) {
                    return project(name).or_else(|| find(&board.properties));
                }
                let value = find(&board.title_block).unwrap_or_default();
                return Some(frame_value_at(board, &value, page, depth, false));
            }
        };
        if !has_variable(&known) {
            return Some(known);
        }
        Some(expand(&known, depth, &|name, _| project(name)))
    })
}
