//! What the checks read about a board, worked out once.

use crate::Kind;
use crate::live::Moves;
use crate::report::Report;
use crate::sheet::{Sheet, Thing, is_drawn};
use ecad_board::{Board, Layer, LayerSet, NetId, PadStack, Track, ViaKind};
use ecad_connect::Network;
use ecad_finding::{Finding, Severity};
use ecad_geom::{Nm, Pt, Rect, pt, round};
use ecad_rules::{Checker, Item, Limit, Rules, Setup};
use ecad_schematic::Component;
use ecad_shape::closed::board_outline;
use ecad_shape::item::Outlines;
use ecad_shape::{Area, Machining, Shape};
use rayon::prelude::*;
use std::sync::OnceLock;
use std::sync::atomic::AtomicUsize;

/// Distances that are shorter by less than this do not count.
pub(crate) const EPSILON: Nm = 500;

/// More findings of one kind are only counted. A rule that is wider than meant finds millions.
pub(crate) const MOST: usize = 100_000;

pub(crate) struct Site<'a> {
    pub board: &'a Board,
    pub outlines: &'a Outlines<'a>,
    pub rules: &'a Rules,
    pub check: &'a Checker<'a>,
    pub setup: &'a Setup,
    pub network: &'a Network<'a>,
    /// The copper layers that the board has.
    pub copper: LayerSet,
    /// Tracks and vias in the order of the file.
    pub tracks: Vec<Item<'a>>,
    /// The copper layers by their numbers: the front, the back, then the inner ones.
    pub sheets: Vec<Sheet<'a>>,
    /// What the schematic asks for, if it is known.
    pub components: Option<&'a [Component]>,
    /// Findings that the project ignores are wanted, too.
    pub everything: bool,
    /// Set if only what moved is of interest.
    pub moves: Option<&'a Moves>,
    /// How many findings there are besides those that the checks give.
    pub left_out: AtomicUsize,
    /// What the board's outline surrounds, and whether the outline is good.
    board_area: OnceLock<(Area, bool)>,
    prints: Vec<OnceLock<Vec<Thing<'a>>>>,
}

