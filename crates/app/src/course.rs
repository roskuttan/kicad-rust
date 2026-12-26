//! Voltages over time, drawn as on the screen of an oscilloscope.

use crate::plot::{self, GAP, LINE, Plot, seconds, volts};
use crate::theme::{self, Color};
use crate::ui::{Area, Ui, text};
use ecad_bench::{Course, During, Story};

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
    let to = until.max(1e-5).min(end);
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
    let before = story.times.partition_point(|t| *t < from).min(story.times.len() - 1);
    let usual = course.volts[before];
    let (mut low, mut high) = (usual, usual);
    for (_, &v) in story.times.iter().zip(&course.volts).filter(|(t, _)| (from..to).contains(*t)) {
        (low, high) = (low.min(v), high.max(v));
    }
    let spare = SPARE * (high - low).max(STEADY * course.rest.abs());
    View { from, to, zero: story.burst[0], low: low - spare, high: high + spare, usual }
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
        let View { from, to, zero, low, high, usual } = self.view;
        // The voltages that count, the most important first.
        let mut levels = vec![(usual, theme::PANEL_EDGE)];
        if let Some((place, false)) = self.dot {
            levels.insert(0, (place.1, Color::CLEAR));
        }
        if low < 0.0 && high > 0.0 {
            levels.push((0.0, theme::PANEL_EDGE));
        }
        let (times, course) = (&self.story.times, &self.course.volts);
        let start = times.partition_point(|t| *t < from).saturating_sub(1);
        let end = (times.partition_point(|t| *t <= to) + 1).min(times.len());
        let points = times[start..end].iter().zip(&course[start..end]);
        let plot = Plot {
            more: Vec::new(),
            band: None,
            words: self.words,
            trace: points.map(|(&t, &v)| [t, v]).collect(),
            along: [from, to],
            up: [low, high],
            ticks: plot::times([from, to], zero),
            levels: levels.into_iter().map(|(v, color)| (v, volts(v), color)).collect(),
            limit: self.limit.clone(),
            dot: self.dot.map(|((t, v), is_named)| ([t, v], is_named.then(|| volts(v)))),
        };
        plot.show(ui, area, y, |t, v| format!("{} at {}", volts(v), seconds(t - zero)));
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
