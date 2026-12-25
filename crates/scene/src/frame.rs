//! Draws the frame and title block around a page.

use crate::page::{Drawer, Line, THINNEST, put_text};
use crate::sink::{Memory, Sink};
use crate::{Ink, Scene, Source, Surface, Word};
use ecad_board::{Board, LayerSet, NetId};
use ecad_geom::{Nm, Pt, Rect, Vec2};
use ecad_project::{Frame, FrameItem, FrameKind, FrameText};
use ecad_text::pen_width;

/// What a frame says about a page of a board.
#[derive(Debug, Clone, Copy)]
pub struct PageNames<'a> {
    pub layer: &'a str,
    /// For `${SHEETPATH}`, which the usual frame shows. KiCad leaves it empty.
    pub sheet: &'a str,
    pub number: usize,
    pub count: usize,
}

/// The page around a board: its frame and title block, and the texts in them. The board itself is
/// not in it.
pub fn build_board_frame(board: &Board, frame: &Frame, page: PageNames) -> (Scene, Vec<Word>) {
    let (mut sink, mut words) = (Sink::new(), Vec::new());
    let mut pen = FramePen {
        frame,
        paper: board.paper.size,
        is_first: true,
        step: 1.0,
        thinnest: 21_200,
        value: &|text| crate::text::frame_value(board, text, page),
        sink: &mut sink,
        words: Some(&mut words),
    };
    pen.all();
    (Sink::finish(vec![sink], LayerSet::EMPTY, &mut Memory::default()), words)
}

/// A text in the frame around a board.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameNote {
    /// As the file has it.
    pub raw: String,
    /// With what its variables stand for.
    pub shown: String,
    pub at: Pt,
}

/// The texts in the frame of a board, without the repetitions of each.
pub fn board_frame_texts(board: &Board, frame: &Frame, page: PageNames) -> Vec<FrameNote> {
    let texts = frame.items.iter().filter(|i| i.pages.0).filter_map(|item| {
        let FrameKind::Text(t) = &item.kind else { return None };
        let (_, start, _) = frame.places(item, board.paper.size).into_iter().find(|p| p.0 == 0)?;
        let shown = with_breaks(&crate::text::frame_value(board, &t.text, page));
        Some(FrameNote { raw: t.text.clone(), shown, at: at(start, 1.0) })
    });
    texts.collect()
}

impl Drawer<'_> {
    /// The page inside its margins.
    pub(crate) fn drawable(&self) -> Option<Rect> {
        let size = self.page.paper.size;
        let [left, top, right, bottom] = self.design.frame.margins();
        let (min, max) = (Vec2::new(left, top), Vec2::new(size.x - right, size.y - bottom));
        (min.x < max.x && min.y < max.y).then(|| Rect { min: at(min, STEP), max: at(max, STEP) })
    }

    pub(crate) fn frame(&mut self) {
        let mut pen = FramePen {
            frame: &self.design.frame,
            paper: self.page.paper.size,
            is_first: self.sheet == 0,
            step: STEP,
            thinnest: THINNEST,
            value: &|text| self.design.frame_value(text, self.sheet),
            sink: &mut self.sink,
            words: self.words.as_mut(),
        };
        pen.all();
    }
}

/// KiCad rounds places on schematics to this.
const STEP: f64 = 100.0;

fn nm(mm: f64, step: f64) -> Nm {
    ecad_geom::round(mm * 1e6 / step).saturating_mul(step as Nm)
}

fn at(p: Vec2, step: f64) -> Pt {
    Pt { x: nm(p.x, step), y: nm(p.y, step) }
}

struct FramePen<'a> {
    frame: &'a Frame,
    /// In millimetres.
    paper: Vec2,
    is_first: bool,
    /// Places are rounded to this.
    step: f64,
    thinnest: Nm,
    /// Puts in what the variables of a text stand for.
    value: &'a dyn Fn(&str) -> String,
    sink: &'a mut Sink,
    words: Option<&'a mut Vec<Word>>,
}

