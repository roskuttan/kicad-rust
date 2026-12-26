//! From a net of a board to the currents in its ground.

use crate::field::{Wire, between_upright};
use crate::paths::{Dot, paths};
use crate::sheet::{Grid, Sheet};
use crate::solve::{Amps, Copper, Joint, Upright};
use crate::way::{Step, Way};
use ecad_advice::Advisor;
use ecad_board::{Board, Layer, NetId, PadKind};
use ecad_geom::{MM, Pt, Rect};
use ecad_roles::{Kind, NetKind, PadRef};
use ecad_signal::Stack;

/// How many squares there are along the longer side.
const ACROSS: usize = 128;
/// The smallest squares, in nanometres.
const LEAST: f64 = 100_000.0;
/// How far around the signal the copper is looked at, in millimetres.
const AROUND: f64 = 12.0;
/// More layers than this change nothing.
const LAYERS: usize = 6;
/// A capacitor between two areas, with its pads and holes, and what each millimetre to them adds, in
/// nanohenries.
const CAP: (f64, f64) = (1.0, 0.5);
/// How far the hole of a pad may be, in millimetres.
const REACH: f64 = 5.0;
/// Within how much of the track the current counts as right below it, in millimetres.
const NEAR: f64 = 1.0;

/// The currents in one layer.
#[derive(Clone, PartialEq, Debug)]
pub struct Flat {
    pub layer: Layer,
    /// For each square the net that it belongs to.
    pub nets: Vec<NetId>,
    /// The current there in amperes per millimetre, to the right and down, for each ampere of the signal.
    pub flow: Vec<[f32; 2]>,
}

/// What goes from one area to another, through a hole or a capacitor.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Jump {
    pub at: Pt,
    pub from: Layer,
    pub to: Layer,
    pub amps: f64,
    /// The capacitor.
    pub part: Option<u32>,
}

/// How the current spreads.
#[derive(Clone, PartialEq, Debug)]
pub struct Spread {
    pub flats: Vec<Flat>,
    pub jumps: Vec<Jump>,
    /// Ways of small parts of the current, each as large as all others. Empty for a pair, whose lines are the way
    /// back of each other.
    pub paths: Vec<Vec<Dot>>,
    /// The part of the current that comes back within [`Back::reach`] of the track, from 0 to 1. Of a pair the
    /// part that comes back on the other line, and not in the ground.
    pub near: f64,
    /// How far from the track half of the current goes at least, in millimetres, and where the ways are that far.
    pub aside: f64,
    pub worst: Option<Pt>,
    /// The area of the loop that signal and way back make, in square millimetres.
    pub area: f64,
}

/// A signal with its way back.
#[derive(Clone, PartialEq, Debug)]
pub struct Back {
    /// Two for a pair.
    pub ways: Vec<Way>,
    pub grid: Grid,
    /// As it is.
    pub quick: Spread,
    /// As it would be for a slow signal, for comparison. `None` for a pair.
    pub slow: Option<Spread>,
    /// In millimetres.
    pub reach: f64,
    /// The area of the loop if there were copper everywhere on the layer next to the track. That says nothing
    /// about a pair.
    pub least: f64,
}

/// Why there is no answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fault {
    /// The net has no tracks from one part to another.
    NoWay,
    /// Nothing is filled with ground or a supply near the signal.
    NoCopper,
    /// The areas at both ends are not joined.
    Apart,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Fault::NoWay => "no tracks lead from one part to another on this net",
            Fault::NoCopper => "there is no filled area of ground or supply near this signal",
            Fault::Apart => "the ground at one end is not joined to the ground at the other end",
        })
    }
}

impl std::error::Error for Fault {}

fn mm(p: Pt) -> [f64; 2] {
    [p.x, p.y].map(|v| f64::from(v) / f64::from(MM))
}

/// How deep the middle of each layer is, in millimetres.
fn depth(stack: &Stack, layer: Layer) -> f64 {
    let first = stack.copper[0].layer;
    let half = (stack.thickness(first) + stack.thickness(layer)) / 2.0;
    if first == layer { 0.0 } else { stack.distance(first, layer).unwrap_or(0.0) + half }
}

