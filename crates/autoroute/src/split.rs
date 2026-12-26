//! Makes the two lines of a pair out of the one wide track that was routed for both.

use crate::pairs::{Gate, Link, Pair, STRAIGHT, via_pitch};
use crate::route::{Router, straightened};
use crate::solid::side_to_side;
use crate::task::{SLACK, Task, ViaSize};
use crate::tidy::{self, Tidy, is_octilinear};
use crate::world::{Piece, World};
use ecad_geom::{Angle, Vec2};

/// A track or via of one of the lines.
pub type Lines = [Vec<Piece>; 2];

/// The wide track: the middle between the lines on each layer, and the vias between these parts.
struct Middle<'a> {
    legs: Vec<(usize, Vec<Vec2>)>,
    vias: Vec<(Vec2, bool)>,
    gates: [&'a Gate; 2],
}

/// Joins to a via or the like are looked for in steps of this.
const STEP: f64 = 50_000.0;
/// So far back from it.
const BACK: f64 = 1_500_000.0;
/// Lines that differ by less in length are as good as equal.
const EVEN: f64 = 60_000.0;

/// Why there are no lines for a pair.
#[derive(Clone, Copy, Debug)]
enum Fault {
    /// Its vias do not fit here.
    Vias(Vec2),
    /// Something is too close to it here, on some layers.
    Place(Vec2, u32),
    /// There is no room for the lines at the gate here, on this layer.
    Gate(Vec2, usize),
    Other(&'static str),
}

/// Makes lines of all pairs that were routed, takes the wide tracks off and puts the lines on. Where
/// that does not work, it looks for other ways. Gives the links that worked and what they became.
pub fn split<'a>(router: &mut Router<'a>, tidy: &mut Tidy<'a>, links: &[Link]) -> Vec<(Link, Lines)> {
    const TRIES: usize = 8;
    let mut out = Vec::new();
    let mut left: Vec<&Link> = links.iter().collect();
    for _ in 0..TRIES {
        let mut again = Vec::new();
        for link in left {
            match split_one(router, tidy, links, link) {
                Ok(lines) => {
                    router.set_lines(link.net, &lines);
                    out.push((link.clone(), lines));
                }
                Err(Fault::Other(why)) => router.say(|| format!("pair {:?} cannot be split: {why}", router.task.pairs[link.pair].nets)),
                Err(fault) => again.push((link, fault)),
            }
        }
        if again.is_empty() || router.is_stopped() {
            break;
        }
        left = Vec::new();
        for (link, fault) in again {
            router.say(|| format!("pair {:?} has to go elsewhere: {fault:?}", router.task.pairs[link.pair].nets));
            match fault {
                Fault::Vias(at) => router.route_elsewhere(link.net, at, None),
                Fault::Place(at, layers) => router.route_elsewhere(link.net, at, Some(layers)),
                Fault::Gate(at, layer) => router.close_gate(link.net, layer, at),
                Fault::Other(_) => {}
            }
            tidy.renew(router, link.net);
            tidy::draw(router, tidy, &[link.net]);
            left.push(link);
        }
        // Tracks that are not of pairs only show where there is room so far, and pairs without lines
        // can still move. So where a pair found no other way, they make room for it.
        let lost: Vec<u32> = left.iter().map(|l| l.net).filter(|&n| router.missing_of(n) > 0).collect();
        if !lost.is_empty() && !router.is_stopped() {
            let loose: Vec<u32> = router.nets().into_iter().filter(|&n| out.iter().all(|(l, _): &(Link, Lines)| l.net != n)).collect();
            router.make_room(&loose, &lost);
            loose.iter().for_each(|&n| tidy.renew(router, n));
            tidy::draw(router, tidy, &left.iter().map(|l| l.net).collect::<Vec<_>>());
        }
    }
    out
}

