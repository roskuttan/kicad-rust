//! The panel in which lessons are read, with their drawings.

use crate::app::App;
use crate::icons::Icon;
use crate::panels::{BAR, SIDE};
use crate::search::Names;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, id, text};
use ecad_guide::{Block, Drawn, Figure, Pencil, lesson};

pub(crate) const WIDTH: f32 = 372.0;
const PAD: f32 = 20.0;
const STEP: f32 = 19.0;
/// Between the dots that run along a line, and how far they go in a second.
const DOTS: f32 = 16.0;
const SPEED: f32 = 26.0;

impl App {
    /// The lesson that is read, next to the side panel.
    pub(crate) fn lesson_panel(&mut self, window: Area) {
        let Some(shown) = self.guide.lesson() else { return };
        let side = if self.panels && self.doc.is_some() { SIDE + theme::MARGIN } else { 0.0 };
        let w = WIDTH.min(window.w - 2.0 * theme::MARGIN);
        let x = (window.w - side - theme::MARGIN - w).max(theme::MARGIN);
        let y = 2.0 * theme::MARGIN + BAR;
        let bottom = window.h - 2.0 * theme::MARGIN - 28.0;
        let area = Area::new(x, y, w, bottom - y);
        self.ui.panel(area);

        let mut rest = area;
        let mut head = rest.cut_top(46.0).inset(10.0, 8.0);
        let mut close =
            self.ui.icon_button("close lesson", head.cut_right(30.0), Icon::Close, false);
        let mut back = false;
        if self.guide.reading.len() > 1 {
            back = self.ui.icon_button("lesson back", head.cut_left(30.0), Icon::Undo, false);
        } else {
            head.cut_left(PAD - 10.0);
        }
        self.ui.text(head, Side::Left, "Lesson", text(theme::SMALL, theme::ACCENT).medium());
        rest.h -= 8.0;

        let time = self.now;
        let names = self.names();
        let mut next = None;
        self.ui.scrolled("lesson", rest, |ui, at| {
            let mut body = Area { h: 1e5, ..at.inset(PAD, 0.0) };
            let title = text(20.0, theme::TEXT).semibold();
            body.y += ui.paragraph(body, &shown.title, 26.0, title) + 6.0;
            let short = text(14.0, theme::TEXT);
            body.y += ui.paragraph(body, &shown.short, 20.0, short) + 14.0;
            for block in &shown.blocks {
                body.y += draw_block(ui, body, block, rest, time, &names) + 14.0;
            }
            if !shown.see.is_empty() {
                let quiet = text(theme::SMALL, theme::FAINT);
                ui.text(body.cut_top(24.0), Side::Left, "Read on", quiet);
            }
            for other in shown.see.iter().filter_map(|s| lesson(s)) {
                let row = body.cut_top(32.0);
                let row = Area::new(row.x - 10.0, row.y, row.w + 20.0, 30.0);
                let r = ui.sense(id(("see", other.id)), row);
                if r.hovered {
                    ui.fill(row, theme::SMALL_RADIUS, theme::HOVER);
                }
                let style = text(theme::BODY, theme::ACCENT).medium();
                ui.text(row.inset(10.0, 0.0), Side::Left, &other.title, style);
                if r.clicked {
                    next = Some(other.id);
                }
            }
            body.y - at.y + 8.0
        });
        if let Some(id) = next {
            self.read(id);
        } else if back {
            self.guide.reading.pop();
        }
        if std::mem::take(&mut close) {
            self.stop_reading();
        }
    }
}

/// Draws a part of a lesson and gives its height.
fn draw_block(ui: &mut Ui, at: Area, block: &Block, seen: Area, time: f64, names: &Names) -> f32 {
    let body = text(theme::BODY, theme::QUIET.mix(theme::TEXT, 0.45));
    match block {
        Block::Text(t) => ui.paragraph(at, &names.with_keys(t), STEP, body),
        Block::Rule(t) => boxed(ui, at, "Rule of thumb", &names.with_keys(t), theme::WARNING),
        Block::Try(t) => boxed(ui, at, "Try it", &names.with_keys(t), theme::ACCENT),
        Block::Figure(f) => {
            let area = Area { h: f.size[1] + 16.0, ..at };
            if area.bottom() > seen.y && area.y < seen.bottom() {
                ui.fill(area, 8.0, theme::FIELD);
                let x = area.x + (area.w - f.size[0]) / 2.0;
                draw_figure(ui, [x, area.y + 8.0], f, time, true);
            }
            area.h
        }
    }
}

