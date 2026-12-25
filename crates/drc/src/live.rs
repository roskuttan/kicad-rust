//! Checks what moves against what stays, fast enough to do it while something is dragged.
//!
//! The checks are the same as for the whole board. They only get to see a small board: what moves,
//! and what is near it.

use crate::decisions::Decisions;
use crate::site::Site;
use crate::{CHECKS, Finding, Kind};
use ecad_board::{
    Barcode, Board, Dimension, Edit, EditError, Footprint, Layer, LayerSet, NetId, Shape, Table, Text, TextBox, Track,
    Via, Zone,
};
use ecad_connect::{Network, Paths, Ways, WithPaths, is_free_pad, settle_nets};
use ecad_geom::{Nm, Rect};
use ecad_rules::{self as rules, Item, Rules};
use ecad_sexpr::NodeId;
use ecad_shape::item::{Outlines, hole, ring_of};
use ecad_shape::{Places, Tree};
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

/// What depends on where things are, and makes a board fail or parts collide.
const KINDS: &[Kind] = &[
    Kind::Clearance,
    Kind::ShortingItems,
    Kind::TracksCrossing,
    Kind::HoleClearance,
    Kind::HoleToHole,
    Kind::HolesCoLocated,
    Kind::CourtyardsOverlap,
    Kind::PthInsideCourtyard,
    Kind::NpthInsideCourtyard,
    Kind::CopperEdgeClearance,
    Kind::CopperOutsideBoard,
    Kind::ItemsNotAllowed,
];

/// The rules that these checks ask about two items.
const DISTANCES: &[rules::Kind] = &[
    rules::Kind::Clearance,
    rules::Kind::PhysicalClearance,
    rules::Kind::PhysicalHoleClearance,
    rules::Kind::HoleClearance,
    rules::Kind::HoleToHole,
    rules::Kind::EdgeClearance,
    rules::Kind::CourtyardClearance,
];

/// Names a change that is only made to look at it.
const NAME: &str = "\u{0}live";

/// A board on which some things are about to move, or to be changed in another way.
pub struct Live {
    /// Holds only the things that move. What is near them comes and goes with each look.
    board: Board,
    still: Still,
    boxes: Vec<Rect>,
    tree: Tree,
    /// The numbers of what tells where the board ends, which is always looked at.
    edge: Vec<usize>,
    rules: Rules,
    /// Whether rules ask what surrounds the things that stay.
    asks_around: bool,
    ways: Ways,
    decisions: Decisions,
    /// What moves as it is.
    rigid: HashSet<NodeId>,
    /// The nets of things that the file gives another one.
    nets: HashMap<NodeId, NetId>,
    /// The layers that matter here.
    layers: LayerSet,
    /// Things further apart than this are never too close.
    reach: Nm,
}

macro_rules! lists {
    ($($name:ident: $type:ty, $item:expr;)*) => {
        /// The things that stay. They are numbered through all lists.
        #[derive(Default)]
        struct Still {
            $($name: Vec<$type>,)*
        }

        /// How many things of each kind there are.
        struct Counts {
            $($name: usize,)*
        }

        /// The things of a board, in the same order.
        fn things(board: &Board) -> impl Iterator<Item = Item<'_>> {
            std::iter::empty()$(.chain(board.$name.iter().map($item)))*
        }

        impl Still {
            /// Takes all but some things from a board.
            fn take(board: &mut Board, moving: &HashSet<NodeId>) -> Still {
                let mut still = Still::default();
                $(
                    let all = std::mem::take(&mut board.$name);
                    (still.$name, board.$name) = all.into_iter().partition(|i| stays($item(i), moving));
                )*
                still
            }

            /// All of them, by their numbers.
            fn items(&self) -> impl Iterator<Item = Item<'_>> {
                std::iter::empty()$(.chain(self.$name.iter().map($item)))*
            }

            fn item(&self, number: usize) -> Option<Item<'_>> {
                let mut n = number;
                $(
                    if let Some(i) = self.$name.get(n) {
                        return Some($item(i));
                    }
                    n -= self.$name.len();
                )*
                debug_assert_eq!(n, 0);
                None
            }

            /// Puts copies of some at the end of a board's lists. The numbers have to rise.
            fn lend(&self, numbers: &[usize], board: &mut Board) {
                let mut rest = numbers;
                let mut first = 0;
                $(
                    let end = first + self.$name.len();
                    let (here, later) = rest.split_at(rest.partition_point(|&n| n < end));
                    board.$name.extend(here.iter().map(|n| self.$name[n - first].clone()));
                    (first, rest) = (end, later);
                )*
                debug_assert!(rest.is_empty() && first >= numbers.len());
            }
        }

        impl Counts {
            fn of(board: &Board) -> Counts {
                Counts { $($name: board.$name.len(),)* }
            }

            /// Takes away what came later.
            fn restore(&self, board: &mut Board) {
                $(board.$name.truncate(self.$name);)*
            }
        }
    };
}

