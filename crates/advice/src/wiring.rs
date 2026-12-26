//! The copper of a signal as an electric circuit is made of it: stretches of track with what is
//! around them, holes, and pads.

use crate::Advisor;
use crate::around::{self, Around, at_place};
use crate::impedance::snap;
use crate::mm;
use crate::run::{Run, part, points, runs};
use crate::sheet::between;
use crate::picture::Hole;
use ecad_board::{Board, Layer, NetId, Unconnected};
use ecad_geom::{MM, Nm, Pt};
use ecad_roles::{NetKind, PadRef};
use ecad_signal::Place;
use ecad_signal::hole::AtLayer;
use std::collections::HashMap;

/// Some copper of one net on one layer that is at one place, for all that a signal can tell.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spot {
    pub net: NetId,
    /// Counted from the front.
    pub layer: usize,
    pub at: Pt,
}

/// A straight piece of one track, or of the two of a pair side by side.
#[derive(Clone, PartialEq, Debug)]
pub struct Stretch {
    pub place: Place,
    /// The widths of the tracks with the gap between them.
    pub sizes: Vec<Nm>,
    /// Where each track begins and ends, by places in [`Wiring::spots`].
    pub ends: Vec<[usize; 2]>,
    /// The same as points on the board.
    pub points: Vec<[Pt; 2]>,
    /// In millimetres.
    pub length: f64,
    /// What a gap in the plane adds to it, in nanohenries.
    pub detour: f64,
}

/// A plated hole, of a via or a pad.
#[derive(Clone, PartialEq, Debug)]
pub struct Barrel {
    pub net: NetId,
    pub at: Pt,
    /// The layers it goes from and to, counted from the front.
    pub layers: [usize; 2],
    /// Its copper on layers with tracks or pads: the layer, and the place in [`Wiring::spots`].
    pub taps: Vec<(usize, usize)>,
    /// The finished hole, in millimetres.
    pub drill: f64,
    /// Its pad and the opening in the plane, on each layer it goes through.
    pub on: Vec<AtLayer>,
    /// The holes near it that carry the current back: how far to the side in millimetres, and their
    /// drills.
    pub back: Vec<([f64; 2], f64)>,
    /// The hole of the other line of its pair, if they go together.
    pub partner: Option<[f64; 2]>,
}

/// A pad that a part is soldered to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Joint {
    pub pad: PadRef,
    pub net: NetId,
    pub spot: usize,
    /// In millimetres.
    pub size: [f64; 2],
    /// From the pad to the chip inside, in millimetres, if the footprint tells.
    pub inside: f64,
}

#[derive(Clone, Default, Debug)]
pub struct Wiring {
    pub spots: Vec<Spot>,
    pub stretches: Vec<Stretch>,
    pub barrels: Vec<Barrel>,
    pub joints: Vec<Joint>,
}

/// Shorter stretches than this are not worth a cut, in nanometres.
const LEAST: f64 = 20_000.0;
/// Longer ones are cut, so that a signal is about the same all along, in nanometres.
const MOST: f64 = 1_500_000.0;
/// Two tracks at a smaller angle count as side by side: the sine of 3 degrees.
const ASKEW: f64 = 0.052;
/// A path without a plane counts as one of its own if it is at least this long, in millimetres.
const WHILE: f64 = 2.0;
/// How far the hole that carries the current back may be, in millimetres.
const BACK: f64 = 10.0;
/// More of them than this change nothing.
const BACKS: usize = 6;
/// How far around a hole a plane is looked for, in millimetres.
const PLANE: f64 = 1.5;
/// How far the two holes of a pair may be apart, in millimetres.
const TOGETHER: f64 = 3.0;

struct Segment {
    net: NetId,
    layer: usize,
    a: Pt,
    b: Pt,
    width: Nm,
    run: usize,
    /// Which part of it is side by side with another one: from, to, that other one, and from and to
    /// on it.
    coupled: Vec<(f64, f64, usize, f64, f64)>,
    /// Where others need it to be cut.
    cuts: Vec<f64>,
}

