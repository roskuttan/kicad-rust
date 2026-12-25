//! Pours the copper of zones. The result has the same points as KiCad's, because it is part of
//! what a design rule check compares, and of what is made.

mod corners;
mod flash;
mod flat;
mod islands;
mod knockouts;
mod nearby;
mod pattern;
mod plot;
mod refill;
mod site;
mod solid;
mod spokes;
mod store;
mod unwanted;

use ecad_board::{Layer, LayerSet, NetId};
use ecad_connect::Joins;
use ecad_geom::Nm;
use ecad_poly::PolySet;
use ecad_rules::{Rules, Shapes};
use ecad_sexpr::NodeId;
use ecad_shape::item::{Outlines, poured};
use rayon::prelude::*;
use site::{Site, Unpoured};
pub use store::{Refill, refill};
use std::collections::{BTreeSet, HashMap};

/// Added to every distance, because curves are made of straight pieces.
const EXTRA_CLEARANCE: Nm = 500;
/// Checks allow distances that are smaller than asked for by this much.
const DRC_EPSILON: Nm = 500;

/// A zone's place in the list of [`Site`], and a layer.
type Key = (usize, Layer);
type Fills = HashMap<Key, PolySet>;

/// The copper of a zone on a layer.
#[derive(Clone, Debug)]
pub struct Filled {
    /// The zone's place in the board's list.
    pub zone: usize,
    pub layer: Layer,
    /// Without holes: slits of no width lead to them.
    pub copper: PolySet,
    /// The polygons that are not connected to a pad, but stay because the zone wants to keep them,
    /// or all if the zone has no net.
    pub islands: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct Poured {
    pub fills: Vec<Filled>,
    /// The holes that the zones join.
    pub joins: Joins,
}

/// A teardrop that is not wanted if one piece of another zone joins the pad and the track.
#[derive(Clone, Copy, Debug)]
struct Doubt {
    /// Its place in the board's list of zones.
    zone: usize,
    pad: NodeId,
    track: NodeId,
}

/// Fills every zone of a board. `shapes` answers for the rules.
pub fn pour(outlines: &Outlines, shapes: &dyn Shapes, rules: &Rules) -> Poured {
    pour_unless(outlines, shapes, rules, &[]).0
}

/// The same, but takes teardrops away again that are not wanted. Gives their places, too.
fn pour_unless(
    outlines: &Outlines,
    shapes: &dyn Shapes,
    rules: &Rules,
    doubts: &[Doubt],
) -> (Poured, BTreeSet<usize>) {
    let shapes = Unpoured(shapes);
    let check = rules.on(outlines.board, &shapes);
    let site = Site::new(outlines, &check, rules);
    let mut joins = flash::plan(&site);
    let board = site.board;
    let own = board.zones.len();
    let mut fills = Fills::new();
    for (i, p) in site.plots.iter().enumerate().skip(own) {
        for layer in p.layers.iter() {
            fills.insert((i, layer), poured(p.zone, layer));
        }
    }
    let is_filled = |i: usize| !site.plots[i].is_area() && !site.plots[i].is_broken;
    let zones = (0..own).filter(|&i| is_filled(i));
    let mut waiting: Vec<(usize, Layer)> =
        zones.flat_map(|i| site.plots[i].layers.iter().map(move |l| (i, l))).collect();
    let order = waiting.clone();
    let mut drafts = HashMap::new();
    while !waiting.is_empty() {
        let left: HashMap<Layer, Vec<usize>> = waiting.iter().fold(HashMap::new(), |mut m, &(i, l)| {
            m.entry(l).or_insert_with(Vec::new).push(i);
            m
        });
        let must_wait = |&(i, layer): &(usize, Layer)| {
            let plot = &site.plots[i];
            left[&layer].iter().any(|&k| {
                let other = &site.plots[k];
                other.goes_before(plot) && !other.is_same_net(plot) && site.may_interact(plot, other)
            })
        };
        let (later, now): (Vec<_>, Vec<_>) = waiting.par_iter().partition(|w| must_wait(w));
        let done: Vec<_> = now
            .into_par_iter()
            .with_max_len(1)
            .map(|(i, layer)| {
                let plot = &site.plots[i];
                let is_copper = !(plot.layers & LayerSet::ALL_COPPER).is_empty();
                let (copper, draft) = if is_copper {
                    let (copper, draft) = site.pour(plot, layer, &joins, &fills);
                    (copper, Some(draft))
                } else {
                    (site.pour_flat(plot, layer), None)
                };
                ((i, layer), copper, draft)
            })
            .collect();
        for (key, copper, draft) in done {
            fills.insert(key, copper);
            drafts.extend(draft.map(|d| (key, d)));
        }
        waiting = later;
    }
    let mut kept = site.settle_islands(&mut fills, &drafts, &joins);
    site.drop_outside(&mut fills, &mut kept);
    flash::settle(&site, &fills, &mut joins);
    let unwanted = site.unwanted(&fills, &joins, doubts);
    if !unwanted.is_empty() {
        fills.retain(|k, _| !unwanted.contains(&k.0));
        site.drop_lost(&mut fills, &mut kept, &joins, &unwanted);
        flash::settle(&site, &fills, &mut joins);
    }
    let filled = |key: Key| {
        let copper = fills.remove(&key).unwrap_or_default();
        let has_net = board.zones[key.0].net != NetId::NONE;
        let islands = kept.remove(&key).filter(|_| has_net);
        let islands = islands.unwrap_or_else(|| if has_net { Vec::new() } else { (0..copper.polygons.len()).collect() });
        Filled { zone: key.0, layer: key.1, copper, islands }
    };
    let fills = order.into_iter().filter(|k| !unwanted.contains(&k.0)).map(filled).collect();
    (Poured { fills, joins }, unwanted)
}