lists! {
    footprints: Footprint, Item::Footprint;
    tracks: Track, Item::Track;
    vias: Via, Item::Via;
    zones: Zone, |z| Item::Zone(None, z);
    shapes: Shape, |s| Item::Shape(None, s);
    texts: Text, |t| Item::Text(None, t);
    text_boxes: TextBox, |t| Item::TextBox(None, t);
    tables: Table, |t| Item::Table(None, t);
    dimensions: Dimension, |d| Item::Dimension(None, d);
    barcodes: Barcode, |b| Item::Barcode(None, b);
}

fn stays(item: Item, moving: &HashSet<NodeId>) -> bool {
    !item.node().is_some_and(|n| moving.contains(&n))
}

/// The layers that matter here.
fn matters(board: &Board) -> LayerSet {
    let others = LayerSet::of(&[Layer::EDGE, Layer::MARGIN, Layer::F_COURTYARD, Layer::B_COURTYARD]);
    board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper() || others.contains(*l)).collect()
}

/// What an item takes up on these layers. Zones count with their outline, not their copper.
fn bounds(outlines: &Outlines, item: Item, layers: LayerSet) -> Rect {
    match item {
        Item::Footprint(f) => Item::parts(f).fold(Rect::EMPTY, |r, i| r.union(bounds(outlines, i, layers))),
        Item::Zone(_, z) => z.outline.iter().fold(Rect::EMPTY, |r, c| r.union(Rect::of(ring_of(c)))),
        _ => {
            let on = (item.layers(outlines.board) & layers).iter();
            let shapes = on.fold(Rect::EMPTY, |r, l| r.union(outlines.shape(item, l).bounds()));
            let bore = hole(item).map(|(line, width)| ecad_shape::Shape::Track { line, width }.bounds());
            shapes.union(bore.unwrap_or(Rect::EMPTY))
        }
    }
}

/// Whether something tells where the board ends.
fn is_edge(item: Item) -> bool {
    let is_drawn = |s: &Shape| s.layers.contains(Layer::EDGE) || s.layers.contains(Layer::MARGIN);
    match item {
        Item::Shape(_, s) => is_drawn(s),
        Item::Footprint(f) => f.shapes.iter().any(is_drawn),
        _ => false,
    }
}

/// How something came to where it is.
#[derive(Clone, Copy, PartialEq)]
enum Moved {
    Rigid,
    Pulled,
}

/// What moved. Everything else stayed.
pub(crate) struct Moves(HashMap<NodeId, Moved>);

impl Moves {
    fn new(board: &Board, rigid: &HashSet<NodeId>) -> Moves {
        let mut all = HashMap::new();
        for item in things(board) {
            let is_rigid = item.node().is_some_and(|n| rigid.contains(&n));
            let how = if is_rigid { Moved::Rigid } else { Moved::Pulled };
            all.extend(item.node().map(|n| (n, how)));
            if let Item::Footprint(f) = item {
                all.extend(Item::parts(f).filter_map(Item::node).map(|n| (n, how)));
            }
        }
        Moves(all)
    }