impl Segment {
    fn length(&self) -> f64 {
        self.a.distance(self.b)
    }

    fn along(&self) -> (f64, f64) {
        let length = self.length().max(1.0);
        (f64::from(self.b.x - self.a.x) / length, f64::from(self.b.y - self.a.y) / length)
    }

    /// How far along and how far aside a point is.
    fn place(&self, p: Pt) -> (f64, f64) {
        let (x, y) = self.along();
        let (dx, dy) = (f64::from(p.x - self.a.x), f64::from(p.y - self.a.y));
        (dx * x + dy * y, dx * y - dy * x)
    }

    fn at(&self, along: f64) -> Pt {
        between(self.a, self.b, along / self.length().max(1.0))
    }
}

/// Points that belong together, by the first of them.
struct Joined(Vec<usize>);

impl Joined {
    fn first(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.first(a), self.first(b));
        self.0[a.max(b)] = a.min(b);
    }
}

#[derive(Default)]
struct Spots {
    all: Vec<Spot>,
    known: HashMap<(NetId, usize, Pt), usize>,
}

impl Spots {
    fn at(&mut self, net: NetId, layer: usize, at: Pt) -> usize {
        // Places that are worked out twice may differ a little.
        const SAME: Nm = 2000;
        let cell = |p: Pt| Pt { x: p.x.div_euclid(SAME), y: p.y.div_euclid(SAME) };
        let here = cell(at);
        for (x, y) in (-1..=1).flat_map(|x| (-1..=1).map(move |y| (x, y))) {
            let known = self.known.get(&(net, layer, Pt { x: here.x + x, y: here.y + y }));
            if let Some(&i) = known.filter(|&&i| self.all[i].at.distance(at) <= 1.5 * f64::from(SAME)) {
                return i;
            }
        }
        self.all.push(Spot { net, layer, at });
        self.known.insert((net, layer, here), self.all.len() - 1);
        self.all.len() - 1
    }
}

impl Advisor {
    /// The copper layers of the board, from the front to the back.
    pub fn layers(&self) -> &[Layer] {
        &self.picture.layers
    }

    /// Whether there is an area of ground or supply at a place of a layer.
    pub fn is_filled(&self, layer: usize, at: Pt) -> bool {
        self.picture.sheets[layer].net_at(at).is_some()
    }

