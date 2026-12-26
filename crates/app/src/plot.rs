//! A plot as on the screen of an instrument: one trace, the values that count beside it, and what is
//! under the pointer read out above.

use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, text};
use ecad_bench::{amps, three};

/// The height of the screen, and of the lines above and below it.
const SCREEN: f32 = 84.0;
pub const LINE: f32 = 18.0;
/// The room for values beside it, and between two of them.
const BESIDE: f32 = 50.0;
const APART: f32 = 14.0;
/// Below a plot.
pub const GAP: f32 = 7.0;

/// What is drawn, in whatever measure the two axes have: a scale may count in powers of ten.
pub struct Plot<'a> {
    /// What is seen, in a few words.
    pub words: &'a str,
    /// The trace, from left to right.
    pub trace: Vec<[f64; 2]>,
    /// The same in other cases, each in its own colour.
    pub more: Vec<(Vec<[f64; 2]>, Color)>,
    /// The piece that counts, from left to right.
    pub band: Option<[f64; 2]>,
    /// From where to where, along and up.
    pub along: [f64; 2],
    pub up: [f64; 2],
    /// Lines across with their names below, and values beside, the most important first.
    pub ticks: Vec<(f64, String)>,
    pub levels: Vec<(f64, String, Color)>,
    /// A value that something is made for.
    pub limit: Option<(String, f64, Color)>,
    /// A place on the trace that is marked, and named if it has words.
    pub dot: Option<([f64; 2], Option<String>)>,
}

impl Plot<'_> {
    /// Draws it from `y` on, and moves that below it. `reads` tells about a place on the trace. Gives
    /// what is under the pointer.
    pub fn show(
        &self,
        ui: &mut Ui,
        area: Area,
        y: &mut f32,
        reads: impl Fn(f64, f64) -> String,
    ) -> Option<f64> {
        let mut rest = Area { y: *y, h: SCREEN + 2.0 * LINE, ..area };
        *y += rest.h + GAP;
        let (small, faint) = (text(theme::SMALL, theme::QUIET), text(theme::SMALL, theme::FAINT));
        let mut top = rest.cut_top(LINE);
        let mut screen = rest.cut_top(SCREEN);
        let beside = screen.cut_left(BESIDE);
        let ([from, to], [low, high]) = (self.along, self.up);
        let across = |t: f64| screen.x + screen.w * ((t - from) / (to - from)) as f32;
        let down = |v: f64| screen.bottom() - screen.h * ((v - low) / (high - low)) as f32;
        ui.fill(screen, theme::SMALL_RADIUS, theme::GROUND);
        if let Some(ends) = self.band {
            let [a, b] = ends.map(|t| across(t.clamp(from, to)));
            ui.fill(Area::new(a, screen.y, (b - a).max(1.0), screen.h), 0.0, theme::PRESSED);
        }

        for (t, words) in &self.ticks {
            let x = across(*t);
            ui.fill(Area::new(x - 0.5, screen.y, 1.0, screen.h), 0.0, theme::PANEL_EDGE.fade(0.6));
            let w = ui.width(words, faint) + 1.0;
            let x = (x - w / 2.0).min(area.right() - w);
            let place = Area::new(x, screen.bottom() + 2.0, w, LINE - 2.0);
            ui.text(place, Side::Center, words, faint);
        }
        let mut taken: Vec<f32> = Vec::new();
        for (v, words, color) in &self.levels {
            let y = down(*v);
            ui.fill(Area::new(screen.x, y - 0.5, screen.w, 1.0), 0.0, *color);
            if taken.iter().all(|t| (t - y).abs() >= APART) {
                let place = Area::new(beside.x, y - APART / 2.0, BESIDE - 6.0, APART);
                ui.text(place, Side::Right, words, small);
                taken.push(y);
            }
        }

        let line = thinned(self.trace.iter().map(|&[t, v]| [across(t), down(v)]));
        ui.clipped(screen, |ui| {
            if let Some((words, limit, color)) = &self.limit {
                let y = down(*limit);
                ui.fill(Area::new(screen.x, y - 0.5, screen.w, 1.0), 0.0, *color);
                let place = Area::new(screen.x, y, screen.w - 6.0, LINE);
                ui.text(place, Side::Right, words, small);
            }
            for (trace, color) in &self.more {
                let line = thinned(trace.iter().map(|&[t, v]| [across(t), down(v)]));
                for ends in line.windows(2) {
                    ui.line(ends[0], ends[1], 1.5, *color);
                }
            }
            for ends in line.windows(2) {
                ui.line(ends[0], ends[1], 1.75, theme::TEXT);
            }
        });
        let dot = |ui: &mut Ui, [x, y]: [f32; 2]| {
            for (r, color) in [(5.5, theme::GROUND), (3.5, theme::TEXT)] {
                ui.fill(Area::new(x - r, y - r, 2.0 * r, 2.0 * r), r, color);
            }
        };
        let here = ui.input.pointer.filter(|_| ui.hovers(screen));
        let read = here.map(|[x, _]| from + (to - from) * f64::from((x - screen.x) / screen.w));
        if let Some([x, _]) = here {
            let t = from + (to - from) * f64::from((x - screen.x) / screen.w);
            let v = at(&self.trace, t);
            ui.fill(Area::new(x - 0.5, screen.y, 1.0, screen.h), 0.0, theme::CONTROL);
            dot(ui, [x, down(v)]);
            let used = ui.text(top, Side::Right, &reads(t, v), text(theme::SMALL, theme::TEXT));
            top.cut_right(used + 6.0);
        } else if let Some(([t, v], words)) = &self.dot {
            let place = [across(*t), down(*v)];
            dot(ui, place);
            if let Some(words) = words {
                let area = Area::new(place[0] + 9.0, place[1] - 6.0, 60.0, LINE);
                ui.text(area, Side::Left, words, text(theme::SMALL, theme::TEXT));
            }
        }
        ui.text(top, Side::Left, self.words, small);
        read
    }
}

