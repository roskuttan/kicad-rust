//! What the displays of a running board show, on the board and larger in the list, and what its
//! sensors feel, to be set by hand.

use super::Live;
use super::list::{GAP, List, STEP, head};
use super::run::Order;
use crate::app::App;
use crate::document::{Document, Target};
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, id, text};
use ecad_bench::{Edge, Feel, Screen, three};
use ecad_board::Layer;

/// Glass without light.
const GLASS: Color = Color::of([0.012, 0.013, 0.016, 1.0]);
/// How much of a part its display may cover, and how much of a dot its light.
const COVERS: f32 = 0.84;
const LIT: f32 = 0.86;
/// Narrower than that is a row of pins and no display.
const NARROW: i32 = 5_000_000;
/// From so many pixels for each dot on, the gaps between the dots are seen.
const GAPS: f32 = 5.0;
/// In the list a display is no higher than this part of its width.
const TALLEST: f32 = 0.75;
/// What stands at the right of a sensor's row, and the letters in it.
const RIGHT: f32 = 158.0;
const VALUE: f32 = 66.0;
/// Steps for a turn that steppers have, with and without gears.
const STEPS: [f64; 9] = [20.0, 24.0, 48.0, 96.0, 200.0, 400.0, 513.0, 2048.0, 4076.0];

/// The largest box of that shape in the middle of an area.
fn fitted(area: Area, width: usize, height: usize) -> Area {
    let k = (area.w / width as f32).min(area.h / height as f32);
    let (w, h) = (k * width as f32, k * height as f32);
    Area::new(area.x + (area.w - w) / 2.0, area.y + (area.h - h) / 2.0, w, h)
}

/// Draws a display that stands upright.
fn draw(ui: &mut Ui, area: Area, screen: &Screen) {
    let edge = (area.w * 0.02).clamp(1.0, 6.0);
    ui.fill(area.inset(-edge, -edge), theme::SMALL_RADIUS.min(edge), GLASS);
    let each = area.w / screen.width as f32;
    let color = |c: [f32; 3]| Color::of([c[0], c[1], c[2], 1.0]);
    if each * ui.scale >= GAPS {
        for (i, dot) in screen.dots.iter().enumerate().filter(|d| *d.1 != [0; 3]) {
            let (x, y) = ((i % screen.width) as f32 * each, (i / screen.width) as f32 * each);
            let place = Area::new(area.x + x, area.y + y, each * LIT, each * LIT);
            ui.fill(place, 0.0, color(dot.map(|c| f32::from(c) / 255.0)));
        }
        return;
    }
    // Each pixel gets the light of the dots behind it, and pixels alike are drawn as one box.
    let px = |v: f32| (v * ui.scale).round() / ui.scale;
    let (left, top) = (px(area.x), px(area.y));
    let size = |v: f32| ((v * ui.scale).round() as usize).max(1);
    let (wide, high) = (size(area.w), size(area.h));
    let across = shares(screen.width, wide);
    let down = shares(screen.height, high);
    let one = 1.0 / ui.scale;
    for (row, ys) in down.iter().enumerate() {
        let light = |xs: &Vec<(usize, f32)>| {
            let mut sum = [0.0; 3];
            for (y, a) in ys {
                for (x, b) in xs {
                    let dot = screen.dots[y * screen.width + x];
                    sum.iter_mut().zip(dot).for_each(|(s, c)| *s += a * b * f32::from(c) / 255.0);
                }
            }
            // As few kinds as an eye tells apart, for long boxes.
            sum.map(|s| (s * 32.0).round() as u8)
        };
        let mut start = 0;
        let mut last = [0; 3];
        for col in 0..=wide {
            let now = across.get(col).map_or([0; 3], light);
            if now == last && col < wide {
                continue;
            }
            if last != [0; 3] {
                let (x, y) = (left + start as f32 * one, top + row as f32 * one);
                let place = Area::new(x, y, (col - start) as f32 * one, one);
                ui.fill(place, 0.0, color(last.map(|c| f32::from(c) / 32.0)));
            }
            (start, last) = (col, now);
        }
    }
}

