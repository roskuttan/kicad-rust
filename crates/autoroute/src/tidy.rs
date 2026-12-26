//! Makes tracks out of the steps on the grid: straight and diagonal, as short as they get, and
//! with the exact clearance to everything else.

use crate::current::Planes;
use crate::quiet;
use crate::real::Seen;
use crate::route::{NetRoute, Router, Wire};
use crate::task::{SLACK, Task};
use crate::world::{Handle, Piece, World};
use ecad_connect::Gap;
use ecad_geom::{Angle, Nm, Pt, Rect, Vec2};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A track with corners, between places that do not move.
#[derive(Clone, Debug)]
pub struct Strand {
    pub net: u32,
    /// The wire of the net that it belongs to.
    pub(crate) wire: usize,
    pub layer: usize,
    pub half: f64,
    pub points: Vec<Vec2>,
    pub(crate) handles: Vec<Handle>,
}

#[derive(Clone, Debug)]
pub struct PlacedVia {
    pub net: u32,
    /// Its point on a layer of the grid.
    pub cell: u32,
    pub at: Vec2,
    pub half: f64,
    pub drill: f64,
    pub is_small: bool,
    pub(crate) handle: Option<Handle>,
}

pub struct Tidy<'a> {
    pub(crate) task: &'a Task,
    pub world: World<'a>,
    pub strands: Vec<Strand>,
    pub vias: Vec<PlacedVia>,
    /// What pairs need between their pads and gates, by their nets.
    fans: Vec<(u32, Handle)>,
    /// Where tracks of a net end in a plane.
    plane_ends: Vec<(u32, Vec2)>,
}

const NEARLY: f64 = 2.0;
/// Larger faults are not mended by moving things a bit.
const MOST_MOVED: f64 = 40_000.0;

/// Something that is too close to something else.
#[derive(Clone, Copy, Debug)]
pub struct Fault {
    pub what: What,
    pub piece: Piece,
    pub missing: f64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    /// A strand and which of its sides.
    Side(usize, usize),
    Via(usize),
}

pub(crate) fn is_octilinear(d: Vec2) -> bool {
    let (x, y) = (d.x.abs(), d.y.abs());
    x < NEARLY || y < NEARLY || (x - y).abs() < NEARLY
}

/// What a corner is worth in length, by how far it turns.
pub(crate) fn corner(a: Vec2, b: Vec2, c: Vec2, half: f64) -> f64 {
    let (d, e) = (b - a, c - b);
    let long = d.length() * e.length();
    if long == 0.0 {
        return 0.0;
    }
    let cos = d.dot(e) / long;
    let width = 2.0 * half;
    // 45 degrees, 90, and more.
    if cos > 0.999_999 {
        0.0
    } else if cos > 0.70 {
        0.1 * width
    } else if cos > -0.01 {
        0.5 * width
    } else {
        4.0 * width
    }
}

/// The length of a track, with something added for corners and odd angles.
fn cost(points: &[Vec2], half: f64) -> f64 {
    let sides = points.windows(2).map(|w| {
        let d = w[1] - w[0];
        if is_octilinear(d) { d.length() } else { 1.1 * d.length() + 0.1 * half }
    });
    sides.sum::<f64>() + points.windows(3).map(|w| corner(w[0], w[1], w[2], half)).sum::<f64>()
}

/// Two ways of going from one point to another with at most one corner.
pub(crate) fn elbows(a: Vec2, b: Vec2) -> [Vec2; 2] {
    let d = b - a;
    let diagonal = d.x.abs().min(d.y.abs());
    let step = Vec2::new(diagonal * d.x.signum(), diagonal * d.y.signum());
    [a + step, b - step]
}

