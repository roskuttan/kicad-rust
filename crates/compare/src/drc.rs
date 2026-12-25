//! Compares what the design rule check finds with what the real KiCad finds.
//!
//! `ecad-compare --drc [--saved DIR] BOARD...` needs a KiCad with `crates/compare/kicad-probe.patch`,
//! as `--rules` does.

use crate::probe::{Failure, Tallies, ask, count};
use ecad_board::Board;
use ecad_connect::{Network, settle_nets};
use ecad_geom::Pt;
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::item::Outlines;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

/// The checks that are here already.
const KINDS: [&str; 1] = ["unconnected_items"];

pub fn compare(file: &Path, saved: Option<&Path>) -> Result<Tallies, Failure> {
    let theirs = ask(file, saved, "ECAD_DRC", &[])?;
    let mut board = Board::open(file)?;
    settle_nets(&mut board);
    let ids = Ids::of(&board);
    // How often we and KiCad found each thing.
    let mut found: BTreeMap<(&str, String), (usize, usize)> = BTreeMap::new();
    for line in theirs.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [kind, layer, x, y, items, rule, message] = f[..] else { continue };
        if let Some(kind) = KINDS.into_iter().find(|k| *k == kind) {
            let items: Vec<&str> = items.split(',').map(|i| ids.known(i)).collect();
            let what = format!("{layer} {x} {y} {} {rule} {message}", items.join(","));
            found.entry((kind, what)).or_default().1 += 1;
        }
    }
    let outlines = Outlines::without_rules(&board, 5000);
    let network = Network::new(&outlines);
    for gap in network.gaps() {
        let items = gap.ends.map(|e| ids.of_node(network.node(e.part)));
        let Pt { x, y } = gap.ends[0].at;
        let what = format!("-1 {x} {y} {}  Missing connection between items", items.join(","));
        found.entry(("unconnected_items", what)).or_default().0 += 1;
    }
    let mut all = Tallies::new();
    for ((kind, what), (ours, theirs)) in found {
        for i in 0..ours.max(theirs) {
            let has = |n: usize| if i < n { "found" } else { "nothing" };
            count(&mut all, kind, has(ours), has(theirs), || what.clone());
        }
    }
    Ok(all)
}

/// The names of a board's items. KiCad makes up names for items that have none in the file, or the
/// same as another one, so these count as unknown.
struct Ids {
    of: HashMap<NodeId, String>,
    known: HashSet<String>,
}

impl Ids {
    fn of(board: &Board) -> Ids {
        let mut items: Vec<Item> = board.tracks.iter().map(Item::Track).collect();
        items.extend(board.vias.iter().map(Item::Via));
        items.extend(board.zones.iter().map(|z| Item::Zone(None, z)));
        items.extend(board.shapes.iter().map(|s| Item::Shape(None, s)));
        for f in &board.footprints {
            items.push(Item::Footprint(f));
            items.extend(f.pads.iter().map(|p| Item::Pad(f, p)));
        }
        let name = |i: &Item| Some((i.node()?, i.id(board)?.to_ascii_lowercase()));
        let of: HashMap<NodeId, String> = items.iter().filter_map(name).collect();
        let mut times: HashMap<&String, usize> = HashMap::new();
        of.values().for_each(|id| *times.entry(id).or_default() += 1);
        let known = times.into_iter().filter(|t| t.1 == 1).map(|t| t.0.clone()).collect();
        Ids { of, known }
    }

    fn known<'a>(&'a self, id: &'a str) -> &'a str {
        if self.known.contains(id) { id } else { "?" }
    }

    fn of_node(&self, node: Option<NodeId>) -> &str {
        node.and_then(|n| self.of.get(&n)).map_or("?", |id| self.known(id))
    }
}
