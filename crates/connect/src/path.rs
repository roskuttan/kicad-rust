//! The way between two pads, for rules such as `A.fromTo('U1-3', 'J1-*')`.

use crate::{Groups, Network};
use ecad_board::{Footprint, Layer, LayerSet, NetId, Track, Via};
use ecad_rules::matches_ignoring_case as matches;
use ecad_rules::{Item, Part, Shapes};
use ecad_sexpr::NodeId;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

/// Finds the shortest way of tracks and vias between pads. Zones do not count.
pub struct Paths<'n, 'a> {
    network: &'n Network<'a>,
    links: OnceLock<Links>,
    known: RwLock<Vec<Known>>,
}

/// What was once found out about ways, for a board that only shows a part of the real one.
#[derive(Clone, Default)]
pub struct Ways(Vec<Known>);

impl Ways {
    /// Finds the ways between some pads, given as in [`Paths::holds`].
    pub fn new(network: &Network, wanted: &[(String, String)]) -> Ways {
        let paths = Paths::new(network);
        let find = |(from, to): &(String, String)| {
            let items = Arc::new(OnceLock::from(paths.find(from, to)));
            Known { from: from.clone(), to: to.clone(), items }
        };
        Ways(wanted.iter().map(find).collect())
    }
}

/// The items on the way from pads of one name to those of another.
#[derive(Clone)]
struct Known {
    from: String,
    to: String,
    items: Arc<OnceLock<HashSet<NodeId>>>,
}

struct Links {
    /// The pads of each group of connected items.
    pads: Vec<Vec<u32>>,
    /// The place of each item in an order that does not change.
    rank: Vec<u32>,
}

impl<'n, 'a> Paths<'n, 'a> {
    pub fn new(network: &'n Network<'a>) -> Paths<'n, 'a> {
        Paths::with(network, &Ways::default())
    }

    /// Keeps to the ways that are known already.
    pub fn with(network: &'n Network<'a>, ways: &Ways) -> Paths<'n, 'a> {
        Paths { network, links: OnceLock::new(), known: RwLock::new(ways.0.clone()) }
    }

    /// Whether an item is on the way from a pad to the only one that it is connected to. Pads are
    /// given as `U1-3` or `U1`, also with `*` and `?`.
    pub fn holds(&self, item: Item<'_>, from: &str, to: &str) -> bool {
        let Some(node) = item.node() else { return false };
        let find = |all: &[Known]| {
            all.iter().find(|k| k.from == from && k.to == to).map(|k| k.items.clone())
        };
        let known = find(&self.known.read().unwrap_or_else(PoisonError::into_inner));
        let known = known.unwrap_or_else(|| {
            let mut all = self.known.write().unwrap_or_else(PoisonError::into_inner);
            find(&all).unwrap_or_else(|| {
                let items = Arc::default();
                all.push(Known { from: from.to_owned(), to: to.to_owned(), items: Arc::clone(&items) });
                items
            })
        });
        known.get_or_init(|| self.find(from, to)).contains(&node)
    }

    fn find(&self, from: &str, to: &str) -> HashSet<NodeId> {
        let links = self.links.get_or_init(|| Links::new(self.network));
        let items = &self.network.contacts.items;
        let fits = |i: u32, name: &str| {
            let Item::Pad(f, p) = items[i as usize].item else { return 0 };
            let part = f.reference();
            usize::from(matches(name, part)) + usize::from(matches(name, &format!("{part}-{}", p.number)))
        };
        let mut found = HashSet::new();
        for pads in &links.pads {
            let goals: Vec<(u32, usize)> = pads.iter().map(|&p| (p, fits(p, to))).filter(|g| g.1 > 0).collect();
            for &start in pads.iter().filter(|&&p| !goals.is_empty() && fits(p, from) > 0) {
                let mut others = goals.iter().filter(|g| g.0 != start);
                // With several pads to choose from, no way is the one that was meant.
                if let (Some(&(goal, 1)), None) = (others.next(), others.next()) {
                    let way = self.way(&links.rank, start, goal);
                    found.extend(way.iter().filter_map(|&i| items[i as usize].item.node()));
                }
            }
        }
        found
    }

