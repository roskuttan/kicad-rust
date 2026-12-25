//! Draws the frame and title block around a page.

use crate::page::{Drawer, Line, THINNEST};
use crate::{Ink, Source, Surface};
use ecad_board::NetId;
use ecad_geom::{Geometry, Nm, Pt, Rect, Vec2};
use ecad_project::{FrameItem, FrameKind, FrameText};
use ecad_text::pen_width;

/// KiCad rounds places on schematics to this.
const STEP: f64 = 100.0;

fn nm(mm: f64) -> Nm {
    ecad_geom::round(mm * 1e6 / STEP).saturating_mul(STEP as Nm)
}

fn at(p: Vec2) -> Pt {
    Pt { x: nm(p.x), y: nm(p.y) }
}

impl Drawer<'_> {
    /// The page inside its margins.
    pub(crate) fn drawable(&self) -> Option<Rect> {
        let size = self.page.paper.size;
        let [left, top, right, bottom] = self.design.frame.margins();
        let (min, max) = (Vec2::new(left, top), Vec2::new(size.x - right, size.y - bottom));
        (min.x < max.x && min.y < max.y).then(|| Rect { min: at(min), max: at(max) })
    }

    pub(crate) fn frame(&mut self) {
        let frame = &self.design.frame;
        let first = self.sheet == 0;
        for (i, item) in frame.items.iter().enumerate() {
            if !(if first { item.pages.0 } else { item.pages.1 }) {
                continue;
            }
            self.sink.begin(Source::Frame(i as u32), NetId(0));
            let pen = nm(frame.pen(item)).max(THINNEST);
            for (n, start, end) in frame.places(item, self.page.paper.size) {
                self.frame_item(item, n, start, end, pen);
            }
        }
    }

    fn frame_item(&mut self, item: &FrameItem, n: u32, start: Vec2, end: Vec2, pen: Nm) {
        let s = Surface::Ink(Ink::Frame, None);
        let (a, b) = (at(start), at(end));
        match &item.kind {
            FrameKind::Line(_) => self.line(s, a, b, pen),
            FrameKind::Rect(_) => {
                let look = self.look(pen, None);
                self.sink.drawing(
                    s,
                    &Geometry::Rect { a, b, radius: 0, angle: ecad_geom::Angle::ZERO },
                    look,
                );
            }
            FrameKind::Polygons(all) => {
                for corners in all {
                    let points: Vec<Pt> = corners.iter().map(|c| at(start + *c)).collect();
                    let Some(&first) = points.first() else { continue };
                    self.sink.polyline(s, points.iter().copied().chain([first]), pen);
                    self.sink.polygon(s, points);
                }
            }
            FrameKind::Picture(p, scale) => {
                let angle = ecad_geom::Angle::ZERO;
                self.sink.picture(s, a, angle, 1.0, *scale, p);
            }
            FrameKind::Text(t) => self.frame_text(t, n, a, nm(self.design.frame.pen(item))),
        }
    }

    fn frame_text(&mut self, t: &FrameText, n: u32, at: Pt, pen: Nm) {
        let mut text = t.repeated(n);
        if n == 0 {
            text = with_breaks(&self.design.frame_value(&t.text, self.sheet));
        }
        let mut size = self.design.frame.text_size(t);
        let line = |size: Vec2, thickness: Option<Nm>| Line {
            text: "",
            at,
            angle: t.angle,
            h_align: t.h_align,
            v_align: t.v_align,
            size: Pt { x: nm(size.x), y: nm(size.y) },
            pen: pen_width(Pt { x: nm(size.x), y: nm(size.y) }, thickness, t.bold),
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
        self.text(Surface::Ink(Ink::Frame, t.color), &line);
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
