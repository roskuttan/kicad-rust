//! Compares what is found while something moves with what a check of the whole board finds
//! afterwards. The moves are random, but the same every time. This needs no KiCad.

use crate::probe::{Failure, Tallies, count};
use ecad_board::{Board, Edit, EditError, NetId};
use ecad_connect::settle_nets;
use ecad_drc::{Decisions, Finding, Kind, Live, check_settled};
use ecad_geom::{Angle, Pt, pt};
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

/// How far things go at most, near a place on the board or from where they are.
const FAR: usize = 2_000_000;

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }

    fn near(&mut self, p: Pt) -> Pt {
        let mut some = || self.below(2 * FAR) as i32 - FAR as i32;
        p + pt(some(), some())
    }
}

pub fn compare(file: &Path, moves: usize) -> Result<Tallies, Failure> {
    let mut board = Board::open(file)?;
    // Copper of zones is no part of it.
    board.zones.iter_mut().for_each(|z| z.fills.clear());
    let mut settled = board.clone();
    settle_nets(&mut settled);
    let nets: HashMap<NodeId, NetId> = joined(&mut settled).map(|(node, net)| (node, *net)).collect();
    drop(settled);
    let decisions = Decisions::of(&board);

    let parts = board.footprints.iter().map(|f| (f.node, f.transform.translate));
    let count_of_parts = board.footprints.len();
    let vias = board.vias.iter().map(|v| (v.node, v.position));
    let things: Vec<(NodeId, Pt)> =
        parts.chain(vias).chain(board.tracks.iter().map(|t| (t.node, t.start))).collect();
    let mut all = Tallies::new();
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    for number in 0..if things.is_empty() { 0 } else { moves } {
        let many = if number % 4 == 0 { 1 + random.below(5) } else { 1 };
        let some = if number % 2 == 0 && count_of_parts > 0 { count_of_parts } else { things.len() };
        let (first, here) = things[random.below(some)];
        let nodes: HashSet<NodeId> = (1..many).map(|_| things[random.below(some)].0).chain([first]).collect();
        let nodes: Vec<NodeId> = nodes.into_iter().collect();
        let mut live = Live::new(board.clone(), &nodes, &[]);
        for step in 0..3 {
            let goal = if step == 0 { here } else { things[random.below(things.len())].1 };
            let by = random.near(goal) - here;
            let change = |e: &mut Edit| -> Result<(), EditError> {
                if step == 2 {
                    e.rotate(&nodes, here, Angle(90.0))?;
                }
                e.translate(&nodes, by)
            };
            let ours = live.check(change)?;

            let mut whole = board.clone();
            whole.edit("move", change)?;
            whole.zones.iter_mut().for_each(|z| z.fills.clear());
            joined(&mut whole).for_each(|(node, net)| *net = nets[&node]);
            let all_theirs = check_settled(&whole, None, &decisions, false).findings;
            let moved = with_parts(&whole, &nodes);
            let theirs = all_theirs.iter().filter(|f| f.excluded.is_none() && is_live(f, &moved));

            let mut both: BTreeMap<(Kind, String), [usize; 2]> = BTreeMap::new();
            theirs.for_each(|f| both.entry((f.kind, words(f))).or_default()[1] += 1);
            for f in &ours {
                let key = (f.kind, words(f));
                // Of all edges near a pad, a check of the whole board only tells the closest. That
                // may be one on its own part.
                let is_closer = |o: &Finding<Kind>| {
                    o.kind == Kind::CopperEdgeClearance && f.items.iter().skip(1).any(|i| o.items[1].node == i.node)
                };
                if both.contains_key(&key) || f.kind != Kind::CopperEdgeClearance || !all_theirs.iter().any(is_closer) {
                    both.entry(key).or_default()[0] += 1;
                }
            }
            for ((kind, what), [ours, theirs]) in both {
                for n in 0..ours.max(theirs) {
                    let found = |by: usize| if n < by { "found" } else { "not found" };
                    let what = || format!("{} while moving, {} afterwards: {what}", found(ours), found(theirs));
                    count(&mut all, kind.key(), found(ours), found(theirs), what);
                }
            }
        }
    }
    Ok(all)
}

/// What takes over the net of what it touches.
fn joined(board: &mut Board) -> impl Iterator<Item = (NodeId, &mut NetId)> {
    let tracks = board.tracks.iter_mut().map(|t| (t.node, &mut t.net));
    let vias = board.vias.iter_mut().map(|v| (v.node, &mut v.net));
    tracks.chain(vias).chain(board.shapes.iter_mut().map(|s| (s.node, &mut s.net)))
}

fn with_parts(board: &Board, nodes: &[NodeId]) -> HashSet<NodeId> {
    let own = board.footprints.iter().filter(|f| nodes.contains(&f.node));
    own.flat_map(Item::parts).filter_map(Item::node).chain(nodes.iter().copied()).collect()
}

/// Whether something that moved is too close to something that did not, or where it may not be.
fn is_live(f: &Finding<Kind>, moved: &HashSet<NodeId>) -> bool {
    let ours = f.items.iter().filter(|i| moved.contains(&i.node)).count();
    Live::KINDS.contains(&f.kind) && ours > 0 && (ours < f.items.len() || ours == 1)
}

/// Which of two holes the marker is at depends on their order.
fn words(f: &Finding<Kind>) -> String {
    let mut items: Vec<String> = f.items.iter().map(|i| format!("{} at {} {}", i.name, i.at.x, i.at.y)).collect();
    items.sort();
    let at = if f.kind == Kind::HoleToHole { pt(0, 0) } else { f.at };
    format!("{} at {} {} {:?}: {}", f.message, at.x, at.y, f.layer, items.join(", "))
}
