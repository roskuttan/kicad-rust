//! Leads a pair around things as one wide line, and splits that into the two lines after.
//!
//! KiCad leads one line around and pushes the other one along, which fails as soon as there is
//! more than one thing in the way. A wide line has nothing to agree on, and what comes out of it
//! keeps the gap everywhere.

use crate::chain::Chain;
use crate::dir::{CornerMode, Dir, is_one_of};
use crate::gates::{Ends, Gate, Gates, SMOOTH, coupling};
use crate::item::Kinds;
use crate::line::Line;
use crate::maze::{Fineness, Maze, Path, Port};
use crate::optimize::{Effort, Optimizer};
use crate::pair::{N, P, Pair};
use crate::seg::{Long, between, cross, distance, distance_sq, dot, halved};
use crate::world::{Filter, NodeId, Override, Search, World};
use ecad_geom::{Nm, Pt, Vec2, pt};
use ecad_poly::resized;

/// Where the wide line goes.
pub enum Goal<'a> {
    /// Anywhere the gap fits, with its middle here or as near as it gets.
    Point(Pt),
    /// Two vias next to each other, as near to this as they fit.
    Vias(Pt),
    /// One of these gates to two things, and a point near them.
    Gates(&'a Gates, &'a Ends, Pt),
}

pub struct Wide<'a> {
    pub world: &'a World<'a>,
    pub node: NodeId,
    /// Tells what to go around.
    pub filter: Filter<'a>,
    /// The wide line has only one net. This tells how far it stays away from pads of that net,
    /// because of the other line.
    pub clearance: Override<'a>,
    /// Has the nets, the layer, the sizes and the vias.
    pub pair: &'a Pair,
}

/// How bad a pair is: long, with parts that are not coupled, or with lines of different length.
fn cost(pair: &Pair) -> i64 {
    let long = (pair.chains[P].length() + pair.chains[N].length()) / 2;
    long + 2 * (long - pair.coupled_length()).max(0) + pair.skew().abs()
}

/// How far points may be off because of rounding.
const NEAR: Nm = 10;

/// The steps of the search are not finer than this part of the pitch.
const FINE: Nm = 6;
/// How many steps a side of the grid may have, so that it is done within a move of the mouse.
const MOST: Nm = 160;

/// So often it looks for another way if the pair gets in its own way.
const TRIES: usize = 3;

/// A gate and one way to leave it.
#[derive(Clone)]
struct Exit<'g> {
    gate: &'g Gate,
    middle: Pt,
    dir: Dir,
    /// Where the wide line starts, straight on from the middle.
    from: Pt,
    /// Whether the positive line is on the left.
    is_left: bool,
    cost: i64,
}

/// What came out of the search.
#[derive(Default)]
pub struct Found {
    pub whole: Option<Pair>,
    /// If there is no whole pair, the one that gets nearest.
    pub part: Option<Pair>,
}

