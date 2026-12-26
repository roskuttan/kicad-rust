//! Repairs mistakes that the design checks find on a board.
//!
//! Each repair is tried on a copy, the copper areas flow around it, and all checks run again. It
//! only counts if the mistake is gone and nothing else is wrong that was not before. So nobody has
//! to trust it, and it can be shown before anyone takes it.

mod strand;
mod tally;

use ecad_autoroute::route_task;
use ecad_autoroute::task::Task;
use ecad_board::{Board, EditError, NetId};
use ecad_compute::{Compute, Watch};
use ecad_connect::settle_nets;
use ecad_drc::{Decisions, Finding, Kind, check_with};
use ecad_geom::Nm;
use ecad_rules::Rules;
use ecad_sexpr::NodeId;
use ecad_shape::Places;
use std::collections::{BTreeSet, HashSet};
use tally::{Tally, key, matters};

/// What a repair is called where one can take it back.
pub const LABEL: &str = "Repair";
/// A via is worth this much track, in nanometres, when repairs are compared.
const VIA: f64 = 3e6;
/// A way around that is this much longer is no repair any more, in nanometres and as a factor.
const LONGEST: (f64, f64) = (30e6, 4.0);

/// A repaired board.
#[derive(Clone, Debug)]
pub struct Mend {
    /// The board with everything done, one step after the one that it was made from.
    pub board: Board,
    /// What was done, as a sentence with its numbers.
    pub words: String,
    /// What is no longer there, on the old board.
    pub gone: Vec<NodeId>,
    /// What came instead, on the new one.
    pub new: Vec<NodeId>,
    /// How many mistakes are gone with it.
    pub settled: usize,
}

/// Why something was not repaired.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Refusal {
    /// Nothing here can repair this kind.
    Kind,
    /// It is not about tracks and vias, so parts would have to change.
    Parts,
    Locked,
    /// The two lines of a fast pair belong together.
    Pair,
    /// All that was tried left the mistake, or made another one.
    NoWay,
}

impl Refusal {
    pub fn words(self) -> &'static str {
        match self {
            Refusal::Kind => "There is no automatic repair for this kind yet.",
            Refusal::Parts => "This is about parts, and a repair can only change tracks and vias.",
            Refusal::Locked => "The tracks here are locked, so they stay as they are.",
            Refusal::Pair => "These tracks are a pair that has to stay together. Lay it by hand.",
            Refusal::NoWay => "No repair was found that does not cause another mistake.",
        }
    }
}

/// One way to repair something, before anyone knows whether it works.
#[derive(Clone, PartialEq, Debug)]
enum Way {
    /// These go, and what they joined is joined anew.
    Anew(Vec<NodeId>),
    /// The net gets what it lacks.
    Join(NetId),
    /// These go, and nothing comes instead.
    Without(NodeId),
    Width(NodeId, Nm),
}

/// Knows what is wrong with a board, and repairs it.
#[derive(Clone)]
pub struct Mender {
    board: Board,
    /// The same with the nets that touching gives to tracks.
    settled: Board,
    decisions: Decisions,
    findings: Vec<Finding<Kind>>,
    tally: Tally,
}

impl Mender {
    /// Looks at a board. Its copper areas should be up to date.
    pub fn new(board: Board) -> Mender {
        let decisions = Decisions::of(&board);
        let mut settled = board.clone();
        settle_nets(&mut settled);
        let findings = check_with(board.clone(), None, &decisions, false).findings;
        let tally = Tally::of(&findings);
        Mender { board, settled, decisions, findings, tally }
    }

    pub fn board(&self) -> &Board {
        &self.board
    }

    /// What is still to be settled, but for what the schematic says about the board.
    pub fn findings(&self) -> impl Iterator<Item = &Finding<Kind>> {
        self.findings.iter().filter(|f| matters(f))
    }

    /// Finds the smallest repair that works.
    pub fn mend(
        &self,
        f: &Finding<Kind>,
        compute: &Compute,
        watch: &Watch,
    ) -> Result<Mend, Refusal> {
        self.after(f, compute, watch).map(|(mend, _)| mend)
    }