impl FramePen<'_> {
    fn all(&mut self) {
        let frame = self.frame;
        for (i, item) in frame.items.iter().enumerate() {
            if !(if self.is_first { item.pages.0 } else { item.pages.1 }) {
                continue;
            }
            self.sink.begin(Source::Frame(i as u32), NetId(0));
            let pen = nm(frame.pen(item), self.step).max(self.thinnest);
            for (n, start, end) in frame.places(item, self.paper) {
                self.item(item, n, start, end, pen);
            }
        }
    }

    fn item(&mut self, item: &FrameItem, n: u32, start: Vec2, end: Vec2, pen: Nm) {
        let s = Surface::Ink(Ink::Frame, None);
        let step = self.step;
        let (a, b) = (at(start, step), at(end, step));
        match &item.kind {
            FrameKind::Line(_) => self.sink.line(s, a.vec(), b.vec(), pen as f64),
            FrameKind::Rect(_) => {
                let corners = [a, Pt { x: b.x, y: a.y }, b, Pt { x: a.x, y: b.y }, a];
                self.sink.polyline(s, corners.into_iter(), pen);
            }
            FrameKind::Polygons(all) => {
                for corners in all {
                    let points: Vec<Pt> = corners.iter().map(|c| at(start + *c, step)).collect();
                    let Some(&first) = points.first() else { continue };
                    self.sink.polyline(s, points.iter().copied().chain([first]), pen);
                    self.sink.polygon(s, points);
                }
            }
            FrameKind::Picture(p, scale) => {
                let angle = ecad_geom::Angle::ZERO;
                self.sink.picture(s, a, angle, 1.0, *scale, p);
            }
            FrameKind::Text(t) => self.text(t, n, a, nm(self.frame.pen(item), step)),
        }
    }

    fn text(&mut self, t: &FrameText, n: u32, at: Pt, pen: Nm) {
        let step = self.step;
        let mut text = t.repeated(n);
        if n == 0 {
            text = with_breaks(&(self.value)(&t.text));
        }
        let mut size = self.frame.text_size(t);
        let line = |size: Vec2, thickness: Option<Nm>| Line {
            text: "",
            at,
            angle: t.angle,
            h_align: t.h_align,
            v_align: t.v_align,
            size: Pt { x: nm(size.x, step), y: nm(size.y, step) },
            pen: pen_width(Pt { x: nm(size.x, step), y: nm(size.y, step) }, thickness, t.bold),
            italic: t.italic,
            spacing: 1.0,
        };
        if t.limit.x > 0.0 || t.limit.y > 0.0 {
            let (w, h) =
                ecad_text::bounds(&text, at, &crate::page::style(&line(size, None))).size();
            // KiCad measures in whole millimetres here.
            let (w, h) = ((w as f64 / 1e6).round(), (h as f64 / 1e6).round());
            if t.limit.x > 0.0 && w > t.limit.x {
                size.x *= t.limit.x / w;
            }
            if t.limit.y > 0.0 && h > t.limit.y {
                size.y *= t.limit.y / h;
            }
        }
        // Bold text has a pen of its own.
        let line = Line { text: &text, ..line(size, (!t.bold && pen > 0).then_some(pen)) };
        let s = Surface::Ink(Ink::Frame, t.color);
        put_text(self.sink, self.words.as_deref_mut(), s, &line, self.thinnest);
    }
}

/// Turns `\n` into a line break and `\\` into `\`.
fn with_breaks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut all = text.chars();
    while let Some(c) = all.next() {
        match (c, all.as_str().chars().next()) {
            ('\\', Some('n')) => out.push('\n'),
            ('\\', Some('\\')) => out.push('\\'),
            _ => {
                out.push(c);
                continue;
            }
        }
        all.next();
    }
    out
}