fn boxed(ui: &mut Ui, at: Area, name: &str, words: &str, color: Color) -> f32 {
    let style = text(theme::BODY, theme::TEXT);
    let inner = at.w - 28.0;
    let h = ui.wrapped(words, inner, 40, style).len() as f32 * STEP + 38.0;
    let area = Area { h, ..at };
    ui.fill(area, 8.0, color.fade(0.08));
    ui.fill(Area::new(area.x, area.y + 8.0, 2.0, h - 16.0), 1.0, color);
    let mut rest = area.inset(14.0, 8.0);
    ui.text(rest.cut_top(20.0), Side::Left, name, text(theme::SMALL, color).semibold());
    ui.paragraph(Area { h: 1e4, ..rest }, words, STEP, style);
    h
}

fn ink(p: Pencil) -> Color {
    match p {
        Pencil::Copper => Color::hex(0xD0524C),
        Pencil::Back => Color::hex(0x5B8FD9),
        Pencil::Wire => Color::hex(0x4FBF8F),
        Pencil::Part => Color::hex(0xC9D0DA),
        Pencil::Board => Color::hex(0x20483A),
        Pencil::Mask => Color::hex(0x1C6B4A),
        Pencil::Silk => Color::hex(0xEDEBDD),
        Pencil::Metal => Color::hex(0xD8B25E),
        Pencil::Paper => theme::FIELD,
        Pencil::Text => theme::TEXT,
        Pencil::Quiet => theme::QUIET,
        Pencil::Accent => theme::ACCENT,
        Pencil::Warning => theme::WARNING,
        Pencil::Error => theme::ERROR,
    }
}

/// Draws a figure with its top left corner at `o`. `time` moves what flows, if it
/// is `alive`.
pub(crate) fn draw_figure(ui: &mut Ui, o: [f32; 2], figure: &Figure, time: f64, alive: bool) {
    let on = |p: &[f32; 2]| [o[0] + p[0], o[1] + p[1]];
    for mark in &figure.marks {
        match mark {
            Drawn::Line { points, width, pencil } => {
                for pair in points.windows(2) {
                    ui.line(on(&pair[0]), on(&pair[1]), *width, ink(*pencil));
                }
            }
            Drawn::Flow { points, pencil } => {
                if !alive {
                    continue;
                }
                let points: Vec<_> = points.iter().map(on).collect();
                flow(ui, &points, ink(*pencil), time);
            }
            Drawn::Box { at, size, round, pencil } => {
                let [x, y] = on(at);
                ui.fill(Area::new(x, y, size[0], size[1]), *round, ink(*pencil));
            }
            Drawn::Frame { at, size, round, pencil } => {
                let [x, y] = on(at);
                let area = Area::new(x, y, size[0], size[1]);
                if *round > 2.0 {
                    ui.frame(area, *round, Color::CLEAR, ink(*pencil));
                    continue;
                }
                let corners = [
                    [x, y],
                    [area.right(), y],
                    [area.right(), area.bottom()],
                    [x, area.bottom()],
                    [x, y],
                ];
                for pair in corners.windows(2) {
                    ui.line(pair[0], pair[1], 1.6, ink(*pencil));
                }
            }
            Drawn::Dot { at, radius: r, pencil } => {
                let [x, y] = on(at);
                ui.fill(Area::new(x - r, y - r, 2.0 * r, 2.0 * r), *r, ink(*pencil));
            }
            Drawn::Text { at, side, words, pencil } => {
                let [x, y] = on(at);
                let (left, side) = match side {
                    ecad_guide::Side::Left => (x, Side::Left),
                    ecad_guide::Side::Center => (x - 200.0, Side::Center),
                    ecad_guide::Side::Right => (x - 400.0, Side::Right),
                };
                let style = text(theme::SMALL, ink(*pencil)).medium();
                ui.text(Area::new(left, y - 8.0, 400.0, 16.0), side, words, style);
            }
        }
    }
    if alive && figure.is_alive() {
        ui.moving = true;
    }
}

/// Dots that run along a line.
fn flow(ui: &mut Ui, points: &[[f32; 2]], color: Color, time: f64) {
    let far = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
    let length: f32 = points.windows(2).map(|p| far(p[0], p[1])).sum();
    let mut at = (time * SPEED as f64).rem_euclid(DOTS as f64) as f32;
    while at < length {
        let mut left = at;
        for p in points.windows(2) {
            let own = far(p[0], p[1]);
            if left <= own && own > 0.0 {
                let t = left / own;
                let [x, y] = [p[0][0] + (p[1][0] - p[0][0]) * t, p[0][1] + (p[1][1] - p[0][1]) * t];
                // They come and go softly at the ends.
                let soft = (at.min(length - at) / 8.0).min(1.0);
                ui.fill(Area::new(x - 2.2, y - 2.2, 4.4, 4.4), 2.2, color.fade(soft));
                break;
            }
            left -= own;
        }
        at += DOTS;
    }
}
