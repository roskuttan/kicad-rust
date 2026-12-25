//! A picture of how warm both sides of a board are.

use crate::body::cover;
use crate::dots::{Dots, Field};
use crate::{Body, Warmth};
use ecad_board::Layer;
use ecad_geom::{Angle, MM, Nm, Rect, Vec2, pt};
use ecad_text::{Align, Style, layout};
use rayon::prelude::*;

/// Red, green and blue, each from 0 to 1.
type Color = [f64; 3];

const PAPER: Color = [0.075, 0.075, 0.08];
const INK: Color = [0.93, 0.92, 0.89];
/// From as cold as the air to the warmest place, each a little lighter than the one before.
const COLORS: [u32; 7] = [0x24161A, 0x4E1A1B, 0x8A2115, 0xC43D0C, 0xEE7414, 0xFBB04A, 0xFFF0C2];

/// The copper and the print of the front and of the back.
const SIDES: [(Layer, Layer); 2] = [(Layer::F_CU, Layer::F_SILK), (Layer::B_CU, Layer::B_SILK)];

/// Dots of red, green, blue and opacity, row by row.
#[derive(Clone, Debug)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub dots: Vec<u8>,
}

/// The colour for a place on the scale from 0 (cold) to 1 (warm).
pub fn color(part: f64) -> [f64; 3] {
    let at = part.clamp(0.0, 1.0) * (COLORS.len() - 1) as f64;
    let i = (at as usize).min(COLORS.len() - 2);
    let channel = |c: u32, k: usize| f64::from((c >> (16 - 8 * k)) & 255) / 255.0;
    std::array::from_fn(|k| {
        let (a, b) = (channel(COLORS[i], k), channel(COLORS[i + 1], k));
        a + (b - a) * (at - i as f64)
    })
}

fn mix(a: Color, b: Color, part: f64) -> Color {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * part)
}

/// Something to draw on.
struct Sheet {
    width: usize,
    height: usize,
    dots: Vec<Color>,
}

impl Sheet {
    fn blend(&mut self, x: i64, y: i64, color: Color, part: f64) {
        if x >= 0 && y >= 0 && (x as usize) < self.width && (y as usize) < self.height {
            let dot = &mut self.dots[y as usize * self.width + x as usize];
            *dot = mix(*dot, color, part.clamp(0.0, 1.0));
        }
    }

    /// A line with round ends, `half` as wide on each side.
    fn line(&mut self, a: Vec2, b: Vec2, half: f64, color: Color) {
        let (low, high) = ((a.x.min(b.x), a.y.min(b.y)), (a.x.max(b.x), a.y.max(b.y)));
        let far = half + 1.0;
        for y in (low.1 - far) as i64..=(high.1 + far) as i64 {
            for x in (low.0 - far) as i64..=(high.0 + far) as i64 {
                let p = (x as f64 + 0.5 - a.x, y as f64 + 0.5 - a.y);
                let way = (b.x - a.x, b.y - a.y);
                let all = way.0 * way.0 + way.1 * way.1;
                let t = if all > 0.0 { (p.0 * way.0 + p.1 * way.1) / all } else { 0.0 };
                let t = t.clamp(0.0, 1.0);
                let away = (p.0 - way.0 * t).hypot(p.1 - way.1 * t);
                self.blend(x, y, color, half + 0.5 - away);
            }
        }
    }

    /// A line of text whose left end, middle or right end is at a point.
    fn text(&mut self, text: &str, x: f64, y: f64, size: f64, align: Align) {
        // Letters are laid out in finer steps than dots.
        const FINE: f64 = 100.0;
        let letter = (size * FINE) as Nm;
        let style = Style {
            size: pt(letter, letter),
            pen: letter / 8,
            angle: Angle(0.0),
            mirror: false,
            italic: false,
            h_align: align,
            v_align: Align::Center,
            line_spacing: 1.0,
        };
        let mut lines: Vec<(Vec2, Vec2)> = Vec::new();
        layout(text, pt((x * FINE) as Nm, (y * FINE) as Nm), &style, |stroke| {
            let last = stroke.len() - 1;
            lines.extend((0..last.max(1)).map(|i| (stroke[i], stroke[(i + 1).min(last)])));
        });
        // Paper around the letters keeps them readable on light places.
        for (half, color) in [(size / 4.0, PAPER), (size / 15.0, INK)] {
            for (a, b) in &lines {
                let [a, b] = [a, b].map(|p| Vec2 { x: p.x / FINE, y: p.y / FINE });
                self.line(a, b, half, color);
            }
        }
    }

