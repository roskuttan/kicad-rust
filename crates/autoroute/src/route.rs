//! Routes all nets at once: they may cross at first, and each round makes that more expensive
//! where it still happens, until every net has a way of its own.

use crate::grid::{BLOCKED, FREE, Maps, SQUARE, Span, TrackMap, USE_BITS};
use crate::plane::{Islands, Sheet, join_covered, sheets};
use crate::solid::{Outline, Part, closest};
use crate::joined::{ByNode, Joined};
use crate::own::Own;
use crate::pairs::{Gate, GateId};
use crate::price::Prices;
use crate::search::{Costs, Planes, Port, Query, Scratch, Window};
use crate::task::Task;
use crate::tidy::{PlacedVia, Strand};
use crate::world::{Piece, World};
use ecad_board::Layer;
use ecad_compute::Watch;
use ecad_geom::Vec2;
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

/// A way between two pins or wires of a net.
#[derive(Clone, Debug)]
pub struct Wire {
    pub nodes: Vec<u32>,
    /// For each step, whether the track has the net's least width.
    pub thin: Vec<bool>,
    /// The pins at its start and end, and how it goes on into them. Without one it ends on another
    /// wire.
    pub pins: [Option<(u32, Landing)>; 2],
    pub cost: f32,
    /// Everything that it is in the way of, once that was asked for.
    spans: OnceLock<Arc<[Span]>>,
}

#[derive(Clone, Debug, Default)]
pub struct NetRoute {
    pub wires: Vec<Wire>,
    spans: Vec<Span>,
    /// Connections that were not found.
    pub missing: u32,
    /// For each pin of the net, which others it can be joined with at all. Pins with different
    /// numbers have something between them that does not move. Empty if all are the same.
    pub regions: Vec<u32>,
    /// Pieces of planes without pins that cannot be joined with the others at all.
    stranded: u32,
    /// Points of the grid whose vias are elsewhere by now, and the points that are closest to them.
    moved: ByNode<u32>,
}

impl NetRoute {
    /// Connections that no order of the nets can make.
    pub fn hopeless(&self) -> u32 {
        self.regions.iter().copied().max().unwrap_or(0) + self.stranded
    }
}

/// Where a pin can be entered.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub ports: Vec<Port>,
    /// For each port.
    pub landings: Vec<Landing>,
}

/// The place on a pin where a track ends that comes from a point of the grid.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Landing {
    pub at: Vec2,
    /// Whether there is only room for a thin track.
    pub is_thin: bool,
}

pub struct Router<'a> {
    pub task: &'a Task,
    pub maps: Maps,
    pub entries: Vec<Entry>,
    pub routes: Vec<NetRoute>,
    /// For each net, where its planes are.
    sheets: Vec<Vec<Sheet>>,
    pub costs: Costs,
    prices: Prices,
    /// What the history starts with: places that are better left to others.
    bias: Vec<f32>,
    /// How far around a connection to look for ways, in steps.
    margin: usize,
    workers: Vec<Mutex<Worker>>,
    pub watch: &'a Watch,
    /// How many connections there are.
    pub wanted: u32,
    /// Connections of the nets that have been tried once.
    first_ones: u32,
    /// How many points were looked at for each net the last time.
    work: Vec<u64>,
    /// How many were looked at in all, how many of those in rescues, and since the last one that
    /// helped.
    looked: u64,
    in_rescues: u64,
    in_vain: u64,
    /// The same for all routers of a board.
    pub effort: Arc<Effort>,
    round: usize,
    /// Whether the last few rounds were in vain.
    is_stuck: bool,
    /// Whether it looks for the ways of pairs, before the lines are drawn.
    is_planning: bool,
    /// How often something did not fit: its net, layers and place on the grid.
    did_not_fit: HashMap<(u32, u32, ecad_geom::Pt), u32>,
    /// See [`pairs::rivals`](crate::pairs::rivals).
    rivals: HashMap<GateId, Vec<(u32, GateId)>>,
    pub log: bool,
    started: std::time::Instant,
}

/// How many points of the grid were looked at for a board.
#[derive(Default, Debug)]
pub struct Effort {
    /// The most that a router needed without rescues.
    usual: AtomicU64,
    in_rescues: AtomicU64,
    /// Whether to stop soon where something finds no way.
    pub is_short: bool,
}

impl Effort {
    pub fn new(is_short: bool) -> Effort {
        Effort { is_short, ..Effort::default() }
    }

    /// Whether what is still open is not worth more time.
    pub fn is_over(&self) -> bool {
        /// So many times more than usual, but not more than this, which takes some minutes.
        const IN_ALL: (u64, u64) = (40, 1_500_000_000);
        self.is_short || self.in_rescues.load(Relaxed) > IN_ALL.1.min(IN_ALL.0 * self.usual.load(Relaxed))
    }
}

/// A connection that has not been made: two pins of a net, and where they are.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Open {
    pub net: u32,
    pub from: Vec2,
    pub to: Vec2,
    /// Whether things that do not move are in the way.
    pub is_impossible: bool,
    /// Whether the net may have no tracks or vias where it would need them.
    pub is_forbidden: bool,
}

/// The room that one thread works with.
#[derive(Default)]
struct Worker {
    scratch: Scratch,
    own: Own,
}

/// What one worker does: a net and the wires to route again.
struct Job {
    net: u32,
    /// What it keeps.
    route: NetRoute,
    window: Window,
}

const MM: f64 = 1e6;

