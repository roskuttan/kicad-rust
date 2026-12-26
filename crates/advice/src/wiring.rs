//! The copper of a signal as an electric circuit is made of it: stretches of track with what is
//! around them, holes, and pads.

use crate::Advisor;
use crate::around::{self, Around};
use crate::impedance::snap;
use crate::mm;
use crate::run::{Run, points, runs};
use crate::sheet::between;
use ecad_board::{Board, Layer, NetId, Track};
use ecad_geom::{MM, Nm, Pt};
use ecad_roles::{NetKind, PadRef};
use ecad_signal::Place;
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
    /// All in millimetres: the drill, the ring around it, and the hole in the planes.
    pub drill: f64,
    pub ring: f64,
    pub opening: f64,
    /// To the nearest hole that carries the current back.
    pub back: f64,
    /// To the hole of the other line of its pair, if they go together.
    pub partner: Option<f64>,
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
/// How far the hole that carries the current back may be, in millimetres.
const BACK: f64 = 10.0;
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
            let first = places.len();
            for run in runs(tracks) {
                let around = Around::of(&self.picture, &self.lines.stack, &run);
                places.push((run, around));
            }
            let of: HashMap<_, usize> = places[first..]
                .iter()
                .enumerate()
                .flat_map(|(i, (run, _))| run.tracks.iter().map(move |&t| (t, first + i)))
                .collect();
            let cut = |t: &Track| {
                let (layer, run) = (self.picture.place(t.layer)?, *of.get(&t.node)?);
                Some((points(t), layer, run, t.width))
            };
            for (points, layer, run, width) in tracks.iter().filter_map(cut) {
                let pieces = points.windows(2).filter(|p| p[0] != p[1]);
                segments.extend(pieces.map(|p| Segment {
                    net,
                    layer,
                    a: p[0],
                    b: p[1],
                    width,
                    run,
                    coupled: Vec::new(),
                    cuts: Vec::new(),
                }));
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

    /// The holes of some nets, without what they are joined to.
    fn barrels(&self, board: &Board, nets: &[NetId]) -> Vec<Barrel> {
        let to_mm = |nm: Nm| f64::from(nm) / f64::from(MM);
        let mut all = Vec::new();
        let is_back = |net: NetId| self.roles.kind(net) == NetKind::Ground;
        let mut add = |net: NetId, at: Pt, layers: [usize; 2], drill: Nm, ring: Nm| {
            let back = |h: &crate::picture::Hole| is_back(h.net) && h.at != at;
            let near = self.picture.holes.nearest(at, BACK, |h| h.at, back);
            let partner = self.intent.net(net).partner;
            let of_partner = |h: &crate::picture::Hole| Some(h.net) == partner;
            let partner = self.picture.holes.nearest(at, TOGETHER, |h| h.at, of_partner);
            let clearance = self.room.sizes(net).clearance;
            all.push(Barrel {
                net,
                at,
                layers,
                taps: Vec::new(),
                drill: to_mm(drill),
                ring: to_mm(ring),
                opening: to_mm(ring + 2 * clearance),
                back: near.map_or(BACK, |n| n.0),
                partner: partner.map(|n| n.0),
            });
        };
        for v in board.vias.iter().filter(|v| nets.contains(&v.net)) {
            if let Some(hole) = self.picture.via(v) {
                add(v.net, v.position, [hole.first, hole.last], v.drill, v.size_on(v.top));
            }
        }
        let last = self.picture.layers.len().saturating_sub(1);
        for p in board.footprints.iter().flat_map(|f| &f.pads).filter(|p| nets.contains(&p.net)) {
            if let Some(drill) = p.drill.filter(|_| p.layers.contains(Layer::F_CU) && p.layers.contains(Layer::B_CU)) {
                let size = p.stack.on(Layer::F_CU).size;
                add(p.net, p.position, [0, last], drill.size.x.min(drill.size.y), size.x.min(size.y));
            }
        }
        all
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
                    s.1.net == b.net && s.1.layer == layer && mm(s.1.at, b.at) <= b.ring / 2.0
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