    fn ring(&mut self, x: f64, y: f64, radius: f64) {
        const CORNERS: usize = 48;
        let at = |i: usize| {
            let turn = std::f64::consts::TAU * i as f64 / CORNERS as f64;
            Vec2 { x: x + radius * turn.cos(), y: y + radius * turn.sin() }
        };
        for (half, color) in [(radius / 4.0, PAPER), (radius / 9.0, INK)] {
            (0..CORNERS).for_each(|i| self.line(at(i), at(i + 1), half, color));
        }
    }
}

/// Where the numbers of the scale are.
fn steps(low: f64, high: f64) -> Vec<f64> {
    let span = (high - low).max(1.0);
    let step = [1.0, 2.0, 5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 500.0];
    let step = step.into_iter().find(|s| span / s <= 7.0).unwrap_or(1000.0);
    let first = (low / step).ceil() as i64;
    let steps = (first..).map(|i| i as f64 * step);
    steps.take_while(|s| *s <= high + 1e-9).collect()
}

impl Warmth {
    /// The front and the back of the board, the back as seen from behind, with a scale. The colours
    /// begin at the temperature of the air. `width` is that of the whole picture.
    pub fn picture(&self, body: &Body, air: f64, width: usize) -> Picture {
        let width = width.clamp(200, 16_000);
        let Rect { min, max } = body.area.bounds();
        let mm = |a: Nm, b: Nm| (f64::from(b) - f64::from(a)) / f64::from(MM);
        let (wide, high) = (mm(min.x, max.x), mm(min.y, max.y));
        let letter = width as f64 / 90.0;
        let margin = 2.0 * letter;
        let scale_room = 9.0 * letter;
        // Wide boards are shown one above the other.
        let is_stacked = wide > 1.3 * high;
        let room = width as f64 - scale_room - margin * if is_stacked { 1.0 } else { 2.0 };
        let zoom = room / if is_stacked { wide } else { 2.0 * wide };
        let title = 2.5 * letter;
        let one = (wide * zoom, high * zoom + title);
        let height = margin * 2.0 + one.1 * if is_stacked { 2.0 } else { 1.0 };
        let height = (height + if is_stacked { letter } else { 0.0 }).ceil() as usize;

        let most = |layer: Layer| self.warmest(body, layer).map_or(air, |w| w.1);
        let hottest = most(Layer::F_CU).max(most(Layer::B_CU)).max(air + 1.0);
        let part = |celsius: f64| (celsius - air) / (hottest - air);

        let mut sheet = Sheet { width, height, dots: vec![PAPER; width * height] };
        for (i, (copper, _)) in SIDES.into_iter().enumerate() {
            let (left, top) = if is_stacked {
                (margin, margin + title + i as f64 * (one.1 + letter))
            } else {
                (margin + i as f64 * (one.0 + margin), margin + title)
            };
            let is_back = i == 1;
            let name = if is_back { "Back, seen from behind" } else { "Front" };
            sheet.text(name, left, top - title * 0.6, letter, Align::Start);
            self.side(body, &mut sheet, (left, top, zoom), i, &part);
            if let Some((at, celsius)) = self.warmest(body, copper) {
                let across = mm(min.x, at.x) * zoom;
                let x = left + if is_back { one.0 - across } else { across };
                let y = top + mm(min.y, at.y) * zoom;
                sheet.ring(x, y, letter);
                let text = format!("{celsius:.0} °C");
                let is_right = x + 8.0 * letter > left + one.0;
                let (x, align) = if is_right {
                    (x - 1.5 * letter, Align::End)
                } else {
                    (x + 1.5 * letter, Align::Start)
                };
                sheet.text(&text, x, y, 1.2 * letter, align);
            }
        }

        // The scale.
        let (left, bar) = (width as f64 - scale_room + 1.5 * letter, 1.5 * letter);
        let (top, bottom) = (margin + title, height as f64 - margin);
        let place = |celsius: f64| bottom - part(celsius) * (bottom - top);
        for y in top as i64..bottom as i64 {
            let own = color((bottom - y as f64) / (bottom - top));
            (left as i64..(left + bar) as i64).for_each(|x| sheet.blend(x, y, own, 1.0));
        }
        sheet.text("°C", left, top - title * 0.6, letter, Align::Start);
        for step in steps(air, hottest) {
            let y = place(step);
            let from = left + bar;
            let ends = [from, from + 0.4 * letter].map(|x| Vec2 { x, y });
            sheet.line(ends[0], ends[1], letter / 20.0, INK);
            sheet.text(&format!("{step:.0}"), from + 0.8 * letter, y, letter, Align::Start);
        }

        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let dots = sheet.dots.iter().flat_map(|c| [byte(c[0]), byte(c[1]), byte(c[2]), 255]);
        Picture { width, height, dots: dots.collect() }
    }

