//! All on a running board that is only high or low: processors, chips, and the nets between them.
//! It runs ahead of the circuit until something happens that the circuit has to know. The circuit
//! follows up to there. If one of its voltages crosses a threshold before that, the digital side
//! goes back to a copy of itself and comes again up to that moment.

use super::brain::Brain;
use super::ports::{Chip, Drive, Input, OFF, Output, Place, Scale, Sense};
use super::web::{Far, Link, Web};
use ecad_chips::{Act, Change, Drive as Does};
use ecad_mcu::Kept;
use ecad_sim::{Failure, Live as Circuit};
use std::cmp::Ordering;
use std::sync::Arc;

/// How far it runs ahead at once if nothing happens, in seconds.
const AHEAD: f64 = 1.0 / 60.0;
/// A supply that moves by this part of itself is told to the nets that hang on it.
const MOVED: f64 = 0.01;
/// Currents of chips are followed as nearly as this part of them and this many amperes, and so many
/// seconds late, as many lamps in a row change one right after the other.
const LOADS: f64 = 0.02;
const LITTLE: f64 = 2e-4;
const LATE: f64 = 2e-4;
/// Moments that are this near are the same, in seconds.
const NEAR: f64 = 1e-15;

/// Who looks at a net between digital pins.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Who {
    /// An input of a chip, by its place among the chips and among the inputs.
    Chip(usize, usize),
    /// A pin of a processor, by its place among its joints.
    Brain(usize, usize),
    /// A pin of a chip at a bus.
    Device(usize, usize),
}

/// Somebody who has to know when a net between digital pins changes.
#[derive(Clone, Copy, Debug)]
struct Watcher {
    web: usize,
    spot: usize,
    sense: Sense,
    who: Who,
    /// When it will see a change, if nothing happens before.
    at: f64,
}

/// A chip that talks over a few wires.
#[derive(Clone, Debug)]
pub(super) struct Device {
    pub part: u32,
    pub act: Box<dyn Act>,
    pub power: Option<Sense>,
    /// The nodes of its supply and its ground.
    pub supply: Option<usize>,
    pub ground: Option<usize>,
    /// By the pins of the model. Not all have to be joined to something.
    pub pins: Vec<Option<Sense>>,
    pub outputs: Vec<Option<usize>>,
    /// The resistors to its supply, where it has some.
    pub pulls: Vec<Option<usize>>,
    /// What of it is simulated, if that isn't all.
    pub lacks: &'static str,
    /// A small board, which brings the resistors of its bus along.
    pub is_board: bool,
    /// When it does something by itself.
    pub due: f64,
    /// The voltages that it gives, by the pins of the model.
    pub sets: Vec<Option<Giver>>,
    /// Its current, where that follows from what it does.
    pub load: Option<Load>,
}

impl Device {
    /// Whether it has to know voltages now.
    fn wants_volts(&self, now: f64) -> bool {
        self.due <= now && self.act.asks()
    }
}

/// A pin that gives a voltage: a source, and what the pin resists.
#[derive(Clone, Debug)]
pub(super) struct Giver {
    pub supply: usize,
    pub ground: usize,
    pub source: usize,
    pub resistor: usize,
    pub ohms: f64,
    /// The part of the supply that it gives. None if it lets go.
    pub share: Option<f64>,
    /// Whether it changes a bit all the time, as the current of a stepper does.
    pub is_smooth: bool,
    /// What the circuit was told last.
    pub told: (bool, f64),
}

/// The current of a chip, as a resistor from its supply to its ground.
#[derive(Clone, Debug)]
pub(super) struct Load {
    pub supply: usize,
    pub ground: usize,
    pub element: usize,
    /// What it takes, in amperes, and what the resistor is now.
    pub amps: f64,
    pub ohms: f64,
    /// What it took when the circuit was told last.
    pub told: f64,
}

impl Load {
    /// What the resistor has to be if it is too far off.
    fn new_ohms(&self, volts: f64) -> Option<f64> {
        let ohms = if volts < 0.5 || self.amps < 1e-6 { OFF } else { volts / self.amps };
        let (old, new) = (volts / self.ohms, volts / ohms);
        ((old - new).abs() > (LOADS * old.abs().max(new.abs())).max(LITTLE)).then_some(ohms)
    }
}

/// An output that will change.
#[derive(Clone, Copy, Debug)]
struct Event {
    at: f64,
    output: usize,
    drive: Drive,
}

