//! Runs one drag or one new track at a time on a board.

use crate::changes::Changes;
use crate::drag::{Dragger, Moved};
use crate::hash::FastSet;
use crate::item::{Item, Kinds, LOCKED, Layers, Net, Origin};
use crate::line::Line;
use crate::load::load;
use crate::pick::Spot;
use crate::place::Placer;
use crate::places::{CopperLayers, Place};
use crate::seg::{distance_sq, seg};
use crate::settings::{Settings, Sizes};
use crate::world::{ItemId, NodeId, ROOT, Search, World};
use ecad_board::{Layer, NetId, PadKind, Track, ViaKind};
use ecad_geom::{Nm, Pt, Rect};
use ecad_rules::{Checker, Item as Thing, Kind, Limit};
use std::sync::Arc;

/// What the user is doing.
#[derive(Debug, Default)]
pub(crate) enum Action {
    #[default]
    None,
    Route(Box<Placer>),
    Drag(Box<Dragger>),
}

/// Why no track can start at a place.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Refusal {
    /// Tracks only run on copper layers.
    NotCopper,
    /// The hole has no copper.
    BareHole,
    /// A rule area forbids tracks. Its name may be empty.
    RuleArea(String),
    Text,
    /// Even the thinnest track would be too close to something.
    TooClose,
}

/// The sizes the user wants, where they don't come from the rules.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Wish {
    pub width: Option<Nm>,
    /// Take the width of the track where the new one starts.
    pub as_connected: bool,
    /// Diameter and drill.
    pub via: Option<(Nm, Nm)>,
    /// Vias other than through ones only go to the next layer that is asked for.
    pub via_kind: ViaKind,
}

impl Default for Wish {
    fn default() -> Wish {
        Wish { width: None, as_connected: true, via: None, via_kind: ViaKind::Through }
    }
}

/// Lays and drags tracks on a board, one at a time.
///
/// All of it happens beside the board. What comes out are [`Changes`], to show them or to apply
/// them. One router can lay many tracks after another. Once the board itself has changed, it
/// needs a new one.
///
/// ```ignore
/// router.start_route(from, Layer::F_CU, Wish::default())?;
/// router.go_to(to);
/// if router.fix(to, false) {
///     let changes = router.finish(false);
/// }
/// ```
pub struct Router<'a> {
    pub(crate) checker: Checker<'a>,
    pub(crate) world: World<'a>,
    pub(crate) places: Arc<[Place]>,
    pub(crate) layers: CopperLayers,
    /// They count from the next track or drag on.
    pub settings: Settings,
    /// Only what can be seen is tidied while things are pushed.
    view: Option<Rect>,
    pub(crate) action: Action,
    pub(crate) wish: Wish,
    /// Where the track goes on after the via at its end.
    next_layer: Option<i16>,
    last: Spot,
    /// What can only be moved by hand.
    locked: FastSet<Origin>,
    /// Something locked that is being dragged.
    unlocked: Option<ItemId>,
}