    /// Repairs one thing after the other, all in one step, and tells what stays and why.
    pub fn mend_all(
        mut self,
        compute: &Compute,
        watch: &Watch,
    ) -> (Mender, Vec<Done>, Vec<(Finding<Kind>, Refusal)>) {
        let (mut done, mut left) = (Vec::new(), Vec::new());
        let mut tried = HashSet::new();
        let total = self.findings().count() as u32;
        while !watch.is_stopped() {
            let next = self.findings().find(|f| !tried.contains(&key(f))).cloned();
            let Some(f) = next else { break };
            watch.set(total.saturating_sub(self.findings().count() as u32) + left.len() as u32, total);
            match self.after(&f, compute, watch) {
                Ok((mend, after)) => {
                    done.push(Done { finding: f, words: mend.words, settled: mend.settled });
                    self = after;
                }
                Err(why) => {
                    tried.insert(key(&f));
                    left.push((f, why));
                }
            }
        }
        // A later repair may have settled what could not be repaired at first.
        left.retain(|(f, _)| self.tally.count(&key(f)) > 0);
        (self, done, left)
    }

    fn after(
        &self,
        f: &Finding<Kind>,
        compute: &Compute,
        watch: &Watch,
    ) -> Result<(Mend, Mender), Refusal> {
        let mut why = Refusal::NoWay;
        for group in self.ways(f)? {
            let mut best: Option<(f64, Mend, Mender)> = None;
            for way in group {
                if watch.is_stopped() {
                    return Err(Refusal::NoWay);
                }
                let (mend, after, cost) = match self.attempt(&way, f, compute, watch) {
                    Ok(Ok(found)) => found,
                    Ok(Err(new)) => {
                        why = if new == Refusal::Pair { new } else { why };
                        continue;
                    }
                    Err(_) => continue,
                };
                if best.as_ref().is_none_or(|b| cost < b.0) {
                    best = Some((cost, mend, after));
                }
            }
            if let Some((_, mend, after)) = best {
                return Ok((mend, after));
            }
        }
        Err(why)
    }

    /// What could be done, the smallest changes first. Of each group the best one is wanted.
    fn ways(&self, f: &Finding<Kind>) -> Result<Vec<Vec<Way>>, Refusal> {
        use Kind::*;
        let is_about_copper = matches!(
            f.kind,
            UnconnectedItems
                | ShortingItems
                | ItemsNotAllowed
                | Clearance
                | TracksCrossing
                | CopperEdgeClearance
                | StarvedThermal
                | ViaDangling
                | TrackDangling
                | HoleToHole
                | HolesCoLocated
                | HoleClearance
                | TrackWidth
                | TrackAngle
                | TrackSegmentLength
                | AnnularWidth
                | ConnectionWidth
                | DrillOutOfRange
                | ViaDiameter
                | SolderMaskBridge
                | PthInsideCourtyard
        );
        if !is_about_copper {
            return Err(Refusal::Kind);
        }
        if matches!(f.kind, UnconnectedItems | StarvedThermal) {
            let net = f.items.iter().find_map(|i| self.net_of(i.node)).ok_or(Refusal::Parts)?;
            return Ok(vec![vec![Way::Join(net)]]);
        }

        let own: Vec<Copper> = f.items.iter().filter_map(|i| self.copper(i.node)).collect();
        if own.is_empty() {
            return Err(Refusal::Parts);
        }
        let free: Vec<&Copper> = own.iter().filter(|c| !c.is_locked).collect();
        if free.is_empty() {
            return Err(Refusal::Locked);
        }
        let mut ways = Vec::new();
        match f.kind {
            // What was begun is brought to its end, if there is something left to join.
            TrackDangling | ViaDangling => ways.push(vec![Way::Join(free[0].net)]),
            HolesCoLocated => ways.push(free.iter().map(|c| Way::Without(c.node)).collect()),
            TrackWidth => {
                let wide = f.wanted.into_iter().map(|w| Way::Width(free[0].node, w));
                ways.push(wide.collect());
            }
            _ => {}
        }
        let strands: Vec<Vec<NodeId>> =
            free.iter().map(|c| strand::strand(&self.settled, c.node)).collect();
        ways.push(strands.iter().cloned().map(Way::Anew).collect());
        let whole = |net: NetId| -> Vec<NodeId> {
            let tracks = self.settled.tracks.iter().filter(|t| t.net == net && !t.locked);
            let vias = self.settled.vias.iter().filter(|v| v.net == net && !v.locked);
            tracks.map(|t| t.node).chain(vias.map(|v| v.node)).collect()
        };
        if strands.len() > 1 {
            ways.push(vec![Way::Anew(strands.concat())]);
        }
        let nets: BTreeSet<NetId> = free.iter().map(|c| c.net).collect();
        ways.push(nets.iter().map(|&n| Way::Anew(whole(n))).collect());
        Ok(ways)
    }