    /// Whether these can be closer to each other than before. Things that move together cannot,
    /// and neither can things that stay. One alone counts if it moved.
    pub fn matter(&self, items: impl IntoIterator<Item = Option<NodeId>>) -> bool {
        let how = |n: Option<NodeId>| n.and_then(|n| self.0.get(&n).copied());
        let (mut count, mut still, mut rigid) = (0, 0, 0);
        for how in items.into_iter().map(how) {
            count += 1;
            still += usize::from(how.is_none());
            rigid += usize::from(how == Some(Moved::Rigid));
        }
        still < count && (count == 1 || rigid < count)
    }
}

impl Live {
    /// The kinds of findings that it looks for.
    pub const KINDS: &[Kind] = KINDS;

    /// `rigid` are the things that move as they are, and `pulled` others that change: tracks that
    /// stay joined to them. Both are whole items of the board, not parts of footprints.
    pub fn new(mut board: Board, rigid: &[NodeId], pulled: &[NodeId]) -> Live {
        let moving: HashSet<NodeId> = rigid.iter().chain(pulled).copied().collect();
        let nets = |b: &Board| -> HashMap<NodeId, NetId> {
            let tracks = b.tracks.iter().map(|t| (t.node, t.net)).chain(b.vias.iter().map(|v| (v.node, v.net)));
            let all = tracks.chain(b.shapes.iter().map(|s| (s.node, s.net)));
            all.filter(|(n, _)| moving.contains(n)).collect()
        };
        let in_file = nets(&board);
        settle_nets(&mut board);
        let mut nets = nets(&board);
        nets.retain(|n, net| in_file.get(n) != Some(net));

        let rules = Rules::load(&board, &Places::new(&board));
        let ways = match rules.ways() {
            none if none.is_empty() => Ways::default(),
            wanted => Ways::new(&Network::new(&Outlines::new(&board, &rules)), &wanted),
        };
        let reach = rules.worst(rules::Kind::CourtyardClearance).unwrap_or(0).max(rules.worst_clearance(&board));
        let decisions = Decisions::of(&board);
        let layers = matters(&board);
        let boxes: Vec<Rect> = {
            let outlines = Outlines::new(&board, &rules);
            let items: Vec<Item> = things(&board).filter(|i| stays(*i, &moving)).collect();
            items.par_iter().map(|&i| bounds(&outlines, i, layers)).collect()
        };
        // A change would read what is not needed again and again.
        let is_item = |n: &NodeId| !moving.contains(n);
        let gone: HashSet<NodeId> = things(&board).filter_map(Item::node).filter(is_item).collect();
        let root = board.doc.root();
        board.doc.remove_where(root, |doc, n| gone.contains(&n) || doc.head(n) == Some("group"));
        board.others.clear();
        board.targets.clear();
        let mut still = Still::take(&mut board, &moving);
        still.zones.iter_mut().for_each(|z| z.fills.clear());
        for z in &mut board.zones {
            board.doc.remove_where(z.node, |doc, n| matches!(doc.head(n), Some("filled_polygon" | "fill_segments")));
            z.fills.clear();
        }
        Live {
            tree: Tree::new(&boxes),
            edge: still.items().enumerate().filter(|(_, i)| is_edge(*i)).map(|(n, _)| n).collect(),
            asks_around: DISTANCES.iter().any(|&k| rules.has_custom(k) && rules.needs_shapes(k)),
            rigid: rigid.iter().copied().collect(),
            board,
            still,
            boxes,
            rules,
            ways,
            decisions,
            nets,
            layers,
            reach,
        }
    }

