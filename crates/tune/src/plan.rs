//! In which order connections get their shapes, and how much each shape adds.

use crate::{Found, Known, Shape, Want};
use ecad_board::{Board, Layer, NetId};
use ecad_connect::track_delay;
use ecad_drc::runs_alone;
use ecad_geom::{Nm, Pt};
use ecad_poly::Segment;
use ecad_route::{Changes, Mode, Near, Pattern, Place, Purpose, Reason, Router, Settings};
use ecad_route::{Shaped, Task, Tuning};
use ecad_sexpr::NodeId;
use ecad_shape::Places;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

/// Less than this is not worth a shape.
const LEAST: i64 = 1000;
/// So many orders are tried at the same time.
const AT_ONCE: usize = 4;

/// A shape that was laid, and what for.
#[derive(Clone, Debug)]
pub struct Laid {
    pub want: usize,
    /// The other line, if the shape makes both longer.
    pub partner: Option<usize>,
    pub purpose: Purpose,
    pub shaped: Shaped,
    pub tuning: Tuning,
    pub is_enough: bool,
}

impl Laid {
    pub fn serves(&self, want: usize) -> bool {
        self.want == want || self.partner == Some(want)
    }
}

/// What came out of one order.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    changes: Option<Changes>,
    pub laid: Vec<Laid>,
    /// Of each want, as it adds up.
    pub lengths: Vec<i64>,
    /// The units that did not get enough.
    short: Vec<usize>,
    /// How much is missing in all.
    missing: f64,
}

impl Plan {
    fn beats(&self, other: &Plan) -> bool {
        let rank = |p: &Plan| (p.short.len(), p.missing);
        rank(self) < rank(other)
    }

    /// What there is to put on the board, if anything.
    pub fn found(&self, wants: &[Want]) -> Option<Found> {
        let changes = self.changes.clone()?;
        let shape = |laid: &Laid| {
            let want = &wants[laid.want];
            let wanted = match laid.purpose {
                Purpose::Skew => [0, 0, want.best - want.least],
                _ => [want.least, want.best, want.most],
            };
            let Laid { purpose, is_enough, .. } = *laid;
            Shape {
                shaped: laid.shaped.clone(),
                tuning: laid.tuning.clone(),
                reason: Reason { purpose, wanted, is_time: want.is_time, is_enough },
            }
        };
        Some(Found { changes, shapes: self.laid.iter().map(shape).collect() })
    }
}

/// One connection, or the two of a pair.
pub type Unit = (usize, Option<usize>);

/// Where a person points.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Aim {
    pub at: Pt,
    /// The track there, if it is one.
    pub track: Option<Place>,
    /// Only between these two points of that track.
    pub within: Option<[Pt; 2]>,
}

/// So far a line of a pair may run without the other one if no rule says it.
const ALONE: Nm = 5_000_000;
/// Stay so far below what a rule allows.
const CLOSE: i64 = 100_000;

pub struct Planner<'a> {
    board: &'a Board,
    known: &'a Known,
    pub wants: Vec<Want>,
    pub tuning: Tuning,
    /// How often a better order is looked for.
    rounds: usize,
    /// The tracks of each want that others don't share, or all if there are none.
    tracks: Vec<Vec<(Place, Layer)>>,
    /// The wants that get longer together with each one.
    along: Vec<Vec<usize>>,
    units: Vec<Unit>,
    /// How much of the track the shapes of one line of a pair may take, by the first of the two.
    spans: HashMap<usize, Nm>,
    pub aim: Option<Aim>,
}