/// Makes the final tracks of a routed board. `look` tells which connections are really open with some
/// tracks, and lets the router learn why. Gives them for the final tracks, too, if it was asked.
pub fn finish<'a>(router: &mut Router<'a>, look: impl Fn(&mut Router<'a>, &Tidy<'a>) -> Seen) -> (Tidy<'a>, Option<Vec<Gap>>) {
    const TRIES: usize = 6;
    let expected = router.routes.iter().map(|r| r.missing as usize).sum();
    let mut best: Option<(Seen, Vec<NetRoute>, Tidy<'a>)> = None;
    for _ in 0..TRIES {
        let tidy = finished(router);
        if router.is_stopped() {
            match best {
                None => return (tidy, None),
                Some(_) => break,
            }
        }
        let seen = look(router, &tidy);
        let open = seen.gaps.len();
        router.say(|| format!("{open} connections are really open, {expected} were expected"));
        if best.as_ref().is_none_or(|b| open < b.0.gaps.len()) {
            best = Some((seen, router.routes.clone(), tidy));
        }
        if open <= expected {
            break;
        }
        // Some ways did not fit after all. Now that it knows where, others may be better.
        router.back_to_grid();
        let nets = router.nets();
        router.mend(&nets);
        router.rescue(&nets);
    }
    let (seen, routes, mut tidy) = best.unwrap();
    router.restore(routes);
    let count = seen.bridges.into_iter().filter(|&b| tidy.bridge(b)).count();
    router.say(|| format!("{count} more bridges between pads and planes"));
    (tidy, Some(seen.gaps))
}

/// Draws the tracks of some nets as well as it goes, and those of all others only on the grid.
pub(crate) fn drawn<'a>(router: &mut Router<'a>, nets: &[u32]) -> Tidy<'a> {
    let mut tidy = Tidy::new(router);
    draw(router, &mut tidy, nets);
    tidy
}

/// Makes tracks of the ways of some nets on the grid.
pub(crate) fn draw<'a>(router: &mut Router<'a>, tidy: &mut Tidy<'a>, nets: &[u32]) {
    let board = router.task.bounds.grown(1_000_000);
    let with_planes: Vec<u32> = router.nets().into_iter().filter(|&n| router.has_planes(n) && !nets.contains(&n)).collect();
    tidy.mend();
    let open = count_open(router);
    tidy.shorten_nets(router, nets, &with_planes, open);
    // What lost its way gets another one while there still is room. So do pins of planes that were
    // cut in two.
    for _ in 0..5 {
        let mut lost = guard(router, tidy);
        lost.extend(with_planes.iter().filter(|&&n| router.open(n).iter().any(|o| !o.is_impossible)));
        if lost.is_empty() || router.is_stopped() {
            break;
        }
        router.mend(&lost);
        lost.iter().for_each(|&n| tidy.renew(router, n));
        tidy.mend();
        tidy.run(|n| nets.contains(&n) && lost.contains(&n));
        lost.iter().filter(|n| nets.contains(n)).for_each(|&n| tidy.tell(router, n));
    }
    guard(router, tidy);
    let open = count_open(router);
    tidy.change(router, nets, open, board, "polished", &|t, nets, area| t.polish(nets, area));
}

pub(crate) fn finished<'a>(router: &mut Router<'a>) -> Tidy<'a> {
    let mut tidy = Tidy::new(router);
    tidy.mend();
    let nets = router.nets();
    let (with_planes, others): (Vec<u32>, Vec<u32>) = nets.into_iter().partition(|&n| router.has_planes(n));
    let open = count_open(router);
    tidy.shorten_nets(router, &others, &with_planes, open);
    let mut open = count_open(router);
    for &net in &with_planes {
        tidy.run(|n| n == net);
        tidy.tell(router, net);
        let now = count_open(router);
        if now > open {
            tidy.renew(router, net);
            tidy.mend();
            tidy.tell(router, net);
        } else {
            open = now;
        }
    }
    for _ in 0..5 {
        let lost = guard(router, &mut tidy);
        if lost.is_empty() || router.is_stopped() {
            break;
        }
        router.mend(&lost);
        lost.iter().for_each(|&n| tidy.renew(router, n));
        tidy.mend();
        tidy.run(|n| lost.contains(&n));
        lost.iter().for_each(|&n| tidy.tell(router, n));
    }
    guard(router, &mut tidy);
    let nets: Vec<u32> = router.nets();
    let open = count_open(router);
    let board = router.task.bounds.grown(1_000_000);
    tidy.change(router, &nets, open, board, "polished", &|t, nets, area| t.polish(nets, area));
    let of_task = &router.task.nets;
    let wide: Vec<u32> = nets.iter().copied().filter(|&n| of_task[n as usize].power.is_some() || of_task[n as usize].wished.is_some()).collect();
    let power: Vec<u32> = nets.into_iter().filter(|&n| of_task[n as usize].power.is_some()).collect();
    let open = count_open(router);
    let planes = Planes::new(router, &power);
    tidy.change(router, &wide, open, board, "widened", &|t, nets, area| t.widen(&planes, nets, area));
    let open = count_open(router);
    tidy.change(router, &power, open, board, "given more vias", &|t, nets, area| t.strengthen(&planes, nets, area));
    tidy
}