/// The signal as wires, with the current that each line carries.
fn wires(stack: &Stack, ways: &[Way]) -> (Vec<Wire>, Vec<Upright>) {
    let (mut flat, mut upright) = (Vec::new(), Vec::new());
    for (way, amps) in ways.iter().zip([1.0, -1.0]) {
        for step in &way.steps {
            let mut line = |from: Pt, to: Pt, layer: Layer, width: f64| {
                let ([ax, ay], [bx, by], z) = (mm(from), mm(to), depth(stack, layer));
                // Wires that act on themselves as a flat track does.
                let thick = 0.2235 * (width + stack.thickness(layer));
                let next = Wire { a: [ax, ay, z], b: [bx, by, z], thick, amps };
                match flat.last_mut() {
                    // The same way on.
                    Some(Wire { a, b, thick: t, amps: i }) if *b == next.a && *t == thick && *i == amps => {
                        let (u, v) = ([b[0] - a[0], b[1] - a[1]], [bx - ax, by - ay]);
                        let turn = u[0] * v[1] - u[1] * v[0];
                        if turn.abs() < 1e-6 && u[0] * v[0] + u[1] * v[1] > 0.0 { *b = next.b } else { flat.push(next) }
                    }
                    _ => flat.push(next),
                }
            };
            match *step {
                Step::Track { layer, width, from, to } => line(from, to, layer, width),
                Step::Part { from, to, layer, .. } => line(from, to, layer, 0.5),
                Step::Hole { at, drill, from, to } => {
                    let [a, b] = [from, to].map(|l| depth(stack, l));
                    upright.push((mm(at), [a.min(b), a.max(b)], drill / 2.0, if b > a { amps } else { -amps }));
                }
            }
        }
    }
    (flat, upright)
}

/// Places where a net goes through the board: vias, and pads with holes.
struct Holes(Vec<(Pt, NetId, [usize; 2], f64)>);

impl Holes {
    fn of(advisor: &Advisor, board: &Board, area: Rect) -> Holes {
        let layers = advisor.layers();
        let place = |l: Layer| layers.iter().position(|&o| o == l);
        let holds = |n: NetId| matches!(advisor.roles.kind(n), NetKind::Ground | NetKind::Supply);
        let vias = board.vias.iter().filter_map(|v| {
            let (a, b) = (place(v.top)?, place(v.bottom)?);
            Some((v.position, v.net, [a.min(b), a.max(b)], f64::from(v.drill) / f64::from(MM)))
        });
        let pads = board.footprints.iter().flat_map(|f| &f.pads).filter_map(|p| {
            let is_plated = p.kind != PadKind::Mechanical && place(Layer::F_CU).is_some_and(|_| p.layers.contains(Layer::B_CU));
            let drill = p.drill.as_ref().filter(|_| is_plated)?;
            let size = drill.size.x.min(drill.size.y);
            Some((p.position, p.net, [0, layers.len() - 1], f64::from(size) / f64::from(MM)))
        });
        let is_here = |h: &(Pt, NetId, [usize; 2], f64)| holds(h.1) && area.contains(h.0);
        Holes(vias.chain(pads).filter(is_here).collect())
    }

    /// The nearest hole of a net.
    fn near(&self, at: Pt, net: NetId) -> Option<&(Pt, NetId, [usize; 2], f64)> {
        let far = |h: &&(Pt, NetId, [usize; 2], f64)| h.0.distance(at);
        let near = self.0.iter().filter(|h| h.1 == net).min_by(|a, b| far(a).total_cmp(&far(b)))?;
        (near.0.distance(at) <= REACH * f64::from(MM)).then_some(near)
    }
}

struct Ground<'a> {
    advisor: &'a Advisor,
    board: &'a Board,
    grid: Grid,
    sheets: &'a [Sheet],
    holes: Holes,
}