impl<'a> Router<'a> {
    pub fn new(task: &'a Task, step: f64, watch: &'a Watch) -> Router<'a> {
        Router::with_maps(task, Maps::new(task, step, None), watch)
    }

    /// A router for nearly the same task as another one, whose ways fit into it.
    pub fn after(old: &Router<'_>, task: &'a Task, watch: &'a Watch) -> Router<'a> {
        let mut new = Router::with_maps(task, Maps::new(task, old.maps.grid.step, Some(&old.maps)), watch);
        new.log = old.log;
        new.effort = old.effort.clone();
        new
    }

    fn with_maps(task: &'a Task, maps: Maps, watch: &'a Watch) -> Router<'a> {
        let step = maps.grid.step;
        let world = World::new(task);
        let entries: Vec<Entry> = (0..task.pins.len()).into_par_iter().map(|p| entry(task, &maps, &world, p)).collect();
        let layers = (0..task.layers.len()).map(|l| {
            // Tracks across one layer and down the next are less in each other's way.
            const OTHER_WAY: f32 = 1.2;
            wished_way(task, l).unwrap_or_else(|| by_way(task.prices[l], OTHER_WAY, l % 2 == 0))
        });
        let costs = Costs { via: (task.via_price * MM / step) as f32, layers: layers.collect(), conflict: 0.5 };
        let threads = rayon::current_num_threads() + 1;
        let mut maps = maps;
        let mut sheets = sheets(task, &maps);
        let sheet = maps.grid.sheet;
        join_covered(task, &maps, &mut sheets, |pin, layer| entries[pin as usize].ports.iter().any(|p| p.node as usize / sheet == layer));
        for (layer, x, y) in sheets.iter().flatten().flat_map(|s| s.bridges(&maps.grid)) {
            let i = maps.history_at(layer, x, y);
            maps.history[i] = 0.7;
        }
        crate::quiet::learn(task, &mut maps);
        Router {
            task,
            sheets,
            bias: maps.history.clone(),
            prices: Prices::new(&maps),
            maps,
            entries,
            routes: vec![NetRoute::default(); task.nets.len()],
            costs,
            margin: 0,
            workers: (0..threads).map(|_| Mutex::default()).collect(),
            watch,
            wanted: 0,
            first_ones: 0,
            work: vec![0; task.nets.len()],
            looked: 0,
            in_rescues: 0,
            in_vain: 0,
            effort: Arc::default(),
            round: 0,
            is_stuck: false,
            is_planning: false,
            did_not_fit: HashMap::new(),
            rivals: crate::pairs::rivals(task),
            log: false,
            started: std::time::Instant::now(),
        }
    }

    /// Tells what is going on, with the seconds since the start.
    pub fn say(&self, what: impl Fn() -> String) {
        if self.log {
            eprintln!("{:6.2} {}", self.started.elapsed().as_secs_f64(), what());
        }
    }

    /// The columns and rows of a node.
    fn place(&self, node: u32) -> (usize, usize) {
        let i = node as usize % self.maps.grid.sheet;
        (i % self.maps.grid.columns, i / self.maps.grid.columns)
    }

    fn layer(&self, node: u32) -> usize {
        node as usize / self.maps.grid.sheet
    }

    pub fn run(&mut self) {
        let nets = self.nets();
        self.wanted = nets.iter().map(|&n| self.connections(n)).sum();
        self.watch.set(0, self.wanted);
        self.route(&nets.iter().map(|&n| (n, Vec::new())).collect::<Vec<_>>());
        self.say(|| format!("{} connections are impossible", self.routes.iter().map(|r| r.hopeless()).sum::<u32>()));
        self.negotiate(&nets, 60);
        self.settle_fights(&nets);
        self.rescue(&nets);
        self.price_planes();
        self.improve_all(&nets);
    }

    fn improve_all(&mut self, nets: &[u32]) {
        self.price_again();
        for _ in 0..3 {
            if self.watch.is_stopped() {
                return;
            }
            let before = self.cost();
            self.improve(nets);
            self.mend(nets);
            self.say(|| format!("improved: {before:.0} to {:.0}, {:.0} mm", self.cost(), self.length()));
            if self.cost() > before * 0.998 {
                break;
            }
        }
        self.rescue(nets);
    }

    /// Which of these nets could be connected if there were no others.
    pub fn can_connect(&mut self, nets: &[u32]) -> Vec<u32> {
        self.route(&nets.iter().map(|&n| (n, Vec::new())).collect::<Vec<_>>());
        nets.iter().copied().filter(|&n| !self.open(n).iter().any(|o| o.is_impossible)).collect()
    }

    /// Finds ways for the pairs, and for all others only as far as it shows where there is room.
    pub fn plan(&mut self, links: &[u32]) {
        self.is_planning = true;
        let nets = self.nets();
        self.wanted = nets.iter().map(|&n| self.connections(n)).sum();
        self.watch.set(0, self.wanted);
        self.route(&nets.iter().map(|&n| (n, Vec::new())).collect::<Vec<_>>());
        self.negotiate(&nets, 30);
        self.settle_plan(&nets, links);
    }

    /// Like [`Router::plan`], but goes on from the ways that another router found.
    pub fn plan_from(&mut self, old: &Router<'_>, links: &[u32]) {
        self.is_planning = true;
        let kept = self.kept_of(old);
        self.route(&kept);
        let nets = self.nets();
        self.costs.conflict = 2.0;
        self.negotiate(&nets, 30);
        self.settle_plan(&nets, links);
    }

    fn settle_plan(&mut self, nets: &[u32], links: &[u32]) {
        self.settle_fights(nets);
        self.price_planes();
        self.price_again();
        let open = links.iter().filter(|&&n| self.is_open(n)).count();
        self.say(|| format!("{open} of {} pairs have no way yet, {} others", links.len(), self.missing() as usize - open));
    }

    /// Tries harder to find ways for pairs, and better ones. The lines of the pairs do not move any
    /// more later on, so all others need to have a way by now, too.
    pub fn improve_plan(&mut self, links: &[u32]) {
        if self.missing() > 0 {
            let nets = self.nets();
            self.make_room(&nets, links);
        }
        self.costs.conflict = f32::INFINITY;
        if !self.watch.is_stopped() {
            self.improve(links);
        }
    }

    /// Does not let a pair start or end at a gate any more.
    pub fn close_gate(&mut self, net: u32, layer: usize, at: Vec2) {
        let sheet = self.maps.grid.sheet;
        for &p in &self.task.nets[net as usize].pins {
            let entry = &mut self.entries[p as usize];
            let is_open = |(p, l): &(Port, Landing)| l.at != at || p.node as usize / sheet != layer;
            let ports = std::mem::take(&mut entry.ports).into_iter().zip(std::mem::take(&mut entry.landings));
            (entry.ports, entry.landings) = ports.filter(is_open).unzip();
        }
        self.route_again(net);
    }

    /// Routes a net again that must keep away from a place, on some layers or with its vias there.
    pub fn route_elsewhere(&mut self, net: u32, at: Vec2, layers: Option<u32>) {
        /// How far, in steps.
        const FAR: i32 = 4;
        let step = self.maps.grid.step;
        for y in -FAR..=FAR {
            let end = |x: i32| at + Vec2::new(x as f64 * step, y as f64 * step);
            let drill = if layers.is_some() { 0.0 } else { 1.0 };
            self.avoid(&Piece { net, layers: layers.unwrap_or(u32::MAX), a: end(-FAR), b: end(FAR), half: 0.0, drill });
        }
        self.route_again(net);
    }

    /// Takes everything off that was routed for a net.
    pub fn clear(&mut self, net: u32) {
        while !self.routes[net as usize].wires.is_empty() {
            self.remove(net, 0);
        }
    }

    /// Whether the way of a pair is much longer than it would have to be.
    pub fn has_detour(&self, net: u32) -> bool {
        /// So much longer, in nanometres and as a part.
        const MORE: (f64, f64) = (5.0 * MM, 1.4);
        self.routes[net as usize].wires.iter().any(|w| {
            let points: Vec<Vec2> = w.nodes.iter().map(|&n| self.maps.place(self.layer(n), n as usize % self.maps.grid.sheet)).collect();
            let long: f64 = points.windows(2).map(|p| (p[1] - p[0]).length()).sum();
            let d = points[points.len() - 1] - points[0];
            let (far, near) = (d.x.abs().max(d.y.abs()), d.x.abs().min(d.y.abs()));
            long > MORE.0 + MORE.1 * (far - near + near * std::f64::consts::SQRT_2)
        })
    }

    fn route_again(&mut self, net: u32) {
        self.clear(net);
        self.costs.conflict = f32::INFINITY;
        self.route(&[(net, Vec::new())]);
    }

    /// Brings the prices of squares up to date. Before each search, but once for many.
    fn look_at_prices(&mut self) {
        self.prices.update(&mut self.maps, &self.costs);
    }

    fn price_planes(&mut self) {
        for (l, costs) in self.costs.layers.iter_mut().enumerate() {
            *costs = wished_way(self.task, l).unwrap_or([self.task.prices[l]; 3]);
        }
    }

    /// Goes on from the ways that another router found for almost the same board.
    pub fn run_from(&mut self, old: &Router<'_>) {
        let nets = self.nets();
        let kept = self.kept_of(old);
        self.price_planes();
        self.route(&kept);
        self.say(|| format!("{} missing after the pairs, {:.0} mm", self.missing(), self.length()));
        self.costs.conflict = f32::INFINITY;
        self.settle_fights(&nets);
        self.rescue(&nets);
        self.improve_all(&nets);
    }

    /// The wires of another router that can stay.
    fn kept_of(&mut self, old: &Router<'_>) -> Vec<(u32, Vec<Wire>)> {
        let nets = self.nets();
        self.wanted = nets.iter().map(|&n| self.connections(n)).sum();
        self.watch.set(0, self.wanted);
        let is_same = self.maps.grid.is_same(&old.maps.grid);
        let pin_of: HashMap<_, u32> = self.task.pins.iter().enumerate().filter_map(|(i, p)| Some((p.node?, i as u32))).collect();
        let mut kept: Vec<(u32, Vec<Wire>)> = nets.iter().map(|&n| (n, Vec::new())).collect();
        for (net, kept) in kept.iter_mut().filter(|_| is_same) {
            // Pairs that are only joined now had no net of their own there.
            let Some(route) = old.routes.get(*net as usize) else { continue };
            for w in &route.wires {
                let mut w = Wire { spans: OnceLock::new(), ..w.clone() };
                let mut is_known = true;
                for p in w.pins.iter_mut().flatten() {
                    let new = old.task.pins[p.0 as usize].node.and_then(|n| pin_of.get(&n));
                    is_known &= new.is_some();
                    p.0 = new.copied().unwrap_or(p.0);
                }
                if is_known && self.is_free(*net, &w) {
                    kept.push(w);
                }
            }
        }
        kept
    }

    /// Whether nothing that does not move is in the way of a wire.
    fn is_free(&self, net: u32, w: &Wire) -> bool {
        let (wide, neck) = self.maps.of_net[net as usize];
        let sheet = self.maps.grid.sheet;
        let vias = self.maps.via_of[self.task.nets[net as usize].class];
        let is_open = |cell: u32| cell & BLOCKED == FREE || cell & BLOCKED == net;
        w.nodes.windows(2).zip(&w.thin).all(|(s, &thin)| {
            if s[0] as usize / sheet != s[1] as usize / sheet {
                return is_open(self.maps.vias[vias[thin as usize] as usize].cells[s[0] as usize % sheet]);
            }
            let cells = &self.maps.tracks[if thin { neck } else { wide } as usize].cells;
            s.iter().all(|&n| is_open(cells[n as usize]))
        })
    }

    /// What steps cost for a net that some layers are better for than others.
    fn own_costs(&self, net: u32) -> Option<Costs> {
        let dear = &self.task.nets[net as usize].dear;
        let layers = self.costs.layers.iter().zip(dear).map(|(costs, times)| costs.map(|c| c * times)).collect();
        (!dear.is_empty()).then(|| Costs { layers, ..self.costs })
    }

    /// Finds what the wires cost with the current costs.
    fn price_again(&mut self) {
        for net in self.nets() {
            let own_costs = self.own_costs(net);
            let costs = own_costs.as_ref().unwrap_or(&self.costs);
            let mut wires = std::mem::take(&mut self.routes[net as usize].wires);
            for w in &mut wires {
                let steps = w.nodes.windows(2).zip(&w.thin).map(|(s, &thin)| {
                    let (layer, l) = (self.layer(s[0]), self.layer(s[1]));
                    let ((ax, ay), (bx, by)) = (self.place(s[0]), self.place(s[1]));
                    if layer != l {
                        let in_pad = if self.maps.is_in_pad(s[0] as usize % self.maps.grid.sheet) { crate::search::VIA_IN_PAD } else { 1.0 };
                        return in_pad * self.costs.via * if thin { crate::search::SMALL_VIA } else { 1.0 } * (1.0 + self.maps.history[self.maps.history_at(self.maps.grid.layers, ax, ay)]);
                    }
                    let long = (ax as f32 - bx as f32).hypot(ay as f32 - by as f32);
                    long * costs.layers[layer][0] * if thin { self.maps.narrow[net as usize] } else { 1.0 } * (1.0 + self.maps.history[self.maps.history_at(layer, bx, by)])
                });
                w.cost = steps.sum();
            }
            self.routes[net as usize].wires = wires;
        }
    }

    /// Connections that are missing but may still be possible.
    pub fn missing(&self) -> u32 {
        self.routes.iter().map(|r| r.missing - r.hopeless()).sum()
    }

    /// The same for one net.
    pub fn missing_of(&self, net: u32) -> u32 {
        let route = &self.routes[net as usize];
        route.missing - route.hopeless()
    }

    fn is_open(&self, net: u32) -> bool {
        let route = &self.routes[net as usize];
        route.missing > route.hopeless()
    }

    /// Makes room for nets that have no way.
    pub fn rescue(&mut self, nets: &[u32]) {
        self.make_room(nets, &[]);
    }

    /// The same, where `links` count more than others.
    ///
    /// One net after the other takes the way it wants, and those that lay there look for another one.
    /// Places that nets fought for get dearer, so in the end each goes where it is needed the least.
    /// Unlike in [`Router::negotiate`], nothing ever crosses, so it does not go around in circles
    /// where only a few nets are left that all want the same place.
    pub fn make_room(&mut self, nets: &[u32], links: &[u32]) {
        /// What it costs to push another net aside, for each try.
        const PRICES: [f32; 4] = [20.0, 60.0, 10.0, 120.0];
        /// So many ways in vain are enough, or this many for all that is missing.
        const IN_VAIN: (usize, usize) = (300, 1000);
        /// The same if it is to stop soon.
        const SOON: usize = 60;
        let lacking = |r: &Self| r.missing() + 3 * links.iter().map(|&n| r.missing_of(n)).sum::<u32>();
        self.is_stuck = false;
        self.round = 1;
        self.effort.usual.fetch_max(self.looked - self.in_rescues, Relaxed);
        for (i, price) in PRICES.into_iter().enumerate() {
            let before = lacking(self);
            // A short try is always worth it.
            if before == 0 || (i > 0 && self.has_tried_enough()) || self.watch.is_stopped() {
                break;
            }
            let old = self.routes.clone();
            let mut best = (before, None);
            self.margin = 40 * (i + 1);
            let mut queue: VecDeque<u32> = nets.iter().copied().filter(|&n| self.is_open(n)).collect();
            let mut in_vain = 0;
            while let Some(net) = queue.pop_front() {
                let enough = if self.effort.is_short { SOON } else if self.has_tried_enough() { IN_VAIN.0 } else { IN_VAIN.0.max(IN_VAIN.1 / best.0.max(1) as usize) };
                if in_vain > enough || self.watch.is_stopped() {
                    break;
                }
                in_vain += 1;
                let looked = self.looked;
                self.costs.conflict = price;
                self.route(&[(net, self.routes[net as usize].wires.clone())]);
                // It comes last itself: it only has to go again where it crosses the lines between a
                // pair and its pads, which cannot move.
                for other in nets.iter().copied().filter(|&n| n != net).chain([net]) {
                    if self.clear_fights(other) && !queue.contains(&other) {
                        queue.push_back(other);
                    }
                }
                if queue.is_empty() {
                    self.costs.conflict = f32::INFINITY;
                    self.mend(nets);
                    queue.extend(nets.iter().filter(|&&n| self.is_open(n)));
                }
                let work = self.looked - looked;
                self.in_rescues += work;
                self.in_vain += work;
                self.effort.in_rescues.fetch_add(work, Relaxed);
                let now = lacking(self);
                if now < best.0 {
                    best = (now, Some(self.routes.clone()));
                    (in_vain, self.in_vain) = (0, 0);
                }
            }
            self.say(|| format!("made room: {before} missing to {}", best.0));
            let is_better = best.1.is_some();
            self.restore(best.1.unwrap_or(old));
            self.maps.set_history(&self.bias);
            // Pairs can also get thinner lines or run apart, so this need not go on for long.
            if !links.is_empty() && !is_better {
                break;
            }
        }
        self.costs.conflict = f32::INFINITY;
    }

    /// Whether more rescues are not worth the time. Counts points that were looked at, since the
    /// result must not depend on how fast the computer is.
    fn has_tried_enough(&self) -> bool {
        /// So many times more than it usually takes, since the last one that helped.
        const IN_VAIN: u64 = 10;
        self.in_vain > IN_VAIN * self.effort.usual.load(Relaxed) || self.effort.is_over()
    }

    /// Takes away wires of a net until none is in conflict. Says whether there were any.
    fn clear_fights(&mut self, net: u32) -> bool {
        let mut had_some = false;
        loop {
            let bad = self.fights(net);
            let Some((wire, _)) = bad.iter().enumerate().filter(|b| *b.1 > 0).max_by_key(|b| *b.1) else { return had_some };
            self.remove(net, wire);
            had_some = true;
        }
    }

    pub fn restore(&mut self, old: Vec<NetRoute>) {
        let new = std::mem::replace(&mut self.routes, old);
        for r in &new {
            self.maps.count(&r.spans, false);
        }
        for r in &self.routes {
            self.maps.count(&r.spans, true);
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.watch.is_stopped()
    }

    /// Counts the copper of all nets where their ways on the grid are, not where it was moved.
    pub fn back_to_grid(&mut self) {
        for net in self.nets() {
            let spans = self.cover(net, &self.routes[net as usize].wires);
            self.routes[net as usize].moved.clear();
            let old = std::mem::replace(&mut self.routes[net as usize].spans, spans);
            self.maps.count(&old, false);
            self.maps.count(&self.routes[net as usize].spans, true);
        }
    }

    /// Makes a place more expensive for good, as something did not fit there, and closes it if that
    /// happens again and again.
    pub fn avoid(&mut self, p: &Piece) {
        const TOO_OFTEN: u32 = 3;
        let middle = (p.a + p.b).scaled(0.5 / self.maps.grid.step).round();
        let often = self.did_not_fit.entry((p.net, p.layers, middle)).or_default();
        *often += 1;
        let is_closed = *often >= TOO_OFTEN;
        let grid = &self.maps.grid;
        let [x0, y0, x1, y1] = grid.around(&ecad_geom::Rect::of([p.a.round(), p.b.round()]), grid.step);
        let (mut closed, mut places) = (Vec::new(), Vec::new());
        let layers: Vec<usize> = if p.drill > 0.0 { vec![grid.layers] } else { (0..grid.layers).filter(|l| p.layers >> l & 1 == 1).collect() };
        for (x, y) in (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))) {
            if (closest(grid.point(y * grid.columns + x), p.a, p.b) - grid.point(y * grid.columns + x)).length() > grid.step {
                continue;
            }
            places.extend(layers.iter().map(|&layer| self.maps.history_at(layer, x, y)));
            if is_closed && p.net != 0 {
                let span = |map: usize| Span { map: map as u16, row: y as u16, from: x as u16, to: x as u16 + 1 };
                let count = self.maps.grid.layers;
                let all = self.maps.tracks.len() * count;
                if p.drill > 0.0 {
                    closed.extend(self.maps.via_of[self.task.nets[p.net as usize].class].map(|v| span(all + v as usize)));
                } else {
                    let (wide, neck) = self.maps.of_net[p.net as usize];
                    closed.extend(layers.iter().flat_map(|l| [wide, neck].map(|m| span(m as usize * count + l))));
                }
            }
        }
        for i in places {
            self.bias[i] += 5.0;
            self.maps.learn(i, 5.0);
        }
        self.maps.block(&closed);
    }

    /// Routes nets again and again, until none are in the way of others.
    fn negotiate(&mut self, nets: &[u32], rounds: usize) {
        /// Above this, a search looks at half the board before it crosses another net. What was learned
        /// about places goes on making them dearer. Once few wires are left in conflict, they have to give in.
        const DEAREST: f32 = 20.0;
        const FEW: f64 = 0.3;
        // So many rounds without getting better are enough. Pairs are few and matter most.
        let patience = if self.is_planning { 14 } else { 6 };
        let mut best = (usize::MAX, 0);
        let mut most = 0;
        for round in 1..=rounds {
            self.round = round;
            let mut again = Vec::new();
            let mut fights = 0;
            for &net in nets {
                let bad = self.fights(net);
                fights += bad.iter().filter(|&&b| b > 0).count();
                let has_planes = self.has_planes(net);
                if bad.iter().any(|&b| b > 0) || self.is_open(net) || has_planes {
                    let route = &self.routes[net as usize];
                    let kept = route.wires.iter().zip(&bad).filter(|(_, b)| **b == 0).map(|(w, _)| w.clone());
                    again.push((net, kept.collect()));
                }
            }
            self.say(|| format!("round {round}: {} nets, {fights} wires in conflict, {} missing, {:.0} mm", again.len(), self.missing(), self.length()));
            self.watch.set(self.wanted.saturating_sub(self.missing() + fights as u32), self.wanted);
            if self.watch.is_stopped() {
                break;
            }
            let bad = fights + self.missing() as usize;
            if bad < best.0 {
                best = (bad, round);
            } else if fights > 0 && round > best.1 + patience {
                break;
            }
            self.is_stuck = round > best.1 + 2;
            if fights == 0 {
                // What the planes need may have changed since they were connected.
                let before = (self.wire_count(), self.missing());
                self.route(&again);
                if (self.wire_count(), self.missing()) == before {
                    break;
                }
                continue;
            }
            most = most.max(fights);
            if self.costs.conflict < DEAREST || (fights as f64) < FEW * most as f64 {
                self.costs.conflict = (self.costs.conflict * 1.35).min(1e4);
            }
            self.margin += 5;
            self.route_all(&again, true);
        }
    }

    pub fn is_routed(&self, net: u32) -> bool {
        net != 0 && self.task.nets[net as usize].pins.len() > 1
    }

    /// Half the way around a net's pins.
    fn span_of(&self, net: u32) -> i64 {
        let pins = self.task.nets[net as usize].pins.iter().map(|&p| self.task.pins[p as usize].center.round());
        let size = ecad_geom::Rect::of(pins).size();
        size.0 + size.1
    }

    fn wire_count(&self) -> usize {
        self.routes.iter().map(|r| r.wires.len()).sum()
    }

    /// Millimetres of track.
    pub fn length(&self) -> f64 {
        let grid = &self.maps.grid;
        let steps = self.routes.iter().flat_map(|r| &r.wires).flat_map(|w| w.nodes.windows(2));
        let long = steps.map(|w| {
            let ((ax, ay), (bx, by)) = (self.place(w[0]), self.place(w[1]));
            (ax as f64 - bx as f64).hypot(ay as f64 - by as f64)
        });
        long.sum::<f64>() * grid.step / MM
    }

    fn cost(&self) -> f64 {
        self.routes.iter().flat_map(|r| &r.wires).map(|w| w.cost as f64).sum()
    }

    /// At how many points wires cross others, for a net that is not where the maps have it.
    fn crossed(&self, net: u32, wires: &[Wire], others: impl Fn(u32, usize) -> u32, own: &Own) -> u32 {
        let sheet = self.maps.grid.sheet;
        let (wide, neck) = self.maps.of_net[net as usize];
        let vias = self.maps.via_of[self.task.nets[net as usize].class].map(|v| &self.maps.vias[v as usize].cells);
        let steps = wires.iter().flat_map(|w| w.nodes.windows(2).zip(&w.thin));
        let bad = steps.filter(|(s, thin)| {
            if s[0] as usize / sheet != s[1] as usize / sheet {
                let i = s[0] as usize % sheet;
                return others(vias[**thin as usize][i], own.of_vias(**thin) + i) > 0;
            }
            let map = if **thin { neck } else { wide } as usize;
            let cells = &self.maps.tracks[map].cells;
            [s[0], s[1]].iter().any(|&n| others(cells[n as usize], own.of_tracks(map) + n as usize) > 0)
        });
        bad.count() as u32 + wires.iter().map(|w| self.gate_fights(w)).sum::<u32>()
    }

    /// The gates of a pair where a wire starts and ends.
    fn gate_ids(&self, w: &Wire) -> impl Iterator<Item = GateId> {
        // Pads with a hole have some at the same place on several layers.
        let layers = [w.nodes[0], w.nodes[w.nodes.len() - 1]].map(|n| self.layer(n));
        w.pins.into_iter().zip(layers).filter_map(|(end, l)| {
            let (p, end) = end?;
            let i = self.task.pins[p as usize].gates.iter().position(|g| g.at == end.at && g.layer == l)?;
            Some((p, i as u32))
        })
    }

    /// How many nets use something where a gate needs the room.
    fn users(&self, gate: GateId) -> u32 {
        let Some(rivals) = self.rivals.get(&gate) else { return 0 };
        rivals.iter().filter(|(net, id)| self.routes[*net as usize].wires.iter().any(|w| self.gate_ids(w).any(|i| i == *id))).count() as u32
    }

    fn gate_fights(&self, w: &Wire) -> u32 {
        self.gate_ids(w).map(|id| self.users(id)).sum()
    }

    /// For each wire of a net, at how many of its points others are in the way.
    fn fights(&self, net: u32) -> Vec<u32> {
        let sheet = self.maps.grid.sheet;
        let (wide, neck) = self.maps.of_net[net as usize];
        let vias = self.maps.via_of[self.task.nets[net as usize].class].map(|v| &self.maps.vias[v as usize].cells);
        let of = |w: &Wire| {
            let steps = w.nodes.windows(2).zip(&w.thin);
            let bad = steps.filter(|(s, thin)| {
                if s[0] as usize / sheet != s[1] as usize / sheet {
                    return vias[**thin as usize][s[0] as usize % sheet] >> USE_BITS > 1;
                }
                let cells = &self.maps.tracks[if **thin { neck } else { wide } as usize].cells;
                cells[s[0] as usize] >> USE_BITS > 1 || cells[s[1] as usize] >> USE_BITS > 1
            });
            bad.count() as u32 + self.gate_fights(w)
        };
        self.routes[net as usize].wires.iter().map(of).collect()
    }

    /// Makes the places of conflicts more expensive for good.
    fn remember_fights(&mut self, net: u32, by: f32) {
        let sheet = self.maps.grid.sheet;
        let (wide, neck) = self.maps.of_net[net as usize];
        let via_maps = self.maps.via_of[self.task.nets[net as usize].class];
        let mut places = Vec::new();
        for w in &self.routes[net as usize].wires {
            let before = places.len();
            for (s, thin) in w.nodes.windows(2).zip(&w.thin) {
                let (layer, i) = (self.layer(s[1]), s[1] as usize % sheet);
                let (x, y) = self.place(s[1]);
                if self.layer(s[0]) != layer {
                    if self.maps.vias[via_maps[*thin as usize] as usize].cells[i] >> USE_BITS > 1 {
                        places.push(self.maps.history_at(self.maps.grid.layers, x, y));
                    }
                } else if self.maps.tracks[if *thin { neck } else { wide } as usize].cells[s[1] as usize] >> USE_BITS > 1 {
                    places.push(self.maps.history_at(layer, x, y));
                }
            }
            if self.is_stuck && places.len() > before {
                // It is not the place that is wrong, but that these nets cross at all.
                places.extend(w.nodes.iter().map(|&n| {
                    let (x, y) = self.place(n);
                    self.maps.history_at(self.layer(n), x, y)
                }));
            }
        }
        places.sort_unstable();
        places.dedup();
        for p in places {
            self.maps.learn(p, by);
        }
        /// How many steps of the grid a gate is worth.
        const GATE: f32 = 10.0;
        let gates: Vec<GateId> = self.routes[net as usize].wires.iter().flat_map(|w| self.gate_ids(w)).filter(|&g| self.users(g) > 0).collect();
        for (p, i) in gates {
            let g = &self.task.pins[p as usize].gates[i as usize];
            let sheet = self.maps.grid.sheet;
            let entry = &mut self.entries[p as usize];
            for (port, _) in entry.ports.iter_mut().zip(&entry.landings).filter(|(p, l)| l.at == g.at && p.node as usize / sheet == g.layer) {
                port.cost += by * GATE;
            }
        }
    }

    /// Routes nets again, but for the wires that they keep.
    fn route(&mut self, nets: &[(u32, Vec<Wire>)]) {
        self.route_all(nets, false);
    }

    /// Whether a net still is in conflict, now that others were routed again. Keeps what is not.
    fn is_needed(&self, job: &mut Job) -> bool {
        let bad = self.fights(job.net);
        let route = &self.routes[job.net as usize];
        job.route.wires = route.wires.iter().zip(&bad).filter(|(_, b)| **b == 0).map(|(w, _)| w.clone()).collect();
        job.route.wires.len() < route.wires.len() || self.is_open(job.net) || self.has_planes(job.net)
    }

    /// The same, or if `lazy`, only what still is in conflict when it is its turn.
    fn route_all(&mut self, nets: &[(u32, Vec<Wire>)], lazy: bool) {
        /// So many nets go at the same time, or more if they are far apart. The choice must not
        /// depend on the number of threads, so that the result does not either.
        const TOGETHER: usize = 16;
        const APART: usize = 64;
        let mut queue: Vec<Job> = nets.iter().map(|(net, kept)| self.job(*net, kept.clone())).collect();
        // Those that take about as long go together, so that no core has to wait.
        queue.sort_by_key(|j| Reverse(self.work[j.net as usize]));
        while !queue.is_empty() {
            let mut batch: Vec<Job> = Vec::new();
            let mut rest = Vec::new();
            for mut job in queue {
                if lazy && !self.is_needed(&mut job) {
                    continue;
                }
                let meets = |w: &Window| {
                    let o = &job.window;
                    w.x0 < o.x1 && o.x0 < w.x1 && w.y0 < o.y1 && o.y0 < w.y1
                };
                if batch.len() < APART && !batch.iter().any(|b| meets(&b.window)) { batch.push(job) } else { rest.push(job) }
            }
            let more = TOGETHER.saturating_sub(batch.len()).min(rest.len());
            queue = rest.split_off(more);
            batch.extend(rest);
            self.look_at_prices();
            let this = &*self;
            let done: Vec<(Job, NetRoute, u32, u64)> = batch.into_par_iter().with_max_len(1).map(|job| this.work(job.net, |scratch, own| {
                let before = scratch.visited + scratch.guide.visited;
                let islands = this.islands(job.net, Some(own));
                let route = this.connect(job.net, job.route.clone(), &mut Vec::new(), islands.as_ref(), scratch, own);
                let crossed = this.crossed(job.net, &route.wires, |cell, bit| own.others(cell, bit), own);
                let route = NetRoute { spans: this.cover(job.net, &route.wires), ..route };
                (job, route, crossed, scratch.visited + scratch.guide.visited - before)
            })).collect();
            if self.round == 0 {
                self.first_ones += done.iter().map(|d| self.connections(d.0.net)).sum::<u32>();
                self.watch.set(self.first_ones, self.wanted);
            }
            let mut again = Vec::new();
            for (i, (job, route, crossed, work)) in done.into_iter().enumerate() {
                let net = job.net;
                self.work[net as usize] = work;
                self.looked += work;
                self.maps.count(&self.routes[net as usize].spans, false);
                self.maps.count(&route.spans, true);
                let old = std::mem::replace(&mut self.routes[net as usize], route);
                // Another one of the batch may have taken the same place. At first that is fine.
                if self.round > 0 && i > 0 && self.fights(net).iter().sum::<u32>() > crossed {
                    self.maps.count(&self.routes[net as usize].spans, false);
                    self.maps.count(&old.spans, true);
                    self.routes[net as usize] = old;
                    again.push(job);
                    continue;
                }
                self.remember_fights(net, if self.is_stuck { 2.0 } else { 0.4 });
            }
            again.append(&mut queue);
            queue = again;
        }
    }

    fn job(&self, net: u32, kept: Vec<Wire>) -> Job {
        let pins = self.task.nets[net as usize].pins.iter().map(|&p| self.task.pins[p as usize].center.round());
        let grid = &self.maps.grid;
        let [x0, y0, x1, y1] = grid.around(&ecad_geom::Rect::of(pins), 2.0 * MM);
        let old = &self.routes[net as usize];
        let route = NetRoute { wires: kept, spans: Vec::new(), missing: old.missing, regions: old.regions.clone(), stranded: old.stranded, moved: ByNode::default() };
        Job { net, route, window: Window { x0, y0, x1, y1 } }
    }

    fn cover(&self, net: u32, wires: &[Wire]) -> Vec<Span> {
        let of = |w: &Wire| w.spans.get_or_init(|| self.cover_wire(net, w).into()).clone();
        let mut spans = wires.iter().map(of).collect::<Vec<_>>().concat();
        Maps::settle(&mut spans);
        spans
    }

    fn cover_wire(&self, net: u32, w: &Wire) -> Vec<Span> {
        let mut spans = Vec::new();
        let class = self.task.nets[net as usize].class;
        let (wide, neck) = self.maps.of_net[net as usize];
        for run in self.runs(net, w) {
            match run {
                Run::Track { layer, thin, points } => {
                    let half = self.maps.tracks[if thin { neck } else { wide } as usize].half[layer];
                    for p in points.windows(2) {
                        self.maps.cover_line(self.task, class, half, layer, p[0], p[1], &mut spans);
                    }
                }
                Run::Via { at, is_small } => {
                    let map = self.maps.via_of[class][is_small as usize] as usize;
                    self.maps.cover_via(self.task, map, class, at, &mut spans);
                }
            }
        }
        for g in self.gates_of(std::slice::from_ref(w)) {
            for (a, b, half) in g.pieces() {
                self.maps.cover_line(self.task, class, half, g.layer, a, b, &mut spans);
            }
        }
        Maps::settle(&mut spans);
        spans
    }

    /// The gates that wires of pairs start and end at.
    pub fn gates_of(&self, wires: &[Wire]) -> impl Iterator<Item = &Gate> {
        wires.iter().flat_map(|w| self.gate_ids(w)).map(|(p, i)| &self.task.pins[p as usize].gates[i as usize])
    }

    /// The vias and tracks of a wire, as they lie on the board.
    pub fn runs(&self, net: u32, w: &Wire) -> Vec<Run> {
        let sheet = self.maps.grid.sheet;
        let via_maps = self.maps.via_of[self.task.nets[net as usize].class];
        let mut out: Vec<Run> = Vec::new();
        let place = |n: u32| self.maps.place(n as usize / sheet, n as usize % sheet);
        let mut points = vec![place(w.nodes[0])];
        let mut thin = w.thin.first().copied().unwrap_or(false);
        let flush = |points: Vec<Vec2>, layer: usize, thin: bool, out: &mut Vec<Run>| {
            let points = straightened(points);
            if points.len() > 1 {
                out.push(Run::Track { layer, thin, points });
            }
        };
        if let Some((_, l)) = w.pins[0] {
            let first = w.nodes[0] as usize / sheet;
            flush(vec![l.at, points[0]], first, thin || l.is_thin, &mut out);
        }
        for (s, &t) in w.nodes.windows(2).zip(&w.thin) {
            let (from, to) = (s[0] as usize / sheet, s[1] as usize / sheet);
            if from != to {
                let at = self.maps.via_place(via_maps[t as usize] as usize, s[0] as usize % sheet);
                points.push(at);
                flush(std::mem::take(&mut points), from, thin, &mut out);
                out.push(Run::Via { at, is_small: t });
                points = vec![at, place(s[1])];
                continue;
            }
            if t != thin && points.len() > 1 {
                let last = points[points.len() - 1];
                flush(std::mem::replace(&mut points, vec![last]), from, thin, &mut out);
            }
            thin = t;
            points.push(place(s[1]));
        }
        let layer = w.nodes.last().map_or(0, |&n| n as usize / sheet);
        let last = points[points.len() - 1];
        flush(points, layer, thin, &mut out);
        if let Some((_, l)) = w.pins[1] {
            flush(vec![last, l.at], layer, thin || l.is_thin, &mut out);
        }
        out
    }

    /// The pieces of a net's planes. `own` says where the net is counted in the maps, if it is.
    fn islands(&self, net: u32, own: Option<&Own>) -> Option<Islands> {
        let sheets = &self.sheets[net as usize];
        (!sheets.is_empty()).then(|| Islands::find(&self.maps, net, sheets, own))
    }

    /// Lets a thread work on a net that stays counted in the maps.
    fn work<T>(&self, net: u32, f: impl FnOnce(&mut Scratch, &Own) -> T) -> T {
        let me = rayon::current_thread_index().unwrap_or(self.workers.len() - 1);
        let Worker { scratch, own } = &mut *self.workers[me].lock().unwrap();
        let planes = self.sheets[net as usize].iter().map(|s| s.map);
        own.mark(&self.maps, net, self.task.nets[net as usize].class, planes, &self.routes[net as usize].spans);
        let out = f(scratch, own);
        own.clear();
        out
    }

    /// Joins everything of a net that is not connected yet, as far as there are ways. `lost` has
    /// pairs of pins and pieces of planes that need not be tried, and gets those that did not work.
    fn connect(&self, net: u32, route: NetRoute, lost: &mut Vec<(usize, usize)>, islands: Option<&Islands>, scratch: &mut Scratch, own: &Own) -> NetRoute {
        let NetRoute { mut wires, mut regions, mut stranded, .. } = route;
        let task = self.task;
        let pins = &task.nets[net as usize].pins;
        let class = task.nets[net as usize].class;
        let own_costs = self.own_costs(net);
        let grid = &self.maps.grid;
        let sheet = grid.sheet;
        self.trim(pins, &mut wires, islands);
        if self.costs.conflict.is_finite() {
            stranded = 0;
        }
        let mut parts = Joined::new(self, pins, islands);
        wires.iter().for_each(|w| parts.add(w));
        let first_island = pins.len();
        let first_wire = first_island + islands.map_or(0, |i| i.sizes.len());
        let missing = loop {
            let part_of: Vec<usize> = (0..parts.count()).map(|i| parts.of(i)).collect();
            let region_of = regions_of(&part_of, &regions);
            let separate = || {
                let kept = (first_island..first_wire).filter(|i| islands.is_some_and(|all| all.kept[i - first_island]));
                let mut separate: Vec<usize> = (0..pins.len()).chain(kept).map(|i| part_of[i]).collect();
                separate.sort_unstable();
                separate.dedup();
                separate.len() as u32 - 1
            };
            if self.watch.is_stopped() {
                break separate();
            }
            let given_up: Vec<(u32, u32)> = lost.iter().map(|&(a, b)| (part_of[a] as u32, part_of[b] as u32)).collect();
            let next = match islands {
                Some(i) => next_part(&part_of, &region_of, pins.len(), first_island, i, &given_up).map(|(from, to)| {
                    let at = match from.checked_sub(first_island) {
                        None => task.pins[pins[from] as usize].center,
                        Some(island) => i.points(island as u32).next().map_or(Vec2::default(), |(_, x, y)| grid.point(y * grid.columns + x)),
                    };
                    ((from, at), (to, at))
                }),
                None => self.nearest_parts(pins, &wires, &part_of, &region_of, &given_up),
            };
            let Some((from, to)) = next else { break separate() };
            // It looks from the end first, which should be the smaller part.
            let is_start = |i: usize| part_of[i] == part_of[to.0];
            let mut starts = Vec::new();
            let mut ends = Vec::new();
            for (i, &p) in pins.iter().enumerate() {
                let ports = &self.entries[p as usize].ports;
                let list = if is_start(i) { &mut starts } else { &mut ends };
                let gates = &task.pins[p as usize].gates;
                if gates.is_empty() {
                    list.extend(ports);
                    continue;
                }
                for (k, g) in gates.iter().enumerate() {
                    let users = self.users((p, k as u32));
                    let more = if users > 0 { users as f32 * self.costs.conflict * (g.cost() / grid.step) as f32 } else { 0.0 };
                    if more < f32::INFINITY {
                        let own = ports.iter().zip(&self.entries[p as usize].landings).filter(|(q, l)| l.at == g.at && q.node as usize / sheet == g.layer);
                        list.extend(own.map(|(q, _)| Port { cost: q.cost + more, ..*q }));
                    }
                }
            }
            let mut vias = Vec::new();
            for (i, w) in wires.iter().enumerate() {
                let list = if is_start(first_wire + i) { &mut starts } else { &mut ends };
                list.extend(w.nodes.iter().map(|&node| Port { node, cost: 0.0, side: false }));
                for s in w.nodes.windows(2).filter(|s| s[0] as usize / sheet != s[1] as usize / sheet) {
                    let at = s[0] as usize % sheet;
                    vias.push(at as u32);
                    list.extend((0..grid.layers).map(|l| Port { node: (l * sheet + at) as u32, cost: 0.0, side: false }));
                }
            }
            let (mut start_islands, mut end_islands) = (Vec::new(), Vec::new());
            if let Some(islands) = islands {
                let mut has_pins = vec![false; part_of.len()];
                part_of[..pins.len()].iter().for_each(|&p| has_pins[p] = true);
                // Pieces that no pin is on are of no use. But if all pads are on one side, a way has to
                // go to the plane on another layer first, and that joins the others.
                let is_empty = |i: usize| !islands.kept[i - first_island] && !has_pins[part_of[i]];
                let largest = (first_island..first_wire).filter(|_| pins.len() > 2 || task.nets[net as usize].is_ground).max_by_key(|&i| (islands.sizes[i - first_island], usize::MAX - i));
                for i in first_island..first_wire {
                    let is_wanted = !is_empty(i) || largest == Some(i);
                    start_islands.push(is_start(i));
                    end_islands.push(!is_start(i) && is_wanted);
                }
            }
            let query = Query {
                maps: &self.maps,
                own,
                net,
                class,
                costs: own_costs.as_ref().unwrap_or(&self.costs),
                prices: &self.prices,
                starts: &starts,
                ends: &ends,
                window: Window { x0: 0, y0: 0, x1: 0, y1: 0 },
                vias: &vias,
                via_distance: task.classes[class].via.drill + task.hole_gap,
                planes: islands.map(|islands| Planes { islands, starts: &start_islands, ends: &end_islands }),
                is_pair: !task.pins[pins[0] as usize].gates.is_empty(),
                barred: task.nets[net as usize].barred,
                no_vias: task.nets[net as usize].no_vias,
            };
            let far = (from.1 - to.1).length();
            let near = ecad_geom::Rect::of([from.1.round(), to.1.round()]);
            let mut way = None;
            let mut saw_all = false;
            // Before it looks at more of the board, it makes sure that neither side is shut in. Other
            // nets that must not be crossed can do that, too, and then the room may be larger.
            let more = if self.costs.conflict.is_finite() { 0 } else { 500_000 };
            for (wider, few) in [(1.0, 20_000), (4.0, more), (1e9, 0)] {
                let margin = ((3.0 * MM + 0.3 * far) + self.margin as f64 * grid.step) * wider;
                let [x0, y0, x1, y1] = grid.around(&near, margin);
                let window = Window { x0: x0 / SQUARE * SQUARE, y0: y0 / SQUARE * SQUARE, x1, y1 };
                way = Query { window, ..query }.run(scratch);
                saw_all = (x0, y0, x1, y1) == (0, 0, grid.columns, grid.rows);
                if way.is_some() || saw_all {
                    break;
                }
                let all = Window { x0: 0, y0: 0, x1: grid.columns, y1: grid.rows };
                if few > 0 && (Query { window: all, ..query }).is_shut_in(scratch, few) {
                    saw_all = true;
                    break;
                }
            }
            let give_up = |lost: &mut Vec<(usize, usize)>| {
                // Every part has a pin or a piece of a plane, and they come first.
                lost.push((part_of[from.0], part_of[to.0]));
            };
            let Some(way) = way else {
                if saw_all && self.costs.conflict.is_finite() {
                    // Other nets were no obstacle, so it will never work.
                    let own = |part: usize| part_of[..pins.len()].iter().filter(|&&p| p == part).count();
                    let (a, b) = (part_of[from.0], part_of[to.0]);
                    let apart = if own(a) <= own(b) { a } else { b };
                    if own(apart) > 0 {
                        let next = regions.iter().copied().max().unwrap_or(0) + 1;
                        regions.resize(pins.len(), 0);
                        (0..pins.len()).filter(|&i| part_of[i] == apart).for_each(|i| regions[i] = next);
                        continue;
                    }
                    stranded += 1;
                }
                give_up(lost);
                continue;
            };
            let pin_at = |node: u32, at_start: bool| {
                let own = pins.iter().enumerate().filter(|(i, _)| is_start(*i) == at_start);
                own.map(|(_, &p)| p).find_map(|p| {
                    let entry = &self.entries[p as usize];
                    let i = entry.ports.iter().position(|q| q.node == node)?;
                    Some((p, entry.landings[i]))
                })
            };
            let ends = [pin_at(way.nodes[0], true), pin_at(way.nodes[way.nodes.len() - 1], false)];
            let thin = query.thin_steps(&way.nodes);
            if way.nodes.len() < 2 {
                // Two parts share a point but were not seen as connected. That cannot get better.
                give_up(lost);
                continue;
            }
            wires.push(Wire { thin, pins: ends, nodes: way.nodes, cost: way.cost, spans: OnceLock::new() });
            parts.add(&wires[wires.len() - 1]);
        };
        self.trim(pins, &mut wires, islands);
        stranded = stranded.min(missing - regions.iter().copied().max().unwrap_or(0).min(missing));
        let missing = missing.max(regions.iter().copied().max().unwrap_or(0));
        NetRoute { wires, spans: Vec::new(), missing, regions, stranded, moved: ByNode::default() }
    }

    /// The two parts of a net that are closest to each other: a pin or wire of each, and where.
    #[allow(clippy::type_complexity)]
    fn nearest_parts(&self, pins: &[u32], wires: &[Wire], part_of: &[usize], region_of: &HashMap<usize, u32>, but: &[(u32, u32)]) -> Option<((usize, Vec2), (usize, Vec2))> {
        if part_of.iter().all(|&p| p == part_of[0]) {
            return None;
        }
        let grid = &self.maps.grid;
        let mut points: Vec<(usize, Vec2)> = Vec::new();
        points.extend(pins.iter().enumerate().map(|(i, &p)| (i, self.task.pins[p as usize].center)));
        const EACH: usize = 16;
        for (i, w) in wires.iter().enumerate() {
            points.extend(w.nodes.iter().step_by(EACH).chain(w.nodes.last()).map(|&n| (pins.len() + i, grid.point(n as usize % grid.sheet))));
        }
        let mut best = None;
        let mut least = f64::INFINITY;
        for (i, a) in points.iter().enumerate() {
            for b in &points[..i] {
                let (p, q) = (part_of[a.0] as u32, part_of[b.0] as u32);
                if p == q {
                    continue;
                }
                let far = (a.1 - b.1).length();
                let same_region = region_of.get(&part_of[a.0]) == region_of.get(&part_of[b.0]);
                if far < least && same_region && !but.contains(&(p, q)) && !but.contains(&(q, p)) {
                    least = far;
                    best = Some((*a, *b));
                }
            }
        }
        best
    }

    /// Cuts off ends of wires that lead nowhere, or that run on in a plane that they have reached.
    fn trim(&self, pins: &[u32], wires: &mut Vec<Wire>, islands: Option<&Islands>) {
        if wires.is_empty() {
            return;
        }
        let sheet = self.maps.grid.sheet;
        let island_at = |n: u32| {
            let (x, y) = self.place(n);
            islands.and_then(|i| i.at(n as usize / sheet, x, y))
        };
        // The points of all ends, and whether one of the pins can be entered there.
        let loose = |w: &Wire| w.pins.iter().any(|p| p.is_none());
        let mut of_loose: Vec<u32> = wires.iter().filter(|w| loose(w)).flat_map(|w| w.nodes.iter().copied()).collect();
        if of_loose.is_empty() {
            return;
        }
        of_loose.sort_unstable();
        let ports = pins.iter().flat_map(|&p| &self.entries[p as usize].ports).map(|q| q.node);
        let on_pin: HashSet<u32> = ports.filter(|n| of_loose.binary_search(n).is_ok()).collect();
        let points = |w: &Wire| {
            let mut own: Vec<u32> = w.nodes.clone();
            for s in w.nodes.windows(2).filter(|s| s[0] as usize / sheet != s[1] as usize / sheet) {
                own.extend((0..self.maps.grid.layers).map(|l| (l * sheet + s[0] as usize % sheet) as u32));
            }
            own.sort_unstable();
            own.dedup();
            own
        };
        // How many wires have a point.
        let mut count: ByNode<u32> = ByNode::default();
        for w in wires.iter() {
            points(w).into_iter().for_each(|n| *count.entry(n).or_default() += 1);
        }
        loop {
            let mut changed = false;
            for w in wires.iter_mut().filter(|w| loose(w)) {
                let is_end = |n: u32| count[&n] > 1 || on_pin.contains(&n);
                // How many points to leave out, seen from an end.
                let extra = |nodes: &mut dyn Iterator<Item = u32>| {
                    let mut last = None;
                    let mut skip = 0;
                    for (i, n) in nodes.enumerate() {
                        let island = island_at(n);
                        if last.is_some() && island != last {
                            return i - 1;
                        }
                        if is_end(n) {
                            return i;
                        }
                        last = island;
                        skip = i + 1;
                    }
                    skip
                };
                let mut skip = [0; 2];
                if w.pins[1].is_none() {
                    skip[1] = extra(&mut w.nodes.iter().rev().copied());
                }
                if w.pins[0].is_none() && skip[1] < w.nodes.len() {
                    skip[0] = extra(&mut w.nodes[..w.nodes.len() - skip[1]].iter().copied());
                }
                if skip == [0; 2] {
                    continue;
                }
                points(w).into_iter().for_each(|n| *count.get_mut(&n).unwrap() -= 1);
                let keep = w.nodes.len() - skip[1];
                w.spans = OnceLock::new();
                w.nodes.truncate(keep);
                w.thin.truncate(keep.saturating_sub(1));
                w.nodes.drain(..skip[0]);
                w.thin.drain(..skip[0].min(w.thin.len()));
                if w.nodes.len() < 2 {
                    w.nodes.clear();
                }
                points(w).into_iter().for_each(|n| *count.get_mut(&n).unwrap() += 1);
                changed = true;
            }
            wires.retain(|w| w.nodes.len() > 1);
            if !changed {
                return;
            }
        }
    }

    /// Takes away wires until nothing is in conflict, and looks for ways that are free.
    fn settle_fights(&mut self, nets: &[u32]) {
        let mut open = Vec::new();
        // Pairs go before others.
        let is_single = |n: u32| self.task.nets[n as usize].pins.iter().all(|&p| self.task.pins[p as usize].gates.is_empty());
        let mut fighting: Vec<(bool, u32, u32)> = nets.iter().map(|&n| (is_single(n), self.fights(n).iter().sum(), n)).filter(|f| f.1 > 0).collect();
        fighting.sort_unstable();
        for (.., net) in fighting.into_iter().rev() {
            // What is removed only makes room, so once a net is clean it stays so.
            if self.clear_fights(net) {
                open.push(net);
            }
        }
        self.costs.conflict = f32::INFINITY;
        self.maps.set_history(&self.bias);
        open.extend(nets.iter().filter(|&&n| self.is_open(n)));
        open.sort_unstable();
        open.dedup();
        self.say(|| format!("{} nets are left without a free way", open.len()));
        let again: Vec<(u32, Vec<Wire>)> = open.iter().map(|&n| (n, self.routes[n as usize].wires.clone())).collect();
        self.route(&again);
    }

    /// Connects pins again that lost their plane.
    pub fn mend(&mut self, nets: &[u32]) {
        let with_planes = nets.iter().filter(|&&n| self.has_planes(n) || self.is_open(n));
        let again: Vec<(u32, Vec<Wire>)> = with_planes.map(|&n| (n, self.routes[n as usize].wires.clone())).collect();
        self.route(&again);
    }

    pub fn has_planes(&self, net: u32) -> bool {
        !self.sheets[net as usize].is_empty()
    }

    /// The nets that there is something to do for.
    pub fn nets(&self) -> Vec<u32> {
        let mut nets: Vec<u32> = (0..self.task.nets.len() as u32).filter(|&n| self.is_routed(n)).collect();
        nets.sort_by_cached_key(|&n| self.span_of(n));
        nets
    }

    /// Says where the copper of a net really is, once it has been moved off the grid.
    pub fn set_copper(&mut self, net: u32, strands: &[&Strand], vias: &[&PlacedVia]) {
        let mut spans = Vec::new();
        let class = self.task.nets[net as usize].class;
        for s in strands {
            for p in s.points.windows(2) {
                self.maps.cover_line(self.task, class, s.half, s.layer, p[0], p[1], &mut spans);
            }
        }
        for v in vias {
            self.maps.cover_via(self.task, self.maps.via_of[class][v.is_small as usize] as usize, class, v.at, &mut spans);
        }
        for g in self.gates_of(&self.routes[net as usize].wires) {
            for (a, b, half) in g.pieces() {
                self.maps.cover_line(self.task, class, half, g.layer, a, b, &mut spans);
            }
        }
        Maps::settle(&mut spans);
        let grid = &self.maps.grid;
        // They were not all right at their points before.
        let is_moved = |v: &&&PlacedVia| (v.at - grid.point(v.cell as usize)).length() > 0.8 * grid.step;
        let moved = vias.iter().filter(is_moved).map(|v| {
            (v.cell, grid.nearest(v.at) as u32)
        });
        self.routes[net as usize].moved = moved.filter(|m| m.0 != m.1).collect();
        let old = std::mem::replace(&mut self.routes[net as usize].spans, spans);
        self.maps.count(&old, false);
        self.maps.count(&self.routes[net as usize].spans, true);
    }

    /// The same for a pair, once it has its two lines. Next to vias these need more room in some places
    /// than the wide track had, and less in others.
    pub fn set_lines(&mut self, net: u32, lines: &[Vec<Piece>; 2]) {
        let mut spans = Vec::new();
        for p in lines.iter().flatten() {
            let class = self.task.nets[p.net as usize].class;
            if p.drill > 0.0 {
                let is_small = self.task.classes[class].small_via.is_some_and(|v| (v.width, v.drill) == (2.0 * p.half, p.drill));
                self.maps.cover_via(self.task, self.maps.via_of[class][is_small as usize] as usize, class, p.a, &mut spans);
            } else {
                self.maps.cover_line(self.task, class, p.half, p.layers.trailing_zeros() as usize, p.a, p.b, &mut spans);
            }
        }
        Maps::settle(&mut spans);
        let old = std::mem::replace(&mut self.routes[net as usize].spans, spans);
        self.maps.count(&old, false);
        self.maps.count(&self.routes[net as usize].spans, true);
        // They stay there, so nobody needs to try to push them aside.
        self.maps.block(&self.routes[net as usize].spans);
    }

    /// The pieces of a net's planes where all copper is now.
    pub fn islands_now(&mut self, net: u32) -> Option<Islands> {
        let spans = self.routes[net as usize].spans.clone();
        self.maps.count(&spans, false);
        let islands = self.islands(net, None);
        self.maps.count(&spans, true);
        islands
    }

    /// The connections of a net that are open where its copper is now.
    pub fn open(&mut self, net: u32) -> Vec<Open> {
        let islands = self.islands_now(net);
        let route = &self.routes[net as usize];
        let pins = &self.task.nets[net as usize].pins;
        let mut parts = Joined::new(self, pins, islands.as_ref());
        parts.moved = Some(&route.moved);
        route.wires.iter().for_each(|w| parts.add(w));
        let part_of: Vec<usize> = (0..pins.len()).map(|i| parts.of(i)).collect();
        let region_of = regions_of(&part_of, &route.regions);
        let mut sizes: BTreeMap<usize, u32> = BTreeMap::new();
        part_of.iter().for_each(|&p| *sizes.entry(p).or_default() += 1);
        let Some(main) = sizes.iter().max_by_key(|s| (*s.1, Reverse(*s.0))).map(|s| *s.0) else { return Vec::new() };
        // Always the nearest pin that does not belong yet, with all that is joined to it.
        let center = |i: usize| self.task.pins[pins[i] as usize].center;
        let mut nearest = vec![(f64::INFINITY, 0); pins.len()];
        let (mut open, mut joining) = (Vec::new(), main);
        let mut has_joined = vec![false; pins.len()];
        loop {
            for i in (0..pins.len()).filter(|&i| part_of[i] == joining) {
                has_joined[i] = true;
                for j in (0..pins.len()).filter(|&j| part_of[j] != joining) {
                    let far = (center(i) - center(j)).length();
                    if far < nearest[j].0 {
                        nearest[j] = (far, i);
                    }
                }
            }
            let next = (0..pins.len()).filter(|&i| !has_joined[i]).min_by(|&a, &b| nearest[a].0.total_cmp(&nearest[b].0));
            let Some(to) = next else { return open };
            let from = nearest[to].1;
            joining = part_of[to];
            let is_impossible = region_of.get(&joining) != region_of.get(&part_of[from]);
            let of = &self.task.nets[net as usize];
            let [a, b] = [from, to].map(|i| self.task.pins[pins[i] as usize].layers());
            let is_forbidden = is_impossible && (a & !of.barred == 0 || b & !of.barred == 0 || of.no_vias && a & b == 0);
            open.push(Open { net, from: center(from), to: center(to), is_impossible, is_forbidden });
        }
    }

    /// Learns where the planes of a net really have copper. `real` tells it for a zone and a layer.
    pub fn correct(&mut self, net: u32, real: impl Fn(usize, Layer) -> Outline) {
        let spans = self.routes[net as usize].spans.clone();
        self.maps.count(&spans, false);
        let mut count = 0;
        for s in &mut self.sheets[net as usize] {
            let outline = real(self.task.planes[s.plane as usize].zone, self.task.layers[s.layer]);
            count += s.correct(&self.maps, &outline);
        }
        self.maps.count(&spans, true);
        self.say(|| format!("the planes of net {net} have no copper at {count} points where it was expected"));
    }

    /// Takes away a wire, and what leads nowhere without it.
    pub fn remove(&mut self, net: u32, wire: usize) {
        let mut route = std::mem::take(&mut self.routes[net as usize]);
        self.maps.count(&route.spans, false);
        route.wires.remove(wire);
        self.trim(&self.task.nets[net as usize].pins, &mut route.wires, self.islands(net, None).as_ref());
        route.spans = self.cover(net, &route.wires);
        route.missing += 1;
        self.maps.count(&route.spans, true);
        self.routes[net as usize] = route;
    }

    /// How many connections a net needs, not counting what is joined already.
    fn connections(&self, net: u32) -> u32 {
        let mut groups: Vec<u32> = self.task.nets[net as usize].pins.iter().map(|&p| self.task.pins[p as usize].group).collect();
        groups.sort_unstable();
        groups.dedup();
        groups.len().saturating_sub(1) as u32
    }

    /// Routes each wire once more, now that the others are where they are.
    fn improve(&mut self, nets: &[u32]) {
        /// So many go at the same time. The result must not depend on the number of threads.
        const TOGETHER: usize = 64;
        let mut nets: Vec<u32> = nets.iter().copied().filter(|&n| !self.routes[n as usize].wires.is_empty()).collect();
        for _ in 0..2 {
            let mut again = Vec::new();
            for batch in nets.chunks(TOGETHER) {
                if self.watch.is_stopped() {
                    return;
                }
                self.look_at_prices();
                let this = &*self;
                let better: Vec<Option<NetRoute>> = batch.par_iter().map(|&net| this.improved(net)).collect();
                for (&net, new) in batch.iter().zip(better).filter_map(|(net, new)| Some((net, new?))) {
                    // Nets that went before may have taken the same place.
                    let old = std::mem::replace(&mut self.routes[net as usize], new);
                    self.maps.count(&old.spans, false);
                    self.maps.count(&self.routes[net as usize].spans, true);
                    if self.fights(net).iter().any(|&f| f > 0) {
                        self.maps.count(&self.routes[net as usize].spans, false);
                        self.maps.count(&old.spans, true);
                        self.routes[net as usize] = old;
                        again.push(net);
                    }
                }
            }
            nets = again;
        }
    }

    /// The route of a net with each of its wires routed again, if that is better.
    fn improved(&self, net: u32) -> Option<NetRoute> {
        self.work(net, |scratch, own| {
            let islands = self.islands(net, Some(own));
            let mut now = self.routes[net as usize].clone();
            let mut is_better = false;
            let mut lost = Vec::new();
            for i in (0..now.wires.len()).rev() {
                if i >= now.wires.len() {
                    continue;
                }
                let mut kept = now.clone();
                kept.wires.remove(i);
                let new = self.connect(net, kept, &mut lost, islands.as_ref(), scratch, own);
                let sum = |w: &[Wire]| w.iter().map(|w| w.cost).sum::<f32>();
                if new.missing < now.missing || new.missing == now.missing && sum(&new.wires) < sum(&now.wires) - 0.01 {
                    now = new;
                    is_better = true;
                }
            }
            is_better.then(|| NetRoute { spans: self.cover(net, &now.wires), ..now })
        })
    }
}