fn split_one(router: &Router<'_>, tidy: &mut Tidy<'_>, links: &[Link], link: &Link) -> Result<Lines, Fault> {
    let task = router.task;
    {
        let pair = &task.pairs[link.pair];
        let middle = middle_of(router, tidy, link.net);
        tidy.take_off(|n| n == link.net);
        // Those of its other links may start at the same pads.
        links.iter().filter(|l| l.pair == link.pair).for_each(|l| tidy.drop_fans(l.net));
        let Some(middle) = middle else {
            return Err(Fault::Other("there is no way for it"));
        };
        let work = Splitter { task, world: &tidy.world, pair };
        // Where they arrive with their sides changed, they do so at one of the vias.
        let swaps: Vec<usize> = if middle.gates[0].side() != middle.gates[1].side() { vec![usize::MAX] } else { (0..middle.vias.len()).collect() };
        let mut lines = Err(Fault::Other("its lines would have to cross"));
        for swap in swaps {
            lines = work.lines(&middle, swap);
            if lines.is_ok() {
                break;
            }
        }
        lines.inspect(|lines| {
            lines.iter().flatten().for_each(|p| {
                tidy.world.add(*p);
            });
        })
    }
}

/// Follows the tracks of a net from its first gate to the second one.
fn middle_of<'a>(router: &'a Router<'_>, tidy: &Tidy<'_>, net: u32) -> Option<Middle<'a>> {
    let route = &router.routes[net as usize];
    let [wire] = &route.wires[..] else { return None };
    let [Some((_, from)), Some((_, to))] = wire.pins else { return None };
    let mut gates = router.gates_of(&route.wires);
    let (Some(first), Some(last)) = (gates.next(), gates.next()) else { return None };
    let gates = [first, last];
    let mut left: Vec<(usize, Vec<Vec2>)> = tidy.strands.iter().filter(|s| s.net == net).map(|s| (s.layer, s.points.clone())).collect();
    let vias: Vec<(Vec2, bool)> = tidy.vias.iter().filter(|v| v.net == net).map(|v| (v.at, v.is_small)).collect();
    let mut legs: Vec<(usize, Vec<Vec2>)> = vec![(gates[0].layer, vec![from.at])];
    let mut used = Vec::new();
    while !left.is_empty() {
        let (layer, points) = legs.last_mut()?;
        let at = points[points.len() - 1];
        let via = vias.iter().find(|v| v.0 == at);
        let next = left.iter().position(|(l, p)| (*l == *layer || via.is_some()) && (p[0] == at || p[p.len() - 1] == at))?;
        let (l, mut more) = left.swap_remove(next);
        if more[0] != at { more.reverse() }
        if l == *layer {
            points.extend_from_slice(&more[1..]);
        } else {
            used.push(*via?);
            legs.push((l, more));
        }
    }
    // It may also start or end with a via.
    if let Some(via) = vias.iter().find(|v| v.0 == to.at).filter(|_| legs[legs.len() - 1].0 != gates[1].layer) {
        used.push(*via);
        legs.push((gates[1].layer, vec![to.at]));
    }
    let (layer, points) = legs.last()?;
    if *layer != gates[1].layer || points[points.len() - 1] != to.at || used.len() != vias.len() {
        return None;
    }
    legs.iter_mut().for_each(|l| l.1 = straightened(std::mem::take(&mut l.1)));
    let last = legs.len() - 1;
    legs.iter().enumerate().all(|(i, l)| l.1.len() > 1 || last > 0 && (i == 0 || i == last)).then_some(Middle { legs, vias: used, gates })
}

fn unit(v: Vec2) -> Vec2 {
    v.scaled(1.0 / v.length().max(1.0))
}

/// To the left of a direction, as [`Gate::side`] counts.
fn left(way: Vec2) -> Vec2 {
    Vec2::new(-way.y, way.x)
}