impl<'a> Router<'a> {
    pub fn new(checker: Checker<'a>, settings: Settings) -> Router<'a> {
        let (world, places, layers) = load(checker.clone());
        let locked = world.placed().map(|id| world.item(id)).filter(|i| i.is_locked());
        let locked = locked.filter_map(|i| i.parent).collect();
        Router {
            locked,
            checker,
            world,
            places,
            layers,
            settings,
            view: None,
            action: Action::None,
            wish: Wish::default(),
            next_layer: None,
            last: Spot::default(),
            unlocked: None,
        }
    }

    // What the user does

    /// Starts a track at a pad, a via, another track or where nothing is. It starts on `layer` if
    /// it can.
    pub fn start_route(&mut self, from: Spot, layer: Layer, wish: Wish) -> Result<(), Refusal> {
        self.cancel();
        let mut layer = self.layers.number(layer).ok_or(Refusal::NotCopper)?;
        if let Some(layers) = from.item.map(|id| self.world.item(id).layers) {
            layer = if layers.has(layer) { layer } else { layers.start };
        }
        (self.wish, self.last) = (wish, from);
        let net = from.item.map_or(Net::NEW, |id| self.world.item(id).net);
        let sizes = self.sizes_for(from.at, from.item, net, layer);
        self.begin_route(from.at, from.item, layer, sizes)
    }

    /// Takes hold of a track or via. False if it can't be dragged. `free_angle` lets a corner go
    /// anywhere.
    pub fn start_drag(&mut self, from: Spot, free_angle: bool) -> bool {
        self.cancel();
        self.last = from;
        let Some(item) = from.item else { return false };
        self.unlocked = Some(item).filter(|&id| self.world.item(id).is_locked());
        self.begin_drag(from.at, item, free_angle)
    }

    /// Follows the pointer. False if there is no way: a dragged thing then stays where it could
    /// go last, and a track ends where it could get to.
    pub fn go_to(&mut self, to: Spot) -> bool {
        self.last = to;
        self.is_done() || self.move_to(to.at, to.item)
    }

    /// Keeps the track up to the pointer, as with a click. True if it is complete, because it got
    /// to something of its net or because `finish` ends it here. If it ends with a via, it goes on
    /// after that on the other layer.
    pub fn fix(&mut self, to: Spot, finish: bool) -> bool {
        if self.is_done() {
            return true;
        }
        if to != self.last {
            self.go_to(to);
        }
        let had_via = self.is_placing_via();
        if self.fix_at(to.item, finish) {
            return true;
        }
        let Action::Route(p) = &mut self.action else { return false };
        if had_via
            && !p.is_placing_via()
            && let Some(next) = self.next_layer.take()
        {
            p.set_layer(&mut self.world, next);
        }
        self.renew_sizes();
        false
    }

    /// Goes back to where the last click was. Gives the point where the track had started from
    /// there, to bring the pointer back.
    pub fn undo(&mut self) -> Option<Pt> {
        self.next_layer = None;
        match &mut self.action {
            Action::Route(p) => p.undo(&mut self.world),
            _ => None,
        }
    }

    /// Goes on with the track on another layer: right from its start if that is possible, else
    /// after a via. The layer that the track is on takes the via away again.
    pub fn set_layer(&mut self, layer: Layer) {
        let Some(layer) = self.layers.number(layer) else { return };
        let Action::Route(p) = &mut self.action else { return };
        if p.layer() == layer {
            self.set_via(false);
        } else if p.is_placing_via() || !p.set_layer(&mut self.world, layer) {
            p.set_via(true);
            self.next_layer = Some(layer);
        }
        self.renew_sizes();
        self.go_to(self.last);
    }

    /// Puts a via at the pointer, from where the track goes on on `layer`.
    pub fn add_via(&mut self, layer: Layer) {
        let Some(layer) = self.layers.number(layer) else { return };
        let Action::Route(p) = &mut self.action else { return };
        if p.layer() != layer {
            p.set_via(true);
            self.next_layer = Some(layer);
            self.renew_sizes();
            self.go_to(self.last);
        }
    }

    pub fn remove_via(&mut self) {
        self.set_via(false);
        self.go_to(self.last);
    }

    /// Starts diagonally instead of straight, or the other way round.
    pub fn flip(&mut self) {
        if let Action::Route(p) = &mut self.action {
            p.flip();
            self.go_to(self.last);
        }
    }

    /// Lets the track only run in one direction up to the next click.
    pub fn set_one_side(&mut self, on: bool) {
        if let Action::Route(p) = &mut self.action {
            p.set_one_side(on);
            self.go_to(self.last);
        }
    }

    pub fn set_wish(&mut self, wish: Wish) {
        self.wish = wish;
        self.renew_sizes();
        self.go_to(self.last);
    }

    /// Ends the track or the drag. The router goes on with the result, so the next track sees it.
    /// Gives all changes since the router was made, or None if nothing came out of it.
    ///
    /// `force` accepts a dragged track that is too close to others.
    pub fn finish(&mut self, force: bool) -> Option<Changes> {
        let node = match &mut self.action {
            Action::None => None,
            Action::Route(p) => p.finish(&mut self.world),
            Action::Drag(d) => d.finish(&mut self.world, force),
        };
        if let Some(node) = node {
            self.world.remove_doubles(node);
        }
        let changes = node.map(|node| self.changes_at(node));
        if let Some(node) = node {
            self.commit(node);
        }
        self.cancel();
        changes.filter(|c| !c.is_empty())
    }

    /// Stops and changes nothing.
    pub fn cancel(&mut self) {
        self.action = Action::None;
        self.next_layer = None;
        self.world.kill_children(ROOT);
        self.world.clear_ranks(ROOT);
        if let Some(id) = self.unlocked.take() {
            self.world.item_mut(id).marker |= LOCKED;
        }
    }

    // What is going on

    pub fn is_idle(&self) -> bool {
        matches!(self.action, Action::None)
    }

    /// Whether the track is complete, so that only [`Router::finish`] is left.
    pub(crate) fn is_done(&self) -> bool {
        matches!(&self.action, Action::Route(p) if p.is_done())
    }

    pub fn is_placing_via(&self) -> bool {
        matches!(&self.action, Action::Route(p) if p.is_placing_via())
    }

    /// The layer of the track that is being laid or dragged.
    pub fn layer(&self) -> Option<Layer> {
        self.layers.layer(match &self.action {
            Action::None => return None,
            Action::Route(p) => p.layer(),
            Action::Drag(d) => d.layer()?,
        })
    }

    pub fn net(&self) -> Option<NetId> {
        let net = match &self.action {
            Action::None => return None,
            Action::Route(p) => p.net(),
            Action::Drag(d) => d.net(),
        };
        Some(NetId(net.code().unwrap_or(0)))
    }

    /// The sizes of the track that is being laid, or of one that would start at `from`.
    pub fn sizes(&self, from: Spot, layer: Layer) -> Sizes {
        let (net, layer) = match &self.action {
            Action::Route(p) => return p.sizes(),
            _ => (
                from.item.map_or(Net::NONE, |id| self.world.item(id).net),
                self.layers.number(layer).unwrap_or(0),
            ),
        };
        let layer = match from.item.map(|id| self.world.item(id).layers) {
            Some(layers) if !layers.has(layer) => layers.start,
            _ => layer,
        };
        self.sizes_for(from.at, from.item, net, layer)
    }

    /// Where the part of the track starts that is not fixed yet, and where it got to.
    pub fn ends(&self) -> Option<(Pt, Pt)> {
        if let Action::Route(p) = &self.action { Some(p.ends()) } else { None }
    }

    /// Whether [`Router::finish`] would accept a drag as it is, without errors.
    pub fn is_ok(&self) -> bool {
        !matches!(&self.action, Action::Drag(d) if !d.is_ok())
    }

    /// Things that the head is too close to. Only if they are not avoided.
    pub fn clashes(&self) -> Vec<Place> {
        let mut found = std::collections::BTreeSet::new();
        for part in self.head_parts() {
            let hits = self.world.hits(self.node(), &(&part).into(), &Search::any(Kinds::ANY));
            found.extend(hits.iter().filter_map(|h| self.world.item(h.item).parent));
        }
        found.into_iter().map(|o| self.places[o as usize]).collect()
    }

    // How it is done

    pub fn set_view(&mut self, view: Option<Rect>) {
        self.view = view;
    }

    /// The branch that shows the board as it would be now.
    pub(crate) fn node(&self) -> NodeId {
        match &self.action {
            Action::None => ROOT,
            Action::Route(p) => p.node(),
            Action::Drag(d) => d.node(),
        }
    }

    pub(crate) fn heads(&self) -> Vec<Moved> {
        match &self.action {
            Action::None => Vec::new(),
            Action::Route(p) => vec![Moved::Line(p.trace())],
            Action::Drag(d) => d.moved().to_vec(),
        }
    }

    pub(crate) fn begin_route(
        &mut self,
        at: Pt,
        item: Option<ItemId>,
        layer: i16,
        sizes: Sizes,
    ) -> Result<(), Refusal> {
        self.check_start(at, item, layer, &sizes)?;
        let mut placer =
            Placer::new(&mut self.world, self.settings.clone(), sizes, at, item, layer);
        placer.set_view(self.view);
        self.action = Action::Route(Box::new(placer));
        Ok(())
    }

    pub(crate) fn begin_drag(&mut self, at: Pt, item: ItemId, free_angle: bool) -> bool {
        let dragger = Dragger::new(&mut self.world, self.settings.clone(), at, item, free_angle);
        self.action = match dragger {
            Some(mut dragger) => {
                dragger.set_view(self.view);
                Action::Drag(Box::new(dragger))
            }
            None => Action::None,
        };
        !matches!(self.action, Action::None)
    }

    pub(crate) fn move_to(&mut self, to: Pt, target: Option<ItemId>) -> bool {
        match &mut self.action {
            Action::None => false,
            Action::Route(p) => {
                p.go_to(&mut self.world, to, target);
                true
            }
            Action::Drag(d) => d.go_to(&mut self.world, to),
        }
    }

    /// Keeps what has been laid so far. True if that ends the track.
    pub(crate) fn fix_at(&mut self, target: Option<ItemId>, finish: bool) -> bool {
        match &mut self.action {
            Action::Route(p) => p.fix(&mut self.world, target, finish),
            _ => false,
        }
    }

    pub(crate) fn set_via(&mut self, with_via: bool) {
        self.next_layer = None;
        if let Action::Route(p) = &mut self.action {
            p.set_via(with_via);
        }
    }

    /// The sizes for the place where the track is now.
    fn renew_sizes(&mut self) {
        let Action::Route(p) = &self.action else { return };
        let (at, net, layer) = (p.ends().0, p.net(), p.layer());
        let sizes = self.sizes_for(at, None, net, layer);
        if let Action::Route(p) = &mut self.action {
            p.set_sizes(sizes, &self.world);
        }
    }

    fn commit(&mut self, node: NodeId) {
        let (lost, new) = self.world.since_start(node);
        let is_locked = |&id: &ItemId| {
            let item = self.world.item(id);
            let origin = item.parent.or(item.source).filter(|o| lost.contains(o));
            origin.is_some_and(|o| self.locked.contains(&o))
        };
        let locked: Vec<ItemId> = new.into_iter().filter(is_locked).collect();
        self.world.commit(node);
        for id in locked {
            self.world.item_mut(id).marker |= LOCKED;
        }
        self.unlocked = None;
    }

    /// What an item is a part of on the board, or takes its looks from.
    pub(crate) fn thing_of(&self, item: &Item) -> Option<Thing<'a>> {
        let origin = item.parent.or(item.source)?;
        Some(self.places[origin as usize].on(self.checker.board))
    }

