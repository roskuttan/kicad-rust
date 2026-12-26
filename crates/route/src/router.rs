//! Runs one drag or one new track at a time on a board.

use crate::bundle::Bundle;
use crate::carry::{Carry, Pose};
use crate::changes::Changes;
use crate::drag::{Drag, Dragger, Moved};
use crate::joints::place_of;
use crate::mend::Anchor;
use crate::hash::FastSet;
use crate::item::{Item, Kinds, LOCKED, Layers, Net, Origin};
use crate::lay::Lay;
use crate::load::load;
use crate::neck::{Legs, Necked};
use crate::pair::{N, P};
use crate::pick::Spot;
use crate::place::Placer;
use crate::place_bus::BusPlacer;
use crate::place_pair::{PairPlacer, Start};
use crate::places::{CopperLayers, Place};
use crate::seg::{distance_sq, seg};
use crate::settings::{Mode, Settings, Sizes};
use crate::tune::{Task, Tuner, Tuning};
use crate::world::{ItemId, NodeId, ROOT, Search, World};
use ecad_board::{Layer, NetId, PadKind, Track, ViaKind};
use ecad_geom::{Nm, Pt, Rect};
use ecad_rules::{Checker, Item as Thing, Kind, Limit};
use ecad_shape::Shape;
use std::sync::Arc;
use std::time::Duration;

/// What the user is doing.
#[derive(Debug, Default)]
pub(crate) enum Action {
    #[default]
    None,
    Route(Box<dyn Lay>),
    Drag(Box<dyn Drag>),
    Tune(Box<Tuner>),
    Carry(Box<Carry>),
}

/// Something that a connection is missing to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum JoinEnd {
    /// By where the file describes it.
    Thing(ecad_sexpr::NodeId),
    /// Poured copper at a point.
    Pour(NetId, Pt, Layer),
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
    /// The net is not half of a differential pair. Their names end in `+` and `-` or in `P` and `N`.
    NoPair,
    /// Nothing of the other net is where the pair could start.
    NoOtherHalf,
    /// Nothing else is there that a track could be laid for at the same time.
    NothingBeside,
    /// Not all of the tracks can start on the same layer.
    OnOtherLayers,
}

/// Where the two lines of a pair would start.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Starts {
    /// Where the user points, and at the other net.
    pub at: [Pt; 2],
    /// What is there.
    pub items: [ItemId; 2],
    /// Both are near each other, and either both or none of them have a track already.
    pub is_likely: bool,
}

/// The sizes the user wants, where they don't come from the rules.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Wish {
    pub width: Option<Nm>,
    /// Between the lines of a pair.
    pub gap: Option<Nm>,
    /// Take the width of the track where the new one starts, and the gap of a pair.
    pub as_connected: bool,
    /// Diameter and drill.
    pub via: Option<(Nm, Nm)>,
    /// Vias other than through ones only go to the next layer that is asked for.
    pub via_kind: ViaKind,
}

