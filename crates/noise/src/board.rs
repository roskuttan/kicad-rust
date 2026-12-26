//! All fast signals of a board, and how strong the field is that each of them makes 3 m away.

use crate::body::{Cable, Driver, Ground, Push, Sheet, Wire, all_around};
use crate::limits;
use crate::source::Source;
use crate::switcher::{self, Switcher};
use ecad_advice::Advisor;
use ecad_board::{Board, Layer, NetId};
use ecad_channel::{Mode, Talk};
use ecad_geom::{MM, Nm, Pt, Rect};
use ecad_intent::Bus;
use ecad_roles::{Kind, NetKind};
use ecad_signal::Place;
use ecad_sim::Complex;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};

/// How far away it is measured, in metres.
const AWAY: f64 = 3.0;
/// The floor of a test site sends it a second time, at the worst with the same phase.
const FLOOR: f64 = 2.0;
/// How much of a pair's signal is on both lines at once, as no sender is perfect.
const UNEVEN: f64 = 0.05;
/// Lengths of cables that are tried, in metres. Which one rings at the wrong place is by chance.
const CABLES: [f64; 3] = [1.0, 1.23, 1.5];
/// Half as thick as a usual cable, in metres.
const RADIUS: f64 = 2e-3;
/// More cables than this are not tried.
const MOST: usize = 4;
/// A plug that is farther than this from the edge of the board has no cable that leaves the case, in millimetres.
const EDGE: f64 = 12.0;
/// How many rectangles there are: with cables, and above 1 GHz.
const CELLS: [f64; 2] = [260.0, 800.0];
/// Where cables stop to matter, in hertz: tests above it keep them out of the way.
const HIGH: f64 = 1e9;
/// How many frequencies are worked out, for each time that it doubles.
const IN_AN_OCTAVE: f64 = 7.0;
/// Of a ferrite that is put on a cable, in ohms.
const FERRITE: f64 = 200.0;

/// What is joined to the board while it is measured.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Setup {
    Alone,
    /// With a cable at this part.
    Cable(u32),
    /// With all cables at once.
    All,
}

/// What a signal makes at one frequency.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub hertz: f64,
    /// In decibels over a microvolt per metre.
    pub field: f64,
    pub limit: f64,
    pub setup: Setup,
}

impl Level {
    /// How far it is over the limit.
    pub fn over(&self) -> f64 {
        self.field - self.limit
    }
}

/// What would make a signal quieter, and by how many decibels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Change {
    /// Edges that take twice as long, by the settings of the chip or a resistor right at it.
    Slower(f64),
    /// A ferrite around the cable.
    Ferrite(f64),
}

/// What makes the noise.
#[derive(Clone, PartialEq, Debug)]
pub enum What {
    /// A signal: how long all of its tracks are in millimetres, how much of that is between two planes, which
    /// sends nothing, and how much has no plane, for which this is only a rough number. And how high the others
    /// are over their plane, as a mean.
    Signal { length: f64, hidden: f64, bare: f64, height: f64 },
    /// A switching regulator: the current that jumps in amperes, and whether anything tells it. The part that
    /// carries the current on, how far it is around that loop, and how high that is over the plane, in
    /// millimetres.
    Regulator { amps: f64, is_known: bool, with: Option<u32>, around: f64, height: f64 },
}

/// A signal or a regulator with the noise that it makes.
#[derive(Clone, Debug)]
pub struct Loud {
    pub what: What,
    pub nets: Vec<NetId>,
    /// The part that sends it.
    pub from: u32,
    pub source: Source,
    /// The highest against the limit.
    pub worst: Level,
    /// At each frequency where it sends.
    pub levels: Vec<Level>,
    /// How much its voltage and its current make of the worst one, each alone, in decibels.
    pub by: [f64; 2],
    pub changes: Vec<Change>,
}

/// What a board sends out by accident.
#[derive(Clone, Debug)]
pub struct Noise {
    /// The worst first.
    pub signals: Vec<Loud>,
    /// Connectors that a cable was put at.
    pub plugs: Vec<u32>,
    /// Up to where a device has to be measured, by its quickest clock.
    pub up_to: f64,
    /// Signals with chips at both ends that nobody told the speed of.
    pub unknown: Vec<NetId>,
}