    /// The copper of some nets. The two lines of a pair are put together where they run side by
    /// side. `board` is the one that this was made for.
    pub fn wiring(&self, board: &Board, nets: &[NetId]) -> Wiring {
        let mut segments: Vec<Segment> = Vec::new();
        let mut places: Vec<(Run, Option<Around>)> = Vec::new();
        for &net in nets {
            let tracks = &self.picture.tracks[net.0 as usize];
            for run in runs(tracks) {
                let pieces = self.pieces(&run);
                let first = places.len();
                for &(from, to) in &pieces {
                    let points = if pieces.len() == 1 { run.points.clone() } else { part(&run.points, from, to) };
                    let piece = Run { points, length: to - from, ..run.clone() };
                    let around = Around::of(&self.picture, &self.lines.stack, &piece);
                    places.push((piece, around));
                }
                let of: HashMap<_, _> = tracks.iter().map(|t| (t.node, t)).collect();
                let Some(layer) = self.picture.place(run.layer) else { continue };
                // The tracks follow each other as the points of the run do.
                let mut here = run.points[0];
                let mut done = 0.0;
                for t in run.tracks.iter().filter_map(|t| of.get(t)) {
                    let mut way = points(t);
                    if way[0] != here {
                        way.reverse();
                    }
                    here = way[way.len() - 1];
                    for p in way.windows(2).filter(|p| p[0] != p[1]) {
                        let length = mm(p[0], p[1]);
                        for (i, &(from, to)) in pieces.iter().enumerate() {
                            let (a, b) = ((from - done).max(0.0), (to - done).min(length));
                            if b - a < 1e-3 && pieces.len() > 1 {
                                continue;
                            }
                            segments.push(Segment {
                                net,
                                layer,
                                a: if a <= 0.0 { p[0] } else { between(p[0], p[1], a / length) },
                                b: if b >= length { p[1] } else { between(p[0], p[1], b / length) },
                                width: t.width,
                                run: first + i,
                                coupled: Vec::new(),
                                cuts: Vec::new(),
                            });
                        }
                        done += length;
                    }
                }
            }
        }
        let mut spots = Spots::default();
        let barrels = self.barrels(board, nets);
        self.cut_where_joined(board, nets, &barrels, &mut segments);
        for (i, &p) in nets.iter().enumerate() {
            let partner = self.intent.net(p).partner;
            if let Some(n) = partner.filter(|n| nets[i + 1..].contains(n)) {
                put_together(&mut segments, p, n);
            }
        }
        let mut wiring = Wiring::default();
        for i in 0..segments.len() {
            self.add_stretches(i, &segments, &places, &mut spots, &mut wiring.stretches);
        }
        let mut joined = Joined((0..spots.all.len()).collect());
        self.add_barrels(barrels, &mut spots, &mut joined, &mut wiring);
        self.add_joints(board, nets, &mut spots, &mut joined, &mut wiring);
        // What is joined becomes one.
        joined.0.extend(joined.0.len()..spots.all.len());
        let firsts: Vec<usize> = (0..spots.all.len()).map(|i| joined.first(i)).collect();
        let mut number = HashMap::new();
        for &f in &firsts {
            let next = number.len();
            number.entry(f).or_insert(next);
        }
        let new = |i: usize| number[&firsts[i]];
        wiring.spots = vec![Spot { net: NetId::NONE, layer: 0, at: Pt { x: 0, y: 0 } }; number.len()];
        number.iter().for_each(|(&f, &n)| wiring.spots[n] = spots.all[f]);
        for s in &mut wiring.stretches {
            s.ends.iter_mut().for_each(|e| *e = e.map(new));
        }
        wiring.stretches.retain(|s| s.ends.iter().any(|e| e[0] != e[1]));
        wiring.barrels.iter_mut().flat_map(|b| &mut b.taps).for_each(|t| t.1 = new(t.1));
        wiring.joints.iter_mut().for_each(|j| j.spot = new(j.spot));
        wiring
    }

    /// Where a path has a plane over or under it, and where it has none for a while: from and to, in
    /// millimetres along it. One piece if it is the same all the way.
    fn pieces(&self, run: &Run) -> Vec<(f64, f64)> {
        let whole = vec![(0.0, run.length)];
        let Some(layer) = self.picture.place(run.layer) else { return whole };
        if run.length < WHILE {
            return whole;
        }
        let count = (run.length / 0.1).ceil() as usize;
        let each = run.length / count as f64;
        let has_plane = |i: usize| {
            let at = at_place(&run.points, (i as f64 + 0.5) * each);
            let filled = |p: Pt| (0..self.picture.layers.len()).any(|l| l != layer && self.is_filled(l, p));
            at.is_some_and(|(p, _)| filled(p))
        };
        let mut pieces: Vec<(f64, f64, bool)> = Vec::new();
        for i in 0..count {
            let (from, to, has) = (i as f64 * each, (i + 1) as f64 * each, has_plane(i));
            match pieces.last_mut() {
                Some(last) if last.2 == has => last.1 = to,
                _ => pieces.push((from, to, has)),
            }
        }
        // Short ones are gaps in the plane, or bridges between two of them.
        while pieces.len() > 1 {
            let length = |p: &(f64, f64, bool)| p.1 - p.0;
            let short = (0..pieces.len()).min_by(|&a, &b| length(&pieces[a]).total_cmp(&length(&pieces[b])));
            let Some(i) = short.filter(|&i| length(&pieces[i]) < WHILE) else { break };
            let gone = pieces.remove(i);
            if i > 0 {
                pieces[i - 1].1 = gone.1;
            } else {
                pieces[0].0 = gone.0;
            }
            pieces.dedup_by(|b, a| {
                let is_same = a.2 == b.2;
                a.1 = if is_same { b.1 } else { a.1 };
                is_same
            });
        }
        pieces.into_iter().map(|p| (p.0, p.1)).collect()
    }