    fn check_start(
        &mut self,
        at: Pt,
        item: Option<ItemId>,
        layer: i16,
        sizes: &Sizes,
    ) -> Result<(), Refusal> {
        if self.settings.may_violate() {
            return Ok(());
        }
        let board = self.checker.board;
        let mut refusal = Ok(());
        for id in self.world.at_point(ROOT, at) {
            let found = self.world.item(id);
            let thing = self.place(id).map(|p| p.on(board));
            let is_edge =
                matches!(thing, Some(Thing::Shape(_, s)) if s.layers.contains(Layer::EDGE));
            if is_edge || !found.layers.has(layer) {
                continue;
            }
            if found.routable {
                refusal = Ok(());
                break;
            }
            match thing {
                Some(Thing::Pad(_, p)) if p.kind == PadKind::Mechanical => {
                    refusal = Err(Refusal::BareHole)
                }
                Some(Thing::Zone(_, z)) => refusal = Err(Refusal::RuleArea(z.name.clone())),
                Some(Thing::Text(..) | Thing::TextBox(..)) => refusal = Err(Refusal::Text),
                _ => {}
            }
        }
        refusal?;
        let net = item.map_or(Net::NONE, |id| self.world.item(id).net);
        let is_free = |width| {
            let spot = Item::segment(seg(at, at), width, net, layer);
            self.world.hits(ROOT, &(&spot).into(), &Search::any(Kinds::ANY)).is_empty()
        };
        if is_free(sizes.width) || is_free(sizes.min_width) {
            Ok(())
        } else {
            Err(Refusal::TooClose)
        }
    }