/// Why it stopped.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Why {
    Time,
    /// Outputs in the circuit have changed.
    Changes,
    /// A processor or chip wants to know a voltage.
    Sample,
}

/// The digital side of the board.
#[derive(Clone)]
pub(crate) struct World {
    pub time: f64,
    pub chips: Vec<Chip>,
    pub outputs: Vec<Output>,
    pub brains: Vec<Brain>,
    pub devices: Vec<Device>,
    /// The next one is the last.
    events: Vec<Event>,
    webs: Vec<Web>,
    /// For each net between digital pins, its web and its place in it. They come behind the nodes of
    /// the circuit.
    spots: Arc<Vec<(usize, usize)>>,
    nodes: usize,
    /// The outputs at each web, with both of their ways.
    switches: Arc<Vec<Vec<(usize, Link, Drive)>>>,
    watchers: Vec<Watcher>,
    /// Which of them are at each web.
    seen_by: Arc<Vec<Vec<usize>>>,
    /// The voltages of the circuit when both were together last, and whether that is now.
    around: Arc<Vec<f64>>,
    is_fresh: bool,
    /// The nodes that webs hang on.
    rails: Arc<Vec<usize>>,
    /// Their voltages when all webs were last worked out.
    then: Arc<Vec<f64>>,
    /// Webs where something was switched just now.
    stirred: Vec<usize>,
    /// For the circuit.
    changes: Vec<(usize, Drive)>,
    /// When the circuit has to be told of a new voltage or current of a chip.
    news: f64,
    /// Nets that a probe is on, and what it saw since both were together last.
    probed: Arc<Vec<usize>>,
    since: f64,
    traced: Traced,
}

