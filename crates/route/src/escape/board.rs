//! What the search needs to know of the board: how large things are, where they may be, and where
//! nets go.

use super::lattice::{Frame, Lattice, Sizes};
use super::solve::{FREE, Field, Fills, Fixed, Gaps, Goal, Job, Kind, WALL};
use super::{Ball, Escape, code};
use crate::item::{Item, Layers, Net, Thing};
use crate::places::Place;
use crate::router::Router;
use crate::seg::seg;
use crate::world::Search;
use ecad_board::{Layer, PadKind, ViaKind, Zone};
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_rules::{Item as OnBoard, Kind as Rule};
use ecad_shape::Shape;
use ecad_shape::polygon::outline;
use std::collections::{BTreeMap, HashMap, HashSet};

pub struct Chip {
    pub balls: Vec<Ball>,
    pub lattice: Lattice,
    pub kinds: Vec<Kind>,
    gaps: Vec<Vec<Gaps>>,
    /// Two nets of each kind, if it has as many.
    nets: Vec<[Net; 2]>,
    fills: Fills,
    via_extra: Vec<f32>,
    prices: Vec<f32>,
    pub jobs: Vec<Job>,
    /// The balls that each job is about.
    pub balls_of: Vec<Vec<usize>>,
    /// Where tracks may run.
    pub layers: Vec<i16>,
    pub all: Layers,
    pub widths: [Nm; 2],
    pub via: (Nm, Nm),
    pub pitch: Nm,
    pub gap: Nm,
    /// How far tracks go beyond the outermost pads.
    pub reach: Nm,
    pub has_via_room: bool,
    vias_in_pads: bool,
    /// The width and the via that most of these nets have elsewhere.
    pub usual: (Nm, (Nm, Nm)),
    /// The diameter of the largest via that has room beside the pads.
    pub room: Nm,
    /// The narrowest track and the smallest via that rules allow, for most nets.
    pub least: (Nm, (Nm, Nm)),
}

/// From one pad to the nearest other one, as it usually is.
fn pitch_of(balls: &[Pt]) -> Nm {
    let mut all: Vec<Nm> = Vec::with_capacity(balls.len());
    for &a in balls {
        let near = balls.iter().filter(|&&b| b != a).map(|&b| a.distance(b) as Nm).min();
        all.extend(near);
    }
    all.sort_unstable();
    all.get(all.len() / 2).copied().unwrap_or(1_000_000)
}

fn median(mut all: Vec<Nm>) -> Nm {
    all.sort_unstable();
    all.get(all.len() / 2).copied().unwrap_or(0)
}

/// What is the same for all nets of the chip.
struct Room {
    pitch: Nm,
    pad: Nm,
    layer: i16,
    /// Pads stand in rows and columns, also in the middle.
    is_grid: bool,
}