/// Which dots are behind each pixel, and what part of the pixel each has.
fn shares(dots: usize, pixels: usize) -> Vec<Vec<(usize, f32)>> {
    let k = dots as f32 / pixels as f32;
    let of = |i: usize| {
        let (from, to) = (i as f32 * k, (i + 1) as f32 * k);
        let own = (from as usize)..(to.ceil() as usize).min(dots);
        let part = |d: usize| (to.min((d + 1) as f32) - from.max(d as f32)) / k;
        own.map(|d| (d, part(d))).filter(|s| s.1 > 1e-3).collect()
    };
    (0..pixels).map(of).collect()
}

/// Whether it goes from very little to very much, as the currents of motors do. Its handle moves by
/// equal parts for each doubling.
fn is_wide(feel: &Feel) -> bool {
    matches!(feel.unit, "A" | "V" | "/min" | "")
        && feel.least > 0.0
        && feel.most > 50.0 * feel.least
}

/// Where the handle of a slider is for a value, from 0 to 1. Light and turns span so much that the
/// small values get more room.
fn handle(feel: &Feel, value: f64) -> f64 {
    if is_wide(feel) {
        return ((value / feel.least).ln() / (feel.most / feel.least).ln()).clamp(0.0, 1.0);
    }
    let part = ((value - feel.least) / (feel.most - feel.least)).clamp(0.0, 1.0);
    match feel.unit {
        "lx" => part.powf(0.25),
        "°/s" => 0.5 + 0.5 * (2.0 * part - 1.0).cbrt(),
        _ => part,
    }
}

/// The value for a place of the handle, rounded to what one would say.
fn value_at(feel: &Feel, at: f64) -> f64 {
    if is_wide(feel) {
        let value = feel.least * (feel.most / feel.least).powf(at);
        if feel.unit.is_empty() {
            // Steps come in few numbers.
            let far = |steps: &f64| (steps / value).ln().abs();
            return STEPS.into_iter().min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(value);
        }
        let step = 10f64.powf(value.log10().floor() - 1.0);
        return ((value / step).round() * step).clamp(feel.least, feel.most);
    }
    let part = match feel.unit {
        "lx" => at.powi(4),
        "°/s" => 0.5 + 0.5 * (2.0 * at - 1.0).powi(3),
        _ => at,
    };
    let value = feel.least + part * (feel.most - feel.least);
    let step = if feel.most - feel.least > 300.0 && value.abs() >= 10.0 { 1.0 } else { 0.1 };
    ((value / step).round() * step).clamp(feel.least, feel.most)
}

fn words(feel: &Feel) -> String {
    if is_wide(feel) && feel.unit != "/min" && feel.value < 100.0 {
        return format!("{} {}", three(feel.value), feel.unit);
    }
    let digits = usize::from(feel.value.abs() < 1000.0 && feel.value.fract().abs() > 0.04);
    let gap = if feel.unit == "°" { "" } else { " " };
    format!("{:.digits$}{gap}{}", feel.value, feel.unit)
}

/// What is felt alike belongs together: the air has one temperature for all.
fn together(feels: &[(u32, Feel)]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (i, (_, feel)) in feels.iter().enumerate() {
        let is_same = |o: &&mut Vec<usize>| {
            let other = &feels[o[0]].1;
            (other.name, other.unit) == (feel.name, feel.unit)
        };
        match out.iter_mut().find(is_same) {
            Some(own) => own.push(i),
            None => out.push(vec![i]),
        }
    }
    out
}

impl Live {
    /// Chips at one address and what programs do wrong, which a person has to know before anything else.
    pub(super) fn clashes(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32) {
        let name = |p: &u32| doc.board.footprints[*p as usize].reference();
        let clashes = self.shown.clashes.iter().map(|(parts, address)| {
            format!(
                "{} answer to the same address, 0x{address:02X}, on the same bus. A program hears \
                 them at once, so give each its own.",
                parts.iter().map(name).collect::<Vec<_>>().join(" and ")
            )
        });
        let others =
            self.shown.warnings.iter().map(|(part, says)| format!("{} {says}.", name(part)));
        for words in clashes.chain(others).collect::<Vec<_>>() {
            *y += GAP;
            let place = Area::new(at.x + 14.0, *y, at.w - 28.0, 1e4);
            *y += ui.paragraph(place, &words, STEP, text(theme::SMALL, theme::WARNING)) + GAP;
        }
    }