/// The connections that are open where the copper is now.
fn count_open(router: &mut Router) -> usize {
    let (with_planes, others): (Vec<u32>, Vec<u32>) = router.nets().into_iter().partition(|&n| router.has_planes(n));
    let open = with_planes.iter().map(|&n| router.open(n).iter().filter(|o| !o.is_impossible).count()).sum::<usize>();
    open + others.iter().map(|&n| router.missing_of(n) as usize).sum::<usize>()
}

/// Makes sure that nothing is too close to anything else: thins tracks that still are, or else
/// takes them away. Gives the nets that lost some.
fn guard<'a>(router: &mut Router<'a>, tidy: &mut Tidy<'a>) -> Vec<u32> {
    let mut lost = Vec::new();
    loop {
        let faults = tidy.mend();
        let Some(worst) = faults.iter().max_by(|a, b| a.missing.total_cmp(&b.missing)) else { break };
        let net = worst.piece.net;
        let at_via = |s: &Strand| s.net == net && s.points.contains(&worst.piece.a);
        let strand = match worst.what {
            What::Side(i, _) => Some(i),
            What::Via(_) => tidy.strands.iter().position(at_via),
        };
        let neck = strand.map_or(0.0, |i| router.task.nets[net as usize].neck[tidy.strands[i].layer] / 2.0);
        match strand {
            Some(i) if matches!(worst.what, What::Side(..)) && tidy.strands[i].half > neck => {
                tidy.lift(i);
                tidy.strands[i].half = neck;
                tidy.put(i);
            }
            _ => {
                router.say(|| format!("{:.0} nm are missing for {:?}", worst.missing, worst.piece));
                router.avoid(&worst.piece);
                router.remove(net, strand.map_or(0, |i| tidy.strands[i].wire));
                tidy.renew(router, net);
                lost.push(net);
            }
        }
        tidy.tell(router, net);
    }
    lost.sort_unstable();
    lost.dedup();
    lost
}

