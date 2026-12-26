//! Finds the smallest shape beside a straight piece of track that makes it as much longer as is
//! wanted.

use super::room::{Room, Side};
use super::wave::{self, Bump, TOOTH, Turns, accordion, gain, sawtooth, trombone};
use ecad_geom::{Pt, Vec2};

/// The room is looked at in pieces of this part of the distance between two legs.
pub const FINE: usize = 8;
/// Closer than this is as good as wanted, in nm.
pub const EXACT: f64 = 50.0;
/// Two places that are not further apart are the same for a pointer.
const SAME: f64 = 10_000.0;

/// Where the shape should be, if there is a choice.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Near {
    Start,
    #[default]
    Middle,
    End,
    /// Where the pointer is. That counts for more than how low the shape gets.
    At(Pt),
}

/// What a shape has to keep to. All in nm.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Between the middles of two legs.
    pub space: f64,
    /// Legs across the line are at least this high.
    pub least: f64,
    pub height: f64,
    pub turns: Turns,
    /// The flat parts of teeth, and those between them.
    pub flat: f64,
    /// Only on this side.
    pub side: Option<Side>,
    pub near: Near,
}

#[derive(Clone, Debug)]
pub struct Fit {
    pub way: Vec<Vec2>,
    pub gain: f64,
    /// How far it goes from the line.
    pub height: f64,
    /// How far it is from the pointer, if there is one.
    pub away: f64,
}

impl Fit {
    fn new(way: Vec<Vec2>, turns: &Turns) -> Fit {
        let height = way.iter().map(|p| p.y.abs()).fold(0.0, f64::max);
        Fit { gain: gain(&way, turns), way, height, away: 0.0 }
    }

    fn placed(self, room: &Room, near: Near) -> Fit {
        let ends = self.way.first().zip(self.way.last()).map(|(a, b)| (a.x, b.x));
        let away = match (near, ends) {
            (Near::At(_), Some((from, to))) => far(room, from, to, near),
            _ => 0.0,
        };
        Fit { away, ..self }
    }

    /// How much of the line it takes.
    pub fn span(&self) -> f64 {
        self.way.first().zip(self.way.last()).map_or(0.0, |(a, b)| (b.x - a.x).abs())
    }

    pub fn is_enough(&self, add: f64) -> bool {
        (self.gain - add).abs() <= EXACT
    }

    /// Whether it is the better one of two that both are enough, or both are not.
    pub fn beats(&self, other: &Fit, add: f64) -> bool {
        match (self.is_enough(add), other.is_enough(add)) {
            (true, true) if (self.away - other.away).abs() > SAME => self.away < other.away,
            (true, true) => (self.way.len(), self.height) < (other.way.len(), other.height),
            (true, false) => true,
            (false, true) => false,
            (false, false) => self.gain > other.gain,
        }
    }
}