    pub(super) fn screens(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32) {
        for (part, screen) in &self.shown.screens {
            let screen = &screen.upright();
            let own = &doc.board.footprints[*part as usize];
            head(ui, at, y, &format!("{} shows", own.reference()));
            let room = at.inset(20.0, 0.0);
            let shape = screen.height as f32 / screen.width as f32;
            let h = room.w * shape.min(TALLEST);
            draw(ui, fitted(Area { y: *y + 4.0, h, ..room }, screen.width, screen.height), screen);
            *y += h + 8.0 + GAP;
        }
    }

    pub(super) fn feels(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32) {
        let feels = self.shown.feels.clone();
        if feels.is_empty() {
            return;
        }
        let mut all = together(&feels);
        // Motors have what is set for them in their own list.
        all.iter_mut().for_each(|own| own.retain(|i| !self.is_of_motor(feels[*i].0)));
        all.retain(|own| !own.is_empty());
        if all.is_empty() {
            return;
        }
        head(ui, at, y, "What the sensors feel");
        for own in all.iter().take(self.few(List::Feels, all.len())) {
            let name = feels[own[0]].1.name;
            let is_open = self.apart == Some(name) && own.len() > 1;
            let parts: Vec<&str> = own
                .iter()
                .map(|i| doc.board.footprints[feels[*i].0 as usize].reference())
                .collect();
            let row = Area::new(at.x, *y, at.w, theme::ROW);
            if own.len() > 1 {
                let r = ui.sense(id(("feels alike", name)), Area { w: at.w - RIGHT - 14.0, ..row });
                if r.hovered {
                    ui.fill(row, 0.0, theme::HOVER);
                }
                if r.clicked {
                    self.apart = (!is_open).then_some(name);
                }
            }
            self.feel_row(ui, doc, at, y, &feels, own, [name, &parts.join(", ")]);
            if is_open {
                for (i, part) in own.iter().zip(&parts) {
                    self.feel_row(ui, doc, at, y, &feels, &[*i], ["", part]);
                }
            }
        }
        self.rest(ui, at, y, List::Feels, all.len());
    }

    /// A slider for one or several sensors.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn feel_row(
        &mut self,
        ui: &mut Ui,
        doc: &Document,
        at: Area,
        y: &mut f32,
        feels: &[(u32, Feel)],
        own: &[usize],
        [name, parts]: [&str; 2],
    ) {
        let mut row = Area::new(at.x, *y, at.w, theme::ROW).inset(14.0, 0.0);
        *y += theme::ROW;
        let mut bar = row.cut_right(RIGHT);
        let (body, small) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
        let used = if name.is_empty() { 12.0 } else { ui.text(row, Side::Left, name, body) + 8.0 };
        row.cut_left(used);
        if row.w > 20.0 {
            ui.text(row, Side::Left, parts, small);
        }
        let mut feel = feels[own[0]].1;
        for i in own {
            feel.least = feel.least.min(feels[*i].1.least);
            feel.most = feel.most.max(feels[*i].1.most);
        }
        let is_one = own.iter().all(|i| (feels[*i].1.value - feel.value).abs() < 1e-9);
        let words = if is_one { words(&feel) } else { "Several".to_owned() };
        ui.text(bar.cut_right(VALUE), Side::Right, &words, text(theme::SMALL, theme::TEXT));
        self.mark(ui, format!("feel {parts}.{}", feel.name), bar);
        let slider = format!("feel {name} {parts} {}", own[0]);
        if let Some(to) = ui.slider(&slider, bar, handle(&feel, feel.value) as f32) {
            let value = value_at(&feel, f64::from(to));
            own.iter().for_each(|i| self.feel(doc, *i, value));
        }
    }

    fn feel(&mut self, doc: &Document, which: usize, value: f64) {
        let Some((part, feel)) = self.shown.feels.get_mut(which) else { return };
        // Shown at once, before the board answers.
        feel.value = value.clamp(feel.least, feel.most);
        let part = doc.board.footprints[*part as usize].reference().to_owned();
        let name = feel.name;
        self.felt.retain(|f| (&f.0, f.1) != (&part, name));
        self.felt.push((part, name, value));
        self.send(Order::Feel(which, value));
    }
}