impl Ground<'_> {
    /// Where the copper of a net begins for something that is soldered to a pad, with how far that is.
    fn begins(&self, pad: PadRef) -> Option<((usize, usize), f64)> {
        let p = &self.board.footprints[pad.part as usize].pads[pad.pad as usize];
        let far = |at: Pt| p.position.distance(at) / f64::from(MM);
        let own = self.sheets.iter().position(|s| p.layers.contains(s.layer));
        let direct = own.and_then(|s| Some((s, self.sheets[s].near(&self.grid, p.position, Some(p.net), 2)?)));
        if let Some(square) = direct {
            return Some((square, 0.0));
        }
        let (at, net, [first, last], _) = *self.holes.near(p.position, p.net)?;
        let layers = self.advisor.layers();
        let through = self.sheets.iter().enumerate().filter(|(_, s)| layers[first..=last].contains(&s.layer));
        let mut squares = through.filter_map(|(i, s)| Some((i, s.near(&self.grid, at, Some(net), 1)?)));
        Some((squares.next()?, far(at)))
    }

    /// Where the current of a pad goes over between its part and the ground.
    fn end(&self, pad: PadRef, layer: Layer) -> Option<(usize, usize)> {
        let pads = &self.board.footprints[pad.part as usize].pads;
        let at = pads[pad.pad as usize].position;
        let own = pads.iter().enumerate().filter(|(_, p)| self.advisor.roles.kind(p.net) == NetKind::Ground);
        let each = own.filter_map(|(i, p)| {
            let (square, far) = self.begins(PadRef { pad: i as u32, ..pad })?;
            Some((p.position.distance(at) / f64::from(MM) + far, square))
        });
        let nearest = each.min_by(|a, b| a.0.total_cmp(&b.0)).map(|e| e.1);
        // Through the air, if the part has no ground.
        let stack = &self.advisor.lines.stack;
        let below = || {
            let far = |s: usize| (depth(stack, self.sheets[s].layer) - depth(stack, layer)).abs();
            let mut order: Vec<usize> = (0..self.sheets.len()).collect();
            order.sort_by(|&a, &b| far(a).total_cmp(&far(b)));
            order.into_iter().find_map(|s| Some((s, self.sheets[s].near(&self.grid, at, None, 6)?)))
        };
        nearest.or_else(below)
    }

    fn joints(&self, deep: &[f64]) -> Vec<(Joint, Option<u32>)> {
        let layers = self.advisor.layers();
        let mut out = Vec::new();
        for &(at, net, [first, last], drill) in &self.holes.0 {
            let through = self.sheets.iter().enumerate().filter(|(_, s)| layers[first..=last].contains(&s.layer));
            let on: Vec<(usize, usize)> =
                through.filter_map(|(i, s)| Some((i, s.near(&self.grid, at, Some(net), 1)?))).collect();
            for pair in on.windows(2) {
                let own = [deep[pair[0].0], deep[pair[1].0]];
                let coil = between_upright((drill / 2.0).max(0.05), own, own).max(0.01);
                out.push((Joint { ends: [pair[0], pair[1]], at: mm(at), deep: Some(own), coil }, None));
            }
        }
        for (i, part) in self.advisor.roles.parts.iter().enumerate() {
            let f = &self.board.footprints[i];
            let [a, b] = part.pads.as_slice() else { continue };
            if part.kind != Kind::Capacitor || a.net == b.net || f.has_attribute("dnp") {
                continue;
            }
            let pad = |pad: u32| self.begins(PadRef { part: i as u32, pad });
            if let (Some((one, far)), Some((other, also))) = (pad(0), pad(1)) {
                let at = mm(ecad_geom::pt(
                    (f.pads[0].position.x + f.pads[1].position.x) / 2,
                    (f.pads[0].position.y + f.pads[1].position.y) / 2,
                ));
                let coil = CAP.0 + CAP.1 * (far + also);
                out.push((Joint { ends: [one, other], at, deep: None, coil }, Some(i as u32)));
            }
        }
        out
    }
}

impl Back {
    /// Works out one signal: the net, those that small parts join to it, and the other line of a pair.
    pub fn of(advisor: &Advisor, board: &Board, net: NetId) -> Result<Back, Fault> {
        let mut way = Way::of(advisor, board, net, None).ok_or(Fault::NoWay)?;
        let mut ways = Vec::new();
        let partner = way.nets.iter().find_map(|&n| advisor.intent.net(n).partner);
        let between = way.ends.map(|e| e.part);
        if let Some(mut other) = partner.and_then(|n| Way::of(advisor, board, n, Some(between))) {
            if other.ends[0].part != way.ends[0].part {
                (way, other) = (other, way);
            }
            if other.ends[0].part == way.ends[0].part {
                ways.push(other);
            }
        }
        ways.insert(0, way);
        // More of the board only if the way back is not found near the signal.
        match Back::within(advisor, board, &ways, AROUND) {
            Err(Fault::Apart | Fault::NoCopper) => Back::within(advisor, board, &ways, f64::INFINITY),
            other => other,
        }
    }