impl Chip {
    pub fn new(router: &mut Router, balls: Vec<Ball>, wish: &Escape) -> Chip {
        let at: Vec<Pt> = balls.iter().map(|b| b.at).collect();
        // The others of the part count as well, also if only some are to be led out.
        let of_parts: HashSet<u32> = balls.iter().filter_map(|b| part_of(b.place)).collect();
        let board = router.checker.board;
        let all_pads: Vec<&ecad_board::Pad> = of_parts.iter().flat_map(|&f| &board.footprints[f as usize].pads).collect();
        let all_at: Vec<Pt> = all_pads.iter().map(|p| p.position).collect();
        let layer = balls[0].layer;
        let sides = all_pads.iter().map(|p| p.stack.on(router.layers.layer(layer).unwrap_or(Layer::F_CU)).size);
        let pad = median(sides.map(|s| s.x.min(s.y)).collect());
        let pitch = pitch_of(&all_at);
        let frame = Frame::of(&all_at);
        // In a single row a pad has two others beside it.
        let is_among_others = |p: &&Pt| {
            let near = |o: &&Pt| **o != **p && p.distance(**o) < f64::from(pitch) * 1.1;
            all_at.iter().filter(near).count() > 2
        };
        let is_grid = all_at.iter().filter(is_among_others).count() >= 4;
        let room = Room { pitch, pad, layer, is_grid };
        let all = router.layers.all();
        let old_wish = router.wish;
        router.wish.as_connected = false;
        router.wish.width = wish.width;
        router.wish.via = wish.via;

        let mut has_via_room = true;
        let mut kinds: Vec<Kind> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        let mut nets: Vec<Vec<Net>> = Vec::new();
        let mut kind_of: BTreeMap<u32, usize> = BTreeMap::new();
        for ball in &balls {
            if kind_of.contains_key(&code(ball.net)) {
                continue;
            }
            let (kind, fits) = router.kind_for(ball, &room, wish, all.end + 1);
            has_via_room &= fits;
            let class = &router.checker.rules.net_class(ecad_board::NetId(code(ball.net))).name;
            let known = kinds.iter().zip(&names).position(|(k, n)| *k == kind && n == class);
            let i = known.unwrap_or_else(|| {
                kinds.push(kind);
                names.push(class.clone());
                nets.push(Vec::new());
                kinds.len() - 1
            });
            nets[i].push(ball.net);
            kind_of.insert(code(ball.net), i);
        }
        let least_of: Vec<Nm> = nets.iter().map(|n| {
            let ball = balls.iter().find(|b| b.net == n[0]).unwrap_or(&balls[0]);
            router.world.rules.least_width(ball.net, ball.at, layer)
        }).collect();
        router.wish = Default::default();
        router.wish.as_connected = false;
        let of_class: Vec<_> = balls.iter().map(|b| {
            let id = router.items_of(&[b.place]).first().copied();
            let s = router.sizes_for(b.at, id, b.net, layer);
            (s.width, (s.via_diameter, s.via_drill))
        }).collect();
        let times = |v: &(Nm, (Nm, Nm))| of_class.iter().filter(|o| *o == v).count();
        let usual_sizes = of_class.iter().max_by_key(|v| times(v)).copied().unwrap_or_default();
        router.wish = old_wish;
        let least = {
            let of = |n: Net| balls.iter().filter(|b| b.net == n).count();
            let ball = balls.iter().max_by_key(|b| if code(b.net) == 0 { 0 } else { of(b.net) }).unwrap_or(&balls[0]);
            let via = router.vias_down_from(ball, usual_sizes.1).last().copied().unwrap_or(usual_sizes.1);
            (router.world.rules.least_width(ball.net, ball.at, layer), via)
        };
        let two = |all: &Vec<Net>| [all[0], all.get(1).copied().unwrap_or(all[0])];
        let gaps = router.gaps(&kinds, &nets.iter().map(two).collect::<Vec<_>>(), at[0], layer);
        if !is_grid && wish.width.is_none() {
            // Tracks of pads side by side lead out straight, so both have to fit.
            let kind = |b: &Ball| kind_of[&code(b.net)];
            for (n, a) in balls.iter().enumerate() {
                for b in &balls[n + 1..] {
                    if a.net != b.net && a.at.distance(b.at) < f64::from(pitch) * 1.1 {
                        let (i, j) = (kind(a), kind(b));
                        let both = 2 * (a.at.distance(b.at) as Nm - gaps[i][j].copper);
                        let width = |k: usize| kinds[k].widths[layer as usize];
                        let (x, y) = side_by_side((width(i), least_of[i]), (width(j), least_of[j]), both);
                        kinds[i].widths[layer as usize] = x;
                        kinds[j].widths[layer as usize] = y.min(kinds[j].widths[layer as usize]);
                    }
                }
            }
        }
        let (kinds, gaps, nets) = joined(kinds, gaps, nets, &mut kind_of);

        let count_of = |i: usize| balls.iter().filter(|b| kind_of[&code(b.net)] == i).count();
        let usual = (0..kinds.len()).max_by_key(|&i| count_of(i)).unwrap_or(0);
        let main = &kinds[usual];
        let gap = gaps[usual][usual].copper;
        let inner = if all.end > 1 { 1 } else { all.end };
        let widths = [main.widths[layer as usize], main.widths[inner as usize]];
        let via = (main.via, main.drill);
        let beyond = wish.beyond.unwrap_or(pitch * 3 / 2).max(pad / 2 + main.widths[layer as usize] + gap);
        let sizes = Sizes { pad, via: main.via, width: widths[0].max(widths[1]), gap, beyond };
        let lattice = Lattice::new(&all_at, frame, &sizes);

        let layers = match &wish.layers {
            Some(own) => own.iter().filter_map(|&l| router.layers.number(l)).collect(),
            None => router.track_layers(&lattice, layer),
        };
        let mut prices = vec![0.0; all.end as usize + 1];
        prices[layer as usize] = 1.0;
        let is_first = |l: i16| l == layer;
        for (n, &l) in layers.iter().filter(|&&l| !is_first(l)).enumerate() {
            prices[l as usize] = 1.05 + 0.05 * n as f32;
        }
        let fills = router.fills(&lattice);
        let off_center = |i: usize| {
            let p = lattice.on_board(i);
            let near = all_at.iter().map(|a| p.distance(*a)).fold(f64::MAX, f64::min);
            let off = (near - f64::from(pitch) / std::f64::consts::SQRT_2).abs();
            if wish.vias_in_pads { near.min(off) as f32 } else { off as f32 }
        };
        let via_extra = if is_grid { (0..lattice.len()).map(off_center).collect() } else { vec![0.0; lattice.len()] };
        let mut chip = Chip {
            balls,
            lattice,
            kinds,
            gaps,
            nets: nets.iter().map(two).collect(),
            fills,
            via_extra,
            prices,
            jobs: Vec::new(),
            balls_of: Vec::new(),
            layers,
            all,
            widths,
            via,
            pitch,
            gap,
            reach: beyond,
            has_via_room,
            vias_in_pads: wish.vias_in_pads,
            usual: usual_sizes,
            room: room_beside(&room, gap),
            least,
        };
        chip.add_jobs(router, &kind_of, &of_parts);
        chip
    }