    /// The holes of some nets, without what they are joined to.
    fn barrels(&self, board: &Board, nets: &[NetId]) -> Vec<Barrel> {
        let to_mm = |nm: Nm| f64::from(nm) / f64::from(MM);
        let mut all = Vec::new();
        let is_back = |net: NetId| self.roles.kind(net) == NetKind::Ground;
        let mut add = |net: NetId, at: Pt, layers: [usize; 2], drill: Nm, on: Vec<AtLayer>| {
            let aside = |p: Pt| [to_mm(p.x - at.x), to_mm(p.y - at.y)];
            let mut back: Vec<(f64, Pt, Nm)> = Vec::new();
            let mut reach = BACK;
            while back.len() < BACKS {
                let is_new = |h: &Hole| is_back(h.net) && h.at != at && back.iter().all(|b| b.1 != h.at);
                let Some((far, hole)) = self.picture.holes.nearest(at, reach, |h| h.at, is_new) else { break };
                back.push((far, hole.at, hole.drill));
                // Those much farther away than the nearest one carry next to nothing.
                reach = back[0].0 * 2.5;
            }
            let partner = self.intent.net(net).partner;
            let of_partner = |h: &Hole| Some(h.net) == partner;
            let partner = self.picture.holes.nearest(at, TOGETHER, |h| h.at, of_partner);
            all.push(Barrel {
                net,
                at,
                layers,
                taps: Vec::new(),
                drill: to_mm(drill),
                on,
                back: back.into_iter().map(|b| (aside(b.1), to_mm(b.2))).collect(),
                partner: partner.map(|n| aside(n.1.at)),
            });
        };
        for v in board.vias.iter().filter(|v| nets.contains(&v.net)) {
            if let Some(hole) = self.picture.via(v) {
                let ends = [hole.first, hole.last];
                let on = (hole.first..=hole.last).map(|l| {
                    let ring = v.size_on(self.picture.layers[l]);
                    self.at_layer(v.net, v.position, l, v.drill, ring, &v.unconnected, ends.contains(&l))
                });
                add(v.net, v.position, ends, v.drill, on.collect());
            }
        }
        let last = self.picture.layers.len().saturating_sub(1);
        for p in board.footprints.iter().flat_map(|f| &f.pads).filter(|p| nets.contains(&p.net)) {
            if let Some(drill) = p.drill.filter(|_| p.layers.contains(Layer::F_CU) && p.layers.contains(Layer::B_CU)) {
                let wide = drill.size.x.min(drill.size.y);
                let on = (0..=last).map(|l| {
                    let size = p.stack.on(self.picture.layers[l]).size;
                    let is_end = l == 0 || l == last;
                    self.at_layer(p.net, p.position, l, wide, size.x.min(size.y), &p.unconnected, is_end)
                });
                add(p.net, p.position, [0, last], wide, on.collect());
            }
        }
        all
    }

