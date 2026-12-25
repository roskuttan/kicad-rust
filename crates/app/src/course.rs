//! Voltages over time, drawn as on the screen of an oscilloscope.

use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, text};
use ecad_bench::{Course, During, Story, amps, three};

/// The height of the screen, and of the lines above and below it.
const SCREEN: f32 = 84.0;
const LINE: f32 = 18.0;
/// The room for voltages beside it, and between two of them.
const BESIDE: f32 = 44.0;
const APART: f32 = 14.0;
/// Below a chart.
const GAP: f32 = 7.0;
/// Around what is shown, as a part of it.
const SPARE: f64 = 0.12;

/// From this multiple of its voltage on, a supply is seen to jump.
const JUMP: f64 = 1.12;
/// It has settled when no more than this part of its voltage is missing.
const SETTLED: f64 = 0.03;
/// Less than this part is not worth a chart.
const STEADY: f64 = 0.01;
/// What is shown before and after all chips take their most, in seconds.
const AROUND: [f64; 2] = [1.5e-4, 3.5e-4];

/// What is seen of a course.
#[derive(Clone, Copy, PartialEq, Debug)]
struct View {
    /// In seconds since the board was plugged in, and what of it counts as zero.
    from: f64,
    to: f64,
    zero: f64,
    /// In volts, the lower one first.
    low: f64,
    high: f64,
    /// The usual voltage in that time.
    usual: f64,
}

/// The time and the voltage where a course is furthest from zero, or closest to it.
fn furthest(times: &[f64], volts: &[f64], [from, to]: [f64; 2], is_far: bool) -> (f64, f64) {
    let all = times.iter().copied().zip(volts.iter().copied());
    let seen = all.filter(|(t, _)| (from..=to).contains(t));
    let sign = if is_far { 1.0 } else { -1.0 };
    seen.max_by(|a, b| (sign * a.1.abs()).total_cmp(&(sign * b.1.abs()))).unwrap_or_default()
}

fn is_jump(course: &Course) -> bool {
    course.peak.abs() > JUMP * course.rest.abs()
}

/// How the supply comes up, as much of it as something happens in.
fn at_start(story: &Story, course: &Course) -> View {
    let end = story.burst[0];
    let until = if is_jump(course) {
        10.0 * furthest(&story.times, &course.volts, [0.0, end], true).0
    } else {
        let is_off = |v: f64| (v - course.rest).abs() > SETTLED * course.rest.abs();
        let mut all = story.times.iter().zip(&course.volts).rev().filter(|(t, _)| **t < end);
        1.4 * all.find(|(_, v)| is_off(**v)).map_or(end, |(t, _)| *t)
    };
    let to = until.clamp(1e-5, end);
    let mut far = course.peak.abs().max(course.rest.abs());
    // What a part takes is only of interest if it is near.
    if let Some((_, limit)) = course.weakest.filter(|w| w.1 < 1.5 * far) {
        far = far.max(limit);
    }
    let far = far * (1.0 + SPARE) * course.rest.signum();
    let near = -0.05 * far;
    View {
        from: -0.04 * to,
        to,
        zero: 0.0,
        low: far.min(near),
        high: far.max(near),
        usual: course.rest,
    }
}

/// How far the supply falls when all chips take their most.
fn in_burst(story: &Story, course: &Course) -> View {
    let [from, to] = [story.burst[0] - AROUND[0], story.burst[1] + AROUND[1]];
    // What a cable loses is gone already.
    let usual = at(&story.times, &course.volts, from);
    let (mut low, mut high) = (usual, usual);
    for (_, &v) in story.times.iter().zip(&course.volts).filter(|(t, _)| (from..to).contains(*t)) {
        (low, high) = (low.min(v), high.max(v));
    }
    let spare = SPARE * (high - low).max(STEADY * course.rest.abs());
    View { from, to, zero: story.burst[0], low: low - spare, high: high + spare, usual }
}

