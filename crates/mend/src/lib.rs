//! Repairs mistakes that the design checks find on a board.
//!
//! Each repair is tried on a copy, the copper areas flow around it, and all checks run again. It
//! only counts if the mistake is gone and nothing else is wrong that was not before. So nobody has
//! to trust it, and it can be shown before anyone takes it.

mod change;
mod lay;
mod strand;
mod tally;

use change::Change;
use ecad_board::{Board, Edit, EditError, NetId};
use ecad_compute::{Compute, Watch};
use ecad_connect::settle_nets;
use ecad_drc::{Decisions, Finding, Kind, check_settled};
use ecad_edit::values::set_value;
use ecad_geom::{Nm, Pt, Rect, format_mm};
use ecad_sexpr::NodeId;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use tally::{Tally, key, matters};

/// What a repair is called where one can take it back.
pub const LABEL: &str = "Repair";
/// How much longer one line of a pair may get if it is mended alone, in millimetres and as a factor.
const PAIR: (f64, f64) = (1.0, 1.1);
/// The copper that stays around a hole that is made larger, in nanometres.
const LEAST_RING: Nm = 100_000;
/// So many mistakes that a repair makes itself may be repaired after it.
const FOLLOWERS: usize = 2;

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

/// Whether mistakes of a kind can be repaired at all, by other tracks and vias.
pub fn can_help(kind: Kind) -> bool {
    use Kind::*;
    matches!(
        kind,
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
    )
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
    /// The size of a via, and of its hole.
    Via(NodeId, Nm, Nm),
    /// Both lines of a pair go, and come again side by side.
    Pair([NetId; 2]),
}

/// Knows what is wrong with a board, and repairs it.
#[derive(Clone)]
pub struct Mender {
    board: Board,
    /// The same with the nets that touching gives to tracks.
    settled: Board,
    decisions: Arc<Decisions>,
    findings: Vec<Finding<Kind>>,
    tally: Tally,
    /// Something was repaired already, and what follows belongs to the same step.
    is_begun: bool,
}

impl Mender {
    /// Looks at a board. Its copper areas should be up to date.
    pub fn new(board: Board) -> Mender {
        let decisions = Arc::new(Decisions::of(&board));
        Mender::with(board, decisions, false)
    }

    fn with(board: Board, decisions: Arc<Decisions>, is_begun: bool) -> Mender {
        let mut settled = board.clone();
        settle_nets(&mut settled);
        let findings = check_settled(&settled, None, &decisions, false).findings;
        let tally = Tally::of(&findings);
        Mender { board, settled, decisions, findings, tally, is_begun }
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
        let after = self.after(f, compute, watch, FOLLOWERS)?;
        let change = Change::between(&self.settled, &after.settled);
        Ok(self.told(change, after))
    }