    /// Everything the search asks about.
    pub fn field(&self, router: &Router) -> Field<'_> {
        Field {
            lattice: &self.lattice,
            layers: self.prices.len(),
            kinds: &self.kinds,
            gaps: &self.gaps,
            fixed: (0..self.kinds.len()).map(|k| self.fixed(router, k)).collect(),
            fills: &self.fills,
            via_extra: &self.via_extra,
            prices: self.prices.clone(),
        }
    }

    fn add_jobs(&mut self, router: &Router, kind_of: &BTreeMap<u32, usize>, of_parts: &HashSet<u32>) {
        let l = &self.lattice;
        let board = router.checker.board;
        // Where each net goes on, on other parts, and what else has it.
        let mut others: HashMap<u32, Vec<(Place, Pt)>> = HashMap::new();
        for (f, footprint) in (0..).zip(&board.footprints).filter(|(f, _)| !of_parts.contains(f)) {
            for (i, pad) in (0..).zip(&footprint.pads).filter(|(_, p)| p.kind != PadKind::Mechanical) {
                others.entry(pad.net.0).or_default().push((Place::Pad(f, i), pad.position));
            }
        }
        let filled: HashSet<u32> = self.fills.iter().flatten().copied().collect();
        let mut by_net: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for (i, ball) in self.balls.iter().enumerate() {
            by_net.entry(code(ball.net)).or_default().push(i);
        }
        let area = Rect::of([l.at(0), l.at(l.len() - 1)]);
        let start = |i: usize| (l.nearest(self.balls[i].at), self.balls[i].layer as usize);
        let mut job_of: HashMap<u32, usize> = HashMap::new();
        for (net, mut own) in by_net {
            let there = others.get(&net).map_or(&[][..], |o| o);
            let kind = kind_of[&net];
            let is_inside = |at: Pt| area.contains(l.frame.inside(at));
            if filled.contains(&net) {
                for i in own {
                    let pads = vec![start(i)];
                    self.jobs.push(Job { net, kind, pads, goal: Goal::Fill, target: None, ends: Vec::new(), mate: None });
                    self.balls_of.push(vec![i]);
                }
                continue;
            }
            let center = l.on_board(l.len() / 2);
            let nearest = there.iter().min_by_key(|(_, at)| at.distance_sq(center)).map(|o| o.1);
            let has_more = !there.is_empty();
            if let Some(to) = nearest {
                own.sort_by_key(|&i| self.balls[i].at.distance_sq(to));
            }
            let ends = there.iter().filter(|(_, at)| is_inside(*at)).flat_map(|&(place, at)| {
                let items = router.items_of(&[place]).into_iter().map(|id| router.world.item(id));
                let node = l.nearest(at);
                items
                    .filter(|i| i.shape_on(i.layers.start).contains(l.on_board(node)))
                    .flat_map(|i| i.layers.iter())
                    .map(|layer| (node, layer as usize))
                    .collect::<Vec<_>>()
            });
            let ends = ends.collect();
            job_of.insert(net, self.jobs.len());
            self.jobs.push(Job {
                net,
                kind,
                pads: own.iter().map(|&i| start(i)).collect(),
                goal: if has_more { Goal::Out } else { Goal::Net },
                target: nearest.map(|at| l.frame.inside(at)),
                ends,
                mate: None,
            });
            self.balls_of.push(own);
        }
        for i in 0..self.jobs.len() {
            let net = Net::new(self.jobs[i].net);
            let pair = router.world.rules.pair(net).filter(|_| self.jobs[i].goal == Goal::Out);
            let mate = pair.and_then(|p| p.into_iter().find(|&n| n != net));
            self.jobs[i].mate = mate.and_then(|m| job_of.get(&code(m)).copied());
        }
    }
}