    fn copper(&self, node: NodeId) -> Option<Copper> {
        let track = self.settled.tracks.iter().find(|t| t.node == node);
        let track = track.map(|t| Copper { node, net: t.net, is_locked: t.locked });
        track.or_else(|| {
            let v = self.settled.vias.iter().find(|v| v.node == node)?;
            Some(Copper { node, net: v.net, is_locked: v.locked })
        })
    }

    fn net_of(&self, node: NodeId) -> Option<NetId> {
        let pads = self.settled.footprints.iter().flat_map(|f| &f.pads);
        let pad = || pads.clone().find(|p| p.node == node).map(|p| p.net);
        let zone = || self.settled.zones.iter().find(|z| z.node == node).map(|z| z.net);
        let net = self.copper(node).map(|c| c.net).or_else(pad).or_else(zone);
        net.filter(|n| *n != NetId::NONE)
    }

    /// Tries a way out. Gives what it costs, if it settles the finding and harms nothing.
    fn attempt(
        &self,
        way: &Way,
        f: &Finding<Kind>,
        compute: &Compute,
        watch: &Watch,
    ) -> Result<Result<(Mend, Mender, f64), Refusal>, EditError> {
        let mut board = self.board.clone();
        let (gone, nets): (Vec<NodeId>, BTreeSet<NetId>) = match way {
            Way::Anew(all) => {
                let nets = all.iter().filter_map(|&n| self.copper(n)).map(|c| c.net);
                (all.clone(), nets.collect())
            }
            Way::Join(net) => (Vec::new(), BTreeSet::from([*net])),
            Way::Without(node) => (vec![*node], BTreeSet::new()),
            Way::Width(..) => Default::default(),
        };
        if let Way::Width(node, width) = *way {
            board.edit(LABEL, |e| e.set_width(node, width))?;
        }
        if !gone.is_empty() {
            board.edit(LABEL, |e| e.delete(&gone))?;
        }
        let is_begun = !gone.is_empty() || matches!(way, Way::Width(..));
        let before: HashSet<NodeId> = copper_of(&board).collect();
        if !nets.is_empty() {
            let laid = match route_only(&board, &nets, compute, watch) {
                Ok(laid) => laid,
                Err(why) => return Ok(Err(why)),
            };
            let names = board.nets.clone();
            if is_begun {
                board.edit_along(LABEL, |e| laid.store(e, &names))?;
            } else if laid.tracks.is_empty() && laid.vias.is_empty() {
                return Ok(Err(Refusal::NoWay));
            } else {
                board.edit(LABEL, |e| laid.store(e, &names))?;
            }
        }
        if !board.zones.is_empty() {
            let poured = ecad_fill::refill(board.clone());
            board.edit_along("Fill zones", |e| poured.store(e))?;
        }

        let findings = check_with(board.clone(), None, &self.decisions, false).findings;
        let tally = Tally::of(&findings);
        let own = key(f);
        if tally.count(&own) >= self.tally.count(&own) || !tally.is_within(&self.tally) {
            return Ok(Err(Refusal::NoWay));
        }
        let mut new: Vec<NodeId> = copper_of(&board).filter(|n| !before.contains(n)).collect();
        let (old_size, new_size) = (size(&self.board, &gone), size(&board, &new));
        let [was, is] = [old_size, new_size].map(|s| s.length + VIA * s.vias as f64);
        if !gone.is_empty() && is > was * LONGEST.1 + LONGEST.0 {
            return Ok(Err(Refusal::NoWay));
        }
        let mut gone = gone;
        if let Way::Width(node, _) = *way {
            (gone, new) = (vec![node], vec![node]);
        }
        let names: Vec<&str> =
            nets.iter().map(|n| self.settled.nets.get(n.0 as usize).map_or("", |n| short(n))).collect();
        let words = words(way, &names.join(" and "), old_size, new_size);
        let settled = self.tally.sum() - tally.sum();
        let mut again = board.clone();
        settle_nets(&mut again);
        let decisions = self.decisions.clone();
        let after = Mender { board: board.clone(), settled: again, decisions, findings, tally };
        Ok(Ok((Mend { board, words, gone, new, settled }, after, is - was)))
    }
}

