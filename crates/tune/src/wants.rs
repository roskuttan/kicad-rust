//! How long connections should be, and what asks for it.

use crate::Known;
use ecad_board::{Board, NetId};
use ecad_drc::{Compared, Stretch, measure};
use ecad_geom::Nm;
use ecad_sexpr::NodeId;
use std::collections::{BTreeSet, HashMap};

/// What to make as long as it should be.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Ask {
    /// All that the rules of the board ask for, and the pairs of fast signals.
    #[default]
    Rules,
    /// Whole nets: all as long as the longest one, or as `to`.
    Nets { nets: Vec<NetId>, to: Option<Nm> },
}

/// A connection and how long it should be. Lengths are in nanometres, times in attoseconds.
#[derive(Clone, PartialEq, Debug)]
pub struct Want {
    /// More than one if parts such as resistors are in the way.
    pub nets: Vec<NetId>,
    pub items: Vec<NodeId>,
    pub length: i64,
    pub is_time: bool,
    pub least: i64,
    pub best: i64,
    pub most: i64,
    /// What asks for it, such as the name of a rule.
    pub why: String,
    /// The other line of its pair, by its place in the list.
    pub partner: Option<usize>,
    /// Some of it is not connected yet, so its length means nothing.
    pub is_open: bool,
    /// How far it may run without its partner beside it, and how far it does.
    pub(crate) alone: Option<(Nm, i64)>,
}

impl Want {
    pub fn allows(&self, length: i64) -> bool {
        (self.least..=self.most).contains(&length)
    }

    pub fn is_good(&self) -> bool {
        self.allows(self.length)
    }

    /// Asks for this length instead.
    pub(crate) fn set(&mut self, to: i64) {
        (self.least, self.best, self.most) = (to - NEAR, to, to + NEAR);
    }

    pub(crate) fn key(&self) -> (&str, &[NetId], bool) {
        (&self.why, &self.nets, self.is_time)
    }
}

/// How far a length may be off that a person gives.
const NEAR: i64 = 10_000;
/// How much the lines of a pair may differ if nothing says so.
const PAIR: i64 = 250_000;
/// How long a signal takes for a millimetre, in picoseconds.
const DELAY: f64 = 6.7;

/// Connections that are compared with the longest of them.
struct Group {
    members: Vec<usize>,
    /// How much shorter they may be, and should be.
    most: i64,
    best: i64,
    /// It only holds two lines of a pair together, whatever else their length should be.
    is_pair: bool,
}

/// What is known about a want while they are gathered.
#[derive(Default)]
struct Gathered {
    all: Vec<Want>,
    best: Vec<Option<i64>>,
    places: HashMap<(Vec<NodeId>, bool), usize>,
    groups: Vec<Group>,
}

impl Gathered {
    fn add(&mut self, s: &Stretch, is_time: bool, why: &str, open: &BTreeSet<NetId>) -> usize {
        self.add_nets(
            vec![s.net],
            &s.items,
            [s.length.total(), s.length.delay.total()],
            is_time,
            why,
            open,
        )
    }

    fn add_nets(
        &mut self,
        nets: Vec<NetId>,
        items: &[NodeId],
        lengths: [i64; 2],
        is_time: bool,
        why: &str,
        open: &BTreeSet<NetId>,
    ) -> usize {
        let mut items = items.to_vec();
        items.sort_unstable();
        *self.places.entry((items.clone(), is_time)).or_insert_with(|| {
            self.all.push(Want {
                is_open: nets.iter().any(|n| open.contains(n)),
                nets,
                items,
                length: lengths[usize::from(is_time)],
                is_time,
                least: 0,
                best: 0,
                most: i64::MAX,
                why: why.to_owned(),
                partner: None,
                alone: None,
            });
            self.best.push(None);
            self.all.len() - 1
        })
    }