impl<'a> Tidy<'a> {
    pub fn new(router: &Router<'a>) -> Tidy<'a> {
        let task = router.task;
        let mut t = Tidy { task, world: World::new(task), strands: Vec::new(), vias: Vec::new(), fans: Vec::new(), plane_ends: Vec::new() };
        (0..router.routes.len()).for_each(|net| t.add(router, net as u32));
        t
    }

    fn add(&mut self, router: &Router<'a>, net: u32) {
        let (strands, vias) = (self.strands.len(), self.vias.len());
        self.take(router, net, &router.routes[net as usize].wires);
        (strands..self.strands.len()).for_each(|i| self.put(i));
        for v in &mut self.vias[vias..] {
            v.handle = Some(self.world.add(via_piece(self.task, v)));
        }
        self.drop_fans(net);
        for g in router.gates_of(&router.routes[net as usize].wires) {
            for (a, b, half) in g.pieces() {
                let piece = Piece { net, layers: 1 << g.layer, a, b, half, drill: 0.0 };
                self.fans.push((net, self.world.add(piece)));
            }
        }
    }

    pub(crate) fn drop_fans(&mut self, net: u32) {
        let world = &mut self.world;
        self.fans.retain(|f| {
            if f.0 == net {
                world.remove(f.1);
            }
            f.0 != net
        });
    }

    /// Adds a track to a plane if it fits.
    fn bridge(&mut self, p: Piece) -> bool {
        if !self.world.fits(&p) {
            return false;
        }
        let layer = p.layers.trailing_zeros() as usize;
        self.strands.push(Strand { net: p.net, wire: usize::MAX, layer, half: p.half, points: vec![p.a, p.b], handles: Vec::new() });
        self.put(self.strands.len() - 1);
        true
    }

    /// Takes a net from the grid again.
    pub fn renew(&mut self, router: &Router<'a>, net: u32) {
        self.take_off(|n| n == net);
        self.add(router, net);
    }

    pub(crate) fn take_off(&mut self, nets: impl Fn(u32) -> bool) {
        for i in 0..self.strands.len() {
            if nets(self.strands[i].net) {
                self.lift(i);
            }
        }
        self.strands.retain(|s| !nets(s.net));
        for v in self.vias.iter_mut().filter(|v| nets(v.net)) {
            v.handle.take().into_iter().for_each(|h| self.world.remove(h));
        }
        self.vias.retain(|v| !nets(v.net));
    }

    /// Tells the router where the copper of a net is now.
    pub fn tell(&self, router: &mut Router<'a>, net: u32) {
        let strands: Vec<&Strand> = self.strands.iter().filter(|s| s.net == net).collect();
        let vias: Vec<&PlacedVia> = self.vias.iter().filter(|v| v.net == net).collect();
        router.set_copper(net, &strands, &vias);
    }

    /// Cuts the wires of a net where others join them.
    fn take(&mut self, router: &Router<'a>, net: u32, wires: &[Wire]) {
        let task = self.task;
        let n = &task.nets[net as usize];
        let Some(class) = task.classes.get(n.class) else { return };
        let sheet = router.maps.grid.sheet;
        let via_maps = router.maps.via_of[n.class];
        let mut count: HashMap<u32, u32> = HashMap::new();
        let mut vias: BTreeMap<u32, (bool, Vec2)> = BTreeMap::new();
        for w in wires {
            w.nodes.iter().for_each(|&i| *count.entry(i).or_default() += 1);
            for (s, &thin) in w.nodes.windows(2).zip(&w.thin).filter(|(s, _)| s[0] as usize / sheet != s[1] as usize / sheet) {
                let at = s[0] as usize % sheet;
                // Where one wire has room for the usual one, the others have it, too.
                if vias.get(&(at as u32)).is_none_or(|v| v.0) {
                    vias.insert(at as u32, (thin, router.maps.via_place(via_maps[thin as usize] as usize, at)));
                }
            }
        }
        self.vias.extend(vias.iter().map(|(&cell, &(is_small, at))| {
            let size = class.small_via.filter(|_| is_small).unwrap_or(class.via);
            PlacedVia { net, cell, at, half: size.width / 2.0, drill: size.drill, is_small, handle: None }
        }));
        // All other tracks that end somewhere without a pin end in planes there.
        let mut ends: BTreeMap<u32, u32> = BTreeMap::new();
        for w in wires {
            for (_, node) in w.pins.iter().zip([w.nodes.first(), w.nodes.last()]).filter(|(p, _)| p.is_none()) {
                node.into_iter().for_each(|&n| *ends.entry(n).or_default() += 1);
            }
        }
        ends.retain(|n, ends| count[n] == *ends && !vias.contains_key(&(n % sheet as u32)));
        self.plane_ends.retain(|e| e.0 != net);
        self.plane_ends.extend(ends.keys().map(|&n| (net, router.maps.place(n as usize / sheet, n as usize % sheet))));
        // A track that ends on a via or runs over one goes to its middle.
        let place = |i: u32| {
            let at = i as usize % sheet;
            vias.get(&(at as u32)).map_or_else(|| router.maps.place(i as usize / sheet, at), |v| v.1)
        };
        let is_joint = |i: u32| count[&i] > 1 || vias.contains_key(&(i % sheet as u32));
        let half = |layer: usize, thin: bool| if thin { n.neck[layer] } else { n.width[layer] } / 2.0;
        for (wire, w) in wires.iter().enumerate() {
            let layer_of = |i: usize| w.nodes[i] as usize / sheet;
            let last = w.nodes.len() - 1;
            // Pieces with a layer and a width, from one end to the other.
            let mut sides: Vec<(usize, f64, Vec2, Vec2, bool)> = Vec::new();
            // A via that stands in the pad needs no track there.
            let has_via = |pin: u32, node: u32, next: u32| {
                node as usize / sheet != next as usize / sheet && task.pins[pin as usize].takes_vias && {
                    let on = task.pins[pin as usize].on(node as usize / sheet);
                    on.is_some_and(|s| s.distance(place(node), 1.0) == 0.0)
                }
            };
            if let Some((p, l)) = w.pins[0] && !has_via(p, w.nodes[0], w.nodes[1]) {
                let thin = w.thin[0] && layer_of(0) == layer_of(1) || l.is_thin;
                sides.push((layer_of(0), half(layer_of(0), thin), l.at, place(w.nodes[0]), is_joint(w.nodes[0])));
            }
            for (k, &thin) in w.thin.iter().enumerate() {
                if layer_of(k) == layer_of(k + 1) {
                    let (a, b) = (w.nodes[k], w.nodes[k + 1]);
                    sides.push((layer_of(k), half(layer_of(k), thin), place(a), place(b), is_joint(b)));
                }
            }
            if let Some((p, l)) = w.pins[1] && !has_via(p, w.nodes[last], w.nodes[last - 1]) {
                let thin = w.thin[last - 1] && layer_of(last) == layer_of(last - 1) || l.is_thin;
                if is_joint(w.nodes[last]) && let Some(s) = sides.last_mut() {
                    s.4 = true;
                }
                sides.push((layer_of(last), half(layer_of(last), thin), place(w.nodes[last]), l.at, true));
            }
            let mut points: Vec<Vec2> = Vec::new();
            for (i, &(layer, half, a, b, ends)) in sides.iter().enumerate() {
                if points.is_empty() {
                    points.push(a);
                }
                points.push(b);
                let next = sides.get(i + 1);
                if ends || next.is_none_or(|n| (n.0, n.1) != (layer, half)) {
                    self.push(net, wire, layer, half, std::mem::take(&mut points));
                }
            }
        }
    }

    fn push(&mut self, net: u32, wire: usize, layer: usize, half: f64, points: Vec<Vec2>) {
        let points = crate::route::straightened(points);
        if points.len() > 1 {
            self.strands.push(Strand { net, wire, layer, half, points, handles: Vec::new() });
        }
    }

    /// Shortens all tracks until that does not help any more.
    pub fn run(&mut self, nets: impl Fn(u32) -> bool) {
        let mut busy: Vec<usize> = (0..self.strands.len()).filter(|&i| nets(self.strands[i].net)).collect();
        for _ in 0..8 {
            busy.retain(|&i| self.shorten(i));
            if busy.is_empty() {
                break;
            }
        }
    }

    /// Pulls nets tight, but leaves out those that would cut planes in two that way.
    fn shorten_nets(&mut self, router: &mut Router<'a>, nets: &[u32], with_planes: &[u32], allowed: usize) {
        let old = router.routes.clone();
        self.run(|n| nets.contains(&n));
        nets.iter().for_each(|&n| self.tell(router, n));
        // Tracks that moved may have cut planes in other places than before.
        let mut open = usize::MAX;
        for _ in 0..5 {
            router.mend(with_planes);
            let now = count_open(router);
            if now <= allowed || now >= open {
                break;
            }
            open = now;
        }
        with_planes.iter().for_each(|&n| self.renew(router, n));
        self.mend();
        with_planes.iter().for_each(|&n| self.tell(router, n));
        let open = count_open(router);
        router.say(|| format!("{} nets pulled tight: {open} open, {allowed} before", nets.len()));
        if open <= allowed || router.is_stopped() {
            return;
        }
        router.restore(old);
        nets.iter().chain(with_planes).for_each(|&n| self.renew(router, n));
        self.mend();
        if nets.len() > 1 {
            let (a, b) = nets.split_at(nets.len() / 2);
            self.shorten_nets(router, a, with_planes, allowed);
            self.shorten_nets(router, b, with_planes, allowed);
        }
    }

    /// Changes the tracks of nets inside of an area, but not those that would cut planes in two that
    /// way.
    fn change(&mut self, router: &mut Router<'a>, nets: &[u32], allowed: usize, area: Rect, how: &str, what: &dyn Fn(&mut Self, &BTreeSet<u32>, Rect)) {
        const SMALL: i64 = 1_000_000;
        if router.is_stopped() {
            return;
        }
        let set: BTreeSet<u32> = nets.iter().copied().collect();
        let strands: Vec<Strand> = self.strands.iter().filter(|s| set.contains(&s.net)).cloned().collect();
        let vias: Vec<PlacedVia> = self.vias.iter().filter(|v| set.contains(&v.net)).cloned().collect();
        what(self, &set, area);
        nets.iter().for_each(|&n| self.tell(router, n));
        let open = count_open(router);
        router.say(|| format!("{} nets {how}: {open} open, {allowed} before", nets.len()));
        if open <= allowed {
            return;
        }
        self.take_off(|n| set.contains(&n));
        for mut s in strands {
            s.handles = add_pieces(&mut self.world, &s);
            self.strands.push(s);
        }
        for mut v in vias {
            v.handle = Some(self.world.add(via_piece(self.task, &v)));
            self.vias.push(v);
        }
        nets.iter().for_each(|&n| self.tell(router, n));
        if nets.len() > 1 {
            let (a, b) = nets.split_at(nets.len() / 2);
            self.change(router, a, allowed, area, how, what);
            self.change(router, b, allowed, area, how, what);
            return;
        }
        // All of the net but for the place where it goes wrong.
        let points = self.strands.iter().filter(|s| s.net == nets[0]).flat_map(|s| s.points.iter().map(|p| p.round()));
        let Rect { min, max } = Rect::of(points.filter(|p| area.contains(*p)));
        let (wide, high) = (max.x as i64 - min.x as i64, max.y as i64 - min.y as i64);
        if wide.max(high) > SMALL {
            let half = |a: Nm, b: Nm| ((a as i64 + b as i64) / 2) as Nm;
            let (end, start) = if wide > high {
                (Pt { x: half(min.x, max.x), ..max }, Pt { x: half(min.x, max.x) + 1, ..min })
            } else {
                (Pt { y: half(min.y, max.y), ..max }, Pt { y: half(min.y, max.y) + 1, ..min })
            };
            self.change(router, nets, allowed, Rect { min, max: end }, how, what);
            self.change(router, nets, allowed, Rect { min: start, max }, how, what);
        }
    }

    /// Pieces that are too close to others, and by how much.
    pub fn faults(&mut self) -> Vec<Fault> {
        let mut out = Vec::new();
        for (i, s) in self.strands.iter().enumerate() {
            for (side, w) in s.points.windows(2).enumerate() {
                let piece = track_piece(s, w[0], w[1]);
                let missing = self.world.missing(&piece, true);
                if missing > SLACK {
                    out.push(Fault { what: What::Side(i, side), piece, missing });
                }
            }
        }
        for i in 0..self.vias.len() {
            let piece = via_piece(self.task, &self.vias[i]);
            // It would find itself.
            if let Some(h) = self.vias[i].handle.take() {
                self.world.remove(h);
            }
            let missing = self.world.missing(&piece, true);
            self.vias[i].handle = Some(self.world.add(piece));
            if missing > SLACK {
                out.push(Fault { what: What::Via(i), piece, missing });
            }
        }
        out
    }

    /// Moves things by a few micrometres to where they fit. Gives the faults that are left.
    pub fn mend(&mut self) -> Vec<Fault> {
        for _ in 0..8 {
            let faults = self.faults();
            if faults.is_empty() {
                break;
            }
            let mut changed = false;
            for f in faults {
                if f.missing > MOST_MOVED {
                    continue;
                }
                changed |= match f.what {
                    What::Via(i) => self.move_joint(f.piece.net, self.vias[i].at, f.missing),
                    What::Side(i, side) => {
                        let Some(&[a, b]) = self.strands[i].points.get(side..side + 2) else { continue };
                        let last = self.strands[i].points.len() - 2;
                        self.push_side(i, side, f.missing)
                            || self.bend(i, side, f.missing)
                            || side == 0 && self.move_joint(f.piece.net, a, f.missing)
                            || side == last && self.move_joint(f.piece.net, b, f.missing)
                    }
                };
            }
            if !changed {
                break;
            }
        }
        self.faults()
    }

    pub(crate) fn lift(&mut self, i: usize) {
        for h in std::mem::take(&mut self.strands[i].handles) {
            self.world.remove(h);
        }
    }

    pub(crate) fn put(&mut self, i: usize) {
        self.strands[i].handles = add_pieces(&mut self.world, &self.strands[i]);
    }

    /// Moves a side of a track by a bit across its direction.
    fn push_side(&mut self, i: usize, side: usize, missing: f64) -> bool {
        self.lift(i);
        let s = &self.strands[i];
        let p = &s.points;
        let mut found = None;
        let (a, b) = (p[side], p[side + 1]);
        let long = (b - a).length();
        if long > 1.0 {
            let across = Vec2::new(a.y - b.y, b.x - a.x).scaled(1.0 / long);
            'found: for more in [1.05, 1.5, 2.5] {
                for by in [missing * more + 100.0, -missing * more - 100.0] {
                    let off = across.scaled(by);
                    let mut new = p.clone();
                    // The ends of tracks stay, with a small step next to them.
                    if side + 2 < p.len() { new[side + 1] = b + off } else { new.insert(side + 1, b + off + (a - b).scaled(by.abs() / long)) }
                    if side > 0 { new[side] = a + off } else { new.insert(1, a + off + (b - a).scaled(by.abs() / long)) }
                    if self.fits(s, &new) {
                        found = Some(new);
                        break 'found;
                    }
                }
            }
        }
        let is_better = found.is_some();
        if let Some(new) = found {
            self.strands[i].points = new;
        }
        self.put(i);
        is_better
    }