impl World {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        nodes: usize,
        chips: Vec<Chip>,
        outputs: Vec<Output>,
        brains: Vec<Brain>,
        devices: Vec<Device>,
        webs: Vec<Web>,
        spots: Vec<(usize, usize)>,
    ) -> World {
        let mut switches = vec![Vec::new(); webs.len()];
        for (k, o) in outputs.iter().enumerate() {
            let Place::Web { spot, high, low } = o.place else { continue };
            let (web, from) = spots[spot - nodes];
            for (side, drive) in [(high, Drive::High), (low, Drive::Low)] {
                let Some((to, ohms, lost)) = side else { continue };
                let to = match to.checked_sub(nodes) {
                    Some(own) => Far::Own(spots[own].1),
                    None => Far::Node(to, lost),
                };
                switches[web].push((k, Link { from, to, ohms }, drive));
            }
        }
        let mut world = World {
            time: 0.0,
            chips,
            outputs,
            brains,
            devices,
            events: Vec::new(),
            webs,
            nodes,
            switches: Arc::new(switches),
            watchers: Vec::new(),
            seen_by: Arc::default(),
            around: Arc::new(vec![0.0; nodes]),
            is_fresh: true,
            rails: Arc::default(),
            then: Arc::default(),
            stirred: Vec::new(),
            changes: Vec::new(),
            news: f64::INFINITY,
            probed: Arc::default(),
            since: 0.0,
            traced: Vec::new(),
            spots: Arc::new(spots),
        };
        world.watch_webs();
        world.stirred = (0..world.webs.len()).collect();
        let is_alone = world.brains.len() < 2;
        for (b, number) in world.brains.iter_mut().zip(0..) {
            (b.is_alone, b.number) = (is_alone, number);
        }
        world
    }

    /// How all is now. Processors have large memories, so they only remember what changes from here on.
    fn keep(&mut self) -> (World, Vec<Option<Kept>>) {
        let cores: Vec<_> = self.brains.iter_mut().map(|b| b.core.take()).collect();
        let copy = self.clone();
        self.brains.iter_mut().zip(cores).for_each(|(b, core)| b.core = core);
        (copy, self.brains.iter_mut().map(Brain::keep).collect())
    }

    fn go_back(&mut self, (copy, kept): &(World, Vec<Option<Kept>>)) {
        let cores: Vec<_> = self.brains.iter_mut().map(|b| b.core.take()).collect();
        self.clone_from(copy);
        for ((b, core), kept) in self.brains.iter_mut().zip(cores).zip(kept) {
            b.core = core;
            if let (Some(core), Some(kept)) = (&mut b.core, kept) {
                core.go_back(kept);
            }
        }
    }

    /// Notes who looks at which web.
    fn watch_webs(&mut self) {
        let mut all: Vec<(Sense, Who)> = Vec::new();
        for (i, c) in self.chips.iter().enumerate() {
            for (k, input) in c.inputs.iter().enumerate() {
                if let Input::Senses(s) = input {
                    all.push((*s, Who::Chip(i, k)));
                }
            }
        }
        for (i, b) in self.brains.iter().enumerate() {
            all.extend(b.joints.iter().enumerate().map(|(k, j)| (j.sense, Who::Brain(i, k))));
        }
        for (i, d) in self.devices.iter().enumerate() {
            let own = d.pins.iter().enumerate();
            all.extend(own.filter_map(|(k, s)| Some(((*s)?, Who::Device(i, k)))));
        }
        let mut seen_by = vec![Vec::new(); self.webs.len()];
        for (sense, who) in all {
            let Some(own) = sense.node.checked_sub(self.nodes) else { continue };
            let (web, spot) = self.spots[own];
            seen_by[web].push(self.watchers.len());
            self.watchers.push(Watcher { web, spot, sense, who, at: f64::INFINITY });
        }
        let mut rails: Vec<usize> = self.watchers.iter().map(|w| w.sense.ground).collect();
        rails.extend(self.watchers.iter().filter_map(|w| match w.sense.scale {
            Scale::Of(node) => Some(node),
            Scale::Volts => None,
        }));
        rails.extend(self.switches.iter().flatten().filter_map(|s| match s.1.to {
            Far::Node(node, _) => Some(node),
            Far::Own(_) => None,
        }));
        rails.extend(self.webs.iter().flat_map(Web::hangs_on));
        rails.sort_unstable();
        rails.dedup();
        self.then = Arc::new(vec![0.0; rails.len()]);
        (self.seen_by, self.rails) = (Arc::new(seen_by), Arc::new(rails));
    }

    /// The voltage of a node, also of a net between digital pins.
    pub fn volts(&self, node: usize) -> f64 {
        match node.checked_sub(self.nodes) {
            None => self.around[node],
            Some(own) => {
                let (web, spot) = self.spots[own];
                self.webs[web].volts(spot, self.time)
            }
        }
    }

    /// Switches an output, now.
    pub fn drive(&mut self, output: usize, drive: Drive) {
        let own = &mut self.outputs[output];
        if own.now == drive {
            return;
        }
        own.now = drive;
        match own.place {
            Place::Circuit { .. } => self.changes.push((output, drive)),
            Place::Web { spot, .. } => {
                let web = self.spots[spot - self.nodes].0;
                if !self.stirred.contains(&web) {
                    self.stirred.push(web);
                }
            }
        }
    }

    /// Switches an output later on.
    pub fn plan(&mut self, at: f64, output: usize, drive: Drive) {
        let event = Event { at, output, drive };
        let place = self.events.partition_point(|e| e.at.total_cmp(&at) != Ordering::Less);
        self.events.insert(place, event);
    }

    /// What was on its way to an output comes no more.
    pub fn forget(&mut self, output: usize) {
        self.events.retain(|e| e.output != output);
    }

    /// Works out anew how the voltages go on where something was switched.
    fn settle(&mut self) {
        while let Some(web) = self.stirred.pop() {
            self.trace(web);
            let links: Vec<(Link, bool)> = self.switches[web]
                .iter()
                .map(|(output, link, drive)| (*link, self.outputs[*output].now == *drive))
                .collect();
            self.webs[web].change(self.time, &links, &self.around);
            for &i in &self.seen_by.clone()[web] {
                self.look_ahead(i, self.time);
            }
        }
    }

    /// When a watcher will see its next change.
    fn look_ahead(&mut self, i: usize, from: f64) {
        let w = &mut self.watchers[i];
        let ground = self.around[w.sense.ground];
        let unit = match w.sense.scale {
            Scale::Volts => 1.0,
            Scale::Of(node) => self.around[node] - ground,
        };
        let rises = !w.sense.is_high;
        let level = ground + unit * if rises { w.sense.up } else { w.sense.down };
        // Without a supply nothing is ever high.
        let is_dead = rises && level - ground < 0.05;
        let web = &self.webs[w.web];
        w.at = if is_dead { f64::INFINITY } else { web.crosses(w.spot, level, rises, from) };
    }

    /// Runs up to a moment, or to the first one that the circuit has to know of.
    fn run(&mut self, limit: f64) -> Why {
        self.settle();
        loop {
            let mut next = limit;
            next = next.min(self.events.last().map_or(f64::INFINITY, |e| e.at));
            next = self.watchers.iter().fold(next, |n, w| n.min(w.at));
            next = self.devices.iter().fold(next, |n, d| n.min(d.due)).min(self.news);
            let now = self.time;
            for b in &mut self.brains {
                next = next.min(b.next(now, next));
            }
            let next = next.max(now);
            if next > now {
                self.is_fresh = false;
            }
            self.time = next;
            if !self.meet() {
                return Why::Sample;
            }
            self.pass();
            self.see();
            self.settle();
            if !self.changes.is_empty() || self.news <= self.time {
                return Why::Changes;
            }
            if next >= limit {
                return Why::Time;
            }
        }
    }

    /// Processors that have got to this moment do what they were about to. False if one of them, or
    /// a chip, has to know a voltage that isn't known yet.
    fn meet(&mut self) -> bool {
        if !self.is_fresh && self.devices.iter().any(|d| d.wants_volts(self.time)) {
            return false;
        }
        for i in 0..self.brains.len() {
            if self.brains[i].wants_volts(self.time) && !self.is_fresh {
                return false;
            }
            let World { brains, around, webs, spots, nodes, time, .. } = self;
            let volts = |node: usize| match node.checked_sub(*nodes) {
                None => around[node],
                Some(own) => webs[spots[own].0].volts(spots[own].1, *time),
            };
            for (output, drive) in brains[i].meet(*time, &volts) {
                self.drive(output, drive);
            }
        }
        true
    }

    /// Outputs change that were to change now.
    fn pass(&mut self) {
        while let Some(e) = self.events.pop_if(|e| e.at <= self.time) {
            self.drive(e.output, e.drive);
            if let Some([high, low]) = self.outputs[e.output].clock {
                let (after, next) = match e.drive {
                    Drive::High => (high, Drive::Low),
                    _ => (low, Drive::High),
                };
                self.plan(e.at + after, e.output, next);
            }
        }
        let mut out = Vec::new();
        for i in 0..self.devices.len() {
            if self.devices[i].due <= self.time {
                if self.devices[i].act.asks() {
                    let volts = self.at_pins(i);
                    self.devices[i].act.hears(self.time, &volts);
                }
                self.devices[i].act.wake(self.time, &mut out);
                self.answer(i, &mut out);
            }
        }
    }

    /// The voltages at the pins of a chip and that of its supply, above its ground.
    fn at_pins(&self, device: usize) -> Vec<f64> {
        let own = &self.devices[device];
        let ground = own.ground.map_or(0.0, |n| self.volts(n));
        let at = |node: Option<usize>| node.map_or(0.0, |n| self.volts(n) - ground);
        let pins = own.pins.iter().map(|p| at(p.map(|s| s.node)));
        pins.chain([at(own.supply)]).collect()
    }

    /// Those who look at nets between digital pins see what has changed there.
    fn see(&mut self) {
        for i in 0..self.watchers.len() {
            if self.watchers[i].at > self.time {
                continue;
            }
            let w = &mut self.watchers[i];
            w.sense.is_high ^= true;
            let (who, is_high) = (w.who, w.sense.is_high);
            self.look_ahead(i, self.time);
            self.tell(who, is_high);
        }
    }

    /// Tells somebody the new level at an input.
    fn tell(&mut self, who: Who, is_high: bool) {
        match who {
            Who::Chip(i, k) => {
                if let Input::Senses(s) = &mut self.chips[i].inputs[k] {
                    s.is_high = is_high;
                }
                self.react(i);
            }
            Who::Brain(i, k) => self.brains[i].see(self.time, k, is_high),
            Who::Device(i, k) => {
                if let Some(s) = &mut self.devices[i].pins[k] {
                    s.is_high = is_high;
                }
                let mut out = Vec::new();
                if self.devices[i].power.is_none_or(|p| p.is_high) {
                    self.devices[i].act.edge(self.time, k, is_high, &mut out);
                }
                self.answer(i, &mut out);
            }
        }
    }

    /// The pins of a chip at a bus do what it says.
    fn answer(&mut self, device: usize, out: &mut Vec<Change>) {
        let now = self.time;
        let own = &mut self.devices[device];
        own.due = own.act.due();
        if let Some(load) = &mut own.load {
            let amps = own.act.amps(now);
            load.amps = amps;
            if (amps - load.told).abs() > (LOADS * amps).max(LITTLE) {
                self.news = self.news.min(now + LATE);
            }
        }
        for c in out.drain(..) {
            let own = &mut self.devices[device];
            if let Some(giver) = &mut own.sets[c.pin] {
                giver.share = match c.to {
                    Does::Share(part) => Some(f64::from(part) / 65535.0),
                    Does::High => Some(1.0),
                    Does::Low => Some(0.0),
                    Does::Weak | Does::Off => None,
                };
                self.news = now;
                continue;
            }
            let (drive, pull) = match c.to {
                Does::High => (Drive::High, Drive::Off),
                Does::Low => (Drive::Low, Drive::Off),
                Does::Weak => (Drive::Off, Drive::High),
                Does::Off | Does::Share(_) => (Drive::Off, Drive::Off),
            };
            for (output, to) in [(own.outputs[c.pin], drive), (own.pulls[c.pin], pull)] {
                let Some(output) = output else { continue };
                self.forget(output);
                match c.after > 0.0 {
                    true => self.plan(self.time + c.after, output, to),
                    false => self.drive(output, to),
                }
            }
        }
    }

    /// A chip acts on its inputs, a moment later.
    fn react(&mut self, i: usize) {
        let chip = &mut self.chips[i];
        let new = chip.react();
        for (k, drive) in new.into_iter().enumerate() {
            let Some(output) = self.chips[i].outputs[k] else { continue };
            self.forget(output);
            if self.outputs[output].now != drive {
                let at = self.time + self.chips[i].delay_to(k, drive);
                self.plan(at, output, drive);
            }
        }
    }

    /// The part of a step after which somebody would see a change in the circuit, or after which a
    /// supply has moved too far.
    fn crosses(&self, before: &[f64], now: &[f64]) -> Option<f64> {
        let nodes = self.nodes;
        let chips = self.chips.iter().flat_map(Chip::senses);
        let brains = self.brains.iter().flat_map(Brain::senses);
        let devices = self.devices.iter().flat_map(|d| d.pins.iter().flatten().chain(&d.power));
        let all = chips.chain(brains).chain(devices).filter(|s| s.node < nodes);
        all.filter_map(|s| s.crosses(before, now)).min_by(f64::total_cmp)
    }

    fn has_moved(&self, now: &[f64]) -> bool {
        self.rails.iter().zip(&*self.then).any(|(&n, &old)| {
            let new = now[n];
            (old - new).abs() > MOVED * old.abs().max(new.abs()).max(0.5)
        })
    }

    /// Takes the voltages of the circuit, which is at the same moment.
    fn join(&mut self, volts: &[f64]) {
        if self.has_moved(volts) {
            self.stirred = (0..self.webs.len()).collect();
            let rails = self.rails.clone();
            let then = Arc::make_mut(&mut self.then);
            then.clear();
            then.extend(rails.iter().map(|&n| volts[n]));
        }
        let around = Arc::make_mut(&mut self.around);
        around.clear();
        around.extend_from_slice(volts);
        self.is_fresh = true;
        self.look();
        self.settle();
    }

    /// Lets everybody see how the inputs in the circuit are, and act on it.
    fn look(&mut self) {
        let around = self.around.clone();
        let nodes = self.nodes;
        for i in 0..self.chips.len() {
            let chip = &mut self.chips[i];
            let mut has_changed = false;
            let inputs = chip.inputs.iter_mut().filter_map(|i| match i {
                Input::Senses(s) if s.node < nodes => Some(s),
                _ => None,
            });
            for s in inputs.chain(&mut chip.power) {
                has_changed |= s.look(&around);
            }
            if has_changed {
                self.react(i);
            }
        }
        for i in 0..self.brains.len() {
            for (output, drive) in self.brains[i].look(self.time, &around, nodes) {
                self.drive(output, drive);
            }
        }
        for i in 0..self.devices.len() {
            let device = &mut self.devices[i];
            let mut out = Vec::new();
            if let Some(p) = &mut device.power
                && p.look(&around)
            {
                device.act.power(self.time, p.is_high, &mut out);
                if p.is_high {
                    for (k, s) in device.pins.iter().enumerate() {
                        if let Some(s) = s {
                            device.act.edge(self.time, k, s.is_high, &mut out);
                        }
                    }
                }
                self.answer(i, &mut out);
            }
            for k in 0..self.devices[i].pins.len() {
                let Some(s) = self.devices[i].pins[k].as_mut().filter(|s| s.node < nodes) else {
                    continue;
                };
                if s.look(&around) {
                    let is_high = s.is_high;
                    self.tell(Who::Device(i, k), is_high);
                }
            }
        }
    }

    /// Remembers what probes saw at a web, up to now.
    fn trace(&mut self, web: usize) {
        let own = &self.webs[web];
        for (node, seen) in self.probed.iter().zip(&mut self.traced) {
            let (at, spot) = self.spots[node - self.nodes];
            if at != web {
                continue;
            }
            if seen.is_empty() {
                seen.push((self.since, own.volts(spot, self.since)));
            }
            let last = seen.last().map_or(self.since, |t| t.0);
            let times = own.moments(self.time).filter(|t| *t > last).chain([self.time]);
            seen.extend(times.map(|t| (t, own.volts(spot, t))));
        }
    }

    pub fn probe(&mut self, nodes: Vec<usize>) {
        self.probed = Arc::new(nodes);
        self.traced = vec![Vec::new(); self.probed.len()];
    }

    pub fn is_own(&self, node: usize) -> bool {
        node >= self.nodes
    }
}