    /// What a hole has around it on one layer.
    #[expect(clippy::too_many_arguments, reason = "a via and a pad have the same things under other names")]
    fn at_layer(
        &self,
        net: NetId,
        at: Pt,
        layer: usize,
        drill: Nm,
        ring: Nm,
        unconnected: &Unconnected,
        is_end: bool,
    ) -> AtLayer {
        let to_mm = |nm: f64| nm / f64::from(MM);
        let is_joined = || {
            let mut pieces = self.picture.pieces[net.0 as usize].iter();
            pieces.any(|p| p.layer == layer && p.distance(at) <= f64::from(ring) / 2.0)
        };
        let has_ring = match unconnected {
            Unconnected::Keep => true,
            Unconnected::KeepEnds => is_end || is_joined(),
            Unconnected::Remove => is_joined(),
            Unconnected::EndsOnly => is_end,
        };
        // The brim of the plane in eight directions.
        let step = 0.025;
        let steps = (PLANE / step) as usize;
        let brim = |turn: usize| {
            let (sin, cos) = (turn as f64 * std::f64::consts::FRAC_PI_4).sin_cos();
            (0..steps).map(|i| to_mm(f64::from(drill) / 2.0) + i as f64 * step).find(|r| {
                let r = r * f64::from(MM);
                self.is_filled(layer, Pt { x: at.x + (r * cos) as Nm, y: at.y + (r * sin) as Nm })
            })
        };
        let mut brims: Vec<f64> = (0..8).filter_map(brim).collect();
        brims.sort_by(f64::total_cmp);
        let opening = (brims.len() >= 5).then(|| {
            let mean = 2.0 * brims.iter().sum::<f64>() / brims.len() as f64;
            // Areas that are not filled yet have no openings. They get those of the rules.
            let least = to_mm(f64::from(if has_ring { ring } else { drill }));
            let clearance = to_mm(f64::from(self.room.sizes(net).clearance));
            if mean < least + 0.05 { least + 2.0 * clearance } else { mean }
        });
        AtLayer { ring: has_ring.then(|| to_mm(f64::from(ring))), opening }
    }

    /// Notes where tracks have to be cut, because another track, a via or a pad joins them on the way.
    fn cut_where_joined(&self, board: &Board, nets: &[NetId], barrels: &[Barrel], segments: &mut [Segment]) {
        let mut joints: HashMap<(NetId, usize), Vec<Pt>> = HashMap::new();
        for s in segments.iter() {
            joints.entry((s.net, s.layer)).or_default().extend([s.a, s.b]);
        }
        for b in barrels {
            (b.layers[0]..=b.layers[1]).for_each(|l| joints.entry((b.net, l)).or_default().push(b.at));
        }
        for p in board.footprints.iter().flat_map(|f| &f.pads).filter(|p| nets.contains(&p.net)) {
            for (l, layer) in self.picture.layers.iter().enumerate() {
                if p.layers.contains(*layer) {
                    joints.entry((p.net, l)).or_default().push(p.position);
                }
            }
        }
        for s in segments {
            for &p in joints.get(&(s.net, s.layer)).into_iter().flatten() {
                let (along, aside) = s.place(p);
                let is_inside = along > 1000.0 && along < s.length() - 1000.0;
                if is_inside && aside.abs() <= f64::from(s.width) / 2.0 {
                    s.cuts.push(along);
                }
            }
        }
    }