impl Default for Wish {
    fn default() -> Wish {
        Wish { width: None, gap: None, as_connected: true, via: None, via_kind: ViaKind::Through }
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
    pub(crate) next_layer: Option<i16>,
    pub(crate) last: Spot,
    /// What can only be moved by hand.
    locked: FastSet<Origin>,
    /// Locked things that are being dragged.
    unlocked: Vec<ItemId>,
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
            unlocked: Vec::new(),
        }
    }

    /// Makes nets pairs that KiCad does not see as such by their names. The positive one of each
    /// comes first.
    pub fn add_pairs(&mut self, pairs: impl IntoIterator<Item = (NetId, NetId)>) {
        let pairs = pairs.into_iter().map(|(p, n)| [Net::new(p.0), Net::new(n.0)]);
        self.world.rules.add_pairs(&pairs.collect::<Vec<_>>());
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

    /// Starts several tracks side by side, each at a pad, a via or another track of its own net.
    /// They start on `layer` if all of them can.
    pub fn start_several(
        &mut self,
        from: &[Spot],
        layer: Layer,
        wish: Wish,
    ) -> Result<(), Refusal> {
        self.cancel();
        let mut nets = Vec::new();
        let mut starts: Vec<(Pt, ItemId)> = Vec::new();
        for (at, id) in from.iter().filter_map(|s| Some((s.at, s.item?))) {
            let net = self.world.item(id).net;
            if net.code().is_some_and(|c| c > 0) && !nets.contains(&net) {
                nets.push(net);
                starts.push((at, id));
            }
        }
        if starts.len() < 2 {
            return Err(Refusal::NothingBeside);
        }
        let number = self.layers.number(layer).ok_or(Refusal::NotCopper)?;
        let can_be = |l: i16| starts.iter().all(|s| self.world.item(s.1).layers.has(l));
        let layer = [number].into_iter().chain(self.layers.all().iter()).find(|&l| can_be(l));
        let layer = layer.ok_or(Refusal::OnOtherLayers)?;
        (self.wish, self.last) = (wish, from[0]);
        let sizes = self.sizes_for_several(&starts, &nets, layer);
        for (&(at, id), &net) in starts.iter().zip(&nets) {
            debug_assert_eq!(self.world.item(id).net, net);
            self.check_start(at, Some(id), layer, &sizes)?;
        }
        let gaps = self.gaps_between(starts[0].0, &nets, layer);
        let settings = self.settings.clone();
        let places = self.places.clone();
        let mut placer =
            BusPlacer::new(&mut self.world, settings, sizes, gaps, &starts, layer, places);
        placer.set_view(self.view);
        self.action = Action::Route(Box::new(placer));
        Ok(())
    }

    /// Starts both lines of a differential pair at two pads, vias or tracks. `from` is at one of
    /// them. It starts on `layer` if it can.
    pub fn start_pair(&mut self, from: Spot, layer: Layer, wish: Wish) -> Result<(), Refusal> {
        self.cancel();
        let mut layer = self.layers.number(layer).ok_or(Refusal::NotCopper)?;
        let id = from.item.ok_or(Refusal::NoPair)?;
        let item = self.world.item(id);
        if !item.layers.has(layer) {
            layer = item.layers.start;
        }
        let net = item.net;
        (self.wish, self.last) = (wish, from);
        let sizes = self.pair_sizes_for(from.at, Some(id), net, layer);
        self.begin_pair(from.at, id, layer, sizes)
    }

    /// Takes hold of a track or via. False if it can't be dragged. `free_angle` lets a corner go
    /// anywhere. The other line of a differential pair comes along, unless the settings say no.
    pub fn start_drag(&mut self, from: Spot, free_angle: bool) -> bool {
        self.start_drag_with(from, &[], free_angle)
    }

    /// The same with more tracks and vias, which all move by the same distance. False if they can't
    /// be dragged together.
    pub fn start_drag_with(&mut self, from: Spot, others: &[ItemId], free_angle: bool) -> bool {
        self.cancel();
        self.last = from;
        let Some(item) = from.item else { return false };
        let all = std::iter::once(&item).chain(others);
        self.unlocked = all.copied().filter(|&id| self.world.item(id).is_locked()).collect();
        let pairs = self.settings.drag_pairs && !self.settings.like_kicad && !free_angle;
        let together = pairs || !others.is_empty();
        let bundle = together.then(|| {
            let settings = self.settings.clone();
            Bundle::new(&mut self.world, settings, from.at, item, others, pairs)
        });
        match bundle.flatten() {
            Some(mut bundle) => {
                bundle.set_view(self.view);
                self.action = Action::Drag(Box::new(bundle));
                true
            }
            None => others.is_empty() && self.begin_drag(from.at, item, free_angle),
        }
    }

    /// Makes tracks longer and shows them that way. False if there is not enough room, and then
    /// they are as long as they can get. `Router::tuner` tells more.
    pub fn start_tuning(&mut self, task: Task, tuning: Tuning) -> bool {
        self.cancel();
        let tuner =
            Tuner::new(&self.world, self.layers.clone(), self.settings.clone(), tuning, task);
        let Some(mut tuner) = tuner else { return false };
        let is_enough = tuner.fill(&mut self.world);
        self.action = Action::Tune(Box::new(tuner));
        is_enough
    }

    /// Does the same again after a change to what is wanted.
    pub fn tune_again(&mut self, change: impl FnOnce(&mut Tuner)) -> bool {
        let Action::Tune(tuner) = &mut self.action else { return false };
        change(tuner);
        tuner.fill(&mut self.world)
    }

    pub fn tuner(&self) -> Option<&Tuner> {
        if let Action::Tune(tuner) = &self.action { Some(tuner) } else { None }
    }

    /// Takes hold of parts, by their numbers on the board, and of tracks and vias that move with
    /// them. What is joined to them stays so, and others make way. The parts and `others`
    /// themselves are not among the changes: whoever asks moves those. It starts where they are.
    pub fn start_carry(&mut self, parts: &[u32], others: &[Place]) {
        self.cancel();
        let (settings, layers) = (self.settings.clone(), self.layers.count());
        let places = self.places.clone();
        let carry = Carry::new(&mut self.world, settings, &places, layers, parts, others);
        self.action = Action::Carry(Box::new(carry));
    }

    /// Puts what is carried somewhere. It takes no longer than about `patience`.
    pub fn carry_to(&mut self, pose: &Pose, patience: Duration) {
        if let Action::Carry(carry) = &mut self.action {
            carry.go_to(&mut self.world, pose, patience);
        }
    }

    /// Joins what is missing a connection, for areas that were filled again and do not reach
    /// everything any more. The rest is as after `start_carry`. Gives the places of those that
    /// have an end which is not on the board.
    pub fn join(&mut self, gaps: &[[JoinEnd; 2]], patience: Duration) -> Vec<usize> {
        self.start_carry(&[], &[]);
        let mut unknown = Vec::new();
        let Action::Carry(carry) = &mut self.action else { return unknown };
        let mut all = Vec::new();
        for (i, ends) in gaps.iter().enumerate() {
            let anchors = ends.map(|end| match end {
                JoinEnd::Thing(node) => {
                    let board = self.checker.board;
                    let own = self.places.iter().position(|p| p.on(board).node() == Some(node))?;
                    let own = self.world.of_origin(own as Origin).into_iter().next()?;
                    let item = self.world.item(own);
                    Some((item.net, place_of(item), Anchor::Thing(own)))
                }
                JoinEnd::Pour(net, at, layer) => {
                    let layer = self.layers.number(layer)?;
                    let net = Net::new(net.0);
                    let near = Shape::Circle { center: at, radius: 1000 };
                    let mut found = Vec::new();
                    self.world.rules.islands(net, &near, layer, &mut found);
                    Some((net, at, Anchor::Pour(*found.first()?)))
                }
            });
            match anchors {
                [Some(a), Some(b)] => all.push((a.0, a.1, [a.2, b.2])),
                _ => unknown.push(i),
            }
        }
        carry.join(&mut self.world, &all, patience);
        unknown
    }

    /// What has no way to the rest of its net where the parts are now, and is not joined any more.
    pub fn open_ends(&self) -> Vec<(NetId, Pt)> {
        let Action::Carry(carry) = &self.action else { return Vec::new() };
        let net = |net: Net| NetId(net.code().unwrap_or(0));
        carry.open().iter().map(|&(n, at)| (net(n), at)).collect()
    }

    /// Follows the pointer. False if there is no way: a dragged thing then stays where it could
    /// go last. A single track always ends where it could get to.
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
            p.set_via(&mut self.world, true);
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
            p.set_via(&mut self.world, true);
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
            p.flip(&mut self.world);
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
            Action::Tune(t) => t.shaped().next().map(|_| t.node()),
            Action::Carry(c) => Some(c.node()),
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
        for id in std::mem::take(&mut self.unlocked) {
            self.world.item_mut(id).marker |= LOCKED;
        }
    }

    /// Takes back all that was done since the router was made.
    pub fn start_over(&mut self) {
        self.cancel();
        if !self.world.is_untouched() {
            self.world.start_over();
        }
    }

    // What is going on

    pub fn is_idle(&self) -> bool {
        matches!(self.action, Action::None)
    }

    /// Whether the track is complete, so that only [`Router::finish`] is left.
    pub fn is_done(&self) -> bool {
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
            Action::Tune(t) => t.layer()?,
            Action::Carry(_) => return None,
        })
    }

    /// The net that is being laid or dragged, or both of a pair.
    pub fn nets(&self) -> Vec<NetId> {
        let nets = match &self.action {
            Action::None => Vec::new(),
            Action::Route(p) => p.nets(),
            Action::Drag(d) => d.nets(),
            Action::Tune(t) => t.nets(),
            Action::Carry(_) => Vec::new(),
        };
        nets.into_iter().map(|net| NetId(net.code().unwrap_or(0))).collect()
    }

    pub fn is_laying_pair(&self) -> bool {
        matches!(&self.action, Action::Route(p) if p.is_pair())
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

    /// The sizes of a pair that would start at `from`. None if there is no pair.
    pub fn pair_sizes(&self, from: Spot, layer: Layer) -> Option<Sizes> {
        let id = from.item?;
        let item = self.world.item(id);
        self.world.rules.pair(item.net)?;
        let layer = self.layers.number(layer).filter(|&l| item.layers.has(l));
        let layer = layer.unwrap_or(item.layers.start);
        Some(self.pair_sizes_for(from.at, from.item, item.net, layer))
    }

    /// Where the part of the track starts that is not fixed yet, and where it got to.
    pub fn ends(&self) -> Option<(Pt, Pt)> {
        if let Action::Route(p) = &self.action { Some(p.ends()) } else { None }
    }

    /// The same for each line that is being laid, in the order of the nets.
    pub fn all_ends(&self) -> Vec<(Pt, Pt)> {
        if let Action::Route(p) = &self.action { p.all_ends() } else { Vec::new() }
    }

    /// Where a pair would start if the user points at one of its nets here.
    pub fn starts_of_pair(&self, from: Spot) -> Option<Starts> {
        const NEAR: i64 = 5_000_000;
        let id = from.item?;
        let (ends, ids) = self.world.ends_at(ROOT, from.at, id)?;
        let own = if ends.items[P].net == self.world.item(id).net { P } else { N };
        let both = [own, 1 - own];
        let has_track = |i: usize| {
            let joint = self.world.joint_of(ROOT, ends.at[i], self.world.item(ids[i]));
            joint.is_some_and(|j| j.links.len() > 1)
        };
        let is_alike = ends.is_midway || has_track(P) == has_track(N);
        let is_near = distance_sq(ends.at[P], ends.at[N]) <= NEAR * NEAR;
        Some(Starts {
            at: both.map(|i| ends.at[i]),
            items: both.map(|i| ids[i]),
            is_likely: is_alike && is_near,
        })
    }

    /// Whether [`Router::fix`] would keep what is shown, or [`Router::finish`] accept a drag as it
    /// is. If not, it is only there to show where there is no room.
    pub fn is_ok(&self) -> bool {
        match &self.action {
            Action::None => true,
            Action::Route(p) => p.is_ok(),
            Action::Drag(d) => d.is_ok(),
            Action::Tune(t) => t.is_enough(),
            Action::Carry(c) => c.open().is_empty() && c.clashes().is_empty(),
        }
    }

    /// Things that the head is too close to. Only if they are not avoided. For moved parts: tracks
    /// and vias that can't make way, because they are locked or part of a length pattern.
    pub fn clashes(&self) -> Vec<Place> {
        let mut found = std::collections::BTreeSet::new();
        if let Action::Carry(c) = &self.action {
            found.extend(c.clashes().iter().filter_map(|&id| self.world.item(id).parent));
            return found.into_iter().map(|o| self.places[o as usize]).collect();
        }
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
            Action::Tune(t) => t.node(),
            Action::Carry(c) => c.node(),
        }
    }

    pub(crate) fn heads(&self) -> Vec<Moved> {
        match &self.action {
            Action::None => Vec::new(),
            Action::Route(p) => p.lines().into_iter().map(Moved::Line).collect(),
            Action::Drag(d) => d.moved().to_vec(),
            Action::Tune(t) => t.moved().to_vec(),
            Action::Carry(c) => c.moved().to_vec(),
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
        self.action = Action::Route(self.with_necks(placer));
        Ok(())
    }

    /// KiCad's router has no necks, and what may violate rules has no need for them.
    fn with_necks(&mut self, lay: impl Legs + 'static) -> Box<dyn Lay> {
        if self.settings.like_kicad {
            return Box::new(lay);
        }
        let narrows = self.settings.necks && self.settings.mode != Mode::MarkObstacles;
        Box::new(Necked::new(&mut self.world, lay, narrows))
    }

    pub(crate) fn begin_pair(
        &mut self,
        at: Pt,
        id: ItemId,
        layer: i16,
        sizes: Sizes,
    ) -> Result<(), Refusal> {
        self.world.rules.pair(self.world.item(id).net).ok_or(Refusal::NoPair)?;
        if !self.settings.may_violate() {
            self.check_spot(at, layer)?;
            if sizes.gap < self.checker.rules.settings.setup.clearance {
                return Err(Refusal::TooClose);
            }
        }
        let (ends, ids) = self.world.ends_at(ROOT, at, id).ok_or(Refusal::NoOtherHalf)?;
        let (settings, start) = (self.settings.clone(), Start { ends, ids: ids.to_vec() });
        let mut placer = PairPlacer::new(&mut self.world, settings, sizes, at, start, layer);
        placer.set_view(self.view);
        self.action = Action::Route(self.with_necks(placer));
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
            Action::None | Action::Tune(_) | Action::Carry(_) => false,
            Action::Route(p) => p.go_to(&mut self.world, to, target),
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
            p.set_via(&mut self.world, with_via);
        }
    }

    /// The sizes for the place where the track is now.
    fn renew_sizes(&mut self) {
        let Action::Route(p) = &self.action else { return };
        let (at, nets, layer) = (p.ends().0, p.nets(), p.layer());
        let is_pair = p.is_pair();
        if !is_pair && nets.len() > 1 {
            let starts: Vec<(Pt, Net)> = p.all_ends().into_iter().map(|e| e.0).zip(nets).collect();
            let nets: Vec<Net> = starts.iter().map(|s| s.1).collect();
            let sizes = self.widest(starts.iter().map(|&(at, net)| (at, None, net)), layer);
            let sizes = Sizes { via_gap: self.via_gap_between(at, &nets, layer, &sizes), ..sizes };
            let gaps = self.gaps_between(at, &nets, layer);
            if let Action::Route(p) = &mut self.action {
                p.set_gaps(gaps);
                p.set_sizes(sizes, &self.world);
            }
            return;
        }
        let sizes = match is_pair {
            true => self.pair_sizes_for(at, None, nets[P], layer),
            false => self.sizes_for(at, None, nets[0], layer),
        };
        if let Action::Route(p) = &mut self.action {
            p.set_sizes(sizes, &self.world);
        }
    }

    pub(crate) fn commit(&mut self, node: NodeId) {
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
        self.unlocked.clear();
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
        self.check_spot(at, layer)?;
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

    /// Whether tracks can start at what is at a point.
    fn check_spot(&self, at: Pt, layer: i16) -> Result<(), Refusal> {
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
        refusal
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

    /// The point of an item that a track from `at` starts at.
    fn start_of(&self, at: Pt, item: Option<ItemId>) -> Pt {
        item.map(|id| self.world.item(id)).map_or(at, |i| {
            let near = |n: usize| (at.vec() - i.anchor(n).vec()).length() as Nm;
            i.anchor((i.kind == Kinds::SEGMENT && near(1) < near(0)) as usize)
        })
    }

    pub(crate) fn sizes_for(&self, at: Pt, item: Option<ItemId>, net: Net, layer: i16) -> Sizes {
        let (wish, setup) = (&self.wish, &self.checker.rules.settings.setup);
        let from = self.start_of(at, item);
        let on = self.layers.layer(layer).unwrap_or(Layer::F_CU);
        let connected = item.filter(|_| wish.as_connected && wish.width.is_none());
        let connected = connected.and_then(|id| self.connected_width(id, at, layer));
        let width = connected.unwrap_or_else(|| {
            let track = self.new_track(from, on, net);
            let ruled =
                || best(self.checker.eval(Kind::TrackWidth, Thing::Track(&track), None, Some(on)));
            setup.track_width.max(wish.width.or_else(ruled).unwrap_or(0))
        });
        let (via_layers, via_kind) = self.via_span(layer);
        let via = self.new_via(from, net, via_kind);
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
            gap: 0,
            via_gap: 0,
            via_diameter,
            via_drill,
            via_layers,
            via_kind,
        }
    }

    /// The same for both lines of a differential pair, `net` being one of its nets.
    pub(crate) fn pair_sizes_for(
        &self,
        at: Pt,
        item: Option<ItemId>,
        net: Net,
        layer: i16,
    ) -> Sizes {
        let sizes = self.sizes_for(at, item, net, layer);
        let Some(nets) = self.world.rules.pair(net) else { return sizes };
        let nets = if nets[P] == net { nets } else { [nets[N], nets[P]] };
        let (wish, setup) = (&self.wish, &self.checker.rules.settings.setup);
        let from = self.start_of(at, item);
        let on = self.layers.layer(layer).unwrap_or(Layer::F_CU);
        let tracks = nets.map(|n| self.new_track(from, on, n));
        let vias = nets.map(|n| self.new_via(from, n, sizes.via_kind));
        let [a, b] = tracks.each_ref().map(Thing::Track);
        let ruled = |kind| best(self.checker.eval(kind, a, Some(b), Some(on)));
        let connected = item.filter(|_| wish.as_connected);
        let connected = connected.and_then(|id| self.world.width_and_gap(ROOT, id));
        // The rules let the lines of a pair come nearer to each other only if its names tell them.
        let is_known =
            net.code().is_some_and(|c| self.checker.rules.coupled_net(NetId(c)).is_some());
        let [a, b] = tracks.each_ref().map(Thing::Track);
        let apart = self.checker.eval(Kind::Clearance, a, Some(b), Some(on));
        let apart = apart.filter(|_| !is_known).map_or(0, |l| l.min());
        let width = wish.width.or(connected.map(|c| c.0));
        let width =
            width.unwrap_or_else(|| ruled(Kind::TrackWidth).unwrap_or(0).max(setup.track_width));
        let ruled_gap = ruled(Kind::PairGap).unwrap_or(0);
        let gap = connected.map_or(setup.clearance, |c| c.1).max(ruled_gap);
        // The rules never look at the two vias of a pair together, so the gap has to do that.
        let least = self.gap_of_vias(vias.each_ref().map(Thing::Via), on, &sizes);
        Sizes {
            width,
            gap: wish.gap.unwrap_or(gap).max(apart),
            via_gap: wish.gap.unwrap_or(ruled_gap).max(least),
            ..sizes
        }
    }

    /// The sizes that are enough for each of several tracks.
    fn widest(&self, starts: impl Iterator<Item = (Pt, Option<ItemId>, Net)>, layer: i16) -> Sizes {
        let all = starts.map(|(at, item, net)| self.sizes_for(at, item, net, layer));
        let widest = |a: Sizes, b: Sizes| Sizes {
            width: a.width.max(b.width),
            min_width: a.min_width.max(b.min_width),
            via_diameter: a.via_diameter.max(b.via_diameter),
            via_drill: a.via_drill.max(b.via_drill),
            ..a
        };
        all.reduce(widest).expect("there are several tracks")
    }

    fn sizes_for_several(&self, starts: &[(Pt, ItemId)], nets: &[Net], layer: i16) -> Sizes {
        let each = starts.iter().zip(nets).map(|(&(at, id), &net)| (at, Some(id), net));
        let sizes = self.widest(each, layer);
        let via_gap = self.via_gap_between(starts[0].0, nets, layer, &sizes);
        Sizes { via_gap, ..sizes }
    }

    /// How far apart the outlines of each two of several tracks side by side are, one row after
    /// the other.
    fn gaps_between(&self, at: Pt, nets: &[Net], layer: i16) -> Vec<Nm> {
        let on = self.layers.layer(layer).unwrap_or(Layer::F_CU);
        let least = self.checker.rules.settings.setup.clearance;
        let tracks: Vec<Track> = nets.iter().map(|&n| self.new_track(at, on, n)).collect();
        let mut out = vec![0; nets.len() * nets.len()];
        for a in 0..nets.len() {
            for b in a + 1..nets.len() {
                let [x, y] = [a, b].map(|i| Thing::Track(&tracks[i]));
                let ruled = self.checker.eval(Kind::Clearance, x, Some(y), Some(on));
                let mut gap = ruled.map_or(0, |l| l.min()).max(self.wish.gap.unwrap_or(0));
                // The two lines of a pair keep the gap of the pair.
                if self.world.rules.pair(nets[a]).is_some_and(|p| p.contains(&nets[b])) {
                    gap = self.pair_sizes_for(at, None, nets[a], layer).gap;
                }
                out[a * nets.len() + b] = gap.max(least);
                out[b * nets.len() + a] = gap.max(least);
            }
        }
        out
    }

    /// How far apart the outlines of vias side by side have to be.
    fn via_gap_between(&self, at: Pt, nets: &[Net], layer: i16, sizes: &Sizes) -> Nm {
        let on = self.layers.layer(layer).unwrap_or(Layer::F_CU);
        let vias: Vec<_> = nets.iter().map(|&n| self.new_via(at, n, sizes.via_kind)).collect();
        let all = |a: usize| (0..a).map(move |b| (a, b));
        let pairs = (0..vias.len()).flat_map(all);
        let pairs = pairs.map(|(a, b)| [Thing::Via(&vias[a]), Thing::Via(&vias[b])]);
        pairs.map(|pair| self.gap_of_vias(pair, on, sizes)).max().unwrap_or(0)
    }

    /// The least distance between the outlines of two vias by all rules.
    fn gap_of_vias(&self, [a, b]: [Thing; 2], on: Layer, sizes: &Sizes) -> Nm {
        let setup = &self.checker.rules.settings.setup;
        let least = |kind, a, b, on| self.checker.eval(kind, a, Some(b), on).map_or(0, |l| l.min());
        let clearance = least(Kind::Clearance, a, b, Some(on)).max(setup.clearance);
        let between_holes = [(a, a), (a, b)].map(|(a, b)| least(Kind::HoleToHole, a, b, None));
        let between_holes = between_holes.into_iter().fold(setup.hole_to_hole, Nm::max);
        let mut to_hole = setup.hole_clearance;
        for kind in [Kind::HoleClearance, Kind::PhysicalHoleClearance] {
            to_hole = to_hole.max(least(kind, a, b, None)).max(least(kind, b, a, None));
        }
        let ring = (sizes.via_diameter - sizes.via_drill) / 2;
        clearance.max(between_holes - 2 * ring).max(to_hole - ring)
    }

    /// A track that stands for the one to be laid, to ask rules about it.
    fn new_track(&self, at: Pt, layer: Layer, net: Net) -> Track {
        Track {
            node: self.checker.board.doc.root(),
            start: at,
            end: at,
            mid: None,
            width: self.checker.rules.settings.setup.track_width,
            layer,
            net: NetId(net.code().unwrap_or(0)),
            locked: false,
            mask_opening: false,
            mask_margin: None,
        }
    }

    fn new_via(&self, at: Pt, net: Net, kind: ViaKind) -> ecad_board::Via {
        let mut via = ecad_board::Via::new(self.checker.board.doc.root());
        via.position = at;
        via.net = NetId(net.code().unwrap_or(0));
        via.kind = kind;
        via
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
}

/// The size that a rule asks for.
pub(crate) fn best(limit: Option<Limit>) -> Option<Nm> {
    let range = limit?.range;
    let least = range.min.unwrap_or(0);
    Some(least.max(range.opt.unwrap_or(least).min(range.max.unwrap_or(Nm::MAX))))
}