    /// One side of the board, with its copper and what is printed on it.
    fn side(
        &self,
        body: &Body,
        sheet: &mut Sheet,
        (left, top, zoom): (f64, f64, f64),
        side: usize,
        part: &(dyn Fn(f64) -> f64 + Sync),
    ) {
        /// So many finer dots lie along the side of each dot, which makes edges smooth.
        const FINER: usize = 3;
        let ((copper, silk), is_back) = (SIDES[side], side == 1);
        let Rect { min, max } = body.area.bounds();
        let dot = (f64::from(MM) / zoom / FINER as f64).max(1.0) as Nm;
        let count = |a: Nm, b: Nm| ((f64::from(b) - f64::from(a)) / f64::from(dot)) as usize + 1;
        let field =
            Field { from: min, dot, across: count(min.x, max.x), down: count(min.y, max.y) };
        let [mut inside, mut metal, mut print] = [(); 3].map(|()| Dots::new(field));
        body.area.polygons.iter().for_each(|p| inside.cover(p));
        cover(body.board, &body.outlines, copper, &mut metal);
        cover(body.board, &body.outlines, silk, &mut print);

        let cells = self.cells(body, copper);
        let cell = |x: i64, y: i64| -> Option<f64> {
            let is_on = x >= 0 && y >= 0 && x < body.across as i64 && y < body.down as i64;
            is_on.then(|| cells[y as usize * body.across + x as usize]).flatten()
        };
        // Between the middles of cells, counting only those on the board.
        let warm = |x: f64, y: f64| {
            let (x, y) = (x / body.cell - 0.5, y / body.cell - 0.5);
            let (cx, cy) = (x.floor(), y.floor());
            let (fx, fy) = (x - cx, y - cy);
            let (mut sum, mut all) = (0.0, 0.0);
            for (dx, dy, share) in [
                (0, 0, (1.0 - fx) * (1.0 - fy)),
                (1, 0, fx * (1.0 - fy)),
                (0, 1, (1.0 - fx) * fy),
                (1, 1, fx * fy),
            ] {
                if let Some(c) = cell(cx as i64 + dx, cy as i64 + dy) {
                    sum += (share + 1e-6) * c;
                    all += share + 1e-6;
                }
            }
            (all > 0.0).then(|| sum / all)
        };
        let (across, down) = (field.across / FINER, field.down / FINER);
        let rows: Vec<Vec<Color>> = (0..down)
            .into_par_iter()
            .map(|y| {
                let dots = |x: usize| {
                    let mut out = [0.0; 3];
                    let middle = |n: usize| (n as f64 + 0.5) / zoom;
                    let celsius = warm(middle(x), middle(y));
                    let own = celsius.map(|c| color(part(c)));
                    for dy in 0..FINER {
                        for dx in 0..FINER {
                            let at = (y * FINER + dy) * field.across + x * FINER + dx;
                            let color = match own {
                                Some(own) if inside.on[at] => {
                                    let own = if metal.on[at] { own } else { mix(own, PAPER, 0.3) };
                                    if print.on[at] { mix(own, INK, 0.45) } else { own }
                                }
                                _ => PAPER,
                            };
                            (0..3).for_each(|k| out[k] += color[k]);
                        }
                    }
                    out.map(|c| c / (FINER * FINER) as f64)
                };
                (0..across).map(dots).collect()
            })
            .collect();
        for (y, row) in rows.into_iter().enumerate() {
            for (x, color) in row.into_iter().enumerate() {
                let x = if is_back { across - 1 - x } else { x };
                sheet.blend(left as i64 + x as i64, top as i64 + y as i64, color, 1.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_get_lighter() {
        let light =
            |c: Color| 0.2126 * c[0].powf(2.2) + 0.7152 * c[1].powf(2.2) + 0.0722 * c[2].powf(2.2);
        let all: Vec<f64> = (0..=100).map(|i| light(color(f64::from(i) / 100.0))).collect();
        assert!(all.is_sorted() && all[100] > 0.8 && all[0] < 0.02);
    }

    #[test]
    fn the_scale_has_a_few_round_numbers() {
        assert_eq!(steps(25.0, 107.0), [40.0, 60.0, 80.0, 100.0]);
        assert_eq!(steps(25.0, 31.0), [25.0, 26.0, 27.0, 28.0, 29.0, 30.0, 31.0]);
    }
}