    /// Adds the stretches of one segment, those with a partner only for the one that has them noted.
    fn add_stretches(
        &self,
        number: usize,
        segments: &[Segment],
        places: &[(Run, Option<Around>)],
        spots: &mut Spots,
        out: &mut Vec<Stretch>,
    ) {
        let s = &segments[number];
        let (run, around) = &places[s.run];
        let place = match around {
            Some(a) => a.place(&self.picture),
            None => Place { layer: self.picture.layers[s.layer], front: None, back: None, beside: None },
        };
        let length = s.length();
        let mut cuts = vec![0.0, length];
        cuts.extend(s.cuts.iter().copied());
        cuts.extend(s.coupled.iter().flat_map(|c| [c.0, c.1]));
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|b, a| *b - *a < 1000.0);
        let more: Vec<f64> = cuts
            .windows(2)
            .flat_map(|w| {
                let count = ((w[1] - w[0]) / MOST).ceil() as usize;
                let each = (w[1] - w[0]) / count as f64;
                (1..count).map(move |i| w[0] + i as f64 * each)
            })
            .collect();
        cuts.extend(more);
        cuts.sort_by(f64::total_cmp);
        let losses = match around {
            Some(a) if self.intent.net(s.net).partner.is_none() => {
                around::losses(&self.picture, &self.lines.stack, run, a)
            }
            _ => Vec::new(),
        };
        // A gap belongs to the stretch with its middle.
        let gaps: Vec<(f64, f64)> = losses
            .iter()
            .filter_map(|l| {
                let middle = (l.gap.along.start + l.gap.along.end) / 2.0;
                let (at, _) = around::at_place(&run.points, middle)?;
                let (along, aside) = s.place(at);
                let is_here = aside.abs() < 1000.0 && along >= 0.0 && along < length;
                let width = f64::from(s.width) / f64::from(MM);
                is_here.then(|| (along, around::slot_inductance(l.detour.aside(), width)))
            })
            .collect();
        for w in cuts.windows(2) {
            let (from, to) = (w[0], w[1]);
            let middle = (from + to) / 2.0;
            let ends = [from, to].map(|c| spots.at(s.net, s.layer, s.at(c)));
            let pair = s.coupled.iter().find(|c| c.0 <= middle && middle <= c.1);
            let mut stretch = Stretch {
                place,
                sizes: vec![s.width],
                ends: vec![ends],
                points: vec![[from, to].map(|c| s.at(c))],
                length: (to - from) / f64::from(MM),
                detour: gaps.iter().filter(|g| from <= g.0 && g.0 < to).map(|g| g.1).sum(),
            };
            if let Some(&(start, end, other, a, b)) = pair {
                if other < number {
                    continue;
                }
                let other = &segments[other];
                let on = |c: f64| a + (c - start) / (end - start) * (b - a);
                let gap = other.place(s.at(middle)).1.abs() - f64::from(s.width + other.width) / 2.0;
                stretch.sizes = vec![s.width, snap(gap as Nm, 1.03), other.width];
                let points = [from, to].map(|c| other.at(on(c)));
                stretch.ends.push(points.map(|p| spots.at(other.net, other.layer, p)));
                stretch.points.push(points);
            }
            out.push(stretch);
        }
    }

    /// Joins holes to the ends of tracks at them.
    fn add_barrels(&self, barrels: Vec<Barrel>, spots: &mut Spots, joined: &mut Joined, wiring: &mut Wiring) {
        for mut b in barrels {
            for layer in b.layers[0]..=b.layers[1] {
                let near = |s: &(usize, &Spot)| {
                    let ring = b.on[layer - b.layers[0]].ring.unwrap_or(b.drill);
                    s.1.net == b.net && s.1.layer == layer && mm(s.1.at, b.at) <= ring / 2.0
                };
                let here: Vec<usize> = spots.all.iter().enumerate().filter(near).map(|s| s.0).collect();
                if let Some(&first) = here.first() {
                    here.iter().for_each(|&o| joined.join(first, o));
                    b.taps.push((layer, first));
                }
            }
            if b.taps.is_empty() {
                // For a pad with a hole that no track goes to.
                let new = spots.at(b.net, b.layers[0], b.at);
                joined.0.extend(joined.0.len()..spots.all.len());
                b.taps.push((b.layers[0], new));
            }
            wiring.barrels.push(b);
        }
    }

    /// Joins pads to the tracks that end on them.
    fn add_joints(
        &self,
        board: &Board,
        nets: &[NetId],
        spots: &mut Spots,
        joined: &mut Joined,
        wiring: &mut Wiring,
    ) {
        for &net in nets {
            let ends = &self.ends[net.0 as usize];
            for (&pad, end) in self.roles.nets[net.0 as usize].pads.iter().zip(ends) {
                let p = &board.footprints[pad.part as usize].pads[pad.pad as usize];
                let outer = if p.layers.contains(Layer::F_CU) { Layer::F_CU } else { Layer::B_CU };
                let size = p.stack.on(outer).size;
                let size = [size.x, size.y].map(|v| f64::from(v) / f64::from(MM));
                let has_hole = wiring.barrels.iter().find(|b| b.net == net && b.at == p.position);
                let spot = match has_hole {
                    Some(b) => b.taps[0].1,
                    None => {
                        let Some(layer) = self.picture.layers.iter().position(|&l| p.layers.contains(l)) else {
                            continue;
                        };
                        let own = spots.at(net, layer, p.position);
                        joined.0.extend(joined.0.len()..spots.all.len());
                        let near = |s: &(usize, &Spot)| {
                            let is_here = s.1.net == net && s.1.layer == layer && s.0 != own;
                            is_here && covers(p, s.1.at)
                        };
                        let here: Vec<usize> = spots.all.iter().enumerate().filter(near).map(|s| s.0).collect();
                        here.iter().for_each(|&o| joined.join(own, o));
                        own
                    }
                };
                wiring.joints.push(Joint { pad, net, spot, size, inside: end.inside });
            }
        }
    }
}