/// A line beside another one. Ends that are `loose` may move along their side.
fn beside(path: &[Vec2], by: f64, loose: [bool; 2]) -> Option<Vec<Vec2>> {
    let mut ways: Vec<Vec2> = path.windows(2).map(|w| unit(w[1] - w[0])).collect();
    ways.insert(0, ways[0]);
    ways.push(ways[ways.len() - 1]);
    let mut points = path.to_vec();
    // Sides that vanish inside of a bend are left out.
    for _ in 0..path.len() {
        let new: Vec<Vec2> = points.iter().enumerate().map(|(i, &p)| {
            let (a, b) = (left(ways[i]), left(ways[i + 1]));
            let sum = a + b;
            // At a corner, the lines through both sides meet here.
            p + sum.scaled(by / (sum.dot(a)).max(0.05))
        }).collect();
        let turned = (1..points.len()).find(|&i| (new[i] - new[i - 1]).dot(ways[i]) < 0.0);
        let Some(i) = turned else { return Some(new) };
        let last = points.len() - 1;
        if i == 1 && loose[0] && last > 1 {
            points[1] = points[1] + ways[2].scaled((points[0] - points[1]).dot(ways[2]));
            points.remove(0);
            ways.remove(0);
            ways[0] = ways[1];
            continue;
        }
        if i == last && loose[1] && last > 1 {
            let way = ways[last - 1];
            points[last - 1] = points[last - 1] + way.scaled((points[last] - points[last - 1]).dot(way));
            points.pop();
            ways.pop();
            ways[last] = way;
            continue;
        }
        // The sides before and after it meet instead.
        if i == 1 || i == last {
            return None;
        }
        let (a, d, b, e) = (points[i - 2], ways[i - 1], points[i + 1], ways[i + 1]);
        let turn = d.cross(e);
        if turn.abs() < 0.01 {
            return None;
        }
        points[i - 1] = a + d.scaled((b - a).cross(e) / turn);
        points.remove(i);
        ways.remove(i);
    }
    None
}

fn length(p: &[Vec2]) -> f64 {
    p.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

/// How good the legs next to a via are, where the vias are, and both lines of both legs.
type Joint = (f64, [Vec2; 2], [[Vec<Vec2>; 2]; 2]);

struct Splitter<'a> {
    task: &'a Task,
    world: &'a World<'a>,
    pair: &'a Pair,
}