impl<'a> Site<'a> {
    pub fn new(
        network: &'a Network<'a>,
        check: &'a Checker<'a>,
        components: Option<&'a [Component]>,
        everything: bool,
    ) -> Site<'a> {
        let outlines = network.contacts.outlines;
        let board = outlines.board;
        let rules = check.rules;
        let mut tracks: Vec<Item> = board.tracks.iter().map(Item::Track).collect();
        tracks.extend(board.vias.iter().map(Item::Via));
        tracks.sort_by_key(|t| t.node());
        let enabled: LayerSet = board.layers.iter().map(|l| l.layer).collect();
        let copper = enabled & LayerSet::ALL_COPPER;
        let layers: Vec<Layer> = copper.iter().collect();
        let sheets = layers.into_par_iter().map(|l| Sheet::new(outlines, network, l)).collect();
        Site {
            board,
            outlines,
            rules,
            check,
            setup: &rules.settings.setup,
            network,
            copper,
            tracks,
            sheets,
            components,
            everything,
            moves: None,
            left_out: AtomicUsize::new(0),
            board_area: OnceLock::new(),
            prints: (0..Layer::COUNT).map(|_| OnceLock::new()).collect(),
        }
    }

    fn edge(&self) -> &(Area, bool) {
        self.board_area.get_or_init(|| {
            let closed = board_outline(self.board, self.setup.max_error);
            (closed.area.into(), closed.is_good)
        })
    }

    /// What the board's outline surrounds. Empty if it is not closed.
    pub fn board_area(&self) -> &Area {
        &self.edge().0
    }

    /// The same, but only if nothing is wrong with the outline.
    pub fn good_area(&self) -> Option<&Area> {
        Some(&self.edge().0).filter(|area| self.edge().1 && !area.is_empty())
    }

    /// Everything on a layer that is not copper.
    pub fn prints(&self, layer: Layer) -> &[Thing<'a>] {
        // Not in parallel: while it waits for the others, a thread takes up any other work, also
        // some that needs this very list, and would wait for itself.
        self.prints[layer.index()].get_or_init(|| {
            let items = Item::all(self.board).filter(|i| is_drawn(self.board, *i, layer));
            items.map(|i| Thing::new(self.outlines, i, false, layer)).collect()
        })
    }

    /// What a pad is made for, such as `pad_prop_heatsink`.
    pub fn purpose(&self, item: Item) -> Option<String> {
        let (Item::Pad(..), doc) = (item, &self.board.doc) else { return None };
        let property = doc.find(item.node()?, "property")?;
        Some(doc.text(doc.arg(property, 0)?).into_owned())
    }

    /// Whether some part of a shape is on the board. All is, as long as the board has no outline.
    pub fn is_on_board(&self, shape: &Shape) -> bool {
        let area = self.board_area();
        area.is_empty() || (area.bounds().touches(&shape.bounds()) && area.touches(shape, 0))
    }

    /// How bad a finding is: the rule decides, else the project.
    pub fn severity(&self, kind: Kind, limit: Option<&Limit>) -> Severity {
        use ecad_rules::Severity as Given;
        let of_rule = limit.map_or(Given::Undefined, Limit::severity);
        let given = if of_rule == Given::Undefined { self.rules.settings.severity(kind.key()) } else { of_rule };
        match given {
            Given::Ignore => Severity::Ignore,
            Given::Warning => Severity::Warning,
            _ => Severity::Error,
        }
    }

    /// Whether it is of interest how close two things are.
    pub fn matter(&self, a: Item, b: Item) -> bool {
        self.moves.is_none_or(|m| m.matter([a.node(), b.node()]))
    }

    pub fn wants(&self, kind: Kind) -> bool {
        self.everything || self.severity(kind, None) != Severity::Ignore
    }

    /// The id of an item in the file, for an order that does not change.
    pub fn id(&self, item: Item<'a>) -> String {
        item.id(self.board).map_or(String::new(), |id| id.to_ascii_lowercase())
    }

    pub fn net_name(&self, net: NetId) -> &'a str {
        self.board.nets.get(net.0 as usize).map_or("", String::as_str)
    }

    pub fn machining(&self) -> &Machining {
        &self.network.contacts.machining
    }

    /// Runs a check on each item of a list, on all processors.
    pub fn each<'s, T: Sync>(
        &'s self,
        list: &'s [T],
        check: impl Fn(&mut Report<'s, 'a>, &'s T) + Sync + Send,
    ) -> Vec<Finding<Kind>> {
        let one = |item| {
            let mut report = Report::new(self);
            check(&mut report, item);
            report.found
        };
        list.par_iter().with_min_len(16).flat_map_iter(one).collect()
    }

    /// Pads with their footprints.
    pub fn pads(&self) -> Vec<Item<'a>> {
        let parts = self.board.footprints.iter();
        parts.flat_map(|f| f.pads.iter().map(move |p| Item::Pad(f, p))).collect()
    }


    /// The place of a copper layer among those that the board has, from the front.
    pub fn copper_place(&self, layer: Layer) -> Option<usize> {
        let depth = layer.copper_depth().filter(|_| self.copper.contains(layer))?;
        Some(self.copper.iter().filter(|l| l.copper_depth().is_some_and(|d| d < depth)).count())
    }

    /// The layers on which rules may ask for different sizes of a pad or via, one list for each
    /// shape that it has.
    pub fn stack(&self, item: Item<'a>) -> Vec<Section> {
        let copper = |layers: LayerSet| layers.iter().map(Section::one).collect();
        match item {
            Item::Via(v) if v.sizes().is_empty() => vec![self.whole(item)],
            Item::Via(v) if v.sizes().iter().any(|s| s.0 == LayerSet::INNER_COPPER) => {
                let is_through = v.kind == ViaKind::Through;
                let mut all = Vec::new();
                if is_through || v.top == Layer::F_CU {
                    all.push(Section::one(Layer::F_CU));
                }
                if is_through || self.copper.len() > 2 {
                    all.push(Section { is_inner: true, ..Section::one(inner()) });
                }
                if is_through || v.bottom == Layer::B_CU {
                    all.push(Section::one(Layer::B_CU));
                }
                all
            }
            Item::Via(v) => {
                let first = std::iter::once(Layer::F_CU);
                let layers: LayerSet = first.chain(v.sizes().iter().flat_map(|s| s.0.iter())).collect();
                copper(layers)
            }
            Item::Pad(_, p) => match &p.stack {
                PadStack::Same(_) => vec![self.whole(item)],
                PadStack::FrontInnerBack { .. } => {
                    let inner = Section { is_inner: true, ..Section::one(inner()) };
                    vec![Section::one(Layer::F_CU), inner, Section::one(Layer::B_CU)]
                }
                PadStack::Custom(layers) => copper(layers.iter().map(|l| l.0).collect()),
            },
            _ => Vec::new(),
        }
    }

    /// The same shape on all layers.
    fn whole(&self, item: Item<'a>) -> Section {
        let Some(node) = item.node() else { return Section::one(Layer::F_CU) };
        let has_copper = |l: &Layer| self.outlines.has_copper(item, *l);
        let is_whole = |l: &Layer| *l == Layer::F_CU || self.machining().width(node, *l) == 0;
        let layers: Vec<Layer> = self.copper.iter().filter(has_copper).filter(is_whole).collect();
        let layers = if layers.is_empty() { vec![Layer::F_CU] } else { layers };
        Section { shape: Layer::F_CU, layers, is_same: true, is_inner: false }
    }
}

/// Stands for all inner layers.
fn inner() -> Layer {
    Layer::inner(1).unwrap_or(Layer::F_CU)
}

/// A part of a pad or via that has the same shape.
pub(crate) struct Section {
    /// Where the shape is described.
    pub shape: Layer,
    /// Where rules may ask for something else.
    pub layers: Vec<Layer>,
    /// The shape is the same on all layers.
    pub is_same: bool,
    /// The shape is that of all inner layers.
    pub is_inner: bool,
}

impl Section {
    fn one(layer: Layer) -> Section {
        Section { shape: layer, layers: vec![layer], is_same: false, is_inner: false }
    }
}

/// The middle of a box.
pub(crate) fn middle(r: &Rect) -> Pt {
    let half = |a: Nm, b: Nm| ((a as i64 + b as i64) / 2) as Nm;
    pt(half(r.min.x, r.max.x), half(r.min.y, r.max.y))
}

/// The middle between the ends of a track.
pub(crate) fn halfway(t: &Track) -> Pt {
    between(t.start, t.end)
}

/// The middle between two points.
pub(crate) fn between(a: Pt, b: Pt) -> Pt {
    let half = |a: Nm, b: Nm| round((a as f64 + b as f64) / 2.0);
    pt(half(a.x, b.x), half(a.y, b.y))
}