impl App {
    /// Draws what the displays show where they are.
    pub(super) fn draw_screens(&mut self, doc: &Document, screens: &[(u32, Screen)], design: Area) {
        for (part, screen) in screens {
            let Some(footprint) = doc.board.footprints.get(*part as usize) else { continue };
            if (footprint.side == Layer::B_CU) != self.camera.flipped() {
                continue;
            }
            let own = doc.body(*part);
            // A module on a row of pins hangs over the board, who knows to which side.
            let least = (own.max.x - own.min.x).min(own.max.y - own.min.y);
            if least < NARROW {
                continue;
            }
            let body = self.on_screen(own);
            let room = body.inset(body.w * (1.0 - COVERS) / 2.0, body.h * (1.0 - COVERS) / 2.0);
            let screen = screen.turned(self.up(doc, *part, body, screen));
            let area = fitted(room, screen.width, screen.height);
            self.ui.clipped(design, |ui| draw(ui, area, &screen));
        }
    }

    /// Where the upper edge of a display is: small boards have their pins there, and the foil of
    /// bare glass is at the lower one. Pins on all sides say nothing, so the part's own turn does.
    fn up(&self, doc: &Document, part: u32, body: Area, screen: &Screen) -> Edge {
        let footprint = &doc.board.footprints[part as usize];
        let mut sum = [0.0; 2];
        for pad in 0..footprint.pads.len() as u32 {
            let Some(item) = doc.pad_item(part, pad) else { continue };
            let r = self.on_screen(doc.bounds_of(&[Target::Item(item)]));
            sum[0] += r.x + r.w / 2.0 - body.x - body.w / 2.0;
            sum[1] += r.y + r.h / 2.0 - body.y - body.h / 2.0;
        }
        let count = footprint.pads.len().max(1) as f32;
        let [x, y] = [sum[0] / count / body.w.max(1.0), sum[1] / count / body.h.max(1.0)];
        // Holes are those of a small board with its pins; bare glass is soldered flat.
        let is_glass = footprint.pads.iter().all(|p| p.drill.is_none());
        let way = if is_glass { -1.0 } else { 1.0 };
        if x.abs().max(y.abs()) < 0.15 {
            let is_wide = (body.w >= body.h) == (screen.width >= screen.height);
            return if is_wide { Edge::Top } else { Edge::Right };
        }
        match (x.abs() > y.abs(), x * way > 0.0, y * way > 0.0) {
            (true, true, _) => Edge::Right,
            (true, false, _) => Edge::Left,
            (false, _, true) => Edge::Bottom,
            (false, _, false) => Edge::Top,
        }
    }
}

/// What was set of sensors, by the part and the name: for when the board changes.
pub(super) type Felt = (String, &'static str, f64);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_share_all_the_light() {
        for (dots, pixels) in [(128, 96), (64, 100), (128, 128), (3, 1)] {
            let all = shares(dots, pixels);
            assert!(all.iter().all(|s| (s.iter().map(|s| s.1).sum::<f32>() - 1.0).abs() < 0.02));
            assert_eq!((all[0][0].0, all[pixels - 1].last().unwrap().0), (0, dots - 1));
        }
    }

    #[test]
    fn sliders_come_back_to_their_value() {
        let feel = |unit, least, most| Feel { name: "", unit, least, most, value: 0.0 };
        for (feel, values) in [
            (feel("lx", 0.0, 65535.0), [0.0, 300.0, 40000.0]),
            (feel("°/s", -2000.0, 2000.0), [-1500.0, 0.0, 20.0]),
            (feel("°C", -40.0, 85.0), [-5.5, 25.0, 85.0]),
            (feel("A", 0.02, 30.0), [0.02, 1.8, 30.0]),
            (feel("", 4.0, 4096.0), [48.0, 200.0, 2048.0]),
            (feel("/min", 1.0, 20000.0), [300.0, 2500.0, 20000.0]),
        ] {
            for v in values {
                assert!((value_at(&feel, handle(&feel, v)) - v).abs() < 1e-6, "{v} {}", feel.unit);
            }
        }
    }
}