/// With which cables, whether they have a ferrite, and what each of the sources makes far away.
type Heard = (Setup, bool, Vec<f64>);

/// Why there is no answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fault {
    NoOutline,
    NoGround,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Fault::NoOutline => "the board has no closed outline",
            Fault::NoGround => "there is no area of ground or supply on the board; are the areas filled?",
        })
    }
}

impl std::error::Error for Fault {}

fn metres(v: Nm) -> f64 {
    f64::from(v) / f64::from(MM) * 1e-3
}

fn decibels(volts_per_metre: f64) -> f64 {
    20.0 * (volts_per_metre * 1e6).max(1e-6).log10()
}

/// The areas of ground and supplies of all layers, one over the other.
pub fn sheet(advisor: &Advisor, board: &Board, cells: f64) -> Result<Sheet, Fault> {
    let around = ecad_shape::closed::board_area(board, 20_000).area.bounds();
    if around.max.x <= around.min.x || around.max.y <= around.min.y {
        return Err(Fault::NoOutline);
    }
    let size = [around.max.x - around.min.x, around.max.y - around.min.y].map(f64::from);
    let step = (size[0] * size[1] / cells).sqrt();
    let count = size.map(|s| (s / step).round().max(3.0) as usize);
    let cell = [size[0] / count[0] as f64, size[1] / count[1] as f64];
    let layers = advisor.layers().len();
    // Places in cells.
    let is_filled = |x: f64, y: f64| {
        let at = Pt { x: around.min.x + (x * cell[0]) as Nm, y: around.min.y + (y * cell[1]) as Nm };
        (0..layers).any(|l| advisor.is_filled(l, at))
    };
    const FINE: usize = 5;
    let part = |i: usize| (i as f64 + 0.5) / FINE as f64;
    let each = (0..count[0] * count[1]).into_par_iter().map(|i| {
        let (x, y) = ((i % count[0]) as f64, (i / count[0]) as f64);
        let mut filled = 0;
        let mut open = [0; 2];
        for a in 0..FINE {
            // Lines that go from the middle of this one to the middle of the next.
            let line = |d: usize| {
                (0..2 * FINE).all(|b| {
                    let along = 0.5 + (b as f64 + 0.5) / (2 * FINE) as f64;
                    if d == 0 { is_filled(x + along, y + part(a)) } else { is_filled(x + part(a), y + along) }
                })
            };
            open[0] += usize::from(line(0));
            open[1] += usize::from(line(1));
            filled += (0..FINE).filter(|&b| is_filled(x + part(a), y + part(b))).count();
        }
        (2 * filled >= FINE * FINE, open.map(|o| o > 0))
    });
    let (is_copper, goes_on): (Vec<bool>, Vec<[bool; 2]>) = each.collect::<Vec<_>>().into_iter().unzip();
    if is_copper.iter().filter(|c| **c).count() < 6 {
        return Err(Fault::NoGround);
    }
    let to_metres = |v: f64| v / f64::from(MM) * 1e-3;
    Ok(Sheet {
        corner: [metres(around.min.x), metres(around.min.y)],
        cell: cell.map(to_metres),
        count,
        is_copper,
        goes_on,
    })
}