/// A repair among many.
#[derive(Clone, Debug)]
pub struct Done {
    pub finding: Finding<Kind>,
    pub words: String,
    pub settled: usize,
}

struct Copper {
    node: NodeId,
    net: NetId,
    is_locked: bool,
}

#[derive(Clone, Copy)]
struct Size {
    length: f64,
    tracks: usize,
    vias: usize,
}

fn copper_of(board: &Board) -> impl Iterator<Item = NodeId> + '_ {
    board.tracks.iter().map(|t| t.node).chain(board.vias.iter().map(|v| v.node))
}

fn size(board: &Board, nodes: &[NodeId]) -> Size {
    let nodes: HashSet<NodeId> = nodes.iter().copied().collect();
    let tracks: Vec<_> = board.tracks.iter().filter(|t| nodes.contains(&t.node)).collect();
    Size {
        length: tracks.iter().map(|t| t.start.distance(t.end)).sum(),
        tracks: tracks.len(),
        vias: board.vias.iter().filter(|v| nodes.contains(&v.node)).count(),
    }
}

/// Lays what some nets lack around everything that is there.
fn route_only(
    board: &Board,
    nets: &BTreeSet<NetId>,
    compute: &Compute,
    watch: &Watch,
) -> Result<ecad_autoroute::Copper, Refusal> {
    compute.pool.install(|| {
        let places = Places::new(board);
        let rules = Rules::load(board, &places);
        let mut task = Task::new(board, &rules, &places);
        let is_ours = |n: &u32| nets.contains(&NetId(*n));
        if task.pairs.iter().any(|p| p.is_fast && p.nets.iter().any(is_ours)) {
            return Err(Refusal::Pair);
        }
        // The router needs every place that it has to reach to be on the board.
        let is_off = |p: &ecad_autoroute::task::Pin| is_ours(&p.net) && !task.bounds.contains(p.center.round());
        if task.pins.iter().any(is_off) {
            return Err(Refusal::NoWay);
        }
        // The others stay as they are, and in the way.
        let others = |i: usize| !nets.contains(&NetId(i as u32));
        task.nets.iter_mut().enumerate().filter(|(i, _)| others(*i)).for_each(|(_, n)| n.pins.clear());
        task.pairs.clear();
        let mut copper = route_task(task, board, &rules, &watch.part(), false).copper;
        copper.tracks.retain(|t| nets.contains(&t.net));
        copper.vias.retain(|v| nets.contains(&v.net));
        Ok(copper)
    })
}

/// The last part of a net's name.
fn short(name: &str) -> &str {
    name.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(name)
}

fn words(way: &Way, net: &str, old: Size, new: Size) -> String {
    let is_none = |s: Size| s.tracks + s.vias == 0;
    let mm = |v: f64| format!("{:.1} mm", v / 1e6);
    if is_none(new) && old.vias == 0 && old.length < 1e5 {
        return "Takes away a tiny rest of a track, which nothing needs.".to_owned();
    }
    let vias = |n: usize| if n == 1 { "1 via".to_owned() } else { format!("{n} vias") };
    let sized = |s: Size| match (s.tracks, s.vias) {
        (0, n) => vias(n),
        (_, 0) => format!("{} of track", mm(s.length)),
        (_, n) => format!("{} of track and {}", mm(s.length), vias(n)),
    };
    match way {
        Way::Width(_, w) => format!("Makes the track {} mm wide.", *w as f64 / 1e6),
        _ if is_none(new) => format!("Takes away {}, which nothing needs.", sized(old)),
        _ if is_none(old) => format!("Joins {net} with {}.", sized(new)),
        _ => format!("Lays {net} anew here: {} instead of {}.", sized(new), sized(old)),
    }
}