    fn within(advisor: &Advisor, board: &Board, ways: &[Way], around: f64) -> Result<Back, Fault> {
        let stack = &advisor.lines.stack;
        let points = ways.iter().flat_map(|w| &w.steps).flat_map(|s| match *s {
            Step::Track { from, to, .. } | Step::Part { from, to, .. } => [from, to],
            Step::Hole { at, .. } => [at, at],
        });
        let own = Rect::of(points);
        let whole = ecad_shape::closed::board_area(board, 20_000).area.bounds();
        let far = around.max(0.4 * ways[0].length()).min(2000.0) * f64::from(MM);
        let near = own.grown(far as i32);
        let area = if whole.max.x > whole.min.x {
            let (min, max) = (near.min, near.max);
            Rect {
                min: Pt { x: min.x.max(whole.min.x), y: min.y.max(whole.min.y) },
                max: Pt { x: max.x.min(whole.max.x), y: max.y.min(whole.max.y) },
            }
        } else {
            near
        };
        if area.max.x <= area.min.x || area.max.y <= area.min.y {
            return Err(Fault::NoCopper);
        }
        let grid = Grid::new(area, ACROSS, LEAST);

        let used: Vec<Layer> = ways.iter().flat_map(|w| &w.steps).filter_map(|s| match s {
            Step::Track { layer, .. } => Some(*layer),
            _ => None,
        }).collect();
        let away = |l: Layer| used.iter().map(|&u| (depth(stack, u) - depth(stack, l)).abs()).fold(f64::INFINITY, f64::min);
        let all = advisor.layers().iter().map(|&l| Sheet::of(board, &advisor.roles, l, &grid));
        let mut sheets: Vec<Sheet> = all.filter(|s| s.nets.iter().any(|n| *n != NetId::NONE)).collect();
        sheets.sort_by(|a, b| away(a.layer).total_cmp(&away(b.layer)));
        sheets.truncate(LAYERS);
        sheets.sort_by_key(|s| stack.position(s.layer));
        if sheets.is_empty() {
            return Err(Fault::NoCopper);
        }
        let deep: Vec<f64> = sheets.iter().map(|s| depth(stack, s.layer)).collect();
        let ground = Ground { advisor, board, grid, sheets: &sheets, holes: Holes::of(advisor, board, area) };
        let (joints, parts): (Vec<Joint>, Vec<Option<u32>>) = ground.joints(&deep).into_iter().unzip();
        let copper = Copper::new(grid, &sheets, deep, joints);
        let (flat, upright) = wires(stack, ways);

        let ends = if ways.len() == 1 {
            let layer = |i: usize| if i == 0 { used.first() } else { used.last() }.copied().unwrap_or(Layer::F_CU);
            let end = |i: usize| ground.end(ways[0].ends[i], layer(i)).ok_or(Fault::NoCopper);
            Some([end(0)?, end(1)?])
        } else {
            None
        };
        let mut feeds = Vec::new();
        if let Some([start, end]) = ends {
            let groups = copper.groups();
            let [a, b] = [copper.node(start), copper.node(end)];
            if groups[a as usize] != groups[b as usize] {
                return Err(Fault::Apart);
            }
            // It comes into the copper where the signal ends.
            feeds = vec![(b, 1.0), (a, -1.0)];
        }
        let slow = copper.slow(&feeds);
        let quick = copper.quick(slow.clone(), &flat, &upright);

        // From a track to the copper next to it.
        let to_copper = |layer: Layer| {
            let others = sheets.iter().filter(|s| s.layer != layer).map(|s| (depth(stack, s.layer) - depth(stack, layer)).abs());
            others.fold(f64::INFINITY, f64::min)
        };
        let of_track = |s: &Step| match *s {
            Step::Track { layer, from, to, .. } => {
                Some((from.distance(to) / f64::from(MM), to_copper(layer))).filter(|t| t.1.is_finite())
            }
            _ => None,
        };
        let tracks: Vec<(f64, f64)> = ways[0].steps.iter().filter_map(of_track).collect();
        let least = tracks.iter().map(|t| t.0 * t.1).sum::<f64>();
        let height = least / tracks.iter().map(|t| t.0).sum::<f64>().max(1e-9);
        // Nearly all of it is within three times the height, if nothing is in its way.
        let reach = NEAR.max(3.0 * height);
        let view = View { copper: &copper, ways, ends, wires: &flat, uprights: &upright, parts: &parts, reach };
        Ok(Back {
            grid,
            quick: view.spread(&quick),
            slow: ends.map(|_| view.spread(&slow)),
            reach,
            least,
            ways: ways.to_vec(),
        })
    }