/// Whether a point is on a pad, as if it were a rectangle.
fn covers(p: &ecad_board::Pad, at: Pt) -> bool {
    let layer = if p.layers.contains(Layer::F_CU) { Layer::F_CU } else { Layer::B_CU };
    let copper = p.stack.on(layer);
    let turned = (at - p.position).rotated(-p.angle) - copper.offset;
    2 * turned.x.abs() <= copper.size.x && 2 * turned.y.abs() <= copper.size.y
}

/// Notes where the tracks of two nets are side by side. Each part of a track gets one partner at most, the
/// nearest one.
fn put_together(segments: &mut [Segment], p: NetId, n: NetId) {
    let mut found: Vec<(f64, usize, usize)> = Vec::new();
    let of = |net: NetId| segments.iter().enumerate().filter(move |s| s.1.net == net);
    for (i, a) in of(p) {
        for (j, b) in of(n).filter(|(_, b)| b.layer == a.layer) {
            let ((ax, ay), (bx, by)) = (a.along(), b.along());
            if (ax * by - ay * bx).abs() > ASKEW {
                continue;
            }
            let (from, to) = (a.place(b.a).0, a.place(b.b).0);
            let (from, to) = (from.min(to).max(0.0), from.max(to).min(a.length()));
            if to - from < LEAST {
                continue;
            }
            let gap = b.place(a.at((from + to) / 2.0)).1.abs() - f64::from(a.width + b.width) / 2.0;
            // Farther apart, the two hardly see each other.
            if gap > 0.0 && gap < f64::from(3 * a.width.max(MM / 5)) {
                found.push((gap, i, j));
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, i, j) in found {
        let (from, to) = (segments[i].place(segments[j].a).0, segments[i].place(segments[j].b).0);
        let whole = (from.min(to).max(0.0), from.max(to).min(segments[i].length()));
        let taken_there = segments[j].coupled.iter().map(|c| {
            let (a, b) = [c.0, c.1].map(|c| segments[i].place(segments[j].at(c)).0).into();
            (a.min(b), a.max(b))
        });
        let mut taken: Vec<(f64, f64)> = segments[i].coupled.iter().map(|c| (c.0, c.1)).chain(taken_there).collect();
        taken.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut free = Vec::new();
        let mut from = whole.0;
        for t in taken {
            if t.0 > from {
                free.push((from, t.0.min(whole.1)));
            }
            from = from.max(t.1);
        }
        free.push((from, whole.1));
        for (from, to) in free.into_iter().filter(|f| f.1 - f.0 >= LEAST) {
            let there = [from, to].map(|c| {
                let at = segments[j].place(segments[i].at(c)).0;
                at.clamp(0.0, segments[j].length())
            });
            segments[i].coupled.push((from, to, j, there[0], there[1]));
            // Cuts of the one are cuts of the other, too, as a stretch is the same for both.
            let (a, b) = if there[0] < there[1] { (from, to) } else { (to, from) };
            segments[j].coupled.push((there[0].min(there[1]), there[0].max(there[1]), i, a, b));
        }
    }
    // A cut that one of the two needs is one for the other as well.
    for i in 0..segments.len() {
        for c in 0..segments[i].coupled.len() {
            let (from, to, j, a, b) = segments[i].coupled[c];
            let cuts: Vec<f64> = segments[i].cuts.iter().copied().filter(|&c| c > from && c < to).collect();
            let on = |c: f64| a + (c - from) / (to - from) * (b - a);
            let new: Vec<f64> = cuts.into_iter().map(on).collect();
            segments[j].cuts.extend(new);
        }
    }
}