    /// What would be wrong if a change were made, from bad to good. It is what a check of the
    /// whole board would find afterwards, but only about what the change moves, and without the
    /// copper of zones: that flows around anything as soon as it is filled again.
    ///
    /// The change goes on from the board that was given at first, not from the last one. It may
    /// only touch the things that were named then.
    pub fn check(
        &mut self,
        change: impl FnOnce(&mut Edit) -> Result<(), EditError>,
    ) -> Result<Vec<Finding<Kind>>, EditError> {
        self.board.edit(NAME, change)?;
        let counts = Counts::of(&self.board);
        let set = |node: NodeId, net: &mut NetId| *net = self.nets.get(&node).copied().unwrap_or(*net);
        self.board.tracks.iter_mut().for_each(|t| set(t.node, &mut t.net));
        self.board.vias.iter_mut().for_each(|v| set(v.node, &mut v.net));
        self.board.shapes.iter_mut().for_each(|s| set(s.node, &mut s.net));
        let moves = Moves::new(&self.board, &self.rigid);
        let near = self.near();
        self.still.lend(&near, &mut self.board);
        let found = self.look(&moves);
        counts.restore(&mut self.board);
        if self.board.next_undo() == Some(NAME) {
            self.board.undo();
        }
        Ok(found)
    }

    /// The numbers of the still things that matter for what moves, where it is now.
    fn near(&self) -> Vec<usize> {
        let outlines = Outlines::new(&self.board, &self.rules);
        let mut near = self.edge.clone();
        for item in things(&self.board) {
            near.extend(self.tree.find(&bounds(&outlines, item, self.layers).grown(self.reach)));
        }
        near.sort_unstable();
        near.dedup();
        // What else touches these can matter for the rules about them.
        let mut around = Vec::new();
        for &n in &near {
            // Zones are only there to be asked about, and touch half the board.
            let item = self.still.item(n);
            if self.asks_around && !matches!(item, Some(Item::Zone(..))) {
                around.extend(self.tree.find(&self.boxes[n]).into_iter().filter(|n| self.is_place(*n)));
            }
            if let Some(Item::Footprint(f)) = item {
                let free = f.pads.iter().filter(|p| is_free_pad(&self.board, p));
                around.extend(free.flat_map(|p| {
                    self.tree.find(&bounds(&outlines, Item::Pad(f, p), self.layers))
                }));
            }
        }
        near.extend(around);
        near.sort_unstable();
        near.dedup();
        near
    }

    /// Whether rules can ask if something is in it.
    fn is_place(&self, number: usize) -> bool {
        let (parts, others) = (self.still.footprints.len(), self.still.footprints.len() + self.still.tracks.len());
        number < parts || (others..others + self.still.vias.len() + self.still.zones.len()).contains(&number)
    }

    fn look(&self, moves: &Moves) -> Vec<Finding<Kind>> {
        let (board, rules) = (&self.board, &self.rules);
        let places = Places::with_rules(board, rules);
        let outlines = Outlines::new(board, rules);
        let network = Network::new(&outlines);
        let paths = Paths::with(&network, &self.ways);
        let places = WithPaths { shapes: &places, paths: &paths };
        let check = rules.on(board, &places);
        let mut site = Site::new(&network, &check, None, false);
        site.moves = Some(moves);
        let is_wanted = |k: &Kind| KINDS.contains(k) && site.wants(*k);
        let wanted = CHECKS.par_iter().with_max_len(1).filter(|c| c.0.iter().any(is_wanted));
        let mut found: Vec<_> = wanted.flat_map_iter(|c| c.1(&site)).collect();
        found.retain(|f| KINDS.contains(&f.kind) && moves.matter(f.items.iter().map(|i| Some(i.node))));
        self.decisions.mark(&site, &mut found);
        found.retain(|f| f.excluded.is_none());
        found.sort_by_key(|f| (Reverse(f.severity), f.kind, f.at.x, f.at.y));
        found
    }
}
