//! What a probe saw, kept as an oscilloscope does it: signals that repeat stand still and are measured,
//! others run by.

use std::collections::VecDeque;

/// How much time is seen of what doesn't repeat, in seconds of a clock at the wall.
pub(crate) const SPAN: f64 = 4.0;
/// Points that are kept of each net.
const MOST: usize = 40_000;
/// A change is kept if it is more than this part of all changes so far, or this many volts.
const FINE: f64 = 0.002;
const LEAST: f64 = 2e-4;
/// Signals that repeat so often within the span stand still, and so many turns are seen.
const OFTEN: f64 = 12.0;
const TURNS: usize = 3;
/// Turns that are measured.
const MEASURED: usize = 24;
/// What counts as a signal: a part of the highest voltage, and so many volts.
const SWING: f64 = 0.02;
const SWINGS: f64 = 0.02;

/// What is drawn of one net.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Seen {
    /// Seconds and volts.
    pub trace: Vec<[f64; 2]>,
    /// The time that is shown.
    pub along: [f64; 2],
    pub least: f64,
    pub most: f64,
    /// How often it repeats, and for which part of the time it is high.
    pub beat: Option<(f64, f64)>,
    /// Whether it stands still.
    pub stands: bool,
}

#[derive(Default)]
pub(crate) struct Track {
    points: VecDeque<[f64; 2]>,
    /// The last one, if it said nothing new.
    held: Option<[f64; 2]>,
    range: Option<(f64, f64)>,
}

impl Track {
    pub fn add(&mut self, t: f64, v: f64) {
        let (low, high) = self.range.map_or((v, v), |r| (r.0.min(v), r.1.max(v)));
        self.range = Some((low, high));
        let fine = (FINE * (high - low)).max(LEAST);
        if self.points.back().is_some_and(|p| (p[1] - v).abs() < fine) {
            self.held = Some([t, v]);
            return;
        }
        self.points.extend(self.held.take());
        self.points.push_back([t, v]);
        while self.points.len() > MOST {
            self.points.pop_front();
        }
    }

    /// Lets go of what is older than this, but for the last point before it.
    pub fn forget(&mut self, before: f64) {
        while self.points.get(1).is_some_and(|p| p[0] < before) {
            self.points.pop_front();
        }
    }

    /// What is seen now, if so many seconds fit on the screen.
    pub fn look(&self, now: f64, span: f64) -> Seen {
        let mut all: Vec<[f64; 2]> = self.points.iter().chain(&self.held).copied().collect();
        let Some(&last) = all.last() else { return Seen::default() };
        if last[0] < now {
            all.push([now, last[1]]);
        }
        let from = now - span;
        let first = all.partition_point(|p| p[0] < from).saturating_sub(1);
        let recent = &all[first..];
        let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
        recent.iter().for_each(|p| (least, most) = (least.min(p[1]), most.max(p[1])));
        let mut seen =
            Seen { along: [from, now], least, most, trace: Vec::new(), beat: None, stands: false };
        let turns = turns(recent, least, most);
        if let Some((rises, high)) = turns {
            let count = rises.len() - 1;
            let turn = (rises[count] - rises[0]) / count as f64;
            seen.beat = Some((1.0 / turn, high));
            // It has to go on until now.
            if turn * OFTEN < span && now - rises[count] < 2.0 * turn && count >= TURNS {
                let start = rises[count - TURNS] - 0.25 * turn;
                seen.along = [start, start + TURNS as f64 * turn];
                seen.stands = true;
            }
        }
        let [from, to] = seen.along;
        let a = all.partition_point(|p| p[0] < from).saturating_sub(1);
        let b = (all.partition_point(|p| p[0] <= to) + 1).min(all.len());
        seen.trace = all[a..b].to_vec();
        seen
    }
}