impl Wide<'_> {
    /// The best way there from the gates of what the pair starts at.
    pub fn route(&self, starts: &Gates, from: &Ends, goal: &Goal) -> Found {
        /// So many places for vias are tried if there is no way to the nearest ones.
        const PLACES: usize = 4;
        let starts = self.exits(starts, from.dirs());
        let (left, right): (Vec<_>, Vec<_>) = starts.iter().cloned().partition(|e| e.is_left);
        let mut out = Found::default();
        // The lines can't change sides on the way, and both ends look outwards.
        let mut connect = |ends: Vec<Exit>, to: Pt| {
            let (to_left, to_right): (Vec<_>, Vec<_>) = ends.into_iter().partition(|e| e.is_left);
            self.connect(&left, Some(&to_right), to, &mut out);
            self.connect(&right, Some(&to_left), to, &mut out);
            out.whole.is_some()
        };
        match goal {
            Goal::Point(to) => self.connect(&starts, None, *to, &mut out),
            Goal::Gates(all, ends, to) => {
                if !connect(self.exits(all, ends.dirs()), *to) {
                    out.whole = self.singly(from, ends);
                }
            }
            Goal::Vias(to) => {
                let mut places = self.places_for_vias(*to).peekable();
                if places.peek().is_none() {
                    // It still shows how far it gets.
                    connect(Vec::new(), *to);
                }
                let mut is_there = false;
                // Each search takes time, so what comes after the nearest place is looked at in
                // one.
                for count in [1, PLACES - 1] {
                    if is_there {
                        break;
                    }
                    let gates: Vec<Gates> = places.by_ref().take(count).collect();
                    let ends = gates.iter().flat_map(|gates| {
                        let ends = self.exits(gates, [Dir::NONE; 2]).into_iter();
                        // Nearer is better, even if the way is a little longer.
                        ends.map(|e| {
                            let vias = [P, N].map(|i| e.gate.lead(i).first());
                            let off = distance(halved(vias[P] + vias[N]), *to) as i64;
                            Exit { cost: e.cost + 2 * off, ..e }
                        })
                    });
                    let ends: Vec<Exit> = ends.collect();
                    is_there = !ends.is_empty() && connect(ends, *to);
                }
            }
        }
        out
    }

    /// Whether the pair can leave one of the gates.
    pub fn has_way_out(&self, starts: &Gates, from: &Ends) -> bool {
        !self.exits(starts, from.dirs()).is_empty()
    }

    /// The shortest ways from the gates to where the pair has room with wider lines, but the same
    /// distance between their middles. One for each direction.
    pub fn necks(&self, starts: &Gates, from: &Ends, width: Nm) -> Vec<Pair> {
        /// The steps of the grid along a side, at most.
        const MOST: Nm = 120;
        const AROUND: Nm = 1_500_000;
        let exits = self.exits(starts, from.dirs());
        if exits.is_empty() {
            return Vec::new();
        }
        let line = self.line();
        let wide = Line { width: self.pair.dims.pitch() + width, ..line.clone() };
        let ports: Vec<Port> =
            exits.iter().map(|e| Port { at: e.from, dir: e.dir, cost: e.cost }).collect();
        let pitch = self.pair.dims.pitch();
        let margin = 2 * wide.width + AROUND;
        let fineness = Fineness { finest: pitch / FINE, most: MOST, margin, run: pitch * 9 / 20 };
        let grid = |line| {
            let places = ports.iter().map(|p| p.at);
            Maze::new(self.world, self.node, self.search_wide(), line, places, fineness)
        };
        let (thin, thick) = (grid(&line), grid(&wide));
        let paths = thin.exits(&ports, &thick, wide.width / 2).into_iter();
        let split = |path: Path| {
            let chain = path.chain;
            // A place right at the port has no way to it yet.
            let start = &exits[path.start];
            if chain.sides() > 0 {
                return self.split(start, None, &chain);
            }
            let step = resized(start.dir.vector(), pitch / FINE);
            self.split(start, None, &[start.from, start.from + step].into_iter().collect())
        };
        paths.filter_map(split).collect()
    }

    /// Two lines that go straight there, each for itself. Between things that are near each other
    /// there can be too little room to come together and part again.
    fn singly(&self, from: &Ends, to: &Ends) -> Option<Pair> {
        const FAR: Nm = 3_000_000;
        if distance(from.middle(), to.middle()) > FAR {
            return None;
        }
        let (starts, ends) = (from.dirs(), to.dirs());
        let ways = [P, N].map(|i| {
            let trace =
                |diagonal| Dir::NONE.trace(from.at[i], to.at[i], diagonal, CornerMode::Mitered45);
            let is_smooth = |way: &Chain| {
                let goes_on =
                    |dir: Dir, side: Dir| !dir.is_some() || is_one_of(dir.turn(side), SMOOTH);
                way.sides() > 0
                    && goes_on(starts[i], Dir::along(&way.side(0)))
                    && goes_on(ends[i], Dir::along(&way.last_side()).opposite())
                    && self.is_free(&Line { via: None, ..self.pair.line(i) }.along(way.clone()))
            };
            [false, true].map(trace).into_iter().filter(is_smooth).collect::<Vec<Chain>>()
        });
        let both = ways[P].iter().flat_map(|p| ways[N].iter().map(|n| [p.clone(), n.clone()]));
        let sound = both.filter(|both| coupling(both, false, &self.pair.dims).is_some());
        let pairs = sound.map(|chains| Pair { chains, vias: None, ..self.pair.clone() });
        pairs.min_by_key(cost)
    }

    /// Places for two vias side by side in rings around a point, the nearest first.
    fn places_for_vias(&self, to: Pt) -> impl Iterator<Item = Gates> {
        const RINGS: Nm = 16;
        let dims = self.pair.dims;
        (0..=RINGS).filter_map(move |ring| {
            let off = f64::from((dims.via_diameter + dims.via_gap) / 4 * ring);
            let count = if ring == 0 { 1 } else { 8 * ring.min(3) };
            let mut gates = Gates::new(dims);
            for i in 0..count {
                let (y, x) = (f64::from(i) / f64::from(count) * std::f64::consts::TAU).sin_cos();
                let middle = to + pt((x * off).round() as Nm, (y * off).round() as Nm);
                gates.add_vias(middle, |at| self.has_room_for_vias(at));
            }
            gates.all.iter().any(|gate| self.is_open(gate)).then_some(gates)
        })
    }

    /// Finds the best way from one of the exits to one of others, or to a point.
    fn connect(&self, starts: &[Exit], ends: Option<&[Exit]>, to: Pt, out: &mut Found) {
        if starts.is_empty() {
            return;
        }
        let line = self.line();
        let port = |e: &Exit| Port { at: e.from, dir: e.dir, cost: e.cost };
        let mut begins: Vec<Port> = starts.iter().map(port).collect();
        let goals = ends.unwrap_or_default().iter().map(port);
        let places = begins.iter().map(|b| b.at).chain(goals.clone().map(|g| g.at)).chain([to]);
        let finest = self.pair.dims.pitch() / FINE;
        // The line on the inside of two turns by 45 degrees loses a little less than that.
        let run = self.pair.dims.pitch() * 9 / 20;
        let search = self.search_wide();
        let fineness = Fineness { finest, most: MOST, margin: 8 * line.width, run };
        let maze = Maze::new(self.world, self.node, search, &line, places, fineness);
        let mut goals: Vec<Port> = goals.collect();
        let mut is_whole = true;
        if ends.is_none() {
            let dot = line.along([to, to + pt(1, 0)].into_iter().collect());
            is_whole = self.is_wide_free(&dot);
            let at = if is_whole { Some(to) } else { maze.nearest_free(to) };
            goals.extend(at.map(|at| Port { at, dir: Dir::NONE, cost: 0 }));
        }
        let found = (0..TRIES).find_map(|_| {
            let path = maze.find(&begins, &goals, to)?;
            let start = &starts[path.start];
            let end = path.end.and_then(|end| ends?.get(end));
            let mut chain = path.chain;
            let mut pair = self.shortened(start, end, &line.along(chain.clone()));
            // On the way to the nearest point it may turn back, but it gets near before that.
            while pair.is_none() && path.end.is_none() && chain.sides() > 1 {
                chain.pop();
                pair = self.shortened(start, end, &line.along(chain.clone()));
            }
            // If it gets in its own way, it has to leave to another side.
            begins.iter_mut().filter(|b| b.dir == start.dir).for_each(|b| b.cost = i64::MAX);
            pair.map(|pair| (pair, path.end.is_some()))
        });
        let Some((pair, is_there)) = found else { return };
        if is_whole && is_there {
            if out.whole.as_ref().is_none_or(|old| cost(&pair) < cost(old)) {
                out.whole = Some(pair);
            }
        } else {
            let left =
                |pair: &Pair| pair.chains.iter().map(|c| distance_sq(c.last(), to)).sum::<i64>();
            if out.part.as_ref().is_none_or(|old| left(&pair) < left(old)) {
                out.part = Some(pair);
            }
        }
    }

    /// All ways out of gates that nothing is in the way of.
    fn exits<'g>(&self, gates: &'g Gates, dirs: [Dir; 2]) -> Vec<Exit<'g>> {
        let pitch = gates.dims.pitch();
        let mut out = Vec::new();
        for gate in &gates.all {
            let across = between(gate.at[P], gate.at[N]);
            let wide = distance(gate.at[P], gate.at[N]);
            if (wide - pitch).abs() > NEAR {
                continue;
            }
            let is_upright = |dir: &Dir| {
                let along = long_of(dir.vector());
                (dot(across, along) as f64).abs()
                    <= 0.02 * wide as f64 * (dir.vector().vec()).length()
            };
            let is_smooth = |dir: Dir| {
                [P, N].into_iter().all(|i| {
                    let lead = gate.leads.as_ref().map(|l| &l[i]).filter(|l| l.sides() > 0);
                    let before = lead.map_or(dirs[i], |l| Dir::along(&l.last_side()));
                    !before.is_some() || is_one_of(before.turn(dir), SMOOTH)
                })
            };
            let is_open = |dir: &Dir| {
                (!gate.dir.is_some() || gate.dir == *dir) && gate.allows(*dir) && is_smooth(*dir)
            };
            let dirs: Vec<Dir> = Dir::all().filter(is_upright).filter(is_open).collect();
            if dirs.is_empty() || !self.is_open(gate) {
                continue;
            }
            // Gates that people would not choose count as longer.
            let detour = (101 - gate.priority).max(0) as i64 * pitch as i64 / 20;
            let cost = gate.lead_length() / 2 + detour;
            let middle = halved(gate.at[P] + gate.at[N]);
            out.extend(dirs.into_iter().filter_map(|dir| {
                let run = self.run(gate, middle, dir)?;
                let is_left = cross(long_of(dir.vector()), across) > 0;
                let cost = cost + distance(run, middle) as i64;
                Some(Exit { gate, middle, dir, from: run, is_left, cost })
            }));
        }
        out
    }

    /// Where the wide line can start. Its end is round, so it may touch something next to the
    /// gate that the pair itself passes. Then the pair goes straight on for longer first.
    fn run(&self, gate: &Gate, middle: Pt, dir: Dir) -> Option<Pt> {
        /// In parts of half a pitch, the least that lets a pair turn by 45 degrees.
        const RUNS: [Nm; 3] = [1, 3, 6];
        let half = self.pair.dims.pitch() / 2;
        let step = |part: Nm| resized(dir.vector(), half * part);
        let straight = |line: Line, from: Pt, to: Pt| line.along([from, to].into_iter().collect());
        let is_open = |part: &Nm| {
            let at = middle + step(*part);
            self.is_wide_free(&straight(self.line(), at, at + step(1)))
        };
        let part = RUNS.into_iter().find(is_open)?;
        let is_straight_free = |i: usize| {
            self.is_free(&straight(self.pair.line(i), gate.at[i], gate.at[i] + step(part)))
        };
        [P, N].into_iter().all(is_straight_free).then(|| middle + step(part))
    }

    /// The wide line, without a way.
    fn line(&self) -> Line {
        let width = self.pair.dims.pitch() + self.pair.dims.width;
        Line { width, via: None, ..self.pair.line(P) }
    }

    /// Whether nothing is in the way of the lines to a gate, not even each other.
    fn is_open(&self, gate: &Gate) -> bool {
        let Some(leads) = &gate.leads else { return true };
        let line = |i: usize| Line { via: None, ..self.pair.line(i) }.along(leads[i].clone());
        coupling(leads, false, &self.pair.dims).is_some()
            && [P, N].into_iter().all(|i| leads[i].sides() == 0 || self.is_free(&line(i)))
    }

    /// Whether the vias fit there, if the pair ends in vias.
    fn has_room_for_vias(&self, at: [Pt; 2]) -> bool {
        let Some(vias) = &self.pair.vias else { return true };
        [P, N].into_iter().all(|i| {
            let mut via = vias[i].clone();
            via.move_to(at[i]);
            self.world.hits(self.node, &(&via).into(), &self.search()).is_empty()
        })
    }

    fn search(&self) -> Search<'_> {
        Search { filter: Some(self.filter), ..Search::any(Kinds::ANY) }
    }

    /// For the wide line, the pads of both nets count.
    fn search_wide(&self) -> Search<'_> {
        Search {
            other_nets_only: false,
            override_exempt: true,
            clearance: Some(self.clearance),
            ..self.search()
        }
    }

    fn is_free(&self, line: &Line) -> bool {
        self.world.line_hit(self.node, line, &self.search()).is_none()
    }

    fn is_wide_free(&self, line: &Line) -> bool {
        self.world.line_hit(self.node, line, &self.search_wide()).is_none()
    }

    fn shortened(&self, start: &Exit, end: Option<&Exit>, line: &Line) -> Option<Pair> {
        let mut shorter = line.clone();
        let effort = Effort { merge: true, ..Effort::default() };
        let mut optimizer = Optimizer::new(self.world, self.node, effort);
        optimizer.filter = Some(self.filter);
        optimizer.run(&mut shorter);
        let split = |line: &Line| self.split(start, end, &line.chain);
        split(&shorter).or_else(|| split(line))
    }

    /// Turns the wide line into a pair, if it fits to the gates.
    fn split(&self, start: &Exit, end: Option<&Exit>, way: &Chain) -> Option<Pair> {
        if !fits(way, (start.dir, end.map(|e| e.dir))) {
            return None;
        }
        let half = self.pair.dims.pitch() as f64 / 2.0;
        let mut way = way.points().to_vec();
        match end {
            Some(end) => way.push(end.middle),
            // A turn right at the end would leave nothing of the line on its inside.
            None if way.len() > 2 => {
                let last = distance(way[way.len() - 2], way[way.len() - 1]);
                if (last as f64) < half / 2.0 {
                    way.pop();
                }
            }
            None => {}
        }
        way.insert(0, start.middle);
        let mut chains = [start.gate.lead(P), start.gate.lead(N)];
        for (i, chain) in chains.iter_mut().enumerate() {
            let mut points = beside(&way, if start.is_left == (i == P) { -half } else { half })?;
            // Rounding would leave a tiny step.
            points[0] = start.gate.at[i];
            if let Some(end) = end {
                *points.last_mut()? = end.gate.at[i];
            }
            points.into_iter().for_each(|p| chain.push(p));
            if let Some(end) = end {
                chain.append(&end.gate.lead(i).reversed());
            }
            chain.tidy();
        }
        // The vias need more room than the lines, so without a place for them there are none.
        let vias = self.pair.vias.clone().filter(|_| end.is_some());
        let mut pair = Pair { chains, vias, ..self.pair.clone() };
        if let Some(vias) = &mut pair.vias {
            for (via, chain) in vias.iter_mut().zip(&pair.chains) {
                via.move_to(chain.last());
            }
        }
        let is_sound = coupling(&pair.chains, pair.vias.is_some(), &pair.dims).is_some();
        (is_sound && self.is_free(&pair.line(P)) && self.is_free(&pair.line(N))).then_some(pair)
    }
}