/// The region of each part, if any pins of the net are out of reach of others.
fn regions_of(part_of: &[usize], regions: &[u32]) -> HashMap<usize, u32> {
    regions.iter().enumerate().filter(|r| *r.1 > 0).map(|(i, &r)| (part_of[i], r)).collect()
}

/// Of a net with planes, a part that is not connected with the largest one of its region: a pin or
/// piece of a plane in it, and a pin of the largest part.
fn next_part(part_of: &[usize], region_of: &HashMap<usize, u32>, pins: usize, first_island: usize, islands: &Islands, but: &[(u32, u32)]) -> Option<(usize, usize)> {
    let mut sizes: HashMap<usize, u64> = HashMap::new();
    for &p in &part_of[..pins] {
        *sizes.entry(p).or_default() += 1;
    }
    for (i, &size) in islands.sizes.iter().enumerate() {
        if let Some(s) = sizes.get_mut(&part_of[first_island + i]) {
            *s += size as u64;
        }
    }
    let region = |i: usize| region_of.get(&part_of[i]).copied().unwrap_or(0);
    let last = region_of.values().copied().max().unwrap_or(0);
    let mains = (0..=last).map(|r| (0..pins).filter(|&i| region(i) == r).max_by_key(|&i| (sizes[&part_of[i]], usize::MAX - i)));
    let mains: Vec<Option<usize>> = mains.collect();
    let kept = islands.kept.iter().enumerate().filter(|k| *k.1).map(|(i, _)| first_island + i);
    let open = (0..pins).chain(kept).filter_map(|i| {
        let main = mains[region(i) as usize]?;
        let is_open = part_of[i] != part_of[main] && !but.contains(&(part_of[i] as u32, part_of[main] as u32));
        is_open.then_some((i, main))
    });
    open.min_by_key(|&(i, _)| (sizes.get(&part_of[i]).copied().unwrap_or(u64::MAX), i))
}

