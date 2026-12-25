//! Compares what the design rule check finds with what the real KiCad finds.
//!
//! `ecad-compare --drc [--saved DIR] BOARD...` needs a KiCad with `crates/compare/kicad-probe.patch`,
//! as `--rules` does.

use crate::probe::{Failure, Tallies, ask, count};
use ecad_board::{Board, Layer, LayerSet};
use ecad_drc::{Finding, Kind};
use ecad_rules::{Item, NoShapes, Rules};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

pub fn compare(file: &Path, saved: Option<&Path>) -> Result<Tallies, Failure> {
    let theirs = ask(file, saved, "ECAD_DRC", &[])?;
    let board = Board::open(file)?;
    let known = known_ids(&board);
    let mut all = Tallies::new();
    compare_names(&board, &known, &theirs, &mut all);
    // How often we and KiCad found each thing.
    let mut found: BTreeMap<(&str, String), (usize, usize)> = BTreeMap::new();
    let ours = ecad_drc::check(board, true);
    for f in &ours.findings {
        let ids = f.items.iter().map(|i| i.uuid.as_str());
        let layer = f.layer.as_deref().and_then(Layer::from_name).map_or(-1, |l| l.index() as i32);
        let Finding { at, rule, message, .. } = f;
        let rule = rule.as_deref().unwrap_or("");
        let what = format!("{layer} {} {} {} {rule} {message}", at.x, at.y, names(&known, ids));
        found.entry((f.kind.key(), what)).or_default().0 += 1;
    }
    for line in theirs.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [kind, layer, x, y, items, rule, message] = f[..] else { continue };
        if let Some(kind) = ecad_drc::kinds().map(Kind::key).find(|k| *k == kind) {
            let what = format!("{layer} {x} {y} {} {rule} {message}", names(&known, items.split(',')));
            found.entry((kind, what)).or_default().1 += 1;
        }
    }
    for ((kind, what), (ours, theirs)) in found {
        for i in 0..ours.max(theirs) {
            let has = |n: usize| if i < n { "found" } else { "nothing" };
            count(&mut all, kind, has(ours), has(theirs), || what.clone());
        }
    }
    Ok(all)
}

/// The ids of a board's items. KiCad makes up ids for items that have none in the file, or the
/// same as another one, so these do not count as known.
fn known_ids(board: &Board) -> HashSet<String> {
    let mut times: HashMap<String, usize> = HashMap::new();
    for id in Item::all(board).filter_map(|i| i.id(board)) {
        *times.entry(id.to_ascii_lowercase()).or_default() += 1;
    }
    times.into_iter().filter(|t| t.1 == 1).map(|t| t.0).collect()
}

/// Whether we and KiCad call the items of a board the same and say that they are at the same place.
fn compare_names(board: &Board, known: &HashSet<String>, theirs: &str, all: &mut Tallies) {
    let mut board = board.clone();
    ecad_connect::settle_nets(&mut board);
    let rules = Rules::load(&board, &NoShapes);
    let enabled: LayerSet = board.layers.iter().map(|l| l.layer).collect();
    let ours: HashMap<String, Item> =
        Item::all(&board).filter_map(|i| Some((i.id(&board)?.to_ascii_lowercase(), i))).collect();
    for line in theirs.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let ["item", id, x, y, name] = f[..] else { continue };
        let Some(item) = ours.get(id).filter(|_| known.contains(id)) else { continue };
        // KiCad makes fields with a number for a name out of hidden texts.
        let is_field = matches!(item, Item::Text(Some(_), t) if t.field.is_none() && !t.visible);
        // KiCad counts layers of zones that the board does not have.
        let is_wide = matches!(item, Item::Zone(_, z) if z.layers.iter().any(|l| !enabled.contains(l)));
        let is_other = matches!(item, Item::Other(..));
        if !is_field && !is_wide && !is_other {
            let own = ecad_drc::name(&board, &rules, *item).replace(['\t', '\n', '\r'], " ");
            count(all, "names", &own, name, || id.to_owned());
        }
        // KiCad tells where areas of footprints are in the library.
        if !is_other && !matches!(item, Item::Zone(Some(_), _)) {
            let at = ecad_drc::place(*item);
            count(all, "places", &format!("{} {}", at.x, at.y), &format!("{x} {y}"), || format!("{id} {name}"));
        }
    }
}

/// What a finding is about. The order of made up ids means nothing.
fn names<'a>(known: &HashSet<String>, ids: impl Iterator<Item = &'a str>) -> String {
    let mut ids: Vec<&str> = ids.map(|i| if known.contains(i) { i } else { "?" }).collect();
    if ids.contains(&"?") {
        ids.sort_unstable();
    }
    ids.join(",")
}