    /// Works out how long each one should be, once all are there.
    fn finish(mut self) -> Vec<Want> {
        let all = &mut self.all;
        let mut target: Vec<Option<i64>> = vec![None; all.len()];
        // What one group asks for can make another one longer.
        for _ in 0..8 {
            let mut has_changed = false;
            for g in &self.groups {
                let members = || g.members.iter().copied().filter(|&m| !self.all[m].is_open);
                let longest = members().map(|m| self.all[m].length.max(self.all[m].least)).max();
                let Some(longest) = longest else { continue };
                let members: Vec<usize> = members().collect();
                for m in members {
                    let want = &mut self.all[m];
                    let least = want.least.max(longest - g.most);
                    has_changed |= least > want.least;
                    want.least = least;
                    if !g.is_pair || want.length < least {
                        target[m] = target[m].max(Some(longest - g.best));
                    }
                }
            }
            if !has_changed {
                break;
            }
        }
        for (i, want) in self.all.iter_mut().enumerate() {
            let best = self.best[i].or(target[i]).unwrap_or(match want.most {
                i64::MAX => want.least.max(want.length),
                most => i64::midpoint(want.least, most),
            });
            // Not right at a limit, where the last nanometre counts.
            let margin = (want.most.saturating_sub(want.least) / 4).min(NEAR);
            let most = want.most.saturating_sub(margin);
            want.best = best.min(most).max(if best < want.least {
                want.least + margin
            } else {
                want.least
            });
        }
        self.all
    }
}

/// Finds how long the connections of a board should be. The nets of the board have to be settled.
pub fn wants(board: &Board, ask: &Ask) -> Vec<Want> {
    find(board, &Known::of(board), ask)
}

pub(crate) fn find(board: &Board, known: &Known, ask: &Ask) -> Vec<Want> {
    let mut out = Gathered::default();
    let nets = |nets: &[NetId]| {
        let tracks = board.tracks.iter().filter(|t| nets.contains(&t.net)).map(|t| t.node);
        let vias = board.vias.iter().filter(|v| nets.contains(&v.net)).map(|v| v.node);
        let pads = board.footprints.iter().flat_map(|f| &f.pads);
        let pads = pads.filter(|p| nets.contains(&p.net)).map(|p| p.node);
        tracks.chain(vias).chain(pads).collect::<Vec<NodeId>>()
    };
    let has_tracks: BTreeSet<NetId> = board.tracks.iter().map(|t| t.net).collect();
    let pairs = known.intent.pairs().map(|(p, n)| [p, n]);
    let pairs: Vec<_> = pairs.filter(|p| p.iter().all(|n| has_tracks.contains(n))).collect();
    let alone;
    match ask {
        Ask::Nets { nets: named, to } => {
            let named: Vec<NetId> =
                named.iter().copied().filter(|n| has_tracks.contains(n)).collect();
            let items: Vec<Vec<NodeId>> = named.iter().map(|&n| nets(&[n])).collect();
            let found = measure(board, &known.rules, &items, &pairs);
            alone = found.alone;
            for ((&net, items), length) in named.iter().zip(&items).zip(&found.lengths) {
                let lengths = [length.total(), length.delay.total()];
                let i = out.add_nets(vec![net], items, lengths, false, "", &found.open);
                if let Some(to) = to.map(i64::from) {
                    out.all[i].set(to);
                    out.best[i] = Some(to);
                }
            }
            if to.is_none() {
                let members = (0..out.all.len()).collect();
                out.groups.push(Group { members, most: NEAR, best: 0, is_pair: false });
            }
        }
        Ask::Rules => alone = rules(known, &nets, &has_tracks, board, &pairs, &mut out),
    }
    let alone: HashMap<NetId, _> =
        pairs.iter().zip(alone).flat_map(|(p, a)| p.map(|net| (net, a))).collect();
    let by_net: HashMap<(NetId, String, bool), usize> = out
        .all
        .iter()
        .enumerate()
        .map(|(i, w)| ((w.nets[0], w.why.clone(), w.is_time), i))
        .collect();
    for i in 0..out.all.len() {
        let want = &out.all[i];
        let other = known.intent.net(want.nets[0]).partner;
        let other = other.and_then(|n| by_net.get(&(n, want.why.clone(), want.is_time)).copied());
        out.all[i].partner = other;
        out.all[i].alone = alone.get(&out.all[i].nets[0]).copied().flatten();
        // They stay together, also where a rule leaves each of them more room.
        if let Some(other) = other.filter(|&o| o > i)
            && !out.groups.iter().any(|g| g.is_pair && g.members.contains(&i))
        {
            let needs = known.intent.net(out.all[i].nets[0]).bus.needs().skew;
            let most = if needs > 0.0 { (needs / DELAY * 1e6) as i64 } else { PAIR };
            let most = if out.all[i].is_time { (most as f64 * DELAY) as i64 } else { most };
            out.groups.push(Group { members: vec![i, other], most, best: 0, is_pair: true });
        }
    }
    out.finish()
}