/// A piece of a wire.
#[derive(Clone, Debug)]
pub enum Run {
    Track { layer: usize, thin: bool, points: Vec<Vec2> },
    Via { at: Vec2, is_small: bool },
}

/// Leaves out points on straight lines, and points that repeat.
pub fn straightened(points: Vec<Vec2>) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = Vec::with_capacity(points.len());
    for p in points {
        if out.last() == Some(&p) {
            continue;
        }
        if let [.., a, b] = out[..] {
            let (d, e) = (b - a, p - b);
            if d.cross(e).abs() <= 1.0 * d.length().max(e.length()) && d.dot(e) > 0.0 {
                out.pop();
            }
        }
        out.push(p);
    }
    out
}

/// Finds where tracks can end on a piece of a track, a via or an area that is already there, and
/// whether that is a bit off its copper.
fn copper_ports(maps: &Maps, neck: &TrackMap, layer: usize, net: u32, part: &Part, out: &mut Vec<(bool, Port, Landing)>) {
    let grid = &maps.grid;
    let near = 1.5 * grid.step;
    let [x0, y0, x1, y1] = grid.around(&part.bounds(), near);
    for i in (y0..y1).flat_map(|y| (x0..x1).map(move |x| y * grid.columns + x)) {
        let node = layer * grid.sheet + i;
        let owner = neck.cells[node] & BLOCKED;
        if owner != FREE && owner != net {
            continue;
        }
        let at = maps.place(layer, i);
        let off = part.distance(at, near);
        let to = match part {
            _ if off <= 0.0 => at,
            Part::Bar { a, b, .. } if off < near => closest(at, *a, *b),
            _ => continue,
        };
        out.push((off > 0.0, Port { node: node as u32, cost: 0.0, side: false }, Landing { at: to, is_thin: true }));
    }
}