fn long_of(v: Pt) -> Long {
    between(pt(0, 0), v)
}

/// Whether a way goes on smoothly from the gates, which are left in these directions.
pub fn fits(way: &Chain, (start, end): (Dir, Option<Dir>)) -> bool {
    let is_smooth = |gate: Dir, side: Dir| is_one_of(gate.turn(side), SMOOTH);
    way.sides() > 0
        && is_smooth(start, Dir::along(&way.side(0)))
        && end.is_none_or(|end| is_smooth(end, Dir::along(&way.last_side()).opposite()))
}

/// The corners of a line that runs beside another one, at the same distance everywhere. Sides
/// that are too short on the inside of a turn are left out.
pub fn beside(way: &[Pt], off: f64) -> Option<Vec<Pt>> {
    let unit = |a: Pt, b: Pt| {
        let v = (b - a).vec();
        let long = v.length();
        Vec2 { x: v.x / long, y: v.y / long }
    };
    let mut sides: Vec<(Vec2, Vec2)> = Vec::new();
    for s in way.windows(2).filter(|s| s[0] != s[1]) {
        let (a, d) = (s[0].vec(), unit(s[0], s[1]));
        sides.push((Vec2 { x: a.x - d.y * off, y: a.y + d.x * off }, d));
    }
    let (first, last) = (sides.first()?.0, *sides.last()?);
    let end = way.last()?.vec();
    let end = Vec2 { x: end.x - last.1.y * off, y: end.y + last.1.x * off };
    loop {
        let mut corners = vec![first];
        for w in sides.windows(2) {
            let ((a, u), (b, v)) = (w[0], w[1]);
            let turn = u.x * v.y - u.y * v.x;
            if turn.abs() < 1e-3 {
                // Nearly straight on.
                if u.x * v.x + u.y * v.y < 0.0 {
                    return None;
                }
                corners.push(b);
                continue;
            }
            let t = ((b.x - a.x) * v.y - (b.y - a.y) * v.x) / turn;
            corners.push(Vec2 { x: a.x + u.x * t, y: a.y + u.y * t });
        }
        corners.push(end);
        let runs_back = |i: &usize| {
            let (a, b, d) = (corners[*i], corners[*i + 1], sides[*i].1);
            (b.x - a.x) * d.x + (b.y - a.y) * d.y < -1.0
        };
        match (0..sides.len()).find(runs_back) {
            None => {
                let round = |v: &Vec2| pt(v.x.round() as Nm, v.y.round() as Nm);
                return Some(corners.iter().map(round).collect());
            }
            Some(i) if i > 0 && i + 1 < sides.len() => {
                sides.remove(i);
            }
            Some(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn way(points: &[(Nm, Nm)]) -> Vec<Pt> {
        points.iter().map(|&(x, y)| pt(x, y)).collect()
    }

    #[test]
    fn runs_beside_a_line() {
        let way = way(&[(0, 0), (1000, 0), (2000, 1000), (2000, 3000)]);
        assert_eq!(
            beside(&way, 100.0).unwrap(),
            [pt(0, 100), pt(959, 100), pt(1900, 1041), pt(1900, 3000)]
        );
    }

    #[test]
    fn leaves_out_what_is_too_short() {
        let way = way(&[(0, 0), (1000, 0), (1050, 50), (1050, 1000)]);
        assert_eq!(beside(&way, 100.0).unwrap(), [pt(0, 100), pt(950, 100), pt(950, 1000)]);
    }

    #[test]
    fn a_line_that_turns_back_has_no_side() {
        assert_eq!(beside(&way(&[(0, 0), (1000, 0), (0, 0)]), 100.0), None);
    }
}