/// A piece of the curve of each net between digital pins that is probed: moments and voltages.
pub(crate) type Traced = Vec<Vec<(f64, f64)>>;

/// The circuit with all that is on the board.
pub(crate) struct Host {
    pub circuit: Circuit,
    pub world: World,
}

impl Host {
    pub fn new(circuit: Circuit, world: World) -> Host {
        Host { circuit, world }
    }

    /// Lets the circuit know what was switched.
    pub fn settle(&mut self) {
        for (output, drive) in std::mem::take(&mut self.world.changes) {
            let Place::Circuit { high, low } = self.world.outputs[output].place else { continue };
            for (side, is_on) in [(high, drive == Drive::High), (low, drive == Drive::Low)] {
                if let Some((element, ohms)) = side {
                    self.circuit.set(element, if is_on { ohms } else { OFF });
                }
            }
        }
        self.world.news = f64::INFINITY;
        let World { devices, around, .. } = &mut self.world;
        for device in devices {
            for giver in device.sets.iter_mut().flatten() {
                let volts = around[giver.supply] - around[giver.ground];
                let new = (giver.share.is_some(), giver.share.unwrap_or(0.0) * volts.max(0.0));
                if new.0 != giver.told.0 {
                    self.circuit.set(giver.resistor, if new.0 { giver.ohms } else { OFF });
                }
                // It follows its supply to a tenth of a millivolt.
                if new.0 != giver.told.0 || (new.1 - giver.told.1).abs() > 1e-4 {
                    match giver.is_smooth {
                        true => self.circuit.nudge(giver.source, new.1),
                        false => self.circuit.set(giver.source, new.1),
                    }
                    giver.told = new;
                }
            }
            if let Some(load) = &mut device.load {
                load.told = load.amps;
                if let Some(ohms) = load.new_ohms(around[load.supply] - around[load.ground]) {
                    self.circuit.set(load.element, ohms);
                    load.ohms = ohms;
                }
            }
        }
        self.world.settle();
    }