/// What steps across, down and diagonally on a layer cost if one way is better than the other.
fn by_way(cost: f32, other_way: f32, is_across: bool) -> [f32; 3] {
    let diagonal = cost * (1.0 + other_way) / 2.0;
    if is_across { [cost, cost * other_way, diagonal] } else { [cost * other_way, cost, diagonal] }
}

/// The same for a layer where a person wants most tracks to run in one way.
fn wished_way(task: &Task, layer: usize) -> Option<[f32; 3]> {
    const OTHER_WAY: f32 = 4.0;
    let way = task.plan.ways.get(layer).copied().flatten()?;
    Some(by_way(task.prices[layer], OTHER_WAY, way == crate::wishes::Way::Across))
}

/// Finds the points of the grid where tracks can end on a pin.
fn entry(task: &Task, maps: &Maps, world: &World<'_>, pin: usize) -> Entry {
    let p = &task.pins[pin];
    let grid = &maps.grid;
    let net = &task.nets[p.net as usize];
    if net.pins.len() < 2 {
        return Entry::default();
    }
    let (wide_map, neck_map) = maps.of_net[p.net as usize];
    let halves_on = |layer: usize| [wide_map, neck_map].map(|m| maps.tracks[m as usize].half[layer]);
    let neck = &maps.tracks[neck_map as usize];
    if !p.gates.is_empty() {
        let mut out = Entry::default();
        for g in &p.gates {
            let [x0, y0, x1, y1] = grid.around(&ecad_geom::Rect::of([g.at.round()]), 2.0 * grid.step);
            for i in (y0..y1).flat_map(|y| (x0..x1).map(move |x| y * grid.columns + x)) {
                let node = g.layer * grid.sheet + i;
                let at = maps.place(g.layer, i);
                let is_free = neck.cells[node] & BLOCKED == FREE && (at - g.at).dot(g.way) > -0.3 * grid.step;
                if is_free && world.fits(&Piece { net: p.net, layers: 1 << g.layer, a: at, b: g.at, half: halves_on(g.layer)[0], drill: 0.0 }) {
                    out.ports.push(Port { node: node as u32, cost: (((at - g.at).length() + g.cost()) / grid.step) as f32, side: g.side() });
                    out.landings.push(Landing { at: g.at, is_thin: false });
                }
            }
        }
        return out;
    }
    let mut ports = Vec::new();
    for layer in 0..grid.layers {
        let Some(solid) = p.on(layer) else { continue };
        if net.barred >> layer & 1 == 1 {
            // No tracks, but a via in the pad leads to the other layers.
            if p.takes_vias && !net.no_vias {
                let [x0, y0, x1, y1] = grid.around(&solid.bounds, grid.step);
                let points = (y0..y1).flat_map(|y| (x0..x1).map(move |x| y * grid.columns + x)).filter(|&i| maps.is_in_pad(i));
                for i in points {
                    let at = maps.place(layer, i);
                    if neck.cells[layer * grid.sheet + i] & BLOCKED == p.net && solid.distance(at, 1.0) == 0.0 {
                        ports.push((Port { node: (layer * grid.sheet + i) as u32, cost: 0.0, side: false }, Landing { at, is_thin: false }));
                    }
                }
            }
            continue;
        }
        let halves = halves_on(layer);
        // Larger pads can be entered anywhere.
        let is_small = p.is_pad && p.width < 4.0 * halves[0];
        let fits = |a: Vec2, b: Vec2| {
            let piece = |half: f64| Piece { net: p.net, layers: 1 << layer, a, b, half, drill: 0.0 };
            halves.iter().position(|&half| world.fits(&piece(half)))
        };
        let mut near = Vec::new();
        if !p.is_pad {
            for part in &solid.parts {
                copper_ports(maps, neck, layer, p.net, part, &mut near);
            }
            near.sort_by_key(|n| (n.1.node, n.0));
            near.dedup_by_key(|n| n.1.node);
            let inside = near.iter().any(|n| !n.0);
            ports.extend(near.into_iter().filter(|n| !n.0 || !inside).map(|n| (n.1, n.2)));
            continue;
        }
        let mut points = Vec::new();
        for b in &solid.boxes {
            let [x0, y0, x1, y1] = grid.around(b, 2.0 * grid.step);
            points.extend((y0..y1).flat_map(|y| (x0..x1).map(move |x| y * grid.columns + x)));
        }
        if solid.boxes.len() > 1 {
            points.sort_unstable();
            points.dedup();
        }
        for i in points {
            let node = layer * grid.sheet + i;
            let owner = neck.cells[node] & BLOCKED;
            if owner != FREE && owner != p.net {
                continue;
            }
            let at = maps.place(layer, i);
            let off = solid.distance(at, 2.0 * grid.step);
            if off > 2.0 * grid.step {
                continue;
            }
            // To the middle if possible, or else a bit into the pad.
            let toward = p.center - at;
            let far = toward.length();
            let into = |by: f64| if far > by { at + toward.scaled(by / far) } else { p.center };
            let mut places = vec![into(off + 0.5 * grid.step), into(off + 1_000.0)];
            if is_small {
                // Not further into long ones: two tracks that come from both ends of neighbours that
                // are very close would be too close to each other in the middle.
                places.insert(0, p.middle.map_or(p.center, |m| m.closest(at)));
            }
            if off <= 0.0 {
                if !is_small {
                    places = vec![into(2.0 * halves[0])];
                }
                places.push(at);
            }
            let landing = places.into_iter().filter(|&q| solid.distance(q, 1.0) <= 0.0).find_map(|q| {
                // Tracks do not get wider than the pad inside of it.
                let is_thin = q != at && fits(at, q)? == 1 || p.width < 2.0 * halves[0];
                let is_thin = is_thin && halves[1] < halves[0];
                Some(Landing { at: q, is_thin })
            });
            let Some(landing) = landing else { continue };
            near.push((off > 0.0, Port { node: node as u32, cost: (far / grid.step) as f32, side: false }, landing));
        }
        let inside = near.iter().any(|n| !n.0);
        ports.extend(near.into_iter().filter(|n| !n.0 || !inside).map(|n| (n.1, n.2)));
    }
    let (ports, landings) = ports.into_iter().unzip();
    Entry { ports, landings }
}