/// When it rose through its middle, and for which part of the time between it was high.
fn turns(points: &[[f64; 2]], least: f64, most: f64) -> Option<(Vec<f64>, f64)> {
    let swing = most - least;
    if swing < SWINGS || swing < SWING * most.abs().max(least.abs()) {
        return None;
    }
    let (up, down) = (least + 0.6 * swing, least + 0.4 * swing);
    // From the end, as the last turns count. Each has a time and whether it goes up.
    let mut edges: Vec<(f64, bool)> = Vec::new();
    let mut is_high = None;
    for ends in points.windows(2).rev() {
        let ([ta, a], [tb, b]) = (ends[0], ends[1]);
        let side = |v: f64| if v > up { Some(true) } else { (v < down).then_some(false) };
        is_high = is_high.or(side(b));
        if let (Some(was), Some(is)) = (side(a), is_high)
            && was != is
        {
            // Where the last part of the way goes through the middle, or as near as is known.
            let middle = (up + down) / 2.0;
            let part = if a == b { 1.0 } else { ((middle - a) / (b - a)).clamp(0.0, 1.0) };
            edges.push((ta + (tb - ta) * part, is));
            is_high = Some(was);
        }
        if edges.len() > 2 * MEASURED + 1 {
            break;
        }
    }
    edges.reverse();
    let first = edges.iter().position(|e| e.1)?;
    let last = edges.iter().rposition(|e| e.1)?;
    let edges = &edges[first..=last];
    let rises: Vec<f64> = edges.iter().filter(|e| e.1).map(|e| e.0).collect();
    if rises.len() < 3 {
        return None;
    }
    let high: f64 = edges.windows(2).filter(|e| e[0].1).map(|e| e[1].0 - e[0].0).sum();
    Some((rises.clone(), high / (rises[rises.len() - 1] - rises[0])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(hertz: f64, high: f64, until: f64) -> Track {
        let mut track = Track::default();
        let step = 0.01 / hertz;
        for i in 0..(until / step) as usize {
            let t = i as f64 * step;
            track.add(t, if (t * hertz).fract() < high { 3.3 } else { 0.1 });
        }
        track
    }

    #[test]
    fn a_fast_signal_stands_still_and_is_measured() {
        let seen = square(1e3, 0.2, 0.5).look(0.5, 4.0);
        let (hertz, high) = seen.beat.unwrap();
        assert!((hertz / 1e3 - 1.0).abs() < 1e-3 && (high - 0.2).abs() < 0.011, "{hertz} {high}");
        assert!(seen.stands && ((seen.along[1] - seen.along[0]) * 1e3 - 3.0).abs() < 0.01);
        assert_eq!((seen.least, seen.most), (0.1, 3.3));
    }

    #[test]
    fn a_slow_one_runs_by() {
        let seen = square(1.0, 0.5, 10.0).look(10.0, 4.0);
        assert!(!seen.stands && seen.along == [6.0, 10.0]);
        assert!((seen.beat.unwrap().0 - 1.0).abs() < 1e-3);
    }

    #[test]
    fn a_ramp_through_both_levels_counts_once_each_way() {
        let mut track = Track::default();
        for i in 0..4_000 {
            let t = f64::from(i) * 1e-3;
            track.add(t, 1.0 + (t * std::f64::consts::TAU * 5.0).sin());
        }
        let (hertz, high) = track.look(4.0, 4.0).beat.unwrap();
        assert!((hertz - 5.0).abs() < 0.01 && (high - 0.5).abs() < 0.02, "{hertz} {high}");
    }

    #[test]
    fn a_steady_supply_has_no_beat_and_takes_no_room() {
        let mut track = Track::default();
        (0..100_000).for_each(|i| track.add(f64::from(i) * 1e-4, 5.0 + 1e-5 * f64::from(i % 3)));
        assert!(track.points.len() < 10, "{}", track.points.len());
        let seen = track.look(10.0, 4.0);
        assert!(seen.beat.is_none() && seen.trace.len() >= 2);
    }
}