/// The value of a trace at a place, between the two points that are known.
pub fn at(trace: &[[f64; 2]], t: f64) -> f64 {
    let next = trace.partition_point(|p| p[0] < t);
    match (next.checked_sub(1).map(|i| trace[i]), trace.get(next)) {
        (Some([a, va]), Some(&[b, vb])) => va + (vb - va) * ((t - a) / (b - a)),
        (Some([_, v]), None) | (None, Some(&[_, v])) => v,
        (None, None) => 0.0,
    }
}

/// A step between numbers on a scale that is easy to count in, with no more than `most` of them.
pub fn step(span: f64, most: f64) -> f64 {
    let least = (span / most).max(1e-15);
    let ten = 10f64.powf(least.log10().floor());
    [1.0, 2.0, 5.0, 10.0].map(|k| k * ten).into_iter().find(|s| *s >= 0.999 * least).unwrap_or(ten)
}

/// Lines across a time in seconds that starts at `zero`, the last with the unit.
pub fn times([from, to]: [f64; 2], zero: f64) -> Vec<(f64, String)> {
    let span = to - zero;
    let (unit, k) = match span {
        s if s >= 0.9995e-3 => ("ms", 1e3),
        s if s >= 0.9995e-6 => ("µs", 1e6),
        _ => ("ns", 1e9),
    };
    let each = step(to - from, 4.5);
    let first = ((from - zero) / each).ceil() as i64;
    let places = (first..).map(|i| i as f64 * each).take_while(|t| zero + t < to);
    let mut ticks: Vec<(f64, String)> = places.map(|t| (zero + t, three(t * k))).collect();
    if let Some((_, words)) = ticks.last_mut() {
        *words = format!("{words} {unit}");
    }
    ticks
}

pub fn volts(volts: f64) -> String {
    amps(volts).replace("0 mA", "0 V").replace('A', "V")
}

pub fn seconds(seconds: f64) -> String {
    amps(seconds).replace("0 mA", "0 s").replace('A', "s")
}

/// A line through many points, with no more of them than can be seen.
fn thinned(points: impl Iterator<Item = [f32; 2]>) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = Vec::new();
    // Of all that fall together: the first, the highest, the lowest and the last.
    let mut group: Vec<[f32; 2]> = Vec::new();
    let mut close = |group: &mut Vec<[f32; 2]>| {
        let by = |i: &usize, j: &usize| group[*i][1].total_cmp(&group[*j][1]);
        let all = 0..group.len();
        let (Some(high), Some(low)) = (all.clone().min_by(by), all.max_by(by)) else { return };
        for i in [0, high.min(low), high.max(low), group.len() - 1] {
            let p = group[i];
            if out.last().is_none_or(|q| (p[0] - q[0]).hypot(p[1] - q[1]) > 0.3) {
                out.push(p);
            }
        }
        group.clear();
    };
    for p in points {
        if group.first().is_some_and(|f| p[0] - f[0] > 0.7) {
            close(&mut group);
        }
        group.push(p);
    }
    close(&mut group);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_easy_to_count_in() {
        for (span, wanted) in [(1e-4, 5e-5), (4.4e-5, 1e-5), (1.5e-3, 5e-4), (9.0, 2.0)] {
            assert!((step(span, 4.5) / wanted - 1.0).abs() < 1e-9, "{span}: {}", step(span, 4.5));
        }
    }

    #[test]
    fn peaks_survive_thinning() {
        let peak = |i: i32| if i == 5_000 { 90.0 } else { (i % 7) as f32 };
        let line = thinned((0..10_000).map(|i| [i as f32 * 0.02, peak(i)]));
        assert!(line.len() < 1_500, "{}", line.len());
        assert!(line.iter().any(|p| p[1] == 90.0));
        assert!(line.windows(2).all(|p| p[0][0] <= p[1][0]));
    }

    #[test]
    fn reads_between_two_points() {
        let trace = [[0.0, 0.0], [1.0, 2.0], [3.0, 4.0]];
        for (time, wanted) in [(-1.0, 0.0), (0.5, 1.0), (2.0, 3.0), (9.0, 4.0)] {
            assert_eq!(at(&trace, time), wanted);
        }
    }

    #[test]
    fn the_last_time_has_the_unit() {
        let words: Vec<String> = times([0.0, 4e-6], 0.0).into_iter().map(|t| t.1).collect();
        assert_eq!(words, ["0", "1", "2", "3 µs"]);
    }
}