/// A step between numbers on a scale that is easy to count in, with no more than `most` of them.
fn step(span: f64, most: f64) -> f64 {
    let least = (span / most).max(1e-15);
    let ten = 10f64.powf(least.log10().floor());
    [1.0, 2.0, 5.0, 10.0].map(|k| k * ten).into_iter().find(|s| *s >= 0.999 * least).unwrap_or(ten)
}

fn volts(volts: f64) -> String {
    amps(volts).replace('A', "V")
}

fn seconds(seconds: f64) -> String {
    amps(seconds).replace("0 mA", "0 s").replace('A', "s")
}

/// The voltage at a time, between the two times that are known.
fn at(times: &[f64], volts: &[f64], time: f64) -> f64 {
    let i = times.partition_point(|t| *t < time).clamp(1, times.len().max(2) - 1);
    let (Some(&[a, b]), Some(&[va, vb])) = (
        times.get(i - 1..=i).and_then(|t| t.first_chunk()),
        volts.get(i - 1..=i).and_then(|v| v.first_chunk()),
    ) else {
        return 0.0;
    };
    let part = if b > a { ((time - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 };
    va + (vb - va) * part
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

/// A course over time, with what is around it. `limit`: a voltage that something is made for.
struct Chart<'a> {
    words: &'a str,
    story: &'a Story,
    course: &'a Course,
    view: View,
    limit: Option<(String, f64, Color)>,
    /// A place that is marked, and named beside the screen or, if it is `true`, at the place.
    dot: Option<((f64, f64), bool)>,
}

impl Chart<'_> {
    fn show(&self, ui: &mut Ui, area: Area, y: &mut f32) {
        let mut rest = Area { y: *y, h: SCREEN + 2.0 * LINE, ..area };
        *y += rest.h + GAP;
        let (small, faint) = (text(theme::SMALL, theme::QUIET), text(theme::SMALL, theme::FAINT));
        let mut top = rest.cut_top(LINE);
        let mut screen = rest.cut_top(SCREEN);
        let beside = screen.cut_left(BESIDE);
        let View { from, to, zero, low, high, usual } = self.view;
        let across = |t: f64| screen.x + screen.w * ((t - from) / (to - from)) as f32;
        let down = |v: f64| screen.bottom() - screen.h * ((v - low) / (high - low)) as f32;
        ui.fill(screen, theme::SMALL_RADIUS, theme::GROUND);

        let unit = if to - zero >= 0.9995e-3 { ("ms", 1e3) } else { ("µs", 1e6) };
        let each = step(to - from, 4.5);
        let first = ((from - zero) / each).ceil() as i64;
        let ticks: Vec<f64> =
            (first..).map(|i| i as f64 * each).take_while(|t| zero + t < to).collect();
        for (i, &t) in ticks.iter().enumerate() {
            let x = across(zero + t);
            ui.fill(Area::new(x - 0.5, screen.y, 1.0, screen.h), 0.0, theme::PANEL_EDGE.fade(0.6));
            let mut words = three(t * unit.1);
            if i + 1 == ticks.len() {
                words = format!("{words} {}", unit.0);
            }
            let w = ui.width(&words, faint) + 1.0;
            let x = (x - w / 2.0).min(area.right() - w);
            ui.text(
                Area::new(x, screen.bottom() + 2.0, w, LINE - 2.0),
                Side::Center,
                &words,
                faint,
            );
        }

        // The voltages that count, the most important first.
        let mut levels = vec![(usual, theme::PANEL_EDGE)];
        if let Some((place, false)) = self.dot {
            levels.insert(0, (place.1, Color::CLEAR));
        }
        if low < 0.0 && high > 0.0 {
            levels.push((0.0, theme::PANEL_EDGE));
        }
        let mut taken: Vec<f32> = Vec::new();
        for (v, color) in levels {
            let y = down(v);
            ui.fill(Area::new(screen.x, y - 0.5, screen.w, 1.0), 0.0, color);
            if taken.iter().all(|t| (t - y).abs() >= APART) {
                let words = if v == 0.0 { "0 V".to_owned() } else { volts(v) };
                let place = Area::new(beside.x, y - APART / 2.0, BESIDE - 6.0, APART);
                ui.text(place, Side::Right, &words, small);
                taken.push(y);
            }
        }

        let (times, course) = (&self.story.times, &self.course.volts);
        let start = times.partition_point(|t| *t < from).saturating_sub(1);
        let end = (times.partition_point(|t| *t <= to) + 1).min(times.len());
        let points = times[start..end].iter().zip(&course[start..end]);
        let line = thinned(points.map(|(&t, &v)| [across(t), down(v)]));
        ui.clipped(screen, |ui| {
            if let Some((words, limit, color)) = &self.limit {
                let y = down(*limit);
                ui.fill(Area::new(screen.x, y - 0.5, screen.w, 1.0), 0.0, *color);
                let place = Area::new(screen.x, y, screen.w - 6.0, LINE);
                ui.text(place, Side::Right, words, small);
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
        if let Some([x, _]) = here {
            let time = from + (to - from) * f64::from((x - screen.x) / screen.w);
            let v = at(times, course, time);
            ui.fill(Area::new(x - 0.5, screen.y, 1.0, screen.h), 0.0, theme::CONTROL);
            dot(ui, [x, down(v)]);
            let words = format!("{} at {}", volts(v), seconds(time - zero));
            let used = ui.text(top, Side::Right, &words, text(theme::SMALL, theme::TEXT));
            top.cut_right(used + 6.0);
        } else if let Some(((t, v), is_named)) = self.dot {
            let place = [across(t), down(v)];
            dot(ui, place);
            if is_named {
                let area = Area::new(place[0] + 9.0, place[1] - 6.0, 60.0, LINE);
                ui.text(area, Side::Left, &volts(v), text(theme::SMALL, theme::TEXT));
            }
        }
        ui.text(top, Side::Left, self.words, small);
    }
}

/// Draws how a supply comes up, and what happens to it when all chips take their most, or only one of
/// the two. `name` gives the name of a part.
pub(crate) fn show(
    ui: &mut Ui,
    area: Area,
    y: &mut f32,
    (story, course): (&Story, &Course),
    only: Option<During>,
    name: impl Fn(u32) -> String,
) {
    if only != Some(During::Burst) {
        let view = at_start(story, course);
        let limit = course.weakest.filter(|w| (view.low..view.high).contains(&w.1));
        let limit = limit.map(|(part, limit)| {
            let is_over = course.peak.abs() > limit;
            let color = if is_over { theme::ERROR } else { theme::CONTROL };
            (format!("{} is made for {}", name(part), volts(limit)), limit, color)
        });
        let peak = furthest(&story.times, &course.volts, [0.0, view.to], true);
        let dot = is_jump(course).then_some((peak, true));
        Chart { words: "Plugged in", story, course, view, limit, dot }.show(ui, area, y);
    }
    if only != Some(During::Start) {
        if (course.dip / course.rest) > 1.0 - STEADY && only.is_none() {
            let words = "Stays within 1 % when all chips take their most.";
            *y += ui.paragraph(
                Area { y: *y, h: 1e4, ..area },
                words,
                LINE,
                text(theme::SMALL, theme::QUIET),
            );
            *y += GAP;
            return;
        }
        let view = in_burst(story, course);
        let dip = furthest(&story.times, &course.volts, story.burst, false);
        let words = "All chips take their most";
        Chart { words, story, course, view, limit: None, dot: Some((dip, false)) }
            .show(ui, area, y);
    }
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
    fn reads_between_two_times() {
        let (times, volts) = ([0.0, 1.0, 3.0], [0.0, 2.0, 4.0]);
        for (time, wanted) in [(-1.0, 0.0), (0.5, 1.0), (2.0, 3.0), (9.0, 4.0)] {
            assert_eq!(at(&times, &volts, time), wanted);
        }
    }
}