    /// The items from one to another, both included. Empty if they are not connected.
    fn way(&self, rank: &[u32], start: u32, goal: u32) -> Vec<u32> {
        let contacts = &self.network.contacts;
        let net = contacts.items[start as usize].net;
        // Copper drawings have no length, so ways with fewer of them come first.
        let cost = |i: u32| match contacts.items[i as usize].item {
            Item::Track(t) => (0, track_length(t).round() as i64),
            Item::Shape(..) => (1, 0),
            _ => (0, 0),
        };
        let mut reached = HashMap::from([(start, ((0, 0), start))]);
        let mut settled = HashSet::new();
        let mut open = BinaryHeap::from([Reverse(((0, 0), rank[start as usize], start))]);
        while let Some(Reverse((so_far, _, i))) = open.pop() {
            if !settled.insert(i) {
                continue;
            }
            if i == goal {
                let mut way = vec![goal];
                while let Some(&(_, before)) = way.last().filter(|&&i| i != start).and_then(|i| reached.get(i)) {
                    way.push(before);
                }
                return way;
            }
            for &next in &contacts.links[i as usize] {
                if contacts.items[next as usize].net != net || settled.contains(&next) {
                    continue;
                }
                let (shapes, length) = cost(next);
                let total: (i32, i64) = (so_far.0 + shapes, so_far.1 + length);
                let is_better = reached.get(&next).is_none_or(|&(old, before)| {
                    total < old || (total == old && rank[i as usize] < rank[before as usize])
                });
                if is_better {
                    reached.insert(next, (total, i));
                    open.push(Reverse((total, rank[next as usize], next)));
                }
            }
        }
        Vec::new()
    }
}

impl Links {
    fn new(network: &Network<'_>) -> Links {
        let contacts = &network.contacts;
        let items = &contacts.items;
        let mut groups = Groups::new(items.len());
        for (i, links) in contacts.links.iter().enumerate().filter(|(i, _)| items[*i].net != NetId::NONE) {
            let same = links.iter().filter(|&&j| items[j as usize].net == items[i].net);
            same.for_each(|&j| groups.join(i, j as usize));
        }
        let is_pad = |i: &usize| matches!(items[*i].item, Item::Pad(..));
        let pads_of = |all: Vec<usize>| all.into_iter().filter(is_pad).map(|i| i as u32).collect();
        let pads = groups.all().into_iter().map(pads_of).collect();
        let board = contacts.outlines.board;
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by_cached_key(|&i| items[i].item.id(board).map(|id| id.to_ascii_lowercase()));
        let mut rank = vec![0; items.len()];
        order.into_iter().zip(0..).for_each(|(i, place)| rank[i] = place);
        Links { pads, rank }
    }
}

/// From end to end along the middle of a track.
pub(crate) fn track_length(t: &Track) -> f64 {
    match t.arc() {
        Some(arc) => ecad_shape::ArcLine::new(arc, t.width).length(),
        None => t.start.distance(t.end),
    }
}

/// Answers for conditions that also ask for the way between pads.
pub struct WithPaths<'p> {
    pub shapes: &'p dyn Shapes,
    pub paths: &'p Paths<'p, 'p>,
}

impl Shapes for WithPaths<'_> {
    fn in_area(&self, item: Item<'_>, part: Part, area: Item<'_>, layers: LayerSet, poured: bool) -> bool {
        self.shapes.in_area(item, part, area, layers, poured)
    }

    fn enclosed(&self, item: Item<'_>, area: Item<'_>, layer: Option<Layer>) -> bool {
        self.shapes.enclosed(item, area, layer)
    }

    fn in_courtyard(&self, item: Item<'_>, of: &Footprint, side: Layer, layer: Option<Layer>) -> bool {
        self.shapes.in_courtyard(item, of, side, layer)
    }

    fn has_courtyard(&self, of: &Footprint, side: Layer) -> bool {
        self.shapes.has_courtyard(of, side)
    }

    fn touch(&self, a: Item<'_>, b: Item<'_>, layer: Layer) -> bool {
        self.shapes.touch(a, b, layer)
    }

    fn is_stacked(&self, via: &Via) -> bool {
        self.shapes.is_stacked(via)
    }

    fn on_path(&self, item: Item<'_>, from: &str, to: &str) -> bool {
        self.paths.holds(item, from, to)
    }
}