impl<'a> Planner<'a> {
    pub fn new(
        board: &'a Board,
        known: &'a Known,
        wants: Vec<Want>,
        tuning: Tuning,
        rounds: usize,
    ) -> Planner<'a> {
        let places: HashMap<NodeId, (Place, Layer)> = board
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.node, (Place::Track(i as u32), t.layer)))
            .collect();
        let of = |w: &Want| {
            let tracks = w.items.iter().filter_map(|n| places.get(n).copied());
            tracks.collect::<Vec<(Place, Layer)>>()
        };
        let all: Vec<Vec<(Place, Layer)>> = wants.iter().map(of).collect();
        let mut users: HashMap<Place, Vec<usize>> = HashMap::new();
        for (i, tracks) in all.iter().enumerate() {
            tracks.iter().for_each(|t| users.entry(t.0).or_default().push(i));
        }
        let mut along = vec![Vec::new(); wants.len()];
        let mut tracks = Vec::with_capacity(all.len());
        for (i, all) in all.iter().enumerate() {
            let own: Vec<_> = all.iter().copied().filter(|t| users[&t.0] == [i]).collect();
            if own.is_empty() {
                let mut others: Vec<usize> =
                    all.iter().flat_map(|t| users[&t.0].iter().copied()).collect();
                others.sort_unstable();
                others.dedup();
                along[i] = others;
                tracks.push(all.clone());
            } else {
                along[i] = vec![i];
                tracks.push(own);
            }
        }
        let is_wanted = |w: &Want| !w.is_open && !w.is_good();
        let mut units = Vec::new();
        for (i, want) in wants.iter().enumerate() {
            let partner = want.partner.filter(|&p| !wants[p].is_open);
            let is_first = partner.is_none_or(|p| p > i);
            if is_first && (is_wanted(want) || partner.is_some_and(|p| is_wanted(&wants[p]))) {
                units.push((i, partner));
            }
        }
        let pairs: Vec<(usize, [NetId; 2])> = units
            .iter()
            .filter_map(|&(a, b)| Some((a, [wants[a].nets[0], wants[b?].nets[0]])))
            .collect();
        let nets: Vec<[NetId; 2]> = pairs.iter().map(|p| p.1).collect();
        let left = |rule: Option<(Nm, i64)>| match rule {
            Some((most, now)) => (i64::from(most) - now - CLOSE).max(0) as Nm,
            None => ALONE,
        };
        let spans = runs_alone(board, &known.rules, &nets).into_iter().map(left);
        let spans = pairs.iter().map(|p| p.0).zip(spans).collect();
        Planner { board, known, wants, tuning, rounds, tracks, along, units, spans, aim: None }
    }

    /// Tries orders until all is as long as it should be, or no better one is found.
    pub fn best(&self) -> Plan {
        if self.units.is_empty() {
            return Plan { lengths: self.lengths(), ..Plan::default() };
        }
        let need = |u: usize| self.need(u) as f64;
        let room = self.room();
        let tightness: Vec<f64> =
            (0..self.units.len()).map(|u| need(u) / room[u].max(1.0)).collect();
        // How early each one comes. What had not enough comes earlier the next time.
        let mut urgency = tightness.clone();
        let mut best: Option<Plan> = None;
        for round in 0..self.rounds.max(1) {
            let orders = (0..AT_ONCE).map(|k| self.order(&urgency, round * AT_ONCE + k));
            let mut orders: Vec<Vec<usize>> = orders.collect();
            orders.dedup();
            let plans: Vec<Plan> = orders.into_par_iter().map(|o| self.run(&o)).collect();
            for plan in &plans {
                for &u in &plan.short {
                    urgency[u] = urgency[u].max(1.0) * 1.3;
                }
            }
            let had = best.as_ref().map(|b| (b.short.len(), b.missing));
            for plan in plans {
                if best.as_ref().is_none_or(|b| plan.beats(b)) {
                    best = Some(plan);
                }
            }
            let has = best.as_ref().map(|b| (b.short.len(), b.missing));
            // Those with less room than they need will never get enough this way.
            let could = |&u: &usize| need(u) > 0.0 && tightness[u] < 1.0;
            if best.as_ref().is_some_and(|b| !b.short.iter().any(could)) || round > 1 && had == has
            {
                break;
            }
        }
        best.unwrap_or_default()
    }

    /// The most urgent first, with some luck from the second try on.
    fn order(&self, urgency: &[f64], seed: usize) -> Vec<usize> {
        let mut state = (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) + 1;
        let mut luck = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let swing = if seed == 0 { 0.0 } else { 0.5 };
        let mut order: Vec<(f64, usize)> = urgency
            .iter()
            .enumerate()
            .map(|(u, &x)| (x * (1.0 + swing * (luck() - 0.5)), u))
            .collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        order.into_iter().map(|o| o.1).collect()
    }

    fn lengths(&self) -> Vec<i64> {
        self.wants.iter().map(|w| w.length).collect()
    }

    /// The unit that a connection is in, with this connection first. None if there is nothing to
    /// do for it.
    pub fn unit_of(&self, want: usize) -> Option<Unit> {
        self.units.iter().find_map(|&(a, b)| match (a, b) {
            _ if a == want => Some((a, b)),
            (a, Some(b)) if b == want => Some((b, Some(a))),
            _ => None,
        })
    }

    /// Lays the shapes for one unit only.
    pub fn one(&self, router: &mut Router, unit: Unit) -> Plan {
        let mut plan = Plan { lengths: self.lengths(), ..Plan::default() };
        self.lay(router, &mut plan, unit);
        plan
    }

    fn need(&self, unit: usize) -> i64 {
        let (a, b) = self.units[unit];
        let need = |w: usize| (self.wants[w].best - self.wants[w].length).max(0);
        need(a).max(b.map_or(0, need))
    }

    fn router<'r>(&'r self, places: &'r Places<'r>) -> Router<'r> {
        router(self.board, self.known, places)
    }

    /// How much longer each unit could get if it was alone.
    fn room(&self) -> Vec<f64> {
        let places = Places::with_rules(self.board, &self.known.rules);
        let count = self.units.len().div_ceil(AT_ONCE);
        let units: Vec<Unit> = self.units.clone();
        let of = |units: &[Unit]| {
            let mut router = self.router(&places);
            let one = |&(a, b): &Unit| {
                let task = self.task(&router, a, b, None, None, Vec::new());
                router.start_tuning(task, self.tuning.clone());
                let gain = router.tuner().map_or(0, |t| t.gain());
                router.cancel();
                f64::from(gain)
            };
            units.iter().map(one).collect::<Vec<f64>>()
        };
        units.par_chunks(count.max(1)).flat_map_iter(of).collect()
    }

    fn task(
        &self,
        router: &Router,
        want: usize,
        partner: Option<usize>,
        layer: Option<Layer>,
        add: Option<Nm>,
        keep: Vec<Segment>,
    ) -> Task {
        let on = |w: usize| {
            let tracks = self.tracks[w].iter().filter(|t| layer.is_none_or(|l| l == t.1));
            router.items_of(&tracks.map(|t| t.0).collect::<Vec<_>>())
        };
        let mut tracks = on(want);
        if let Some(track) = self.aim.and_then(|a| a.track) {
            let there = router.items_of(&[track]);
            tracks.sort_by_key(|t| !there.contains(t));
        }
        Task {
            tracks,
            partner: partner.map(on).unwrap_or_default(),
            add,
            within: None,
            keep,
        }
    }

    /// Lays the shapes in an order.
    fn run(&self, order: &[usize]) -> Plan {
        let places = Places::with_rules(self.board, &self.known.rules);
        let mut router = self.router(&places);
        let mut plan = Plan { lengths: self.lengths(), ..Plan::default() };
        for &u in order {
            self.lay(&mut router, &mut plan, self.units[u]);
        }
        let missing = |plan: &Plan, w: usize| {
            let (want, length) = (&self.wants[w], plan.lengths[w]);
            if want.allows(length) { 0.0 } else { (want.best - length).abs() as f64 }
        };
        for (u, &(a, b)) in self.units.iter().enumerate() {
            let is_missing = missing(&plan, a) + b.map_or(0.0, |b| missing(&plan, b));
            if is_missing > 0.0 {
                plan.short.push(u);
                plan.missing += is_missing;
            }
        }
        plan
    }

    fn lay(&self, router: &mut Router, plan: &mut Plan, (a, b): Unit) {
        let is_good = |plan: &Plan, w: usize| self.wants[w].allows(plan.lengths[w]);
        let need = |plan: &Plan, w: usize| self.wants[w].best - plan.lengths[w];
        if let Some(b) = b
            && !(is_good(plan, a) && is_good(plan, b))
        {
            let add = need(plan, a).min(need(plan, b));
            self.add(router, plan, a, Some(b), Purpose::Pair, add);
        }
        for w in [Some(a), b].into_iter().flatten() {
            if !is_good(plan, w) {
                let purpose = if b.is_some() { Purpose::Skew } else { Purpose::Track };
                self.add(router, plan, w, None, purpose, need(plan, w));
            }
        }
    }

    /// Makes a connection longer, or both of a pair. Times are done one layer after the other,
    /// since signals are not equally fast on all.
    fn add(
        &self,
        router: &mut Router,
        plan: &mut Plan,
        want: usize,
        partner: Option<usize>,
        purpose: Purpose,
        add: i64,
    ) {
        let net = self.wants[want].nets[0];
        let mut tuning = self.tuning.clone();
        if let Some(aim) = self.aim {
            tuning.near = Near::At(aim.at);
        }
        if purpose == Purpose::Skew && tuning.pattern == Pattern::Auto {
            tuning.pattern = Pattern::Sawtooth;
            tuning.span = [Some(want), self.wants[want].partner]
                .into_iter()
                .flatten()
                .find_map(|w| self.spans.get(&w).copied());
        }
        let layers: Vec<Option<Layer>> = match self.wants[want].is_time {
            false => vec![None],
            true => {
                let mut layers: Vec<Layer> = self.tracks[want].iter().map(|t| t.1).collect();
                let there = self.aim.and_then(|a| a.track);
                let there = self.tracks[want].iter().find(|t| Some(t.0) == there).map(|t| t.1);
                layers.sort_unstable_by_key(|&l| (Some(l) != there, l));
                layers.dedup();
                layers.into_iter().map(Some).collect()
            }
        };
        let mut left = add;
        for layer in layers {
            // How much time a nanometre takes, or how much length.
            let each = layer.map_or(1.0, |l| self.delay(net, l));
            let add = (left as f64 / each.max(1e-9)) as i64;
            if add < LEAST || each <= 0.0 {
                continue;
            }
            let own: HashSet<NetId> = [Some(want), partner]
                .into_iter()
                .flatten()
                .flat_map(|w| self.wants[w].nets.iter().copied())
                .collect();
            let legs =
                plan.laid.iter().filter(|l| own.contains(&l.shaped.net) || l.partner.is_some());
            let keep = legs
                .flat_map(|l| &l.shaped.points)
                .flat_map(|p| p.windows(2))
                .map(|p| Segment { a: p[0], b: p[1] })
                .collect();
            let add = Nm::try_from(add).unwrap_or(Nm::MAX);
            let mut task = self.task(router, want, partner, layer, Some(add), keep);
            // At first only where the pointer is. A person who marks a stretch wants no other one.
            let (there, is_marked) = self.stretch(want, layer);
            task.within = there;
            let mut is_enough = router.start_tuning(task.clone(), tuning.clone());
            if !is_enough && there.is_some() && !is_marked {
                task.within = None;
                is_enough = router.start_tuning(task, tuning.clone());
            }
            let Some(tuner) = router.tuner() else { continue };
            let gain = tuner.gain();
            let laid = tuner.shaped().map(|s| Laid {
                want,
                partner,
                purpose,
                shaped: s.clone(),
                tuning: tuning.clone(),
                is_enough,
            });
            let laid: Vec<Laid> = laid.collect();
            if let Some(changes) = router.finish(false) {
                plan.changes = Some(changes);
                plan.laid.extend(laid);
                let gained = (f64::from(gain) * each).round() as i64;
                left -= gained;
                for w in [Some(want), partner].into_iter().flatten() {
                    for &w in &self.along[w] {
                        plan.lengths[w] += gained;
                    }
                }
            }
        }
    }

    /// The part of a connection that a person points at, and whether it was marked.
    fn stretch(&self, want: usize, layer: Option<Layer>) -> (Option<[Pt; 2]>, bool) {
        let Some(Aim { track: Some(place), within, .. }) = self.aim else { return (None, false) };
        let is_there = |t: &(Place, Layer)| t.0 == place && layer.is_none_or(|l| l == t.1);
        let is_own = self.tracks[want].iter().any(is_there);
        let Place::Track(i) = place else { return (None, false) };
        let track = &self.board.tracks[i as usize];
        let whole = [track.start, track.end];
        (is_own.then(|| within.unwrap_or(whole)), within.is_some())
    }

    /// How many attoseconds a signal takes for a nanometre on a layer.
    fn delay(&self, net: NetId, layer: Layer) -> f64 {
        let profile = self.known.rules.tuning_profile(net);
        profile.map_or(0.0, |p| track_delay(p, layer, 1_000_000_000) as f64 / 1e9)
    }
}

/// A router that leaves everything else where it is.
pub fn router<'a>(board: &'a Board, known: &'a Known, places: &'a Places<'a>) -> Router<'a> {
    let settings = Settings { mode: Mode::WalkAround, ..Settings::default() };
    let mut router = Router::new(known.rules.on(board, places), settings);
    router.add_pairs(known.intent.pairs());
    router
}