impl Splitter<'_> {
    fn piece(&self, line: usize, layer: usize, half: f64, a: Vec2, b: Vec2) -> Piece {
        Piece { net: self.pair.nets[line], layers: 1 << layer, a, b, half, drill: 0.0 }
    }

    fn fits(&self, line: usize, layer: usize, half: f64, path: &[Vec2]) -> bool {
        path.windows(2).all(|w| self.world.fits(&self.piece(line, layer, half, w[0], w[1])))
    }

    /// The lines change sides at the via with the number `swap`.
    fn lines(&self, m: &Middle<'_>, swap: usize) -> Result<Lines, Fault> {
        let class = &self.task.classes[self.task.nets[self.pair.nets[0] as usize].class];
        let count = m.legs.len();
        // Where the positive line is.
        let sides: Vec<f64> = (0..count).map(|i| if m.gates[0].side() == (i <= swap) { 1.0 } else { -1.0 }).collect();
        let mut paths: [Vec<Vec<Vec2>>; 2] = [Vec::new(), Vec::new()];
        for (i, (layer, points)) in m.legs.iter().enumerate() {
            let (first, last) = (m.gates[0].way, m.gates[1].way.scaled(-1.0));
            // The straight ends of the fans take part, so that corners can reach into them.
            let straight = STRAIGHT * self.pair.pitch(*layer);
            let mut points = points.clone();
            if i == 0 { points.insert(0, points[0] - first.scaled(straight)) }
            if i + 1 == count { points.push(points[points.len() - 1] + last.scaled(straight)) }
            let points = straightened(points);
            for (line, sign) in [(0, sides[i]), (1, -sides[i])] {
                let path = beside(&points, sign * self.pair.pitch(*layer) / 2.0, [i > 0, i + 1 < count]).ok_or(Fault::Place(points[points.len() / 2], 1 << layer))?;
                paths[line].push(path);
            }
        }
        let mut vias: Vec<([Vec2; 2], ViaSize)> = Vec::new();
        for (i, &(at, is_small)) in m.vias.iter().enumerate() {
            let size = class.small_via.filter(|_| is_small).unwrap_or(class.via);
            let places = self.join(&mut paths, i, at, size, [m.legs[i].0, m.legs[i + 1].0]).ok_or(Fault::Vias(at))?;
            vias.push((places, size));
        }
        for path in paths.iter_mut().flatten() {
            *path = straightened(path.iter().map(|p| p.round().vec()).collect());
        }
        for line in 0..2 {
            let ends = [paths[line][0][0], *paths[line][count - 1].last().unwrap()];
            let fans = m.gates.map(|g| *g.fans[line].last().unwrap());
            let off = (fans[0] - ends[0]).length().max((fans[1] - ends[1]).length());
            if off > 10.0 {
                return Err(Fault::Other("it misses its gate"));
            }
            paths[line][0][0] = fans[0];
            *paths[line][count - 1].last_mut().unwrap() = fans[1];
        }
        let halves = |i: usize| self.pair.width[m.legs[i].0] / 2.0;
        if self.pair.is_fast {
            self.make_even(&mut paths, m, &sides, &halves);
        }
        // Tracks in pads next to them may need more room than the pads.
        let at_pads = m.gates.map(|g| {
            let thinnest = class.thinnest[g.layer] / 2.0;
            let halves = [g.half, (g.half + thinnest) / 2.0, thinnest];
            let fits = |&half: &f64| (0..2).all(|line| self.fits(line, g.layer, half, &g.fans[line]));
            halves.into_iter().find(fits).unwrap_or(g.half)
        });
        let mut out: Lines = [Vec::new(), Vec::new()];
        for line in 0..2 {
            for (i, path) in paths[line].iter().enumerate() {
                out[line].extend(path.windows(2).map(|w| self.piece(line, m.legs[i].0, halves(i), w[0], w[1])));
            }
            for (g, half) in m.gates.iter().zip(at_pads) {
                out[line].extend(g.fans[line].windows(2).map(|w| self.piece(line, g.layer, half, w[0], w[1])));
            }
            for (at, size) in &vias {
                let layers = (1u32 << self.task.layers.len()) - 1;
                out[line].push(Piece { net: self.pair.nets[line], layers, a: at[line], b: at[line], half: size.width / 2.0, drill: size.drill });
            }
        }
        let fault = |p: &Piece| {
            let is_in = |g: &&&Gate| g.fans.iter().any(|f| f.windows(2).any(|w| w[0] == p.a && w[1] == p.b));
            match m.gates.iter().find(is_in) {
                Some(g) if p.drill == 0.0 => Fault::Gate(g.at, g.layer),
                _ if p.drill > 0.0 => Fault::Vias(p.a),
                _ => Fault::Place((p.a + p.b).scaled(0.5), p.layers),
            }
        };
        if let Some(p) = out.iter().flatten().find(|p| !self.world.fits(p)) {
            return Err(fault(p));
        }
        match self.too_close(&out) {
            Some(p) => Err(fault(&p)),
            None => Ok(out),
        }
    }

    /// A piece that is closer to the other line than the rules allow.
    fn too_close(&self, lines: &Lines) -> Option<Piece> {
        let class = self.task.nets[self.pair.nets[0] as usize].class;
        let clearance = self.task.between[class][class];
        for a in &lines[0] {
            for b in &lines[1] {
                if a.layers & b.layers == 0 {
                    continue;
                }
                let need = if a.drill > 0.0 && b.drill > 0.0 {
                    clearance.via.max((a.drill + b.drill) / 2.0 + self.task.hole_gap - a.half - b.half)
                } else if a.drill > 0.0 || b.drill > 0.0 {
                    let hole = a.drill.max(b.drill) / 2.0 + self.task.hole_to_copper - a.half.max(b.half);
                    clearance.via.max(hole)
                } else {
                    self.pair.clearance
                };
                let gap = side_to_side(a.a, a.b, b.a, b.b) - a.half - b.half;
                if gap < need - SLACK - 1.0 {
                    return Some(*a);
                }
            }
        }
        None
    }

    /// Finds places for both vias between two legs, and leads the lines there.
    fn join(&self, paths: &mut [Vec<Vec<Vec2>>; 2], i: usize, at: Vec2, size: ViaSize, layers: [usize; 2]) -> Option<[Vec2; 2]> {
        const FEW: usize = 12;
        let class = self.task.nets[self.pair.nets[0] as usize].class;
        let clearance = self.task.between[class][class];
        let pitch = self.pair.pitch(layers[0]).max(self.pair.pitch(layers[1]));
        let apart = via_pitch(size, clearance.via, self.task.hole_gap, pitch);
        let every = (1u32 << self.task.layers.len()) - 1;
        let mut best: Option<Joint> = None;
        // Where the pair turns back, one line has to go around the via of the other one.
        for (is_wide, turn) in [false, true].into_iter().flat_map(|w| (0..16).map(move |t| (w, t))) {
            if is_wide && best.is_some() {
                break;
            }
            let way = Vec2::new(1.0, 0.0).rotated(Angle(22.5 * turn as f64)).scaled(apart / 2.0 + 500.0);
            let places = [(at + way).round().vec(), (at - way).round().vec()];
            let via = |line: usize| Piece { net: self.pair.nets[line], layers: every, a: places[line], b: places[line], half: size.width / 2.0, drill: size.drill };
            if !(0..2).all(|line| self.world.fits(&via(line))) {
                continue;
            }
            // For each of both legs, a way for each line that keeps clear of the other one.
            let mut both: [Option<(f64, [Vec<Vec2>; 2])>; 2] = [None, None];
            for (k, found) in both.iter_mut().enumerate() {
                let layer = layers[k];
                let half = self.pair.width[layer] / 2.0;
                let ways: [Vec<(f64, Vec<Vec2>)>; 2] = [0, 1].map(|line| {
                    let mut path = paths[line][i + k].clone();
                    if k == 1 { path.reverse() }
                    let other = places[1 - line];
                    let radius = half + size.width / 2.0 + clearance.via + 1_000.0;
                    let around = is_wide.then_some((other, radius));
                    let mut ways = leads(&path, places[line], half, around);
                    ways.retain(|w| w.1.windows(2).all(|s| side_to_side(s[0], s[1], other, other) >= half + size.width / 2.0 + clearance.via));
                    let mut good = Vec::new();
                    for w in ways {
                        if self.fits(line, layer, half, &w.1) {
                            good.push(w);
                            if good.len() == FEW {
                                break;
                            }
                        }
                    }
                    good
                });
                for a in &ways[0] {
                    for b in &ways[1] {
                        let cost = a.0 + b.0 + 0.5 * (length(&a.1) - length(&b.1)).abs();
                        let need = 2.0 * half + self.pair.clearance - 1.0;
                        let is_clear = || a.1.windows(2).all(|s| b.1.windows(2).all(|t| side_to_side(s[0], s[1], t[0], t[1]) >= need));
                        if found.as_ref().is_none_or(|f| cost < f.0) && is_clear() {
                            *found = Some((cost, [a.1.clone(), b.1.clone()]));
                        }
                    }
                }
            }
            let [Some(a), Some(b)] = both else { continue };
            let cost = a.0 + b.0;
            if best.as_ref().is_none_or(|b| cost < b.0) {
                best = Some((cost, places, [a.1, b.1]));
            }
        }
        let (_, places, ways) = best?;
        for (k, lines) in ways.into_iter().enumerate() {
            for (line, mut path) in lines.into_iter().enumerate() {
                if k == 1 { path.reverse() }
                paths[line][i + k] = path;
            }
        }
        Some(places)
    }

    /// Adds small detours to the shorter line.
    fn make_even(&self, paths: &mut [Vec<Vec<Vec2>>; 2], m: &Middle<'_>, sides: &[f64], half: &dyn Fn(usize) -> f64) {
        // The highest detour.
        let widest = m.legs.iter().map(|l| self.pair.width[l.0]).fold(0.0, f64::max);
        let highest = (2.5 * widest).max(600_000.0);
        /// What one that is as high as wide and slanted on both sides adds to the length.
        const GAIN: f64 = 2.0 * (std::f64::consts::SQRT_2 - 1.0);
        let long = |paths: &[Vec<Vec<Vec2>>; 2], line: usize| paths[line].iter().map(|p| length(p)).sum::<f64>();
        let fans = |line: usize| m.gates.iter().map(|g| length(&g.fans[line])).sum::<f64>();
        let off = long(paths, 0) + fans(0) - long(paths, 1) - fans(1);
        if off.abs() < EVEN {
            return;
        }
        let line = if off < 0.0 { 0 } else { 1 };
        let sides: Vec<(usize, f64)> = m.legs.iter().map(|l| l.0).zip(sides.iter().copied()).collect();
        let least = (off.abs() / (GAIN * highest)).ceil().max(1.0) as usize;
        // Rather a few high ones than none, if there is no room for all.
        let ways = (least..least + 12).map(|count| (count, off.abs() / (GAIN * count as f64)));
        for (count, high) in ways.chain((1..least).rev().map(|count| (count, highest))) {
            if high < 60_000.0 {
                continue;
            }
            if let Some(new) = self.detours(&paths[line], line, count, high, &sides, half) {
                paths[line] = new;
                return;
            }
        }
    }

    /// Puts some detours of one height into a line, away from the other line.
    fn detours(&self, paths: &[Vec<Vec2>], line: usize, count: usize, high: f64, sides: &[(usize, f64)], half: &dyn Fn(usize) -> f64) -> Option<Vec<Vec<Vec2>>> {
        let mut out = paths.to_vec();
        let mut left_over = count;
        for (i, path) in out.iter_mut().enumerate() {
            let (layer, side) = sides[i];
            let half = half(i);
            let flat = (4.0 * half).max(300_000.0);
            let long = 2.0 * high + flat;
            let side = if line == 0 { side } else { -side };
            let mut new = vec![path[0]];
            for w in path.windows(2) {
                let d = w[1] - w[0];
                let whole = d.length();
                let way = unit(d);
                let out_way = left(way).scaled(side * high);
                // Not right at corners.
                let mut at = flat;
                while left_over > 0 && at + long + flat <= whole {
                    let p = |t: f64| w[0] + way.scaled(t);
                    let bump = [p(at), p(at + high) + out_way, p(at + high + flat) + out_way, p(at + long)].map(|p| p.round().vec());
                    if self.fits(line, layer, half, &bump) {
                        new.extend(bump);
                        left_over -= 1;
                        at += long + flat;
                    } else {
                        at += STEP;
                    }
                }
                new.push(w[1]);
            }
            *path = new;
        }
        (left_over == 0).then_some(out)
    }
}