/// Connectors at the edge of the board, with the way that a cable leaves it.
fn plugs(advisor: &Advisor, board: &Board) -> Vec<(u32, [f64; 2], [f64; 2])> {
    let around = ecad_shape::closed::board_area(board, 20_000).area.bounds();
    let mut all: Vec<(f64, u32, [f64; 2], [f64; 2])> = Vec::new();
    for (i, part) in advisor.roles.parts.iter().enumerate() {
        let f = &board.footprints[i];
        if part.kind != Kind::Connector || part.pads.len() < 2 || f.has_attribute("dnp") {
            continue;
        }
        let pads = Rect::of(f.pads.iter().map(|p| p.position));
        let (x, y) = ((pads.min.x + pads.max.x) / 2, (pads.min.y + pads.max.y) / 2);
        let sides = [
            (pads.min.x - around.min.x, [-1.0, 0.0]),
            (around.max.x - pads.max.x, [1.0, 0.0]),
            (pads.min.y - around.min.y, [0.0, -1.0]),
            (around.max.y - pads.max.y, [0.0, 1.0]),
        ];
        let Some((far, out)) = sides.into_iter().min_by_key(|s| s.0) else { continue };
        if f64::from(far) > EDGE * f64::from(MM) {
            continue;
        }
        // Where the edge is.
        let mut at = [metres(x), metres(y)];
        let edge = |d: usize| metres(if out[d] > 0.0 { [around.max.x, around.max.y][d] } else { [around.min.x, around.min.y][d] });
        (0..2).filter(|&d| out[d] != 0.0).for_each(|d| at[d] = edge(d));
        // Those that people plug cables in come first, and then the large ones.
        let names = f.lib_id.to_uppercase();
        let is_outside = ["USB", "RJ", "HDMI", "JACK", "BARREL", "DSUB", "D-SUB", "TERMINAL", "ETHERNET", "M12"];
        let rank = if is_outside.iter().any(|w| names.contains(w)) { 0.0 } else { 1.0 };
        all.push((rank - f.pads.len() as f64 * 1e-4, i as u32, at, out));
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.truncate(MOST);
    all.into_iter().map(|(_, i, at, out)| (i, at, out)).collect()
}

/// Between a track and its plane: metres, the permittivity, and whether its open side is the front.
fn over_plane(advisor: &Advisor, place: &Place) -> Option<(f64, f64, bool)> {
    let stack = &advisor.lines.stack;
    let of = |plane: Layer, is_front: bool| {
        let (a, b) = (stack.position(place.layer)?, stack.position(plane)?);
        let between = &stack.between[a.min(b)..a.max(b)];
        let sheets = || between.iter().flat_map(|i| &i.sheets);
        let height: f64 = sheets().map(|s| s.height).sum();
        let thin: f64 = sheets().map(|s| s.height / s.permittivity).sum();
        let copper = stack.thickness(place.layer) / 2.0;
        Some(((height + copper) * 1e-3, height / thin, is_front))
    };
    match (place.front, place.back) {
        (Some(_), Some(_)) => None,
        (None, Some(back)) => of(back, true),
        (Some(front), None) => of(front, false),
        (None, None) => {
            // As if all of the board were between it and the copper that carries the current back.
            let is_front = stack.position(place.layer)? * 2 < stack.copper.len();
            Some((stack.height() * 1e-3, 4.0, is_front))
        }
    }
}

/// Something ready to be looked at from far away: for each frequency what it drives the board with.
struct Ready {
    /// Of signals with several senders only the loudest counts.
    group: usize,
    what: What,
    nets: Vec<NetId>,
    from: u32,
    source: Source,
    /// By frequency, for one step from a zero to a one.
    drivers: Vec<Vec<Driver>>,
}

/// All drivers of one part on one signal.
fn signal(advisor: &Advisor, talk: &Talk, source: Source, group: usize, from: u32, hertz: &[f64]) -> Ready {
    let mut drivers: Vec<Vec<Driver>> = vec![Vec::new(); hertz.len()];
    let modes: &[(Mode, f64)] = if talk.is_pair() { &[(Mode::Meant, 1.0), (Mode::Together, UNEVEN)] } else { &[(Mode::Meant, 1.0)] };
    for &(mode, by) in modes {
        for flow in talk.flows(from, mode, hertz) {
            let stretch = &talk.wiring().stretches[flow.stretch];
            let Some((height, permittivity, is_front)) = over_plane(advisor, &stretch.place) else { continue };
            let ends = stretch.points[flow.track].map(|p| [metres(p.x), metres(p.y)]);
            for (to, &[current, charge]) in drivers.iter_mut().zip(&flow.at) {
                let by = Complex::from(by);
                to.push(Driver { ends, height, permittivity, is_front, current: current * by, charge: charge * by });
            }
        }
    }
    let (mut length, mut hidden, mut bare, mut high) = (0.0, 0.0, 0.0, 0.0);
    for s in &talk.wiring().stretches {
        length += s.length;
        match over_plane(advisor, &s.place) {
            None => hidden += s.length,
            Some(_) if s.place.front.is_none() && s.place.back.is_none() => bare += s.length,
            Some((h, ..)) => high += h * 1e3 * s.length,
        }
    }
    let seen: f64 = length - hidden - bare;
    let what = What::Signal { length, hidden, bare, height: if seen > 0.0 { high / seen } else { 0.0 } };
    Ready { group, what, nets: talk.nets().to_vec(), from, source, drivers }
}

fn regulator(s: Switcher, group: usize, count: usize) -> Ready {
    let what = What::Regulator { amps: s.amps, is_known: s.is_known, with: s.with, around: s.around, height: s.height };
    Ready { group, what, nets: vec![s.net], from: s.chip, source: s.source, drivers: vec![s.drivers; count] }
}

/// Frequencies from one to the other.
fn steps(from: f64, to: f64) -> Vec<f64> {
    let count = ((to / from).log2() * IN_AN_OCTAVE).ceil().max(1.0) as usize;
    (0..=count).map(|i| from * (to / from).powf(i as f64 / count as f64)).collect()
}

/// How much one step from a zero to a one makes 3 m away, by setup and frequency, in volts per metre.
type Sends = BTreeMap<Setup, Vec<f64>>;

/// Between two frequencies that were worked out.
fn at(hertz: &[f64], values: &[f64], f: f64) -> f64 {
    let i = hertz.partition_point(|&h| h < f).clamp(1, hertz.len() - 1);
    let (a, b) = (values[i - 1], values[i]);
    if a <= 0.0 || b <= 0.0 {
        return 0.0;
    }
    let part = ((f / hertz[i - 1]).ln() / (hertz[i] / hertz[i - 1]).ln()).clamp(0.0, 1.0);
    (a.ln() + part * (b.ln() - a.ln())).exp()
}

impl Noise {
    /// Works out all signals. `told` gives the speed of a net where the person knows it: bits in a second, or
    /// how often a clock goes up. `goes_on` is asked now and then, with the part that is done.
    pub fn of(
        advisor: &Advisor,
        board: &Board,
        told: impl Fn(NetId) -> Option<f64> + Sync,
        goes_on: &(dyn Fn(f64) -> bool + Sync),
    ) -> Result<Noise, Fault> {
        let coarse = sheet(advisor, board, CELLS[0])?;
        let known: HashMap<NetId, Source> = (0..board.nets.len() as u32)
            .filter_map(|i| {
                let net = NetId(i);
                let duty = advisor.intent.memories.iter().flat_map(|m| &m.pins);
                let line = advisor.intent.line(net);
                let duty = duty.into_iter().find(|p| line.contains(&p.net)).map(|p| p.duty);
                Some((net, Source::of(advisor, board, net, duty, told(net))?))
            })
            .collect();
        let talks = Talk::all(advisor, board, |net, _| known.get(&net).map(|s| s.traffic));
        let source = |t: &Talk| t.nets().iter().find_map(|n| known.get(n)).copied();
        let quickest = talks.iter().filter_map(|t| Some(source(t)?.quickest())).fold(0.0, f64::max);
        let up_to = limits::measured_up_to(quickest);
        let mut hertz = steps(30e6, HIGH);
        let low = hertz.len();
        if up_to > HIGH {
            hertz.extend(steps(HIGH, up_to).into_iter().skip(1));
        }
        let each = talks.iter().enumerate().flat_map(|(i, t)| t.senders().into_iter().map(move |s| (i, t, s)));
        let each: Vec<_> = each.collect();
        let one = |&(i, t, sender): &(usize, &Talk, u32)| Some(signal(advisor, t, source(t)?, i, sender, &hertz));
        let mut ready: Vec<Ready> = each.par_iter().filter_map(one).collect();
        for (i, s) in switcher::find(advisor, board, &told).into_iter().enumerate() {
            ready.push(regulator(s, talks.len() + i, hertz.len()));
        }

        let plugs = plugs(advisor, board);
        let cable = |p: &(u32, [f64; 2], [f64; 2]), long: f64| {
            let to = [p.1[0] + p.2[0] * long, p.1[1] + p.2[1] * long, 0.0];
            Cable { from: p.1, to, radius: RADIUS }
        };
        // Each plug alone, and all of them together.
        let mut tries: Vec<(Setup, Vec<usize>)> = plugs.iter().enumerate().map(|(i, p)| (Setup::Cable(p.0), vec![i])).collect();
        if plugs.len() > 1 {
            tries.push((Setup::All, (0..plugs.len()).collect()));
        }
        let fine = if up_to > HIGH { Some(sheet(advisor, board, CELLS[1])?) } else { None };
        let done = AtomicUsize::new(0);
        let directions = all_around(12);
        // What each signal makes at one frequency: the setup, whether there is a ferrite, and the fields.
        let at_one = |f: usize, ready: &[&[Driver]]| -> Option<Vec<Heard>> {
            let sheet = if f < low { &coarse } else { fine.as_ref()? };
            let ground = Ground::new(sheet, hertz[f], &directions);
            let pushes: Vec<Push> = ready.iter().map(|r| ground.push(r)).collect();
            let far = |sent: Vec<Vec<Complex>>| sent.iter().map(|s| ground.most(s) / AWAY * FLOOR).collect();
            let alone = ground.alone(&pushes);
            let mut out = Vec::new();
            for long in CABLES.iter().filter(|_| f < low) {
                let wires: Vec<Wire> = plugs.iter().filter_map(|p| ground.wire(&cable(p, *long))).collect();
                let harness = ground.harness(wires);
                for (setup, own) in &tries {
                    for ohms in [0.0, FERRITE] {
                        let sent = ground.wired(&harness, own, ohms, &pushes, &alone);
                        out.push((setup.clone(), ohms > 0.0, far(sent)));
                    }
                }
            }
            out.push((Setup::Alone, false, far(alone)));
            Some(out)
        };
        // The largest ones first, so that no processor waits for them at the end.
        let order: Vec<usize> = (0..hertz.len()).rev().collect();
        let found: Vec<(usize, Vec<Heard>)> = order
            .par_iter()
            .with_max_len(1)
            .filter_map(|&f| {
                let count = done.fetch_add(1, Ordering::Relaxed);
                if !goes_on(count as f64 / hertz.len() as f64) {
                    return None;
                }
                let drivers: Vec<&[Driver]> = ready.iter().map(|r| &*r.drivers[f]).collect();
                Some((f, at_one(f, &drivers)?))
            })
            .collect();
        let mut sends: Vec<[Sends; 2]> = vec![Default::default(); ready.len()];
        for (f, setup, is_calm, values) in found.iter().flat_map(|(f, all)| all.iter().map(move |(s, c, v)| (f, s, c, v))) {
            for (s, &v) in sends.iter_mut().zip(values) {
                let to = s[usize::from(*is_calm)].entry(setup.clone()).or_insert_with(|| vec![0.0; hertz.len()]);
                to[*f] = to[*f].max(v);
            }
        }
        // Each signal by the one of its senders that is the loudest.
        let mut signals: BTreeMap<usize, Loud> = BTreeMap::new();
        for (r, sends) in ready.iter().zip(&sends) {
            let Some(loud) = loud(r, sends, &hertz, [low, hertz.len()]) else { continue };
            match signals.entry(r.group) {
                std::collections::btree_map::Entry::Occupied(mut o) => {
                    if loud.worst.over() > o.get().worst.over() {
                        o.insert(loud);
                    }
                }
                std::collections::btree_map::Entry::Vacant(v) => {
                    v.insert(loud);
                }
            }
        }
        let mut signals: Vec<Loud> = signals.into_values().collect();
        // By what the worst one is made of.
        signals.par_iter_mut().for_each(|s| {
            let f = hertz.partition_point(|&h| h < s.worst.hertz).min(hertz.len() - 1);
            let Some(r) = ready.iter().find(|r| r.from == s.from && r.nets == s.nets) else { return };
            let none = Complex::from(0.0);
            let volts: Vec<Driver> = r.drivers[f].iter().map(|d| Driver { current: none, ..*d }).collect();
            let amps: Vec<Driver> = r.drivers[f].iter().map(|d| Driver { charge: none, ..*d }).collect();
            let all = at_one(f, &[&volts, &amps]).unwrap_or_default();
            let own = all.iter().filter(|a| a.0 == s.worst.setup && !a.1);
            let most = own.fold([0.0f64; 2], |m, a| [m[0].max(a.2[0]), m[1].max(a.2[1])]);
            s.by = most.map(|m| decibels(m * s.source.part(s.worst.hertz, 1.0)));
        });
        signals.sort_by(|a, b| b.worst.over().total_cmp(&a.worst.over()));

        let is_wired = |net: NetId| {
            let pads = &advisor.roles.nets[net.0 as usize].pads;
            let is_chip = |k: Kind| matches!(k, Kind::Chip | Kind::Connector);
            let mut parts: Vec<u32> =
                pads.iter().map(|p| p.part).filter(|&p| is_chip(advisor.roles.parts[p as usize].kind)).collect();
            parts.sort_unstable();
            parts.dedup();
            parts.len() > 1
        };
        let nets = || (0..board.nets.len() as u32).map(NetId);
        let is_signal = |n: &NetId| advisor.roles.kind(*n) == NetKind::Signal;
        let unknown =
            nets().filter(|n| is_signal(n) && advisor.intent.net(*n).bus == Bus::Unknown && !known.contains_key(n) && is_wired(*n));
        Ok(Noise {
            signals,
            plugs: plugs.iter().map(|p| p.0).collect(),
            up_to,
            unknown: unknown.collect(),
        })
    }
}

/// What a signal makes with everything that it sends.
fn loud(ready: &Ready, [bare, calm]: &[Sends; 2], hertz: &[f64], [low, all]: [usize; 2]) -> Option<Loud> {
    let source = &ready.source;
    let top = hertz[all - 1];
    let level = |sends: &Sends, f: f64, slower: f64| -> Option<Level> {
        let limit = limits::strictest(f)?;
        let part = source.part(f, slower);
        let each = sends.iter().filter_map(|(setup, values)| {
            // With cables only up to 1 GHz.
            let known = if *setup == Setup::Alone { all } else { low };
            (f <= hertz[known - 1]).then(|| (decibels(at(&hertz[..known], &values[..known], f) * part), setup))
        });
        let (field, setup) = each.max_by(|a, b| a.0.total_cmp(&b.0))?;
        Some(Level { hertz: f, field, limit, setup: setup.clone() })
    };
    let places = source.places(hertz[0], top, hertz);
    let over = |sends: &Sends, slower: f64| -> Vec<Level> {
        places.iter().filter_map(|&f| level(sends, f, slower)).collect()
    };
    let worst = |levels: &[Level]| levels.iter().max_by(|a, b| a.over().total_cmp(&b.over())).cloned();
    let levels = over(bare, 1.0);
    let highest = worst(&levels)?;
    if highest.field < -60.0 {
        return None;
    }
    let mut changes = Vec::new();
    let slower = highest.over() - worst(&over(bare, 2.0))?.over();
    if slower > 1.0 {
        changes.push(Change::Slower(slower));
    }
    if highest.setup != Setup::Alone {
        let mut quiet = calm.clone();
        quiet.extend(bare.get_key_value(&Setup::Alone).map(|(k, v)| (k.clone(), v.clone())));
        let quieter = highest.over() - worst(&over(&quiet, 1.0))?.over();
        if quieter > 1.0 {
            changes.push(Change::Ferrite(quieter));
        }
    }
    Some(Loud {
        what: ready.what.clone(),
        nets: ready.nets.clone(),
        from: ready.from,
        source: *source,
        worst: highest,
        levels,
        by: [0.0; 2],
        changes,
    })
}