    /// The width of a track, or of the best track that ends at a pad or via.
    fn connected_width(&self, id: ItemId, at: Pt, layer: i16) -> Option<Nm> {
        let item = self.world.item(id);
        if item.is_track() {
            return Some(item.width());
        }
        let joint = self.world.joint_of(ROOT, item.pos, item)?;
        let tracks: Vec<&Item> =
            joint.links.iter().map(|&l| self.world.item(l)).filter(|i| i.is_track()).collect();
        let here = || tracks.iter().filter(|t| t.layers.start == layer);
        let far = |t: &Item| {
            let ends = [t.anchor(0), t.anchor(1)];
            let is_first = distance_sq(ends[0], item.pos) > distance_sq(ends[1], item.pos);
            distance_sq(if is_first { ends[0] } else { ends[1] }, at)
        };
        let nearest = here().min_by_key(|t| far(t)).filter(|_| at != Pt::default());
        let thinnest =
            || here().map(|t| t.width()).min().or(tracks.iter().map(|t| t.width()).min());
        nearest.map(|t| t.width()).or_else(thinnest)
    }

    pub(crate) fn sizes_for(&self, at: Pt, item: Option<ItemId>, net: Net, layer: i16) -> Sizes {
        let Checker { board, rules, .. } = &self.checker;
        let (wish, setup) = (&self.wish, &rules.settings.setup);
        let start = item.map(|id| self.world.item(id));
        let net = NetId(net.code().unwrap_or(0));
        let from = start.map_or(at, |i| {
            let near = |n: usize| (at.vec() - i.anchor(n).vec()).length() as Nm;
            i.anchor((i.kind == Kinds::SEGMENT && near(1) < near(0)) as usize)
        });
        let on = self.layers.layer(layer).unwrap_or(Layer::F_CU);
        let connected = item.filter(|_| wish.as_connected && wish.width.is_none());
        let connected = connected.and_then(|id| self.connected_width(id, at, layer));
        let best = |limit: Option<Limit>| {
            let range = limit?.range;
            let least = range.min.unwrap_or(0);
            Some(least.max(range.opt.unwrap_or(least).min(range.max.unwrap_or(Nm::MAX))))
        };
        let width = connected.unwrap_or_else(|| {
            let track = Track {
                node: board.doc.root(),
                start: from,
                end: from,
                mid: None,
                width: setup.track_width,
                layer: on,
                net,
                locked: false,
                mask_opening: false,
                mask_margin: None,
            };
            let ruled =
                || best(self.checker.eval(Kind::TrackWidth, Thing::Track(&track), None, Some(on)));
            setup.track_width.max(wish.width.or_else(ruled).unwrap_or(0))
        });
        let mut via = ecad_board::Via::new(board.doc.root());
        via.position = from;
        via.net = net;
        let (via_layers, via_kind) = self.via_span(layer);
        via.kind = via_kind;
        let ruled =
            |kind| best(self.checker.eval(kind, Thing::Via(&via), None, Some(on))).unwrap_or(0);
        let (via_diameter, via_drill) = wish.via.unwrap_or_else(|| {
            let diameter = ruled(Kind::ViaDiameter).max(setup.via_diameter);
            (diameter, ruled(Kind::HoleSize).max(setup.hole_size))
        });
        Sizes {
            width,
            is_width_chosen: !wish.as_connected || wish.width.is_some(),
            min_width: setup.track_width,
            via_diameter,
            via_drill,
            via_layers,
            via_kind,
        }
    }

    /// Which layers a via has that leaves a layer, and what kind it is.
    fn via_span(&self, layer: i16) -> (Layers, ViaKind) {
        let all = self.layers.all();
        let next = self.next_layer.unwrap_or(if layer == all.start { all.end } else { all.start });
        let span = Layers::new(layer, next);
        match self.wish.via_kind {
            ViaKind::Through => (all, ViaKind::Through),
            _ if span == all => (all, ViaKind::Through),
            ViaKind::Micro => (span, ViaKind::Micro),
            _ if span.start == all.start || span.end == all.end => (span, ViaKind::Blind),
            _ => (span, ViaKind::Buried),
        }
    }

    /// The line that is being laid or dragged, if it is one.
    pub(crate) fn line(&self) -> Option<Line> {
        self.heads().into_iter().find_map(|h| if let Moved::Line(l) = h { Some(l) } else { None })
    }
}