/// Ways to lead the end of a line to a place next to it, the best first. They may go `around` something
/// round.
fn leads(path: &[Vec2], to: Vec2, half: f64, around: Option<(Vec2, f64)>) -> Vec<(f64, Vec<Vec2>)> {
    let mut out: Vec<(f64, Vec<Vec2>)> = Vec::new();
    let whole = length(path);
    for i in 0..=(BACK.min(0.9 * whole) / STEP) as usize {
        // The line without its last bit.
        let mut back = i as f64 * STEP;
        let mut kept = path.to_vec();
        while kept.len() > 1 {
            let (a, b) = (kept[kept.len() - 2], kept[kept.len() - 1]);
            let long = (b - a).length();
            if long > back {
                *kept.last_mut().unwrap() = b + (a - b).scaled(back / long);
                break;
            }
            back -= long;
            kept.pop();
        }
        if kept.len() < 2 {
            break;
        }
        let from = kept[kept.len() - 1];
        let short = |a: Vec2, b: Vec2| -> Vec<Vec<Vec2>> {
            if is_octilinear(b - a) { vec![vec![b]] } else { crate::tidy::elbows(a, b).into_iter().map(|e| vec![e, b]).collect() }
        };
        let mut ways = short(from, to);
        if let Some((other, radius)) = around {
            // The corners of the octagon around it.
            let far = radius / (std::f64::consts::PI / 8.0).cos();
            let corner = |k: i32| other + Vec2::new(far, 0.0).rotated(Angle(22.5 + 45.0 * k as f64));
            for k in 0..8 {
                for (count, step) in [(0, 1), (1, 1), (1, -1), (2, 1), (2, -1)] {
                    let ring: Vec<Vec2> = (0..=count).map(|c| corner(k + c * step)).collect();
                    for a in short(from, ring[0]) {
                        for b in short(ring[count as usize], to) {
                            ways.push([&a[..], &ring[1..], &b[..]].concat());
                        }
                    }
                }
            }
        }
        for more in ways {
            let mut all = kept.clone();
            all.extend(more);
            let all = straightened(all);
            let bends: f64 = all.windows(3).map(|w| crate::tidy::corner(w[0], w[1], w[2], half)).sum();
            let is_sharp = all.windows(3).any(|w| unit(w[1] - w[0]).dot(unit(w[2] - w[1])) < -0.01);
            if !is_sharp {
                out.push((length(&all) + bends, all));
            }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}