    /// Leads a side of a track around something round that it is a bit too close to. Each time the
    /// fault gets about four times smaller.
    fn bend(&mut self, i: usize, side: usize, missing: f64) -> bool {
        self.lift(i);
        let s = &self.strands[i];
        let (a, b) = (s.points[side], s.points[side + 1]);
        let mut found = None;
        if let Some((at, away)) = self.world.worst_place(&track_piece(s, a, b))
            && (at - a).length().min((at - b).length()) > 1_000.0
        {
            found = [1.02, 1.5].iter().map(|more| at + away.scaled(missing * more + 50.0)).find(|&at| {
                let off = |a: Vec2, b: Vec2| self.world.missing(&track_piece(s, a, b), true);
                off(a, at).max(off(at, b)) < missing * 0.6
            });
        }
        if let Some(at) = found {
            self.strands[i].points.insert(side + 1, at);
        }
        self.put(i);
        found.is_some()
    }

    pub(crate) fn is_plane_end(&self, net: u32, at: Vec2) -> bool {
        self.plane_ends.contains(&(net, at))
    }

    /// Moves a place where tracks of a net end, and the via there.
    fn move_joint(&mut self, net: u32, at: Vec2, missing: f64) -> bool {
        let ends = |s: &Strand| [s.points[0] == at, s.points[s.points.len() - 1] == at];
        let strands: Vec<usize> = (0..self.strands.len()).filter(|&i| self.strands[i].net == net && ends(&self.strands[i]) != [false; 2]).collect();
        let vias: Vec<usize> = (0..self.vias.len()).filter(|&i| self.vias[i].net == net && self.vias[i].at == at).collect();
        strands.iter().for_each(|&i| self.lift(i));
        for &i in &vias {
            self.vias[i].handle.take().into_iter().for_each(|h| self.world.remove(h));
        }
        let old: Vec<Strand> = strands.iter().map(|&i| self.strands[i].clone()).collect();
        let pads = if vias.is_empty() { Vec::new() } else { self.pads_with_via(net, at) };
        let mut done = false;
        'found: for more in [1.05, 1.5, 2.5] {
            for turn in 0..16 {
                let way = Vec2::new(1.0, 0.0).rotated(Angle(22.5 * turn as f64));
                let to = at + way.scaled(missing * more + 100.0);
                if pads.iter().any(|&(l, p)| self.task.pins[p as usize].on(l).is_some_and(|s| s.distance(to, 1.0) > 0.0)) {
                    continue;
                }
                for (&i, old) in strands.iter().zip(&old) {
                    let [first, last] = ends(old);
                    let points = &mut self.strands[i].points;
                    points.clone_from(&old.points);
                    let n = points.len() - 1;
                    points[0] = if first { to } else { points[0] };
                    points[n] = if last { to } else { points[n] };
                }
                let vias_fit = vias.iter().all(|&i| {
                    let v = PlacedVia { at: to, ..self.vias[i].clone() };
                    self.world.fits(&via_piece(self.task, &v))
                });
                if vias_fit && strands.iter().all(|&i| self.fits(&self.strands[i], &self.strands[i].points)) {
                    vias.iter().for_each(|&i| self.vias[i].at = to);
                    self.plane_ends.iter_mut().filter(|e| e.0 == net && e.1 == at).for_each(|e| e.1 = to);
                    done = true;
                    break 'found;
                }
            }
        }
        if !done {
            for (&i, old) in strands.iter().zip(old) {
                self.strands[i] = old;
            }
        }
        strands.iter().for_each(|&i| self.put(i));
        for &i in &vias {
            self.vias[i].handle = Some(self.world.add(via_piece(self.task, &self.vias[i])));
        }
        done
    }

    fn shorten(&mut self, i: usize) -> bool {
        let mut s = self.strands[i].clone();
        for h in s.handles.drain(..) {
            self.world.remove(h);
        }
        let before = s.points.clone();
        // What does not fit yet may stay, but nothing new that does not fit is added.
        for _ in 0..20 {
            let cut = self.cut_corners(&mut s);
            let slid = self.slide_sides(&mut s);
            if !cut && !slid {
                break;
            }
        }
        s.handles = add_pieces(&mut self.world, &s);
        let changed = s.points != before;
        self.strands[i] = s;
        changed
    }

    pub(crate) fn fits(&self, s: &Strand, points: &[Vec2]) -> bool {
        points.windows(2).all(|w| w[0] == w[1] || self.world.fits(&track_piece(s, w[0], w[1])))
    }

    /// What a part of a track costs.
    fn full_cost(&self, s: &Strand, points: &[Vec2]) -> f64 {
        cost(points, s.half) + quiet::price(self.task, s.net, points)
    }

    /// Replaces parts of a track by ones with one corner.
    fn cut_corners(&self, s: &mut Strand) -> bool {
        let mut changed = false;
        let mut i = 0;
        while i + 1 < s.points.len() {
            let mut j = s.points.len() - 1;
            while j > i {
                let (a, b) = (s.points[i], s.points[j]);
                // Corners next to the part count as well.
                let from = i.saturating_sub(1);
                let to = (j + 2).min(s.points.len());
                let old = self.full_cost(s, &s.points[from..to]);
                let was_bad = !self.fits(s, &s.points[i..=j]);
                let mut best: Option<(f64, Vec<Vec2>)> = None;
                for elbow in elbows(a, b) {
                    let mut middle = vec![a];
                    if (elbow - a).length() > 1.0 && (elbow - b).length() > 1.0 {
                        middle.push(elbow);
                    }
                    middle.push(b);
                    let mut all = s.points[from..i].to_vec();
                    all.extend_from_slice(&middle);
                    all.extend_from_slice(&s.points[j + 1..to]);
                    let new = self.full_cost(s, &all);
                    if (new < old - 1.0 || was_bad) && best.as_ref().is_none_or(|b| new < b.0) && self.fits(s, &middle) {
                        best = Some((new, middle));
                    }
                }
                if let Some((_, middle)) = best {
                    s.points.splice(i..=j, middle);
                    s.points = crate::route::straightened(std::mem::take(&mut s.points));
                    changed = true;
                    j = s.points.len();
                    if i + 1 >= j {
                        break;
                    }
                }
                j -= 1;
            }
            i += 1;
        }
        changed
    }

    /// Moves sides of a track sideways as far as that makes it shorter.
    fn slide_sides(&self, s: &mut Strand) -> bool {
        let mut changed = false;
        let mut k = 0;
        while k + 3 < s.points.len() {
            let [a, b, c, d] = [s.points[k], s.points[k + 1], s.points[k + 2], s.points[k + 3]];
            k += 1;
            let side = c - b;
            let long = side.length();
            if long < 1.0 {
                continue;
            }
            let across = Vec2::new(-side.y, side.x).scaled(1.0 / long);
            let (up, down) = ((a - b).dot(across), (d - c).dot(across));
            // Both neighbours must lie on the same side, or moving only shifts length around.
            if up * down <= 0.0 {
                continue;
            }
            let far = up.abs().min(down.abs());
            let moved = |by: f64| {
                let b = b + (a - b).scaled(by / up.abs());
                let c = c + (d - c).scaled(by / down.abs());
                [a, b, c, d]
            };
            let from = (k - 1).saturating_sub(1);
            let to = (k + 4).min(s.points.len());
            let whole = |four: [Vec2; 4]| {
                let mut all = s.points[from..k - 1].to_vec();
                all.extend(four);
                all.extend_from_slice(&s.points[k + 3..to]);
                crate::route::straightened(all)
            };
            let old = self.full_cost(s, &s.points[from..to]);
            let mut good = 0.0;
            let works = |by: f64| {
                let four = moved(by);
                let turns_back = (four[2] - four[1]).dot(side) < 0.0;
                !turns_back && self.fits(s, &four)
            };
            if works(far) {
                good = far;
            } else {
                let (mut low, mut high) = (0.0, far);
                while high - low > 2_000.0 {
                    let middle = (low + high) / 2.0;
                    if works(middle) {
                        low = middle;
                        good = middle;
                    } else {
                        high = middle;
                    }
                }
            }
            if good < 1_000.0 && good < far {
                continue;
            }
            let four = moved(good);
            if self.full_cost(s, &whole(four)) < old - 10.0 {
                s.points.splice(k - 1..k + 3, four);
                s.points = crate::route::straightened(std::mem::take(&mut s.points));
                changed = true;
                k = k.saturating_sub(2);
            }
        }
        changed
    }
}

pub(crate) fn track_piece(s: &Strand, a: Vec2, b: Vec2) -> Piece {
    Piece { net: s.net, layers: 1 << s.layer, a, b, half: s.half, drill: 0.0 }
}

pub(crate) fn via_piece(task: &Task, v: &PlacedVia) -> Piece {
    let layers = (1u32 << task.layers.len()) - 1;
    Piece { net: v.net, layers, a: v.at, b: v.at, half: v.half, drill: v.drill }
}

fn add_pieces(world: &mut World<'_>, s: &Strand) -> Vec<Handle> {
    s.points.windows(2).map(|w| world.add(track_piece(s, w[0], w[1]))).collect()
}