fn part_of(place: Place) -> Option<u32> {
    match place {
        Place::Pad(f, _) => Some(f),
        _ => None,
    }
}

/// The diameter of the largest via that keeps its distance in the middle of four pads.
fn room_beside(room: &Room, gap: Nm) -> Nm {
    if !room.is_grid {
        return 0;
    }
    let across = f64::from(room.pitch) / std::f64::consts::SQRT_2;
    ((across as Nm - room.pad / 2 - gap) * 2).max(0)
}

/// Makes two tracks narrower until they take no more than `both` together, first the wider one,
/// and none below its least. Each comes with that.
fn side_by_side((a, least_a): (Nm, Nm), (b, least_b): (Nm, Nm), both: Nm) -> (Nm, Nm) {
    if a + b <= both {
        return (a, b);
    }
    // The other one takes what is left.
    let half = both / 2;
    let new_a = a.min(half.max(both - b)).max(least_a.min(a));
    let new_b = b.min(both - new_a).max(least_b.min(b));
    (a.min(both - new_b).max(least_a.min(a)), new_b)
}

type Merged = (Vec<Kind>, Vec<Vec<Gaps>>, Vec<Vec<Net>>);

/// Makes one of kinds that do not differ, as each of them costs time.
fn joined(
    mut kinds: Vec<Kind>,
    mut gaps: Vec<Vec<Gaps>>,
    mut nets: Vec<Vec<Net>>,
    kind_of: &mut BTreeMap<u32, usize>,
) -> Merged {
    let mut a = 0;
    while a < kinds.len() {
        let mut b = a + 1;
        while b < kinds.len() {
            if kinds[a] != kinds[b] || gaps[a] != gaps[b] {
                b += 1;
                continue;
            }
            kinds.remove(b);
            gaps.remove(b);
            gaps.iter_mut().for_each(|row| {
                row.remove(b);
            });
            let more = nets.remove(b);
            nets[a].extend(more);
            for kind in kind_of.values_mut() {
                match *kind {
                    k if k == b => *kind = a,
                    k if k > b => *kind -= 1,
                    _ => {}
                }
            }
        }
        a += 1;
    }
    (kinds, gaps, nets)
}

