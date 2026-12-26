//! The layers of a board, drawn as a cut through it: copper in its colours, and what is between.

use crate::app::{App, Command};
use crate::document::LayerRow;
use crate::icons::Icon;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, id, text};
use ecad_scene::Surface;

/// The solder mask on both sides.
const MASK: f32 = 3.0;
const ROW: f32 = 25.0;
const TABS: f32 = 36.0;
const CORE: Color = Color::hex(0x3B3D2F);
const HATCH: Color = Color::hex(0x56594A);

/// Heights of a copper layer and of what is between two, for so many layers.
fn heights(copper: usize) -> (f32, f32) {
    match copper {
        0..=2 => (30.0, 30.0),
        3..=4 => (28.0, 18.0),
        5..=8 => (25.0, 8.0),
        _ => (23.0, 4.0),
    }
}

/// What a click on a layer does.
#[derive(Clone, Copy)]
enum Click {
    Work(Surface),
    Show(Surface),
}

fn height(rows: &[LayerRow]) -> f32 {
    let copper = rows.iter().filter(|r| r.is_copper()).count();
    let (own, between) = heights(copper);
    let cut = copper as f32 * own + copper.saturating_sub(1) as f32 * between + 2.0 * MASK;
    cut + (rows.len() - copper) as f32 * ROW + 8.0
}

impl App {
    pub(crate) fn stack_height(&self) -> f32 {
        let numbers = self.layers_height().unwrap_or(0.0);
        self.doc.as_ref().map_or(0.0, |d| height(&d.layers) + TABS + numbers)
    }

    pub(crate) fn stack(&mut self, area: Area) {
        let mut rest = area;
        // On top, so that they stay where they are when layers come and go.
        if let Some(h) = self.layers_height() {
            let numbers = rest.cut_top(h);
            self.ui.fill(
                Area { y: numbers.bottom() - 1.0, h: 1.0, ..numbers },
                0.0,
                theme::PANEL_EDGE,
            );
            self.layer_numbers(numbers);
        }
        self.presets(rest.cut_top(TABS));
        let Some(doc) = &self.doc else { return };
        let rows = doc.layers.clone();
        let active = doc.active;
        let between = between(&doc.board, self.unit);
        let alone = self.ui.input.mods.alt || self.ui.input.mods.command;
        let mut click = None;
        self.ui.scrolled("layers", rest, |ui, at| {
            let copper = rows.iter().filter(|r| r.is_copper()).count();
            let (own, gap) = heights(copper);
            let mut left = Area { h: 1e5, ..at };
            let mask = Color::hex(0x3E5B4B);
            ui.fill(left.cut_top(MASK), 0.0, mask);
            for (i, row) in rows.iter().filter(|r| r.is_copper()).enumerate() {
                if i > 0 {
                    let words = between.get(i - 1).map_or("", String::as_str);
                    core(ui, left.cut_top(gap), words);
                }
                let place = left.cut_top(own);
                click = click.or(copper_row(ui, place, row, active == Some(row.surface)));
            }
            ui.fill(left.cut_top(MASK), 0.0, mask);
            left.cut_top(4.0);
            for row in rows.iter().filter(|r| !r.is_copper()) {
                let place = left.cut_top(ROW);
                if place.bottom() < rest.y || place.y > rest.bottom() {
                    continue;
                }
                click = click.or(plain_row(ui, place, row, active == Some(row.surface)));
            }
            height(&rows)
        });
        if let (Some(click), Some(doc)) = (click, &mut self.doc) {
            match click {
                Click::Work(s) | Click::Show(s) if alone => doc.solo(s),
                Click::Show(s) => doc.toggle(s),
                Click::Work(s) => doc.activate(s),
            }
            self.keep_sketch_layer(true);
        }
    }

    /// Which layers to see at once.
    fn presets(&mut self, area: Area) {
        let mut row = area.inset(6.0, 4.0);
        let width = row.w / 4.0;
        let all = [
            (Command::Front, "Front"),
            (Command::Back, "Back"),
            (Command::Copper, "Copper"),
            (Command::Default, "Usual"),
        ];
        for (command, label) in all {
            let place = row.cut_left(width);
            if self.ui.button(label, place, label, false) {
                self.run(command);
            }
            if self.ui.hovers(place) {
                self.tip = Some((place, command));
            }
        }
    }
}