fn better(a: Option<Fit>, b: Option<Fit>, add: f64) -> Option<Fit> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if b.beats(&a, add) { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// The least `x` between the two for which `f` gets to `goal`. `f` grows with `x`.
fn solve(mut low: f64, mut high: f64, goal: f64, f: impl Fn(f64) -> f64) -> f64 {
    for _ in 0..60 {
        let middle = (low + high) / 2.0;
        if f(middle) < goal { low = middle } else { high = middle }
    }
    high
}

/// How far a stretch is from where it should be.
fn far(room: &Room, from: f64, to: f64, near: Near) -> f64 {
    match near {
        Near::Start => from,
        Near::Middle => ((from + to) / 2.0 - room.base.length / 2.0).abs(),
        Near::End => room.base.length - to,
        Near::At(p) => {
            let p = room.base.place(p.vec());
            ((from + to) / 2.0 - p.x).hypot(p.y)
        }
    }
}

/// Legs across the line. It gives less than wanted if there is no room for all of it.
pub fn fit_accordion(room: &Room, limits: &Limits, add: f64) -> Option<Fit> {
    let bumps = all_bumps(room, limits);
    let cut = wave::cut(&limits.turns);
    let height = |b: &Bump| b.room.min(limits.height);
    let is_joined = |i: usize| bumps[i].from <= bumps[i - 1].to + 1.0;
    // What the bump adds, together with a leg that it shares with the one before.
    let own = |i: usize| 2.0 * height(&bumps[i]) - 2.0 * cut;
    let break_before = |i: usize| if is_joined(i) { 0.0 } else { 2.0 * cut };
    let (mut end, mut sum) = (0, 0.0);
    let mut windows: Vec<(usize, usize)> = Vec::new();
    // The shortest row from each bump on that is enough.
    for start in 0..bumps.len() {
        if start > 0 && end > start {
            sum -= own(start - 1);
            if end > start {
                sum += break_before(start)
            }
        } else {
            (end, sum) = (start, 0.0);
        }
        while end < bumps.len() && sum - 2.0 * cut < add {
            sum += own(end);
            if end > start {
                sum -= break_before(end)
            }
            end += 1;
        }
        if sum - 2.0 * cut >= add {
            windows.push((start, end));
        }
    }
    let build = |row: &[Bump], height: f64| accordion(row, height);
    if windows.is_empty() {
        return (!bumps.is_empty()).then(|| Fit::new(build(&bumps, limits.height), &limits.turns));
    }
    let count = windows.iter().map(|w| w.1 - w.0).min()?;
    let mut best: Option<(Fit, f64)> = None;
    let is_led = matches!(limits.near, Near::At(_));
    for &(from, to) in windows.iter().filter(|w| is_led || w.1 - w.0 == count) {
        let row = &bumps[from..to];
        let total = |height: f64| gain(&build(row, height), &limits.turns);
        if total(limits.least) > add + EXACT {
            continue;
        }
        let fit =
            Fit::new(build(row, solve(limits.least, limits.height, add, total)), &limits.turns);
        let away = far(room, row[0].from, row[row.len() - 1].to, limits.near);
        let is_best = best.as_ref().is_none_or(|(b, other)| {
            let slack = limits.space / 20.0;
            if is_led && (away - other).abs() > slack {
                return away < *other;
            }
            fit.height < b.height - slack || fit.height < b.height + slack && away < *other
        });
        if is_best {
            best = Some((fit, away));
        }
    }
    if let Some((fit, _)) = best {
        return Some(fit.placed(room, limits.near));
    }
    // One bump less is too little and one more too much, so take what comes closest from below.
    let row = |w: &(usize, usize)| {
        let row = &bumps[w.0..w.1 - 1];
        (!row.is_empty()).then(|| Fit::new(build(row, limits.height), &limits.turns))
    };
    windows
        .iter()
        .filter_map(row)
        .filter(|f| f.gain <= add)
        .max_by(|a, b| a.gain.total_cmp(&b.gain))
}

/// The bumps that together make the line as long as it can be.
fn all_bumps(room: &Room, limits: &Limits) -> Vec<Bump> {
    const WIDE: usize = FINE;
    let count = room.count();
    if count < WIDE {
        return Vec::new();
    }
    let cut = wave::cut(&limits.turns);
    let free = Side::BOTH.map(|side| {
        let mut all = room.over_all(side, WIDE);
        if limits.side.is_some_and(|only| only != side) {
            all.fill(0.0);
        }
        all
    });
    // The best way to get to each place: on the line with room for a leg, or at the end of a bump
    // on one of the sides.
    #[derive(Clone, Copy)]
    struct Best {
        gain: f64,
        from: Option<(usize, usize)>,
    }
    const NONE: Best = Best { gain: f64::NEG_INFINITY, from: None };
    let mut best = vec![[NONE; 3]; count + 1];
    best[0][2].gain = 0.0;
    for i in 0..=count {
        for state in 0..3 {
            let now = best[i][state].gain;
            if now == f64::NEG_INFINITY {
                continue;
            }
            let mut offer = |at: usize, state_there: usize, gain: f64| {
                if let Some(there) = best.get_mut(at)
                    && gain > there[state_there].gain + 1e-6
                {
                    there[state_there] = Best { gain, from: Some((i, state)) };
                }
            };
            match state {
                2 => offer(i + 1, 2, now),
                _ => offer(i + WIDE, 2, now),
            }
            // Two bumps on one side can't share a leg.
            for side in (0..2).filter(|&side| state != side) {
                let high = free[side].get(i).copied().unwrap_or(0.0).min(limits.height);
                if high >= limits.least {
                    let legs = if state == 2 { 2.0 } else { 1.0 };
                    offer(i + WIDE, side, now + 2.0 * high - legs * 2.0 * cut);
                }
            }
        }
    }
    let last = (0..=count).flat_map(|i| (0..3).map(move |s| (i, s)));
    let mut at = last.max_by(|a, b| best[a.0][a.1].gain.total_cmp(&best[b.0][b.1].gain));
    let mut bumps = Vec::new();
    while let Some((i, state)) = at {
        if state < 2 {
            let (from, side) = (i - WIDE, Side::BOTH[state]);
            let x = |i: usize| i as f64 * room.step;
            bumps.push(Bump { from: x(from), to: x(i), side, room: free[state][from] });
        }
        at = best[i][state].from;
    }
    bumps.reverse();
    bumps
}

/// A few long legs along the line.
pub fn fit_trombone(room: &Room, limits: &Limits, add: f64) -> Option<Fit> {
    const MOST: usize = 8;
    let (space, radius) = (limits.space, limits.turns.radius);
    let mut best: Option<Fit> = None;
    for legs in (2..=MOST).step_by(2) {
        for (down, up) in [(legs / 2, legs / 2), (0, legs), (legs, 0)] {
            let height = |n: usize| n as f64 * space;
            let is_out = |side: Side, n: usize| {
                n > 0 && limits.side.is_some_and(|only| only != side) || height(n) > limits.height
            };
            if is_out(Side::Left, up) || is_out(Side::Right, down) {
                continue;
            }
            let is_free = |i: usize| {
                room.over(Side::Left, i, i + 1) >= height(up).max(1.0)
                    && room.over(Side::Right, i, i + 1) >= height(down).max(1.0)
            };
            // Every leg needs some length of its own.
            let least = 2.0 * space + 2.0 * radius + space;
            let mut start = None;
            for i in 0..=room.count() {
                if i < room.count() && is_free(i) {
                    start = start.or(Some(i));
                    continue;
                }
                let Some(from) = start.take() else { continue };
                let (from, to) = (from as f64 * room.step, i as f64 * room.step);
                if to - from < least {
                    continue;
                }
                let build = |long: f64| {
                    let from = match limits.near {
                        Near::Start => from,
                        Near::Middle | Near::At(_) => {
                            let middle = match limits.near {
                                Near::At(p) => room.base.place(p.vec()).x,
                                _ => room.base.length / 2.0,
                            };
                            (middle - long / 2.0).min(to - long).max(from)
                        }
                        Near::End => to - long,
                    };
                    trombone(from, from + long, down, up, space)
                };
                let total = |long: f64| gain(&build(long), &limits.turns);
                if total(least) > add + EXACT {
                    continue;
                }
                let long = if total(to - from) < add {
                    to - from
                } else {
                    solve(least, to - from, add, total)
                };
                let fit = Fit::new(build(long), &limits.turns).placed(room, limits.near);
                best = better(best, Some(fit), add);
            }
        }
        if best.as_ref().is_some_and(|b| b.is_enough(add)) {
            break;
        }
    }
    best
}

/// Low teeth, all of one height.
pub fn fit_sawtooth(room: &Room, limits: &Limits, add: f64) -> Option<Fit> {
    let high = limits.height;
    let wide = limits.flat + 2.0 * high;
    let cells = |x: f64| (x / room.step).ceil().max(1.0) as usize;
    let (wide, unit) = (cells(wide), cells(wide + limits.flat));
    let wanted = (add / (TOOTH * high)).ceil().max(1.0) as usize;
    let row = |side: Side| {
        let free = room.over_all(side, wide);
        let mut teeth: Vec<Bump> = Vec::new();
        let mut i = 0;
        while i < free.len() {
            if free[i] < high {
                i += 1;
                continue;
            }
            let (from, to) = (i as f64 * room.step, (i + wide) as f64 * room.step);
            teeth.push(Bump { from, to, side, room: free[i] });
            i += unit;
        }
        let count = wanted.min(teeth.len());
        let rows = (0..=teeth.len() - count).filter(|_| count > 0);
        let away = |&i: &usize| far(room, teeth[i].from, teeth[i + count - 1].to, limits.near);
        let first = rows.min_by(|a, b| away(a).total_cmp(&away(b)))?;
        let height = high.min(add / (TOOTH * count as f64));
        let way = sawtooth(&teeth[first..first + count], limits.flat, height);
        Some((Fit::new(way, &limits.turns), away(&first)))
    };
    let sides = Side::BOTH.into_iter().filter(|&s| limits.side.is_none_or(|only| only == s));
    let mut best: Option<(Fit, f64)> = None;
    for (fit, away) in sides.filter_map(row) {
        if best.as_ref().is_none_or(|(b, other)| {
            let same = (fit.gain - b.gain).abs() < EXACT;
            if same { away < *other } else { fit.gain > b.gain }
        }) {
            best = Some((fit, away));
        }
    }
    best.map(|b| b.0.placed(room, limits.near))
}

#[cfg(test)]
mod tests {
    use super::super::Corners;
    use super::super::room::Base;
    use super::*;
    use crate::seg::seg;
    use ecad_geom::{Nm, Pt, pt};

    const MM: f64 = 1e6;

    fn limits() -> Limits {
        Limits {
            space: 0.6 * MM,
            least: 0.4 * MM,
            height: 2.0 * MM,
            turns: Turns { corners: Corners::Round, radius: 0.2 * MM },
            flat: 0.6 * MM,
            side: None,
            near: Near::Middle,
        }
    }

    fn room(length: f64) -> Room {
        let base = Base::new(&seg(pt(0, 0), pt((length * MM) as Nm, 0)));
        Room::new(base, 0.6 * MM / FINE as f64, 10.0 * MM)
    }

    fn square(x: f64, y: f64, s: f64) -> Vec<Vec<Pt>> {
        let at = |x: f64, y: f64| pt((x * MM) as Nm, (y * MM) as Nm);
        vec![vec![at(x, y), at(x + s, y), at(x + s, y + s), at(x, y + s)]]
    }

    #[test]
    fn every_length_that_fits_is_met() {
        let room = room(20.0);
        for tenth in 9..1200 {
            let add = f64::from(tenth) * 0.1 * MM;
            let fit = fit_accordion(&room, &limits(), add).unwrap();
            assert!(fit.is_enough(add), "{tenth} {}", fit.gain);
            assert!(fit.height <= 2.0 * MM);
            let middle = (fit.way[0].x + fit.way[fit.way.len() - 1].x) / 2.0;
            assert!((middle - 10.0 * MM).abs() < 0.4 * MM, "{middle}");
        }
        let most = fit_accordion(&room, &limits(), 500.0 * MM).unwrap();
        assert!(!most.is_enough(500.0 * MM) && most.gain > 120.0 * MM);
    }

    #[test]
    fn it_keeps_out_of_what_is_there() {
        let mut room = room(20.0);
        room.block(&square(6.0, -3.0, 2.0));
        room.block(&square(11.0, 0.3, 4.0));
        let fit = fit_accordion(&room, &limits(), 60.0 * MM).unwrap();
        assert!(fit.is_enough(60.0 * MM));
        for w in fit.way.windows(2) {
            let (a, b) = (w[0].x.min(w[1].x) / MM, w[0].x.max(w[1].x) / MM);
            let (low, high) = (w[0].y.min(w[1].y) / MM, w[0].y.max(w[1].y) / MM);
            // Up is a smaller y on the board.
            assert!(!(b >= 6.0 && a <= 8.0 && high > 1.0), "{w:?}");
            assert!(!(b >= 11.0 && a <= 15.0 && low < -0.3), "{w:?}");
        }
    }

    #[test]
    fn one_side_is_enough_for_legs() {
        let only = Limits { side: Some(Side::Right), ..limits() };
        let fit = fit_accordion(&room(20.0), &only, 30.0 * MM).unwrap();
        assert!(fit.is_enough(30.0 * MM));
        assert!(fit.way.iter().all(|p| p.y <= 0.0));
        assert!(fit.way.windows(2).all(|w| w[0].x == w[1].x || w[1].x - w[0].x > 0.59 * MM));
    }

    #[test]
    fn a_trombone_has_few_corners() {
        let room = room(20.0);
        for add in [6.0, 20.0, 35.0, 60.0] {
            let fit = fit_trombone(&room, &limits(), add * MM).unwrap();
            assert!(fit.is_enough(add * MM), "{add} {}", fit.gain);
            assert!(fit.way.len() <= if add < 36.0 { 8 } else { 12 });
        }
        let up = Limits { side: Some(Side::Left), ..limits() };
        let fit = fit_trombone(&room, &up, 20.0 * MM).unwrap();
        assert!(fit.is_enough(20.0 * MM) && fit.way.iter().all(|p| p.y >= 0.0));
    }

    #[test]
    fn it_comes_to_the_pointer() {
        let room = room(40.0);
        for x in [8.0, 20.0, 31.0] {
            let at = pt((x * MM) as Nm, (0.5 * MM) as Nm);
            let led = Limits { near: Near::At(at), ..limits() };
            let fits = [
                fit_accordion(&room, &led, 10.0 * MM),
                fit_trombone(&room, &led, 10.0 * MM),
                fit_sawtooth(&room, &Limits { height: 0.2 * MM, ..led }, 0.8 * MM),
            ];
            for (i, fit) in fits.into_iter().enumerate() {
                let fit = fit.unwrap();
                let middle = (fit.way[0].x + fit.way[fit.way.len() - 1].x) / 2.0;
                // Teeth are 1.6 mm apart here.
                assert!((middle - x * MM).abs() <= 0.8 * MM, "{i} at {x}: {middle}");
                assert!(fit.away < MM, "{}", fit.away);
            }
        }
    }

    #[test]
    fn teeth_are_low() {
        let low = Limits { height: 0.15 * MM, near: Near::Start, ..limits() };
        for add in [0.01, 0.1, 0.5, 1.0] {
            let fit = fit_sawtooth(&room(20.0), &low, add * MM).unwrap();
            assert!(fit.is_enough(add * MM), "{add} {}", fit.gain);
            assert!(fit.way[0].x < 0.5 * MM);
        }
    }
}