    /// Goes on until a moment. `each` is called after each step of the circuit, `curves` with what
    /// probes saw between digital pins.
    pub fn run(
        &mut self,
        until: f64,
        mut each: impl FnMut(&Circuit),
        mut curves: impl FnMut(Traced),
    ) -> Result<(), Failure> {
        // Moments that are this near are the same.
        let near = NEAR.max(until.abs() * 4.0 * f64::EPSILON);
        self.settle();
        while until - self.circuit.time() > near {
            self.world.since = self.world.time;
            let kept = self.world.keep();
            let limit = until.min(self.circuit.time() + AHEAD);
            self.world.run(limit);
            let to = self.world.time;
            while to - self.circuit.time() > near {
                let world = &self.world;
                let has_crossed = self.circuit.step(to, |a, b| kept.0.crosses(a, b))?;
                each(&self.circuit);
                let volts = self.circuit.all_volts();
                if to - self.circuit.time() <= near || !(has_crossed || world.has_moved(volts)) {
                    continue;
                }
                // What it did after this moment never was.
                self.world.go_back(&kept);
                self.world.run(self.circuit.time());
                break;
            }
            if !self.world.probed.is_empty() {
                (0..self.world.webs.len()).for_each(|w| self.world.trace(w));
                let empty = vec![Vec::new(); self.world.probed.len()];
                curves(std::mem::replace(&mut self.world.traced, empty));
            }
            self.world.join(self.circuit.all_volts());
            self.settle();
        }
        Ok(())
    }
}
