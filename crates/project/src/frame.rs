//! The frame and title block around a page: what KiCad calls a drawing sheet, a `.kicad_wks` file.

use std::borrow::Cow;
use crate::{Picture, Project};
use crate::variables::expand;
use ecad_geom::{Color, HAlign, VAlign, Vec2};
use ecad_sexpr::{Doc, NodeId, markup::modern_overbars};
use std::path::Path;
use std::sync::Arc;

/// Lengths here are in millimetres, as in the file.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub items: Vec<FrameItem>,
    text_size: Vec2,
    line_width: f64,
    text_pen: f64,
    /// Left, top, right and bottom.
    margins: [f64; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrameItem {
    pub kind: FrameKind,
    /// Whether it is on the first page, and on the others.
    pub pages: (bool, bool),
    /// 0 for the usual one of the frame, except for polygons.
    pub line_width: f64,
    at: Anchor,
    repeat: u32,
    step: Vec2,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FrameKind {
    Line(Anchor),
    Rect(Anchor),
    /// Corners around the position.
    Polygons(Vec<Vec<Vec2>>),
    Text(FrameText),
    /// Around the position, with its scale.
    Picture(Arc<Picture>, f64),
}

/// A point, measured from a corner of the page towards the inside.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    at: Vec2,
    right: bool,
    bottom: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrameText {
    pub text: String,
    pub size: Vec2,
    pub bold: bool,
    pub italic: bool,
    pub h_align: HAlign,
    pub v_align: VAlign,
    /// Degrees, counter-clockwise.
    pub angle: f64,
    pub color: Option<Color>,
    /// The most room it may take, or 0.
    pub limit: Vec2,
    /// What each repetition adds to the number or letter in the text.
    pub count: i64,
}

/// A size of paper.
#[derive(Debug, Clone, PartialEq)]
pub struct Paper {
    pub name: String,
    /// In millimetres.
    pub size: Vec2,
}

impl Default for Paper {
    fn default() -> Paper {
        Paper { name: "A4".to_owned(), size: Vec2::new(297.0, 210.0) }
    }
}

impl Paper {
    /// Reads `(paper "A4" portrait)`.
    pub fn read(doc: &Doc, node: NodeId) -> Paper {
        const SIZES: [(&str, f64, f64); 15] = [
            ("A5", 210.0, 148.0),
            ("A4", 297.0, 210.0),
            ("A3", 420.0, 297.0),
            ("A2", 594.0, 420.0),
            ("A1", 841.0, 594.0),
            ("A0", 1189.0, 841.0),
            ("A", 279.4, 215.9),
            ("B", 431.8, 279.4),
            ("C", 558.8, 431.8),
            ("D", 863.6, 558.8),
            ("E", 1117.6, 863.6),
            ("GERBER", 812.8, 812.8),
            ("USLetter", 279.4, 215.9),
            ("USLegal", 355.6, 215.9),
            ("USLedger", 431.8, 279.4),
        ];
        let name = doc.arg(node, 0).map(|n| doc.text(n).into_owned()).unwrap_or_default();
        let number = |i| Some(number(doc, doc.arg(node, i)?).max(0.254));
        if name.eq_ignore_ascii_case("User") {
            let size = Vec2::new(number(1).unwrap_or(431.8), number(2).unwrap_or(279.4));
            return Paper { name: "User".to_owned(), size };
        }
        let known = SIZES.iter().find(|s| s.0.eq_ignore_ascii_case(&name));
        let Some(&(name, w, h)) = known else { return Paper::default() };
        let portrait = doc.args(node).skip(1).any(|n| doc.text(n) == "portrait");
        let size = if portrait { Vec2::new(h, w) } else { Vec2::new(w, h) };
        Paper { name: name.to_owned(), size }
    }
}

impl Default for Frame {
    /// The one that pages have if they name no other.
    fn default() -> Frame {
        Frame::parse(include_str!("frame.kicad_wks")).unwrap_or_else(Frame::empty)
    }
}

impl Frame {
    /// Left, top, right and bottom.
    pub fn margins(&self) -> [f64; 4] {
        self.margins
    }

    pub fn empty() -> Frame {
        Frame {
            items: Vec::new(),
            text_size: Vec2::new(1.5, 1.5),
            line_width: 0.0,
            text_pen: 0.0,
            margins: [10.0; 4],
        }
    }

    /// Finds the frame that a project names: a file, or one that is stored inside `docs`.
    pub fn load(name: &str, folder: &Path, project: &Project, docs: &[&Doc]) -> Frame {
        if name == "empty.kicad_wks" {
            return Frame::empty();
        }
        let known = |v: &str, _| match v {
            "KIPRJMOD" => Some(folder.to_string_lossy().into_owned()),
            _ => project.variable(v).map(Cow::into_owned).or_else(|| std::env::var(v).ok()),
        };
        let name = expand(name, 0, &known);
        let text = match name.strip_prefix("kicad-embed://") {
            Some(name) => docs.iter().find_map(|d| crate::embedded_file(d, name)),
            None if name.is_empty() => None,
            None => std::fs::read(folder.join(name.replace('\\', "/"))).ok(),
        };
        let text = text.and_then(|t| String::from_utf8(t).ok());
        text.and_then(|t| Frame::parse(&t)).unwrap_or_default()
    }

    pub fn parse(text: &str) -> Option<Frame> {
        let doc = Doc::parse(text).ok()?;
        let mut frame = Frame::empty();
        let root = doc.root();
        let version =
            doc.find(root, "version").and_then(|n| doc.arg(n, 0)).map_or(0.0, |n| number(&doc, n));
        for n in doc.args(root) {
            let kind = match doc.head(n) {
                Some("setup") => {
                    frame.set_up(&doc, n);
                    continue;
                }
                Some("line") => FrameKind::Line(anchor(&doc, n, "end")),
                Some("rect") => FrameKind::Rect(anchor(&doc, n, "end")),
                Some("polygon") => FrameKind::Polygons(polygons(&doc, n)),
                Some("tbtext") => {
                    let mut text = text_of(&doc, n);
                    if version < 20210606.0 {
                        text.text = modern_overbars(&text.text);
                    }
                    FrameKind::Text(text)
                }
                Some("bitmap") => {
                    let old = doc.find(n, "pngdata").and_then(|d| Picture::read_old(&doc, d));
                    let Some(picture) = old.or_else(|| Picture::read(&doc, n)) else { continue };
                    let scale = doc.find(n, "scale").and_then(|s| doc.arg(s, 0));
                    let scale = scale.map_or(1.0, |s| number(&doc, s));
                    FrameKind::Picture(Arc::new(picture), scale)
                }
                _ => continue,
            };
            let start = if matches!(kind, FrameKind::Line(_) | FrameKind::Rect(_)) {
                "start"
            } else {
                "pos"
            };
            let value =
                |name| doc.find(n, name).and_then(|c| doc.arg(c, 0)).map(|v| number(&doc, v));
            let option = |name| {
                let mut all = doc.find_all(n, "option");
                all.any(|o| doc.args(o).any(|a| doc.text(a) == name))
            };
            let font = doc.find(n, "font").and_then(|f| doc.find(f, "linewidth"));
            let width = font.and_then(|w| doc.arg(w, 0)).map(|v| number(&doc, v));
            frame.items.push(FrameItem {
                kind,
                pages: (!option("notonpage1"), !option("page1only")),
                line_width: width.or(value("linewidth")).unwrap_or(0.0),
                at: anchor(&doc, n, start),
                repeat: value("repeat").map_or(1, |v| v.clamp(1.0, 100.0) as u32),
                step: Vec2::new(value("incrx").unwrap_or(0.0), value("incry").unwrap_or(0.0)),
            });
        }
        Some(frame)
    }

    fn set_up(&mut self, doc: &Doc, n: NodeId) {
        for c in doc.args(n) {
            let value = |i| doc.arg(c, i).map_or(0.0, |v| number(doc, v));
            match doc.head(c) {
                Some("linewidth") => self.line_width = value(0),
                Some("textsize") => self.text_size = Vec2::new(value(0), value(1)),
                Some("textlinewidth") => self.text_pen = value(0),
                Some("left_margin") => self.margins[0] = value(0),
                Some("top_margin") => self.margins[1] = value(0),
                Some("right_margin") => self.margins[2] = value(0),
                Some("bottom_margin") => self.margins[3] = value(0),
                _ => {}
            }
        }
    }

    /// The pen for an item. 0 leaves it to whoever draws.
    pub fn pen(&self, item: &FrameItem) -> f64 {
        match item.kind {
            _ if item.line_width != 0.0 => item.line_width,
            FrameKind::Text(_) => self.text_pen,
            FrameKind::Polygons(_) | FrameKind::Picture(..) => 0.0,
            _ => self.line_width,
        }
    }

    pub fn text_size(&self, t: &FrameText) -> Vec2 {
        let or = |own: f64, usual| if own == 0.0 { usual } else { own };
        Vec2::new(or(t.size.x, self.text_size.x), or(t.size.y, self.text_size.y))
    }

    /// Where an item is on a page: the number of each repetition, its start, and its end if it
    /// has one.
    pub fn places(&self, item: &FrameItem, paper: Vec2) -> Vec<(u32, Vec2, Vec2)> {
        let [left, top, right, bottom] = self.margins;
        let (low, high) = (Vec2::new(left, top), Vec2::new(paper.x - right, paper.y - bottom));
        let put = |a: &Anchor, i: u32| {
            let p = a.at + item.step.scaled(i as f64);
            Vec2::new(
                if a.right { high.x - p.x } else { low.x + p.x },
                if a.bottom { high.y - p.y } else { low.y + p.y },
            )
        };
        let end = match &item.kind {
            FrameKind::Line(e) | FrameKind::Rect(e) => e,
            _ => &item.at,
        };
        // How far the item reaches from its position.
        let mut reach = (Vec2::default(), Vec2::default());
        if let FrameKind::Polygons(all) = &item.kind {
            let mut corners = all.iter().flatten().copied();
            if let Some(first) = corners.next() {
                reach = corners.fold((first, first), |(a, b), p| {
                    (Vec2::new(a.x.min(p.x), a.y.min(p.y)), Vec2::new(b.x.max(p.x), b.y.max(p.y)))
                });
            }
        }
        // Repetitions end at the margins, unless the first one is outside already.
        let start = [put(&item.at, 0) + reach.0, put(&item.at, 0) + reach.1, put(end, 0)];
        let (mut a, mut b) = (low, high);
        for p in start {
            a = Vec2::new(a.x.min(p.x), a.y.min(p.y));
            b = Vec2::new(b.x.max(p.x), b.y.max(p.y));
        }
        let inside = |p: Vec2| {
            const NEAR: f64 = 1e-9;
            p.x >= a.x - NEAR && p.x <= b.x + NEAR && p.y >= a.y - NEAR && p.y <= b.y + NEAR
        };
        let all = (0..item.repeat).map(|i| (i, put(&item.at, i), put(end, i)));
        let kept = |&(i, s, e): &(u32, Vec2, Vec2)| {
            i == 0 || (inside(s + reach.0) && inside(s + reach.1) && inside(e))
        };
        all.filter(kept).collect()
    }
}

impl FrameText {
    /// The text of one repetition. The first one, 0, can have variables.
    pub fn repeated(&self, i: u32) -> String {
        count_on(&self.text, i as i64 * self.count).unwrap_or_else(|| self.text.clone())
    }
}

/// Adds to the last number or letter in `text`. `Z` becomes `AA`.
fn count_on(text: &str, add: i64) -> Option<String> {
    let end = text.rfind(|c: char| c.is_ascii_alphanumeric())? + 1;
    let last = text[..end].chars().next_back()?;
    let same = |c: char| match last {
        '0'..='9' => c.is_ascii_digit(),
        'a'..='z' => c.is_ascii_lowercase(),
        _ => c.is_ascii_uppercase(),
    };
    let start = text[..end]
        .rfind(|c| !same(c))
        .map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
    let part = &text[start..end];
    let new = if last.is_ascii_digit() {
        let n = part.parse::<i64>().ok()?.checked_add(add).filter(|n| *n >= 0)?;
        let width = if part.starts_with('0') { part.len() } else { 0 };
        format!("{n:0width$}")
    } else {
        let base = if last.is_ascii_lowercase() { b'a' } else { b'A' };
        let step = |n: i64, c: u8| n.checked_mul(26)?.checked_add((c - base) as i64 + 1);
        let mut n = part.bytes().try_fold(0, step)?.checked_add(add).filter(|n| *n > 0)?;
        let mut letters = Vec::new();
        while n > 0 {
            letters.push((base + ((n - 1) % 26) as u8) as char);
            n = (n - 1) / 26;
        }
        letters.iter().rev().collect()
    };
    Some(format!("{}{new}{}", &text[..start], &text[end..]))
}

fn number(doc: &Doc, n: NodeId) -> f64 {
    doc.text(n).parse().ok().filter(|v: &f64| v.is_finite()).unwrap_or(0.0)
}

fn point(doc: &Doc, n: NodeId) -> Vec2 {
    let value = |i| doc.arg(n, i).map_or(0.0, |v| number(doc, v));
    Vec2::new(value(0), value(1))
}

fn anchor(doc: &Doc, n: NodeId, name: &str) -> Anchor {
    let mut a = Anchor { at: Vec2::default(), right: true, bottom: true };
    let Some(n) = doc.find(n, name) else { return a };
    a.at = point(doc, n);
    for word in doc.args(n).skip(2) {
        (a.right, a.bottom) = match &*doc.text(word) {
            "ltcorner" => (false, false),
            "lbcorner" => (false, true),
            "rtcorner" => (true, false),
            _ => (true, true),
        };
    }
    a
}

fn polygons(doc: &Doc, n: NodeId) -> Vec<Vec<Vec2>> {
    let turn = doc.find(n, "rotate").and_then(|r| doc.arg(r, 0)).map_or(0.0, |v| number(doc, v));
    let turn = ecad_geom::Angle(turn);
    let corners = |p| doc.find_all(p, "xy").map(|c| point(doc, c).rotated(turn)).collect();
    doc.find_all(n, "pts").map(corners).collect()
}

fn text_of(doc: &Doc, n: NodeId) -> FrameText {
    let mut t = FrameText {
        text: modern_variables(&doc.arg(n, 0).map(|a| doc.text(a)).unwrap_or_default()),
        size: Vec2::default(),
        bold: false,
        italic: false,
        h_align: HAlign::Left,
        v_align: VAlign::Center,
        angle: 0.0,
        color: None,
        limit: Vec2::default(),
        count: 1,
    };
    for c in doc.args(n) {
        let value = || doc.arg(c, 0).map_or(0.0, |v| number(doc, v));
        match doc.head(c) {
            Some("incrlabel") => t.count = value() as i64,
            Some("maxlen") => t.limit.x = value(),
            Some("maxheight") => t.limit.y = value(),
            Some("rotate") => t.angle = value(),
            Some("justify") => {
                for word in doc.args(c) {
                    match &*doc.text(word) {
                        "center" => (t.h_align, t.v_align) = (HAlign::Center, VAlign::Center),
                        "left" => t.h_align = HAlign::Left,
                        "right" => t.h_align = HAlign::Right,
                        "top" => t.v_align = VAlign::Top,
                        "bottom" => t.v_align = VAlign::Bottom,
                        _ => {}
                    }
                }
            }
            Some("font") => {
                for f in doc.args(c) {
                    match doc.head(f) {
                        Some("size") => t.size = point(doc, f),
                        Some("color") => {
                            let v = |i| doc.arg(f, i).map_or(0.0, |v| number(doc, v));
                            t.color = Some(Color([
                                v(0) as u8,
                                v(1) as u8,
                                v(2) as u8,
                                (v(3) * 255.0) as u8,
                            ]));
                        }
                        _ if doc.text(f) == "bold" => t.bold = true,
                        _ if doc.text(f) == "italic" => t.italic = true,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    t
}

/// Older frames write `%T` for the title and so on.
fn modern_variables(old: &str) -> String {
    let mut out = String::with_capacity(old.len());
    let mut all = old.chars();
    while let Some(c) = all.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let name = match all.next() {
            Some('%') => {
                out.push('%');
                continue;
            }
            Some('D') => "ISSUE_DATE",
            Some('R') => "REVISION",
            Some('K') => "KICAD_VERSION",
            Some('Z') => "PAPER",
            Some('S') => "#",
            Some('N') => "##",
            Some('F') => "FILENAME",
            Some('L') => "LAYER",
            Some('P') => "SHEETPATH",
            Some('Y') => "COMPANY",
            Some('T') => "TITLE",
            Some('C') => match all.next().and_then(|c| c.to_digit(9)) {
                Some(n) => {
                    out.push_str(&format!("${{COMMENT{}}}", n + 1));
                    continue;
                }
                None => continue,
            },
            _ => continue,
        };
        out.push_str(&format!("${{{name}}}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_on_in_numbers_and_letters() {
        let next = |s, n| count_on(s, n).unwrap();
        assert_eq!(next("1", 9), "10");
        assert_eq!(next("A", 1), "B");
        assert_eq!(next("Z", 1), "AA");
        assert_eq!(next("az)", 1), "ba)");
        assert_eq!(next("no. 09", 1), "no. 10");
        assert_eq!(count_on("--", 1), None);
    }

    #[test]
    fn old_variables_get_their_new_names() {
        assert_eq!(modern_variables("Rev %R, 5%%, %C0"), "Rev ${REVISION}, 5%, ${COMMENT1}");
    }

    #[test]
    fn repetitions_end_at_the_margin() {
        let frame = Frame::default();
        let numbers =
            frame.items.iter().filter(|i| matches!(&i.kind, FrameKind::Text(t) if t.text == "1"));
        let count: Vec<usize> =
            numbers.map(|i| frame.places(i, Paper::default().size).len()).collect();
        assert_eq!(count, [6, 6]);
    }
}