impl Router<'_> {
    /// The sizes for a net so that tracks fit between pads and vias, as far as rules allow it, and
    /// whether vias have room between the pads.
    fn kind_for(&self, ball: &Ball, room: &Room, wish: &Escape, layers: i16) -> (Kind, bool) {
        let id = self.items_of(&[ball.place]).first().copied();
        let sizes = |layer: i16| self.sizes_for(ball.at, id, ball.net, layer);
        let own = sizes(room.layer);
        let gap = {
            let [a, b] = [ball.net, Net::NONE].map(|n| Item::segment(seg(ball.at, ball.at), own.width, n, room.layer));
            let search = Search { with_epsilon: false, ..Search::default() };
            self.world.clearance(&(&a).into(), &(&b).into(), &search).max(0)
        };
        let least = |layer: i16| self.world.rules.least_width(ball.net, ball.at, layer).max(own.min_width);
        // Some more room for tracks between vias is worth a smaller via.
        let (mut via, mut fits) = ((own.via_diameter, own.via_drill), true);
        if room.is_grid {
            let largest = room_beside(room, gap);
            let inner = if layers > 2 { 1 } else { layers - 1 };
            let is_in_pads = |v: &(Nm, Nm)| v.1 <= room.pad && room.pitch - v.0.max(room.pad / 2 + v.0 / 2) >= gap;
            let is_between_pads = |v: &(Nm, Nm)| v.0 <= largest;
            let is_beside_pads = |v: &(Nm, Nm)| if wish.vias_in_pads { is_in_pads(v) } else { is_between_pads(v) };
            let has_lane = |v: &(Nm, Nm)| room.pitch - v.0 - 2 * gap >= least(inner);
            let all = if wish.via.is_some() { vec![via] } else { self.vias_down_from(ball, via) };
            // Else as large as fits, as smaller holes cost more.
            let both = all.iter().find(|v| is_beside_pads(v) && has_lane(v));
            let found = both.or_else(|| all.iter().find(|v| is_beside_pads(v)));
            fits = found.is_some();
            via = found.or(all.last()).copied().unwrap_or(via);
        }
        let widths = (0..layers).map(|layer| {
            let other = if layer == room.layer { room.pad } else if wish.vias_in_pads { via.0.max(room.pad) } else { via.0 };
            let lane = if room.is_grid { room.pitch - other - 2 * gap } else { room.pad };
            let full = sizes(layer).width;
            let is_pad_layer = layer == room.layer;
            let fitting = if is_pad_layer || room.is_grid { full.min(lane).max(least(layer)) } else { full };
            if wish.width.is_some() { full } else { fitting }
        });
        (Kind { widths: widths.collect(), via: via.0, drill: via.1 }, fits)
    }

    /// The usual via of a net and all smaller ones that the project knows, down to the smallest
    /// that rules allow.
    fn vias_down_from(&self, ball: &Ball, usual: (Nm, Nm)) -> Vec<(Nm, Nm)> {
        let settings = &self.checker.rules.settings;
        let mut via = ecad_board::Via::new(self.checker.board.doc.root());
        via.position = ball.at;
        via.net = ecad_board::NetId(code(ball.net));
        via.kind = ViaKind::Through;
        via.set_size(usual.0);
        via.drill = usual.1;
        // Rules of the project count more than what holds for the whole board.
        let ask = |rule, or| self.checker.eval(rule, OnBoard::Via(&via), None, Some(Layer::F_CU)).map_or(or, |l| l.min());
        let size = ask(Rule::ViaDiameter, settings.setup.via_diameter);
        let hole = ask(Rule::HoleSize, settings.setup.hole_size);
        let ring = ask(Rule::AnnularWidth, settings.setup.annular_width);
        let mut all = vec![usual];
        let known = settings.via_sizes.iter().copied();
        all.extend(known.filter(|v| v.0 >= size && v.1 >= hole && v.0 - v.1 >= 2 * ring));
        all.push((size.max(hole + 2 * ring), hole));
        all.retain(|v| v.0 <= usual.0 && v.1 <= usual.1 && v.0 > v.1 && v.1 > 0);
        all.sort_unstable_by(|a, b| b.cmp(a));
        all.dedup();
        all
    }

    /// The distances between each two kinds.
    fn gaps(&self, kinds: &[Kind], nets: &[[Net; 2]], at: Pt, layer: i16) -> Vec<Vec<Gaps>> {
        let all = self.layers.all();
        let search = Search { with_epsilon: false, ..Search::default() };
        let inner = if all.end > 1 { 1 } else { all.end };
        let gap = |a: &Thing, b: &Thing| self.world.clearance(a, b, &search).max(0);
        let between = |a: usize, b: usize| {
            let [x, y] = if a == b { nets[a] } else { [nets[a][0], nets[b][0]] };
            // A net alone in its kind has no other to keep a distance from, only its own holes.
            let y = if x == y { Net::NONE } else { y };
            let vias = [(a, x), (b, y)].map(|(k, n)| Item::via(at, all, kinds[k].via, kinds[k].drill, n, ViaKind::Through));
            let mut out = Gaps::default();
            for l in [layer, inner] {
                let tracks = [(a, x), (b, y)].map(|(k, n)| Item::segment(seg(at, at), kinds[k].widths[l as usize], n, l));
                out.copper = out.copper.max(gap(&(&tracks[0]).into(), &(&tracks[1]).into()));
                out.copper = out.copper.max(gap(&(&tracks[0]).into(), &(&vias[1]).into()));
                out.copper = out.copper.max(gap(&(&vias[0]).into(), &(&tracks[1]).into()));
                for (track, via) in [(&tracks[0], &vias[1]), (&tracks[1], &vias[0])] {
                    if let Some(hole) = Thing::hole_of(via) {
                        out.hole = out.hole.max(gap(&hole, &track.into()));
                    }
                }
            }
            out.copper = out.copper.max(gap(&(&vias[0]).into(), &(&vias[1]).into()));
            if let [Some(c), Some(d)] = [&vias[0], &vias[1]].map(Thing::hole_of) {
                out.holes = gap(&c, &d);
                out.hole = out.hole.max(gap(&c, &(&vias[1]).into())).max(gap(&(&vias[0]).into(), &d));
            }
            out
        };
        (0..kinds.len()).map(|a| (0..kinds.len()).map(|b| between(a, b)).collect()).collect()
    }

    /// The layers that tracks may use: the one of the pads, the other side of the board, and
    /// those between them that are no planes.
    fn track_layers(&self, lattice: &Lattice, own: i16) -> Vec<i16> {
        let all = self.layers.all();
        let board = self.checker.board;
        let places: Vec<Pt> = (0..lattice.len()).step_by(7).map(|i| lattice.on_board(i)).collect();
        // The largest part of the chip that a single net fills there.
        let covered = |l: i16| {
            let Some(layer) = self.layers.layer(l) else { return 0.0 };
            let mut nets: HashMap<u32, Vec<Shape>> = HashMap::new();
            for z in board.zones.iter().filter(|z| is_copper_area(z) && z.layers.contains(layer)) {
                nets.entry(z.net.0).or_default().push(Shape::Area(outline(&z.outline).into()));
            }
            let count = |zones: &Vec<Shape>| places.iter().filter(|&&p| zones.iter().any(|z| z.contains(p))).count();
            nets.values().map(count).max().unwrap_or(0) as f64 / places.len().max(1) as f64
        };
        let is_power = |l: i16| {
            let layer = self.layers.layer(l);
            board.layers.iter().any(|b| Some(b.layer) == layer && b.kind == "power")
        };
        let inner: Vec<i16> = (all.start + 1..all.end).collect();
        let share: Vec<f64> = inner.iter().map(|&l| covered(l)).collect();
        // The length of tracks there shows what a layer is for, if the board has some.
        let mut length: HashMap<i16, f64> = HashMap::new();
        for t in &board.tracks {
            if let Some(l) = self.layers.number(t.layer) {
                *length.entry(l).or_default() += t.start.distance(t.end);
            }
        }
        let most = length.values().copied().fold(0.0, f64::max);
        let is_used = |l: i16| most > 0.0 && length.get(&l).is_some_and(|&v| v > most / 5.0);
        let mut out: Vec<i16> = Vec::new();
        for (n, &l) in inner.iter().enumerate() {
            if !is_power(l) && (share[n] < 0.85 || is_used(l)) {
                out.push(l);
            }
        }
        if out.is_empty() && inner.len() > 2 {
            // Everything inside is filled. Tracks go where there is a plane next to them.
            out = inner.iter().copied().filter(|&l| !is_power(l)).skip(1).step_by(2).collect();
        }
        out.extend([all.start, all.end]);
        out.sort_unstable();
        out.dedup();
        // The nearest ones first: vias are through all layers anyway, but others are easier to follow.
        out.sort_by_key(|l| (l - own).abs());
        out
    }

    /// For each layer, whose copper fills which place.
    fn fills(&self, lattice: &Lattice) -> Fills {
        const NOBODY: u32 = u32::MAX;
        let board = self.checker.board;
        let of_parts = board.footprints.iter().flat_map(|f| &f.zones);
        let mut zones: Vec<&Zone> = board.zones.iter().chain(of_parts).filter(|z| is_copper_area(z)).collect();
        // The one that is poured first takes the place.
        zones.sort_by_key(|z| std::cmp::Reverse(z.priority));
        let zones: Vec<(&Zone, Shape, Rect)> = zones
            .into_iter()
            .map(|z| {
                let area = Shape::Area(outline(&z.outline).into());
                let bounds = area.bounds();
                (z, area, bounds)
            })
            .collect();
        let of_layer = |l: i16| {
            let Some(layer) = self.layers.layer(l) else { return vec![NOBODY; lattice.len()] };
            let here: Vec<_> = zones.iter().filter(|(z, ..)| z.layers.contains(layer)).collect();
            let owner = |p: Pt| {
                let zone = here.iter().find(|(_, area, bounds)| bounds.contains(p) && area.contains(p));
                zone.map_or(NOBODY, |(z, ..)| z.net.0)
            };
            let at = |i: usize| {
                let p = lattice.on_board(i);
                let net = owner(p);
                // Near the edge of an area there may be no copper in the end.
                let near = lattice.pitch / 4;
                let around = [pt(near, 0), pt(-near, 0), pt(0, near), pt(0, -near)];
                let is_inside = net != NOBODY && net != 0 && around.iter().all(|&d| owner(p + d) == net);
                if is_inside { net } else { NOBODY }
            };
            if here.is_empty() { vec![NOBODY; lattice.len()] } else { (0..lattice.len()).map(at).collect() }
        };
        self.layers.all().iter().map(of_layer).collect()
    }
}