fn rules(
    known: &Known,
    nets: &dyn Fn(&[NetId]) -> Vec<NodeId>,
    has_tracks: &BTreeSet<NetId>,
    board: &Board,
    couples: &[[NetId; 2]],
    out: &mut Gathered,
) -> Vec<Option<(Nm, i64)>> {
    // Pairs of fast signals, over all nets that carry the signal.
    let intent = &known.intent;
    let is_first = |net: NetId| intent.line(net).first() == Some(&net);
    let lines = |p: NetId| {
        let line = intent.line(p).iter().filter_map(|&p| Some((p, intent.net(p).partner?)));
        let line = line.filter(|(p, n)| has_tracks.contains(p) && has_tracks.contains(n));
        line.unzip::<NetId, NetId, Vec<_>, Vec<_>>()
    };
    let pairs: Vec<_> = intent
        .pairs()
        .filter(|&(p, _)| is_first(p) && intent.net(p).bus.is_fast())
        .filter(|&(p, _)| intent.net(p).bus.needs().skew > 0.0)
        .map(|(p, _)| (intent.net(p).bus.needs(), lines(p)))
        .filter(|(_, lines)| !lines.0.is_empty())
        .collect();
    let items: Vec<Vec<NodeId>> = pairs.iter().flat_map(|(_, (p, n))| [nets(p), nets(n)]).collect();
    let found = measure(board, &known.rules, &items, couples);
    let mut ruled_pairs: BTreeSet<NetId> = BTreeSet::new();
    for rule in &found.rules {
        let range = rule.range;
        let add = |s: &Stretch| (s.net, out.add(s, rule.is_time, &rule.title, &found.open));
        let places: Vec<(NetId, usize)> = rule.stretches.iter().map(add).collect();
        let most = range.max.map_or(i64::MAX / 4, i64::from);
        let best = range.opt.map_or(0, i64::from);
        match rule.compared {
            Compared::Each => {
                for &(_, i) in &places {
                    let want = &mut out.all[i];
                    want.least = want.least.max(range.min.map_or(0, i64::from));
                    want.most = want.most.min(range.max.map_or(i64::MAX, i64::from));
                    out.best[i] = range.opt.map(i64::from).or(out.best[i]);
                }
            }
            Compared::All => {
                let members = places.iter().map(|p| p.1).collect();
                out.groups.push(Group { members, most, best, is_pair: false });
            }
            Compared::Pairs => {
                for &(net, i) in &places {
                    let other = known.rules.coupled_net(net).filter(|&o| o > net);
                    let other = other.and_then(|o| places.iter().find(|p| p.0 == o));
                    if let Some(&(other, j)) = other {
                        ruled_pairs.extend([net, other]);
                        out.groups.push(Group { members: vec![i, j], most, best, is_pair: true });
                    }
                }
            }
        }
    }
    let ruled: BTreeSet<NetId> = out.all.iter().flat_map(|w| w.nets.iter().copied()).collect();
    let has_rule = |nets: &[NetId]| nets.iter().any(|n| ruled.contains(n));
    for (k, (needs, (p, n))) in pairs.iter().enumerate() {
        // A rule of the board knows better.
        if p.iter().any(|p| ruled_pairs.contains(p)) || has_rule(p) && has_rule(n) {
            continue;
        }
        let why = format!("{} pair", needs.name.trim_end_matches(" pair"));
        let members = [(p, 2 * k), (n, 2 * k + 1)].map(|(nets, i)| {
            let length = &found.lengths[i];
            let lengths = [length.total(), length.delay.total()];
            out.add_nets(nets.clone(), &items[i], lengths, false, &why, &found.open)
        });
        let most = (needs.skew / DELAY * 1e6) as i64;
        out.groups.push(Group { members: members.to_vec(), most, best: 0, is_pair: true });
    }
    found.alone
}