    /// Repairs one thing after the other, all in one step, and tells what stays and why. Missing
    /// connections are only made if `with_open`, as there may be many while a board is in work.
    pub fn mend_all(
        mut self,
        with_open: bool,
        compute: &Compute,
        watch: &Watch,
    ) -> (Mender, Vec<Done>, Vec<(Finding<Kind>, Refusal)>) {
        let (mut done, mut left) = (Vec::new(), Vec::new());
        let mut tried = HashSet::new();
        let is_wanted = |f: &&Finding<Kind>| with_open || f.kind != Kind::UnconnectedItems;
        let count = |m: &Mender| m.findings().filter(is_wanted).count() as u32;
        let total = count(&self);
        while !watch.is_stopped() {
            let is_next = |f: &&Finding<Kind>| is_wanted(f) && !tried.contains(&key(f));
            let next = self.findings().find(is_next).cloned();
            let Some(f) = next else { break };
            watch.set(total.saturating_sub(count(&self)) + left.len() as u32, total);
            match self.after(&f, compute, watch, FOLLOWERS) {
                Ok(after) => {
                    let change = Change::between(&self.settled, &after.settled);
                    let settled = self.tally.sum() - after.tally.sum();
                    done.push(Done { finding: f, words: change.words(), settled });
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

    fn told(&self, change: Change, after: Mender) -> Mend {
        let words = change.words();
        let settled = self.tally.sum() - after.tally.sum();
        Mend { board: after.board, words, gone: change.gone, new: change.new, settled }
    }

    /// The board without this finding. What a repair spoils itself may be repaired as well, up to
    /// `followers` times.
    fn after(
        &self,
        f: &Finding<Kind>,
        compute: &Compute,
        watch: &Watch,
        followers: usize,
    ) -> Result<Mender, Refusal> {
        let mut pair = None;
        for group in self.ways(f)? {
            let mut best: Option<(f64, Mender)> = None;
            for way in group {
                if watch.is_stopped() {
                    return Err(Refusal::NoWay);
                }
                let after = match self.attempt(&way, f, compute, watch, followers) {
                    Ok(after) => after,
                    Err(No::NoWay) => continue,
                    Err(No::Pair(nets)) => {
                        pair = Some(nets);
                        continue;
                    }
                };
                let change = Change::between(&self.settled, &after.settled);
                let cost = change.cost();
                if !change.is_detour() && best.as_ref().is_none_or(|b| cost < b.0) {
                    best = Some((cost, after));
                }
            }
            if let Some((_, after)) = best {
                return Ok(after);
            }
        }
        let nets = pair.ok_or(Refusal::NoWay)?;
        if [nets[0], nets[1]].into_iter().any(|n| self.free_copper(n).len() < self.copper_of(n)) {
            return Err(Refusal::Pair);
        }
        self.attempt(&Way::Pair(nets), f, compute, watch, followers).map_err(|_| Refusal::Pair)
    }

    /// What could be done, the smallest changes first. Of each group the best one is wanted.
    fn ways(&self, f: &Finding<Kind>) -> Result<Vec<Vec<Way>>, Refusal> {
        use Kind::*;
        if !can_help(f.kind) {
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
            ViaDiameter | AnnularWidth | DrillOutOfRange => ways.push(self.sizes(f, free[0].node)),
            _ => {}
        }
        let strands: Vec<Vec<NodeId>> =
            free.iter().map(|c| strand::strand(&self.settled, c.node)).collect();
        ways.push(strands.iter().cloned().map(Way::Anew).collect());
        if strands.len() > 1 {
            ways.push(vec![Way::Anew(strands.concat())]);
        }
        let nets: BTreeSet<NetId> = free.iter().map(|c| c.net).collect();
        ways.push(nets.iter().map(|&n| Way::Anew(self.free_copper(n))).collect());
        if nets.len() > 1 {
            ways.push(vec![Way::Anew(nets.iter().flat_map(|&n| self.free_copper(n)).collect())]);
        }
        Ok(ways)
    }

    /// The size that a via needs, no larger than that.
    fn sizes(&self, f: &Finding<Kind>, node: NodeId) -> Vec<Way> {
        let via = self.settled.vias.iter().find(|v| v.node == node);
        let (Some(v), Some(wanted)) = (via, f.wanted) else { return Vec::new() };
        let (size, drill) = (v.largest_size(), v.drill);
        let (size, drill) = match f.kind {
            Kind::ViaDiameter => (wanted, drill),
            Kind::AnnularWidth => (drill + 2 * wanted, drill),
            _ => (size.max(wanted + 2 * LEAST_RING), wanted),
        };
        vec![Way::Via(node, size, drill)]
    }

    /// The tracks and vias of a net that are not locked.
    fn free_copper(&self, net: NetId) -> Vec<NodeId> {
        let tracks = self.settled.tracks.iter().filter(|t| t.net == net && !t.locked);
        let vias = self.settled.vias.iter().filter(|v| v.net == net && !v.locked);
        tracks.map(|t| t.node).chain(vias.map(|v| v.node)).collect()
    }

    fn copper_of(&self, net: NetId) -> usize {
        let tracks = self.settled.tracks.iter().filter(|t| t.net == net).count();
        tracks + self.settled.vias.iter().filter(|v| v.net == net).count()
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

    /// Tries a way out. It counts if it settles the finding and harms nothing.
    fn attempt(
        &self,
        way: &Way,
        f: &Finding<Kind>,
        compute: &Compute,
        watch: &Watch,
        followers: usize,
    ) -> Result<Mender, No> {
        let own = key(f);
        let mut after = self.changed(way, f, compute, watch)?;
        if after.tally.count(&own) >= self.tally.count(&own) {
            return Err(No::NoWay);
        }
        for left in (0..=followers).rev() {
            let spoiled = |f: &&Finding<Kind>| {
                let k = key(f);
                after.tally.count(&k) > self.tally.count(&k)
            };
            let Some(f) = after.findings().find(spoiled) else { return Ok(after) };
            if left == 0 {
                break;
            }
            after = after.after(f, compute, watch, 0).map_err(|_| No::NoWay)?;
        }
        Err(No::NoWay)
    }

    fn changed(
        &self,
        way: &Way,
        f: &Finding<Kind>,
        compute: &Compute,
        watch: &Watch,
    ) -> Result<Mender, No> {
        let mut board = self.board.clone();
        let mut is_begun = self.is_begun;
        let mut edit = |board: &mut Board, f: &dyn Fn(&mut Edit) -> Result<(), EditError>| {
            let done = if is_begun { board.edit_along(LABEL, f) } else { board.edit(LABEL, f) };
            is_begun = true;
            done.map_err(|_| No::NoWay)
        };
        let gone: Vec<NodeId> = match way {
            Way::Anew(all) => all.clone(),
            Way::Without(node) => vec![*node],
            Way::Pair(nets) => nets.iter().flat_map(|&n| self.free_copper(n)).collect(),
            Way::Join(_) | Way::Width(..) | Way::Via(..) => Vec::new(),
        };
        if !gone.is_empty() {
            edit(&mut board, &|e| e.delete(&gone))?;
        }
        if let Way::Width(node, width) = *way {
            edit(&mut board, &|e| e.set_width(node, width))?;
        }
        if let Way::Via(node, size, drill) = *way {
            edit(&mut board, &|e| {
                e.change(node, |doc| {
                    set_value(doc, node, "size", &format_mm(size))?;
                    set_value(doc, node, "drill", &format_mm(drill))
                })?
            })?;
        }
        let nets: BTreeSet<NetId> = match way {
            Way::Anew(_) => gone.iter().filter_map(|&n| self.copper(n)).map(|c| c.net).collect(),
            Way::Join(net) => BTreeSet::from([*net]),
            Way::Pair(_) | Way::Without(_) | Way::Width(..) | Way::Via(..) => BTreeSet::new(),
        };
        let mut settled = board.clone();
        settle_nets(&mut settled);
        let laid = if let Way::Pair(nets) = *way {
            compute.pool.install(|| lay::lay_pair(&settled, nets, watch))
        } else if nets.is_empty() {
            Default::default()
        } else {
            let place = Rect::of(self.ends_of(&gone).into_iter().chain([f.at]));
            let is_loose = f.kind == Kind::StarvedThermal;
            let laid = compute.pool.install(|| lay::lay(&settled, &nets, place, is_loose, watch));
            // A short piece of one line may be mended alone, but no more.
            let (new, old) = (laid.copper.length(), self.length_of(&gone));
            if let Some(pair) = laid.pair.filter(|_| new > old * PAIR.1 + PAIR.0) {
                return Err(No::Pair(pair));
            }
            laid.copper
        };
        if !laid.tracks.is_empty() || !laid.vias.is_empty() {
            let names = settled.nets.clone();
            edit(&mut board, &|e| laid.store(e, &names))?;
        } else if matches!(way, Way::Join(_)) {
            return Err(No::NoWay);
        }
        if !board.zones.is_empty() {
            let poured = ecad_fill::refill(board.clone());
            edit(&mut board, &|e| poured.store(e))?;
        }
        Ok(Mender::with(board, self.decisions.clone(), true))
    }

    fn ends_of(&self, nodes: &[NodeId]) -> Vec<Pt> {
        let tracks = self.settled.tracks.iter().filter(|t| nodes.contains(&t.node));
        let vias = self.settled.vias.iter().filter(|v| nodes.contains(&v.node));
        tracks.flat_map(|t| [t.start, t.end]).chain(vias.map(|v| v.position)).collect()
    }

    /// Millimetres of track.
    fn length_of(&self, nodes: &[NodeId]) -> f64 {
        let tracks = self.settled.tracks.iter().filter(|t| nodes.contains(&t.node));
        tracks.map(|t| t.start.distance(t.end)).sum::<f64>() / 1e6
    }
}

/// Why a way out does not work.
enum No {
    NoWay,
    /// It would tear a fast pair apart.
    Pair([NetId; 2]),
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