fn is_copper_area(z: &Zone) -> bool {
    z.keepout.is_none() && z.teardrop.is_none()
}

/// Who may be at a place after something of a net was found near it.
fn shared(old: u32, new: u32) -> u32 {
    match old {
        FREE => new,
        same if same == new => same,
        _ => WALL,
    }
}

impl Chip {
    /// Whether a via takes the solder of a small pad with it if it is not filled.
    pub fn is_in_small_pad(&self, router: &Router, at: Pt, size: Nm, drill: Nm) -> bool {
        let hole = Shape::Circle { center: at, radius: drill / 2 };
        self.balls.iter().filter(|b| b.at.distance(at) < f64::from(self.pitch)).any(|b| {
            router.items_of(&[b.place]).into_iter().map(|id| router.world.item(id)).any(|item| {
                let is_large = item.side.is_some_and(|s| i64::from(s) * 2 > i64::from(size) * 5);
                item.hole.is_none() && !is_large && item.shape_on(b.layer).touches(&hole, 0)
            })
        })
    }

    /// What the board leaves free for a kind.
    fn fixed(&self, router: &Router, kind: usize) -> Fixed {
        use super::solve::DIRS;
        let l = &self.lattice;
        let (own, nets) = (&self.kinds[kind], self.nets[kind]);
        let places = l.len();
        let mut out = Fixed { steps: vec![FREE; places * self.prices.len() * DIRS], vias: vec![FREE; places] };
        let corners = [l.xs[0], l.xs[l.xs.len() - 1]].into_iter();
        let corners = corners.flat_map(|x| [l.ys[0], l.ys[l.ys.len() - 1]].map(|y| l.frame.outside(pt(x, y))));
        let area = Rect::of(corners).grown(5_000_000);
        let points: Vec<Pt> = (0..places).map(|i| l.on_board(i)).collect();
        let search = Search { with_epsilon: false, ..Search::default() };
        let center = l.on_board(places / 2);
        for id in router.world.placed().filter(|id| !id.is_hole()) {
            let item = router.world.item(id);
            let things = [Some(Thing::from(item)), Thing::hole_of(item)];
            if item.traits.is_virtual || !things.iter().flatten().any(|t| t.bounds().touches(&area)) {
                continue;
            }
            // Whoever stands for the kind has to be another net than that of the thing.
            let net = if nets[0] == item.net { nets[1] } else { nets[0] };
            let net = if net == item.net { Net::NONE } else { net };
            let owner = if item.net.is_some() { code(item.net) } else { WALL };
            let near = |shape: &Shape, reach: Nm| {
                let b = shape.bounds().grown(reach);
                let corners = [b.min, b.max, pt(b.min.x, b.max.y), pt(b.max.x, b.min.y)];
                l.span(&Rect::of(corners.map(|p| l.frame.inside(p))))
            };
            let bounds = item.shape.bounds();
            let at = pt(center.x.clamp(bounds.min.x, bounds.max.x), center.y.clamp(bounds.min.y, bounds.max.y));
            for thing in things.into_iter().flatten() {
                for layer in thing.layers().shared(self.all).iter() {
                    let width = own.widths[layer as usize];
                    if self.prices[layer as usize] == 0.0 || width == 0 {
                        continue;
                    }
                    let track = Item::segment(seg(at, at), width, net, layer);
                    let Some(gap) = router.world.gap_to(&thing, &(&track).into(), &search) else { continue };
                    let shape = thing.shape(layer);
                    let [xs, ys] = near(shape, gap + width / 2);
                    for i in ys.flat_map(|y| xs.clone().map(move |x| y * l.xs.len() + x)) {
                        for dir in 0..DIRS {
                            let Some(next) = l.next(i, dir) else { continue };
                            let step = &mut out.steps[(layer as usize * places + i) * DIRS + dir];
                            let line = Shape::track(points[i], points[next], width);
                            if *step != WALL && shared(*step, owner) != *step && shape.touches(&line, gap) {
                                *step = shared(*step, owner);
                            }
                        }
                    }
                }
                self.fix_vias(router, &thing, owner, (own, net, at), &points, &near, &mut out.vias);
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn fix_vias(
        &self,
        router: &Router,
        thing: &Thing,
        owner: u32,
        (own, net, at): (&Kind, Net, Pt),
        points: &[Pt],
        near: &dyn Fn(&Shape, Nm) -> [std::ops::Range<usize>; 2],
        out: &mut [u32],
    ) {
        let l = &self.lattice;
        let search = Search { with_epsilon: false, ..Search::default() };
        let via = Item::via(at, self.all, own.via, own.drill, net, ViaKind::Through);
        let is_flat_pad = !thing.is_hole() && thing.item.hole.is_none() && thing.item.routable && thing.item.side.is_some();
        let parts = [Some((Thing::from(&via), own.via)), Thing::hole_of(&via).map(|h| (h, own.drill))];
        for (part, size) in parts.into_iter().flatten() {
            let mut layers: Vec<i16> = thing.layers().shared(self.all).iter().collect();
            if !thing.is_layered() {
                layers.truncate(1);
            }
            for layer in layers {
                if !thing.can_hit(&part) {
                    continue;
                }
                let Some(gap) = router.world.gap_to(thing, &part, &search) else { continue };
                let shape = thing.shape(layer);
                let [xs, ys] = near(shape, gap + size / 2);
                let is_large = thing.item.side.is_some_and(|s| i64::from(s) * 2 > i64::from(own.via) * 5);
                for i in ys.flat_map(|y| xs.clone().map(move |x| y * l.xs.len() + x)) {
                    let disc = Shape::Circle { center: points[i], radius: size / 2 };
                    if out[i] == WALL || !shape.touches(&disc, gap) {
                        continue;
                    }
                    // Two holes keep their distance also within a net, and a via at the edge of a
                    // pad draws its solder away.
                    let is_in_pad = || {
                        let hole = Shape::Circle { center: points[i], radius: own.drill / 2 };
                        (is_large || self.vias_in_pads) && is_within(shape, &hole, points[i])
                    };
                    let is_wall = thing.is_hole() && part.is_hole() || is_flat_pad && !is_in_pad();
                    out[i] = if is_wall { WALL } else { shared(out[i], owner) };
                }
            }
        }
    }
}

/// Whether a disc lies in a shape as a whole.
fn is_within(shape: &Shape, disc: &Shape, center: Pt) -> bool {
    let Shape::Circle { radius, .. } = *disc else { return false };
    let steep = (f64::from(radius) * std::f64::consts::FRAC_1_SQRT_2) as Nm;
    let around = [(radius, 0), (-radius, 0), (0, radius), (0, -radius), (steep, steep), (steep, -steep), (-steep, steep), (-steep, -steep)];
    around.iter().all(|&(x, y)| shape.contains(center + pt(x, y)))
}