/// What is between the copper layers, from the front to the back.
fn between(board: &ecad_board::Board, unit: crate::facts::Unit) -> Vec<String> {
    let all = ecad_fab::between_copper(board);
    all.iter()
        .map(|(material, thick)| format!("{material}  {}", unit.length(*thick as f64)))
        .collect()
}

/// The board itself, hatched as in a drawing.
fn core(ui: &mut Ui, area: Area, words: &str) {
    ui.fill(area, 0.0, CORE);
    ui.clipped(area, |ui| {
        let mut x = area.x - area.h;
        while x < area.right() {
            ui.line([x, area.bottom()], [x + area.h, area.y], 1.0, HATCH);
            x += 9.0;
        }
    });
    if area.h >= 16.0 && !words.is_empty() {
        let style = text(theme::SMALL, theme::TEXT);
        let w = ui.width(words, style) + 12.0;
        let place = Area::new(area.x + 12.0, area.y, w, area.h);
        ui.fill(place.inset(0.0, 1.0), 0.0, CORE);
        ui.text(place, Side::Center, words, style);
    }
}

fn copper_row(ui: &mut Ui, area: Area, row: &LayerRow, active: bool) -> Option<Click> {
    let (mut left, eye) = (area, id(("eye", &row.name)));
    let end = left.cut_right(38.0);
    let r = ui.sense(id(("layer", &row.name)), left);
    let e = ui.sense(eye, end);
    let near = ui.glide(eye, (r.hovered || e.hovered) as u8 as f32);
    let on = ui.glide(eye ^ 1, active as u8 as f32);
    let [cr, cg, cb, _] = row.color;
    let own = Color([cr, cg, cb, 1.0]);
    let still = if row.visible { 0.34 } else { 0.0 };
    let back = theme::PANEL.mix(own, (still + 0.1 * near).max(on));
    ui.fill(area, 0.0, back);
    if !active {
        ui.fill(Area { w: 5.0, ..area }, 0.0, if row.visible { own } else { own.fade(0.4) });
    }
    let ink = match (active, row.visible) {
        (true, _) => own.ink(),
        (_, true) => theme::TEXT,
        _ => theme::FAINT,
    };
    left.cut_left(14.0);
    let style = text(theme::BODY, ink);
    ui.text(left, Side::Left, &row.name, if active { style.semibold() } else { style });
    ui.icon(end, if row.visible { Icon::Eye } else { Icon::EyeOff }, 16.0, ink);
    clicked(row, r.clicked, e.clicked)
}

fn plain_row(ui: &mut Ui, area: Area, row: &LayerRow, active: bool) -> Option<Click> {
    let (mut left, eye) = (area, id(("eye", &row.name)));
    let end = left.cut_right(38.0);
    let r = ui.sense(id(("layer", &row.name)), left);
    let e = ui.sense(eye, end);
    let [cr, cg, cb, _] = row.color;
    let own = Color([cr, cg, cb, 1.0]);
    let near = r.hovered || e.hovered;
    if active {
        ui.fill(area, 0.0, own);
    } else if near {
        ui.fill(area, 0.0, theme::HOVER);
    }
    let ink = match (active, row.visible) {
        (true, _) => own.ink(),
        (_, true) => theme::TEXT,
        _ => theme::FAINT,
    };
    let sign = Area::new(area.x + 14.0, area.y + area.h / 2.0 - 1.5, 14.0, 3.0);
    let color = if active { ink } else { own.fade(if row.visible { 1.0 } else { 0.4 }) };
    ui.fill(sign, 0.0, color);
    left.cut_left(38.0);
    let style = text(theme::BODY, ink);
    ui.text(left, Side::Left, &row.name, if active { style.semibold() } else { style });
    // The sign for shown layers only where one points, so that hidden ones stand out.
    if !row.visible || near || active {
        ui.icon(end, if row.visible { Icon::Eye } else { Icon::EyeOff }, 16.0, ink);
    }
    clicked(row, r.clicked, e.clicked)
}

fn clicked(row: &LayerRow, own: bool, eye: bool) -> Option<Click> {
    match (own, eye) {
        (true, _) => Some(Click::Work(row.surface)),
        (_, true) => Some(Click::Show(row.surface)),
        _ => None,
    }
}