    /// The quick one, or the slow one if there is one.
    pub fn spread(&self, is_slow: bool) -> &Spread {
        self.slow.as_ref().filter(|_| is_slow).unwrap_or(&self.quick)
    }
}

/// All that is needed to say what some currents mean.
struct View<'a> {
    copper: &'a Copper<'a>,
    ways: &'a [Way],
    ends: Option<[(usize, usize); 2]>,
    wires: &'a [Wire],
    uprights: &'a [Upright],
    parts: &'a [Option<u32>],
    reach: f64,
}

impl View<'_> {
    fn place(&self, (sheet, square): (usize, usize)) -> [f64; 3] {
        let wide = self.copper.grid.count[0];
        let [x, y] = mm(self.copper.grid.at([(square % wide) as f64, (square / wide) as f64]));
        [x, y, self.copper.deep[sheet]]
    }

    fn spread(&self, amps: &Amps) -> Spread {
        let (copper, wide) = (self.copper, self.copper.grid.count[0]);
        let step = copper.step();
        let flat = |(sheet, all): (&Sheet, &Vec<crate::wave::C>)| {
            let one = |i: usize| {
                let left = if i % wide > 0 { all[i - 1].re } else { 0.0 };
                let above = if i >= wide { all[i - wide].im } else { 0.0 };
                [(all[i].re + left) / 2.0 / step, (all[i].im + above) / 2.0 / step].map(|v| v as f32)
            };
            Flat { layer: sheet.layer, nets: sheet.nets.clone(), flow: (0..all.len()).map(one).collect() }
        };
        let flats: Vec<Flat> = copper.sheets.iter().zip(&amps.flat).map(flat).collect();
        let jump = |((j, &amps), &part): ((&Joint, &f64), &Option<u32>)| Jump {
            at: Pt { x: (j.at[0] * f64::from(MM)) as i32, y: (j.at[1] * f64::from(MM)) as i32 },
            from: copper.sheets[j.ends[0].0].layer,
            to: copper.sheets[j.ends[1].0].layer,
            amps,
            part,
        };
        let jumps = copper.joints.iter().zip(&amps.joints).zip(self.parts).map(jump).collect();
        let paths = self.ends.map_or(Vec::new(), |[start, end]| paths(copper, amps, end, start));
        let half = self.half(&paths);
        Spread {
            near: if self.ends.is_some() { self.near(&flats) } else { self.on_the_other(&flats) },
            aside: half.map_or(0.0, |h| h.0),
            worst: half.map(|h| h.1),
            area: self.area(amps),
            flats,
            jumps,
            paths,
        }
    }

    /// How far a place is from the signal in millimetres, and which way that goes there.
    fn from_signal(&self, p: [f64; 2]) -> (f64, [f64; 2]) {
        let (far, along, _) = self.beside(p);
        (far, along)
    }

    /// The same, and how far one has come on the signal there.
    fn beside(&self, p: [f64; 2]) -> (f64, [f64; 2], f64) {
        let mut before = 0.0;
        let one = |w: &Wire| {
            let along = [w.b[0] - w.a[0], w.b[1] - w.a[1]];
            let length = along[0].hypot(along[1]).max(1e-9);
            let from = [p[0] - w.a[0], p[1] - w.a[1]];
            let t = ((from[0] * along[0] + from[1] * along[1]) / (length * length)).clamp(0.0, 1.0);
            let far = (from[0] - t * along[0]).hypot(from[1] - t * along[1]);
            before += length;
            (far, along.map(|v| v / length * w.amps), before - length + t * length)
        };
        let all = self.wires.iter().map(one);
        all.min_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or((f64::INFINITY, [0.0; 2], 0.0))
    }

    /// How far half of the current is away from the signal, where that is most. Each place along the
    /// signal is looked at by itself: on a long way every bit of the current strays somewhere, but
    /// that is no detour as long as the others are near there.
    fn half(&self, paths: &[Vec<Dot>]) -> Option<(f64, Pt)> {
        let length: f64 = self.wires.iter().map(|w| (w.b[0] - w.a[0]).hypot(w.b[1] - w.a[1])).sum();
        let count = ((length / (2.0 * self.copper.step())) as usize).clamp(1, 200);
        let mut places: Vec<Vec<(f64, Pt)>> = vec![Vec::new(); count];
        for path in paths {
            let mut nearest: Vec<Option<(f64, Pt)>> = vec![None; count];
            let mut last: Option<(usize, f64)> = None;
            for d in path {
                let (far, _, along) = self.beside(mm(d.at));
                let n = ((along / length.max(1e-9) * count as f64) as usize).min(count - 1);
                // Inside of a corner it goes past some places at once.
                let (from, far_before) = last.unwrap_or((n, far));
                for slot in &mut nearest[from.min(n)..=from.max(n)] {
                    let far = far.min(far_before);
                    if slot.is_none_or(|s| s.0 > far) {
                        *slot = Some((far, d.at));
                    }
                }
                last = Some((n, far));
            }
            places.iter_mut().zip(nearest).for_each(|(p, n)| p.extend(n));
        }
        let middle = |mut all: Vec<(f64, Pt)>| {
            all.sort_by(|a, b| a.0.total_cmp(&b.0));
            all.get(all.len() / 2).copied()
        };
        places.into_iter().filter_map(middle).max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// The part of the current that comes back near the track, as a mean over its length.
    fn near(&self, flats: &[Flat]) -> f64 {
        let step = self.copper.step();
        let mut sum = 0.0;
        for i in 0..self.copper.grid.len() {
            let all: [f64; 2] = std::array::from_fn(|d| flats.iter().map(|f| f64::from(f.flow[i][d])).sum());
            if all == [0.0; 2] {
                continue;
            }
            let [x, y, _] = self.place((0, i));
            let (far, along) = self.from_signal([x, y]);
            if far <= self.reach {
                sum -= (all[0] * along[0] + all[1] * along[1]) * step * step;
            }
        }
        let length: f64 = self.ways.iter().map(Way::length).sum();
        (sum / length.max(1e-9)).clamp(0.0, 1.0)
    }

    /// The part of the current of a pair that does not come back in the ground.
    fn on_the_other(&self, flats: &[Flat]) -> f64 {
        let step = self.copper.step();
        let mut sum = 0.0;
        for i in 0..self.copper.grid.len() {
            let all: [f64; 2] = std::array::from_fn(|d| flats.iter().map(|f| f64::from(f.flow[i][d])).sum());
            if all != [0.0; 2] {
                let [x, y, _] = self.place((0, i));
                let along = self.from_signal([x, y]).1;
                sum += (all[0] * along[0] + all[1] * along[1]).abs() * step * step;
            }
        }
        let length: f64 = self.ways.iter().map(Way::length).sum();
        // Below each line it flows the other way.
        (1.0 - sum / length.max(1e-9)).clamp(0.0, 1.0)
    }

    /// The area of the loop of all currents, as seen from where it looks largest.
    fn area(&self, amps: &Amps) -> f64 {
        let mut sum = [0.0; 3];
        let mut add = |a: [f64; 3], b: [f64; 3], amps: f64| {
            for d in 0..3 {
                let (u, v) = ((d + 1) % 3, (d + 2) % 3);
                sum[d] += amps * (a[u] * b[v] - a[v] * b[u]) / 2.0;
            }
        };
        self.wires.iter().for_each(|w| add(w.a, w.b, w.amps));
        for &([x, y], [top, bottom], _, down) in self.uprights {
            add([x, y, top], [x, y, bottom], down);
        }
        if let (Some([start, end]), Some(first), Some(last)) = (self.ends, self.wires.first(), self.wires.last()) {
            add(self.place(start), first.a, 1.0);
            add(last.b, self.place(end), 1.0);
        }
        if let Some(second) = self.wires.iter().position(|w| w.amps < 0.0).filter(|&i| i > 0) {
            add(self.wires[second - 1].b, self.wires[self.wires.len() - 1].b, 1.0);
            add(self.wires[second].a, self.wires[0].a, 1.0);
        }
        let wide = self.copper.grid.count[0];
        for (s, all) in amps.flat.iter().enumerate() {
            for (i, c) in all.iter().enumerate() {
                let here = self.place((s, i));
                if c.re != 0.0 {
                    add(here, self.place((s, i + 1)), c.re);
                }
                if c.im != 0.0 {
                    add(here, self.place((s, i + wide)), c.im);
                }
            }
        }
        for (j, &a) in self.copper.joints.iter().zip(&amps.joints) {
            add(self.place(j.ends[0]), self.place(j.ends[1]), a);
        }
        sum.iter().map(|v| v * v).sum::<f64>().sqrt()
    }
}
