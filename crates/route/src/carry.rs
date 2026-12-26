//! Moves parts, with their tracks still joined to them, and lets others make way.
//!
//! For each place of the part all is worked out anew from how the board was before, so what was
//! pushed aside comes back once the part is gone. First the part is put down, with whatever goes
//! along as it is. Then each track that is joined to it gets a new way, that keeps as much of the
//! old one as possible. A search on a fine grid finds one where that does not work. In the end all
//! others make way.

use crate::bent::Bent;
use crate::bundle::{too_close_to, way_out};
use crate::chain::Chain;
use crate::dir::CornerMode;
use crate::drag::Moved;
use crate::item::{Item, Kinds, LOCKED, Layers, Net, Origin, Thing};
use crate::joints::{Joints, is_fixed, place_of};
use crate::tips::trim;
use crate::line::Line;
use crate::mend::{Anchor, Mend};
use crate::places::Place;
use crate::seg::{distance, seg};
use crate::settings::{Mode, Settings};
use crate::shove::{Allowed, Newcomer, Shove};
use crate::slide::{Part, Style, ways};
use crate::world::{Along, ItemId, NodeId, ROOT, Search, World};
use ecad_geom::{Angle, Nm, Pt, pt};
use ecad_shape::Shape;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where something is, seen from where it was.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Pose {
    /// It is turned and seen from the other side around this point, and moved after that.
    pub about: Pt,
    /// On the other side of the board, with left and right swapped. This comes before the turn.
    pub is_flipped: bool,
    pub turn: Angle,
    pub by: Pt,
}

impl Pose {
    pub fn is_start(&self) -> bool {
        !self.is_flipped && self.turn.normalized() == Angle::ZERO && self.by == pt(0, 0)
    }

    pub fn point(&self, p: Pt) -> Pt {
        let p = p - self.about;
        let p = if self.is_flipped { pt(-p.x, p.y) } else { p };
        p.rotated(self.turn) + self.about + self.by
    }

    /// Where something was that is there now.
    pub fn back(&self, p: Pt) -> Pt {
        let p = (p - self.about - self.by).rotated(-self.turn);
        let p = if self.is_flipped { pt(-p.x, p.y) } else { p };
        p + self.about
    }

    fn shape(&self, shape: &Shape) -> Shape {
        let shape = shape.placed(Angle::ZERO, pt(0, 0) - self.about);
        let shape = if self.is_flipped { shape.mirrored() } else { shape };
        shape.placed(self.turn, self.about + self.by)
    }

    /// The layer that one becomes, of so many.
    pub fn layer(&self, layer: i16, count: i16) -> i16 {
        if self.is_flipped { count - 1 - layer } else { layer }
    }

    fn layers(&self, layers: Layers, count: i16) -> Layers {
        Layers::new(self.layer(layers.start, count), self.layer(layers.end, count))
    }

    fn item(&self, old: &Item, count: i16) -> Item {
        let mut new = old.clone();
        new.rank = -1;
        new.pose = old.traits.net_tie.then(|| Arc::new(*self));
        new.pos = self.point(old.pos);
        new.shape = self.shape(&old.shape);
        new.layers = self.layers(old.layers, count);
        new.anchors.iter_mut().for_each(|p| *p = self.point(*p));
        if let Some(hole) = &mut new.hole {
            hole.shape = self.shape(&hole.shape);
            hole.layers = self.layers(hole.layers, count);
        }
        if let Some(via) = &mut new.via {
            for (layer, shape) in &mut via.discs {
                *layer = if via.stack == crate::item::Stack::Same { *layer } else { self.layer(*layer, count) };
                *shape = self.shape(shape);
            }
        }
        if self.is_flipped {
            let has = |l: i16| old.flashed >> self.layer(l, count).max(0) & 1 == 1;
            new.flashed = (0..count.min(63)).filter(|&l| has(l)).fold(0, |bits, l| bits | 1 << l);
        }
        new
    }
}

/// A line of which one end goes along. That is the last point.
#[derive(Clone, Debug)]
struct Strand {
    /// Without its tracks on the board.
    line: Line,
    bent: Bent,
    /// How far it goes straight on from its fixed end before it turns.
    stubs: [Nm; 4],
    /// Which of the things that move holds its end.
    holder: usize,
    /// Things that were too close to it right from the start.
    too_close: Vec<u64>,
}

/// What the fixed end of a strand leads to.
#[derive(Clone, Copy)]
struct Held {
    anchor: Option<Anchor>,
    /// Stands for the strand. None if something else is there now.
    mark: Option<ItemId>,
}

#[derive(Clone, Debug)]
pub struct Carry {
    settings: Settings,
    layers: i16,
    joints: Joints,
    /// Which pads were joined at the start, for the nets that were looked at.
    groups: HashMap<Net, Vec<Vec<u64>>>,
    /// What moves as it is.
    rigid: Vec<Item>,
    /// Those whose new place somebody else takes care of.
    given: HashSet<Origin>,
    /// Lines between two things that move, which do so too.
    pieces: Vec<Line>,
    strands: Vec<Strand>,
    /// Things that were too close to something that moves right from the start.
    were_close: HashSet<(u64, u64)>,
    /// The board without all of that.
    base: NodeId,
    last: Option<NodeId>,
    moved: Vec<Moved>,
    /// How many of the strands have no way.
    /// Things that are not joined any more, and where they are.
    open: Vec<(Net, Pt)>,
    /// Tracks and vias that could not make way.
    clashes: Vec<ItemId>,
}

/// A via this near to a pad goes along with it, if nothing else needs it where it is.
const COMPANION: i64 = 2_500_000;
/// Pushing one line aside takes no longer than this.
const PER_LINE: Duration = Duration::from_millis(40);

/// Whether a point is on the copper of something that a track could be joined to.
fn has_copper(item: &Item, p: Pt, layer: i16) -> bool {
    let joins = item.kind != Kinds::SOLID || item.routable;
    joins && item.layers.has(layer) && item.shape_on(layer).contains(p)
}

/// Places on a line that something holds, in order, with what does.
fn held_at(world: &World, line: &mut Line, rigid: &[ItemId]) -> Vec<(usize, ItemId)> {
    let layer = line.layer();
    let area = line.chain.bounds();
    let own: Vec<ItemId> = rigid
        .iter()
        .copied()
        .filter(|&id| {
            let item = world.item(id);
            item.net == line.net && item.layers.has(layer) && item.shape.bounds().touches(&area)
        })
        .collect();
    let holds = |p: Pt| own.iter().copied().find(|&id| has_copper(world.item(id), p, layer));
    // Where a track goes right over a pad.
    for &id in &own {
        let item = world.item(id);
        if item.is_track() {
            continue;
        }
        let passes = |line: &Line| {
            line.chain.iter().find_map(|side| {
                let p = side.nearest(item.pos);
                let is_new = p != side.a && p != side.b;
                let is_there = |p: Pt| has_copper(item, p, layer);
                (is_new && is_there(p) && !is_there(side.a) && !is_there(side.b)).then_some(p)
            })
        };
        if let Some(p) = passes(line) {
            line.chain.split(p, true);
        }
    }
    let points = line.chain.points().iter().enumerate();
    points.filter_map(|(i, &p)| Some((i, holds(p)?))).collect()
}

/// What moves, and how the lines at it are cut into pieces.
struct Cut {
    /// Tracks that are taken off the board.
    links: Vec<ItemId>,
    pieces: Vec<Line>,
    /// With what holds the last point.
    strands: Vec<(Line, ItemId)>,
    /// What is left of tracks that were cut where something else is joined to them.
    rests: Vec<Line>,
}

fn cut(world: &World, rigid: &[ItemId]) -> Cut {
    let mut out = Cut { links: Vec::new(), pieces: Vec::new(), strands: Vec::new(), rests: Vec::new() };
    let is_rigid: HashSet<ItemId> = rigid.iter().copied().collect();
    let mut seen: HashSet<ItemId> = HashSet::new();
    let touching = |_: &Thing, _: &Thing| Some(1);
    for &id in rigid {
        let item = world.item(id);
        if !item.net.is_some() || !(item.routable || item.is_via() || item.is_track()) {
            continue;
        }
        let same = |id: ItemId, t: &Thing| {
            t.net() == item.net && !is_rigid.contains(&id) && !t.item.traits.is_virtual
        };
        let search = Search {
            other_nets_only: false,
            override_exempt: true,
            kinds: Kinds::TRACK,
            clearance: Some(&touching),
            filter: Some(&same),
            ..Search::default()
        };
        // A mark where necks end is not found by itself.
        let mut probe = item.clone();
        probe.traits.is_virtual = false;
        for hit in world.hits(ROOT, &(&probe).into(), &search) {
            if seen.contains(&hit.item) {
                continue;
            }
            let (mut line, _) = world.line_with(ROOT, hit.item, &Along::default());
            seen.extend(&line.links);
            if line.links.iter().any(|&l| world.item(l).is_locked() && !is_rigid.contains(&l)) {
                continue;
            }
            let held = held_at(world, &mut line, rigid);
            let (Some(&first), Some(&last)) = (held.first(), held.last()) else { continue };
            // Those that move as they are are not part of a new line.
            let links = std::mem::take(&mut line.links);
            let own: Vec<ItemId> =
                links.iter().copied().filter(|l| is_rigid.contains(l)).collect();
            let is_own = |a: Pt, b: Pt| {
                own.iter().any(|&l| {
                    let ends = world.item(l).ends();
                    (ends.a == a && ends.b == b) || (ends.a == b && ends.b == a)
                })
            };
            out.links.extend(links.iter().filter(|l| !is_rigid.contains(l)));
            let mut add = |line: Line, holder: ItemId| {
                let (rest, strand) = cut_at_tap(world, line, holder, &links, &is_rigid);
                out.rests.extend(rest);
                out.strands.push((strand, holder));
            };
            let part = |from: usize, to: usize| line.along(line.chain.slice(from, to));
            if first.0 > 0 {
                add(part(0, first.0), first.1);
            }
            for pair in held.windows(2) {
                let piece = part(pair[0].0, pair[1].0);
                if piece.chain.sides() > 0 && !is_own(piece.chain.first(), piece.chain.last()) {
                    out.pieces.push(piece);
                }
            }
            if last.0 + 1 < line.chain.len() {
                let rest = part(last.0, line.chain.len() - 1);
                add(line.along(rest.chain.reversed()), last.1);
            }
        }
    }
    out
}

/// Where things of its own net are joined to a line on its way, without its own tracks.
pub fn taps(
    world: &World,
    node: NodeId,
    line: &Line,
    is_other: &dyn Fn(ItemId) -> bool,
) -> Vec<Pt> {
    let (layer, half) = (line.layer(), line.width / 2);
    if !line.net.is_some() {
        return Vec::new();
    }
    let touching = |_: &Thing, _: &Thing| Some(1);
    let other = |id: ItemId, t: &Thing| {
        t.net() == line.net && !id.is_hole() && !t.item.traits.is_virtual && is_other(id)
    };
    let search = Search {
        other_nets_only: false,
        override_exempt: true,
        clearance: Some(&touching),
        filter: Some(&other),
        ..Search::default()
    };
    let mut taps: Vec<Pt> = Vec::new();
    for side in line.chain.iter() {
        for hit in world.hits(node, &(&line.track(side)).into(), &search) {
            let item = world.item(hit.item);
            let aims = if item.is_track() {
                vec![item.ends().a, item.ends().b]
            } else if item.is_via() || item.routable {
                vec![item.pos]
            } else {
                continue;
            };
            for aim in aims {
                let p = side.nearest(aim);
                let is_on = match item.is_track() {
                    true => distance(p, aim) <= half,
                    false => has_copper(item, p, layer),
                };
                if is_on {
                    taps.push(p);
                }
            }
        }
    }
    taps
}

/// Cuts a strand at the last place where something else that stays is joined to it. Gives what is
/// before that, if anything, and what is left.
fn cut_at_tap(
    world: &World,
    mut line: Line,
    holder: ItemId,
    links: &[ItemId],
    is_rigid: &HashSet<ItemId>,
) -> (Option<Line>, Line) {
    let holder = world.item(holder);
    let is_other = |id: ItemId| !links.contains(&id) && !is_rigid.contains(&id);
    let mut taps = taps(world, ROOT, &line, &is_other);
    let first = line.chain.first();
    taps.retain(|&p| p != first && !has_copper(holder, p, line.layer()));
    for &p in &taps {
        line.chain.split(p, true);
    }
    let points = line.chain.points();
    let Some(at) = points.iter().rposition(|p| taps.contains(p)).filter(|&i| i > 0) else {
        return (None, line);
    };
    let rest = line.along(line.chain.slice(0, at));
    let strand = line.along(line.chain.slice(at, line.chain.len() - 1));
    (Some(rest), strand)
}

/// What is at the fixed end of a strand and should rather go along: the via of a part that is right
/// beside its pad, or the mark where a neck ends.
fn companions(world: &World, cut: &Cut, rigid: &[ItemId]) -> Vec<ItemId> {
    let mut out = Vec::new();
    for (line, _) in &cut.strands {
        let (p, layer, long) = (line.chain.first(), line.layer(), line.chain.length());
        if long > COMPANION {
            continue;
        }
        let Some(joint) = world.joint(ROOT, p, layer, line.net) else { continue };
        let Some(via) = world.via_at(joint) else { continue };
        let item = world.item(via);
        if item.is_locked() || rigid.contains(&via) || out.contains(&via) {
            continue;
        }
        let tracks: Vec<ItemId> =
            joint.links.iter().copied().filter(|&l| world.item(l).is_track()).collect();
        if item.traits.is_virtual {
            // Where three meet, the others run on.
            if tracks.len() == 2 {
                out.push(via);
            }
            continue;
        }
        let is_pad = |&id: &ItemId| {
            let other = world.item(id);
            !id.is_hole() && other.kind == Kinds::SOLID && other.net == line.net && other.routable
        };
        let on_pad = world.at_point(ROOT, p).iter().any(is_pad);
        // Whoever is nearer to it keeps it.
        let needs_it = tracks.iter().filter(|t| !cut.links.contains(t)).any(|&t| {
            let (other, _) = world.line_with(ROOT, t, &Along::default());
            let far = if other.chain.first() == p { other.chain.last() } else { other.chain.first() };
            let ends_at_pad = world.at_point(ROOT, far).iter().any(is_pad);
            other.chain.length() <= long || (ends_at_pad && other.chain.length() < COMPANION)
        });
        if !on_pad && !needs_it {
            out.push(via);
        }
    }
    out
}

fn stubs(world: &World, line: &Line) -> [Nm; 4] {
    if line.chain.sides() == 0 {
        return [0; 4];
    }
    let (p, layer) = (line.chain.first(), line.layer());
    let dir = line.chain.points()[1] - p;
    let here = world.at_point(ROOT, p).into_iter().filter(|id| !id.is_hole());
    let here = here.map(|id| world.item(id)).filter(|i| !i.is_track() && !i.traits.is_virtual);
    let here = here.filter(|i| i.net == line.net && i.layers.has(layer));
    let out = here.map(|i| way_out(&i.shape_on(layer).bounds(), p, dir)).max().unwrap_or(0);
    [1, 2, 5, 9].map(|k| out + (k - 1) * line.width).map(|s| s.max(0))
}

impl Carry {
    /// Takes hold of parts, and of other things that move with them. `given` are the things whose
    /// place is changed by whoever moves them, so that they are not among the changes.
    pub fn new(
        world: &mut World,
        settings: Settings,
        places: &[Place],
        layers: i16,
        parts: &[u32],
        others: &[Place],
    ) -> Carry {
        world.square_hulls = !settings.turns_by_45();
        world.kill_children(ROOT);
        let is_given = |place: &Place| match place {
            Place::Pad(f, _) => parts.contains(f),
            Place::Zone(f, _)
            | Place::Shape(f, _)
            | Place::Text(f, _)
            | Place::TextBox(f, _)
            | Place::Table(f, _)
            | Place::Dimension(f, _)
            | Place::Barcode(f, _) => f.is_some_and(|f| parts.contains(&f)),
            Place::Track(_) | Place::Via(_) => false,
        };
        let given = places.iter().enumerate();
        let given = given.filter(|(_, p)| is_given(p) || others.contains(p));
        let given: HashSet<Origin> = given.map(|(i, _)| i as Origin).collect();
        let is_moved = |id: &ItemId| world.item(*id).parent.is_some_and(|p| given.contains(&p));
        let mut rigid: Vec<ItemId> = world.placed().filter(is_moved).collect();
        rigid.sort_unstable();
        let mut cut_up = cut(world, &rigid);
        for _ in 0..4 {
            let more = companions(world, &cut_up, &rigid);
            if more.is_empty() {
                break;
            }
            rigid.extend(more);
            cut_up = cut(world, &rigid);
        }
        let mut strands = Vec::new();
        let mut pieces = cut_up.pieces;
        for (line, holder) in cut_up.strands {
            // What leads nowhere goes along as it is.
            if is_loose(world, &line) {
                pieces.push(line);
                continue;
            }
            strands.push(Strand {
                bent: Bent::of(&line.chain),
                stubs: stubs(world, &line),
                holder: rigid.iter().position(|&id| id == holder).unwrap_or(0),
                too_close: too_close_to(world, ROOT, &line),
                line,
            });
        }
        let mut were_close = HashSet::new();
        for &id in &rigid {
            let own = world.item(id);
            let things = [Some(Thing::from(own)), Thing::hole_of(own)];
            for thing in things.iter().flatten() {
                let hits = world.hits(ROOT, thing, &Search::default());
                were_close.extend(hits.iter().map(|h| (own.uid, world.item(h.item).uid)));
            }
        }
        let base = world.branch(ROOT);
        for id in cut_up.links {
            world.remove(base, id);
        }
        for &id in &rigid {
            world.remove(base, id);
        }
        for mut line in cut_up.rests {
            world.add_line(base, &mut line, false);
        }
        Carry {
            layers,
            joints: Joints::new(layers),
            groups: HashMap::new(),
            rigid: rigid.iter().map(|&id| world.item(id).clone()).collect(),
            given,
            pieces,
            strands,
            were_close,
            base,
            last: None,
            moved: Vec::new(),
            open: Vec::new(),
            clashes: Vec::new(),
            settings,
        }
    }

    /// Puts everything there. This takes no longer than about `patience`.
    pub fn go_to(&mut self, world: &mut World, pose: &Pose, patience: Duration) {
        let until = Instant::now() + patience;
        world.kill_children(self.base);
        self.last = None;
        self.open.clear();
        self.clashes.clear();
        self.moved.clear();
        if pose.is_start() {
            return;
        }
        let node = world.branch(self.base);
        let mut new: Vec<Newcomer> = Vec::new();
        let mut rigid: Vec<ItemId> = Vec::new();
        let mut along: Vec<(Moved, Vec<ItemId>)> = Vec::new();
        for old in &self.rigid {
            let mut item = pose.item(old, self.layers);
            item.marker |= LOCKED;
            let shown = Item { marker: old.marker, ..item.clone() };
            let id = world.add(node, item);
            if !self.is_given(old.parent) && old.is_via() && !old.traits.is_virtual {
                along.push((Moved::Via(Box::new(shown)), vec![id]));
            }
            rigid.push(id);
            let item = world.item(id);
            if item.kind == Kinds::SOLID {
                new.push(Newcomer::Solid(id));
            } else if item.is_track() {
                new.push(Newcomer::Line(world.line_with(node, id, &Along::default()).0));
            } else if !item.traits.is_virtual {
                new.push(Newcomer::Line(Line { net: item.net, layers: item.layers, ..Line::of_via(id) }));
            }
        }
        let holders = rigid.clone();
        for piece in &self.pieces {
            let mut line = Line {
                chain: placed(&piece.chain, pose, piece.width),
                layers: pose.layers(piece.layers, self.layers),
                links: Vec::new(),
                ..piece.clone()
            };
            let shown = Moved::Line(line.clone());
            world.add_line(node, &mut line, false);
            along.push((shown, line.links.clone()));
            for &id in &line.links {
                world.item_mut(id).marker |= LOCKED;
            }
            rigid.extend(&line.links);
            new.push(Newcomer::Line(line));
        }
        let mut shove = Shove::new(node);
        let settings = Settings { shove_time: PER_LINE, ..self.settings.clone() };
        let pushes = self.settings.mode == Mode::Shove;
        let joints = std::mem::take(&mut self.joints);
        let mut mend = Mend::new(joints, self.settings.corners, until);
        mend.may_take = pushes;
        let mut held = self.hold_ends(world, shove.current(), &mend, &holders);
        if pushes {
            for newcomer in &new {
                self.clear(world, &mut shove, &mut mend, newcomer, &settings, until);
            }
        }
        // Short ones have the least choice.
        let mut order: Vec<usize> = (0..self.strands.len()).collect();
        order.sort_by_key(|&i| self.strands[i].line.chain.length());
        let mut unlaid: HashSet<Net> = HashSet::new();
        for i in order {
            let strand = &self.strands[i];
            // Its pad can be on the other side now.
            let holder = holders[strand.holder];
            let own = held[i];
            held[i].mark = None;
            if let Some(mark) = own.mark.filter(|&m| held.iter().all(|h| h.mark != Some(m))) {
                world.remove(shove.current(), mark);
            }
            let has_layer = world.item(holder).layers.has(strand.line.layer());
            let can_be = has_layer && own.mark.is_some();
            let ends = own.anchor.map(|fixed| [Anchor::Thing(holder), fixed]);
            let settings = pushes.then_some(&settings);
            let is_there = self.lay_strand(
                world, &mut shove, &mut mend, strand, ends, can_be, pose, settings, until,
            );
            if !is_there {
                unlaid.insert(strand.line.net);
            }
        }
        if pushes {
            for newcomer in &new {
                self.clear_all(world, &shove, &mut mend, newcomer);
            }
        }
        along.retain(|(_, ids)| {
            let has_room = ids.iter().all(|&id| has_room(world, shove.current(), id, &rigid));
            if !has_room {
                // There is another way to join what it joined.
                ids.iter().for_each(|&id| world.remove(shove.current(), id));
            }
            has_room
        });
        self.moved.extend(along.into_iter().map(|(shown, _)| shown));
        self.audit(world, shove.current(), &mend, "strands");
        self.open = self.join_lost(world, &mut shove, &mut mend, &unlaid);
        self.audit(world, shove.current(), &mend, "join");
        if pushes {
            shove.tidy(world, &settings);
        }
        mend.drop_marks(world, shove.current());
        self.trim(world, shove.current(), &mend);
        self.audit(world, shove.current(), &mend, "all");
        let node = shove.current();
        // They were only held for the others.
        for id in rigid {
            if world.exists(id) {
                world.item_mut(id).marker &= !LOCKED;
            }
        }
        self.clashes = self.find_clashes(world, &shove, &new);
        if std::env::var_os("MEND").is_some() { for &id in &self.clashes { println!("        CLASH {:?} {:?} {:?}", world.item(id).kind, world.item(id).net, world.item(id).pos); } }
        self.last = Some(node);
        self.joints = mend.joints;
    }

    fn audit(&self, world: &World, node: NodeId, mend: &Mend, what: &str) {
        if std::env::var_os("MEND").is_some() {
            for id in world.changes(node).1 {
                let item = world.item(id);
                if id.is_hole() || item.traits.is_virtual { continue }
                for h in world.hits(node, &world.thing(id), &Search::any(Kinds::ANY)) {
                    let o = world.item(h.item.whole());
                    println!("        TOUCH {what} {:?} {:?} {:?} w {:?} / {:?} {:?} {:?} {:?}", item.kind, item.net, item.pos, item.is_track().then(|| item.ends()), o.kind, o.net, o.pos, o.is_track().then(|| o.ends()));
                }
            }
            for (net, groups) in &self.groups {
                for g in groups.iter().filter(|g| g.len() > 1) {
                    let all = world.in_net(node, *net, Kinds::SOLID);
                    let first = all.iter().find(|&&i| !i.is_hole() && g.contains(&world.item(i).uid)).copied();
                    let Some(first) = first else { continue };
                    let w = mend.joints.whole(world, node, *net, &[first], &[]);
                    let n = w.items.iter().filter(|&&i| g.contains(&world.item(i).uid)).count();
                    if std::env::var("NET").is_ok_and(|n| format!("{net:?}") == format!("Net({n})")) { println!("        GROUPS {groups:?} {:?}", all.iter().map(|&i| (world.item(i).uid, world.item(i).pos)).collect::<Vec<_>>()); }
                    if n < g.len() { println!("        AFTER {what} {net:?} {n} of {}", g.len()); }
                    if std::env::var("NET").is_ok_and(|n| format!("{net:?}") == format!("Net({n})")) {
                        for &i in &w.items { let it = world.item(i); println!("        IN {:?} {:?} {:?} {:?}", it.kind, it.layers, it.pos, it.is_track().then(|| it.ends())); }
                    }
                }
            }
        }
    }

    /// Makes sure that all pads are joined as they were at the start, and joins what is not. Gives
    /// what could not be joined.
    fn join_lost(
        &mut self,
        world: &mut World,
        shove: &mut Shove,
        mend: &mut Mend,
        unlaid: &HashSet<Net>,
    ) -> Vec<(Net, Pt)> {
        let (gone, new) = world.changes(shove.current());
        let nets = gone.iter().chain(&new).map(|id| world.item(*id).net).filter(|n| n.is_some());
        let nets: BTreeSet<Net> = nets.collect();
        let pads = |world: &World, node: NodeId, net: Net| {
            let all = world.in_net(node, net, Kinds::ANY).into_iter();
            all.filter(|&id| !id.is_hole() && is_fixed(world.item(id))).collect::<Vec<ItemId>>()
        };
        let mut open = Vec::new();
        for net in nets {
            let groups = self.groups.entry(net).or_insert_with(|| {
                let mut left = pads(world, ROOT, net);
                let mut out: Vec<Vec<u64>> = Vec::new();
                while let Some(&id) = left.first() {
                    let own = mend.joints.whole(world, ROOT, net, &[id], &[]).items;
                    let own: HashSet<ItemId> = own.into_iter().collect();
                    let group = left.iter().filter(|id| own.contains(id));
                    out.push(group.map(|&id| world.item(id).uid).collect());
                    left.retain(|p| !own.contains(p) && *p != id);
                }
                out
            });
            for group in groups.iter().filter(|g| g.len() > 1) {
                let mut left = pads(world, shove.current(), net);
                left.retain(|&id| group.contains(&world.item(id).uid));
                let mut tried: HashSet<ItemId> = HashSet::new();

                while let Some(&first) = left.first() {
                    let node = shove.current();
                    let joined = mend.joints.whole(world, node, net, &[first], &[]).items;
                    let joined: HashSet<ItemId> = joined.into_iter().collect();
                    left.retain(|id| !joined.contains(id) && *id != first);
                    let Some(&lost) = left.first() else { break };
                    let near = place_of(world.item(lost));
                    let ends = [Anchor::Thing(lost), Anchor::Thing(first)];
                    let is_joined = shove.try_out(world, |shove, world| {
                        mend.join(world, shove.current(), net, near, ends)
                    });
                    if std::env::var_os("MEND").is_some() {
                        println!("        LOST {net:?} {near:?} {:?} unlaid {} joined {is_joined}", world.item(first).pos, unlaid.contains(&net));
                    }
                    if is_joined && tried.insert(lost) {
                        left.insert(0, first);
                        continue;
                    }
                    // The rest is looked at from there.
                    open.push((net, near));
                }
            }
            self.clear_rests(world, shove.current(), mend, net);
        }
        open
    }

    /// Joins what is missing a connection, without moving anything along.
    pub fn join(&mut self, world: &mut World, gaps: &[(Net, Pt, [Anchor; 2])], patience: Duration) {
        let until = Instant::now() + patience;
        world.kill_children(self.base);
        self.clashes.clear();
        let mut shove = Shove::new(world.branch(self.base));
        let joints = std::mem::take(&mut self.joints);
        let mut mend = Mend::new(joints, self.settings.corners, until);
        mend.may_take = self.settings.mode == Mode::Shove;
        self.open.clear();
        for &(net, near, ends) in gaps {
            let is_joined = shove.try_out(world, |shove, world| {
                mend.join(world, shove.current(), net, near, ends)
            });
            if !is_joined {
                self.open.push((net, near));
            }
        }
        mend.drop_marks(world, shove.current());
        self.trim(world, shove.current(), &mend);
        self.last = Some(shove.current());
        self.joints = mend.joints;
    }

    /// Cuts off all ends that lead nowhere because of what was changed.
    fn trim(&self, world: &mut World, node: NodeId, mend: &Mend) {
        let (gone, mut all) = world.changes(node);
        all.extend(gone.iter().flat_map(|&id| world.touching(node, world.item(id))));
        trim(&mend.joints, world, node, all.into_iter().filter(|id| !id.is_hole()).collect());
    }

    /// Takes away pieces of tracks that lead to no pad now, but did so at the start.
    fn clear_rests(&self, world: &mut World, node: NodeId, mend: &Mend, net: Net) {
        let loose = |node: NodeId| {
            let all = world.in_net(node, net, Kinds::ANY).into_iter().filter(|id| !id.is_hole());
            let (pads, mut rest): (Vec<ItemId>, Vec<ItemId>) =
                all.partition(|&id| is_fixed(world.item(id)));
            let joined = mend.joints.whole(world, node, net, &pads, &[]).items;
            let joined: HashSet<ItemId> = joined.into_iter().collect();
            rest.retain(|&id| !joined.contains(&id) && !world.item(id).traits.is_virtual);
            (!pads.is_empty()).then_some(rest)
        };
        let now = loose(node);
        if std::env::var_os("MEND").is_some() { println!("        RESTS {net:?} {:?}", now.as_ref().map(|n| n.iter().map(|&i| (i, world.item(i).ends())).collect::<Vec<_>>())); }
        let Some(now) = now.filter(|l| !l.is_empty()) else { return };
        let before = loose(ROOT).unwrap_or_default();
        for id in now.into_iter().filter(|id| !before.contains(id)) {
            if !world.item(id).is_locked() {
                world.remove(node, id);
            }
        }
    }

    /// Finds out what the fixed ends of the strands are joined to. Until a strand is there again,
    /// a mark stands for it, so that nobody takes away what it leads to.
    fn hold_ends(
        &self,
        world: &mut World,
        node: NodeId,
        mend: &Mend,
        holders: &[ItemId],
    ) -> Vec<Held> {
        let mut out: Vec<Held> = Vec::new();
        for (i, strand) in self.strands.iter().enumerate() {
            let line = &strand.line;
            let (p, layer) = (line.chain.first(), line.layer());
            let is_same = |other: &Strand| {
                let other = &other.line;
                (other.chain.first(), other.layer(), other.net) == (p, layer, line.net)
            };
            if let Some(same) = self.strands[..i].iter().position(is_same) {
                out.push(out[same]);
                continue;
            }
            let anchor = mend.anchor_at(world, node, p, layer, line.net).or_else(|| {
                // Several of them may be joined to nothing but each other.
                let mut others = self.strands[i + 1..].iter();
                others.find(|s| is_same(s)).map(|s| Anchor::Thing(holders[s.holder]))
            });
            out.push(Held { anchor, mark: None });
        }
        // No mark may be taken for a pad that something is joined to.
        for i in 0..out.len() {
            let line = &self.strands[i].line;
            let (p, layer) = (line.chain.first(), line.layer());
            let is_same = |other: &Strand| {
                let other = &other.line;
                (other.chain.first(), other.layer(), other.net) == (p, layer, line.net)
            };
            if let Some(same) = self.strands[..i].iter().position(is_same) {
                out[i].mark = out[same].mark;
                continue;
            }
            let dot = Shape::Circle { center: p, radius: line.width / 4 };
            let dot = Item::solid(p, dot, line.net, Layers::one(layer));
            let is_free = world.hits(node, &(&dot).into(), &Search::any(Kinds::SOLID)).is_empty();
            out[i].mark = is_free.then(|| world.add(node, dot));
        }
        out
    }

    /// Lets others make way for something that moved, or moves them elsewhere.
    fn clear(
        &self,
        world: &mut World,
        shove: &mut Shove,
        mend: &mut Mend,
        new: &Newcomer,
        settings: &Settings,
        until: Instant,
    ) {
        let mut allowed = self.allowed(world, new);
        loop {
            let Some(id) = shove.make_room(world, new, settings, until, &allowed) else { return };
            let uid = world.item(id).uid;
            let is_gone = shove.try_out(world, |shove, world| {
                mend.take_away(world, shove.current(), id)
            });
            if !is_gone {
                allowed.stuck.insert(uid);
            }
        }
    }

    /// Takes away what still is where something that moved has to be. A track that is not joined is
    /// better than one that joins what must not be joined.
    fn clear_all(&self, world: &mut World, shove: &Shove, mend: &mut Mend, new: &Newcomer) {
        const MOST: usize = 200;
        let mut allowed = self.allowed(world, new);
        for _ in 0..MOST {
            let Some(id) = shove.in_way(world, new, &allowed) else { return };
            if std::env::var_os("MEND").is_some() { println!("        STILL IN WAY {:?} {:?}", world.item(id).net, world.item(id).ends()); }
            let uid = world.item(id).uid;
            if !mend.take_off(world, shove.current(), id) {
                allowed.stuck.insert(uid);
            }
        }
    }

    /// What is still too close to something that moved. Only locked things and those of length
    /// patterns can be left, or when others may not be pushed.
    fn find_clashes(&self, world: &World, shove: &Shove, all: &[Newcomer]) -> Vec<ItemId> {
        let mut out = Vec::new();
        for new in all {
            let mut allowed = Allowed { asks_locked: true, ..self.allowed(world, new) };
            while let Some(id) = shove.in_way(world, new, &allowed) {
                allowed.stuck.insert(world.item(id).uid);
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
        out
    }

    fn allowed(&self, world: &World, new: &Newcomer) -> Allowed {
        let own = match new {
            Newcomer::Solid(id) => vec![*id],
            Newcomer::Line(line) => line.links.clone(),
        };
        let own: HashSet<u64> = own.into_iter().map(|id| world.item(id).uid).collect();
        let close = self.were_close.iter().filter(|(a, _)| own.contains(a)).map(|(_, b)| *b);
        Allowed { close: close.collect(), ..Allowed::default() }
    }

    /// Joins a track to its pad again. False if there is no way. With `settings` it may push others
    /// aside.
    fn lay_strand(
        &self,
        world: &mut World,
        shove: &mut Shove,
        mend: &mut Mend,
        strand: &Strand,
        ends: Option<[Anchor; 2]>,
        can_be: bool,
        pose: &Pose,
        settings: Option<&Settings>,
        until: Instant,
    ) -> bool {
        /// So many ways may push others, if they are shorter than those that need not.
        const PUSHING: usize = 3;
        let to = pose.point(strand.line.chain.last());
        let node = shove.current();
        let mut pushing: Vec<Line> = Vec::new();
        let ways = if can_be { self.old_ways(strand, to) } else { Vec::new() };
        for (line, _) in ways {
            if line.chain.self_crossing().is_some()
                || self.is_held_up(world, node, strand, &line, Kinds::SOLID)
            {
                continue;
            }
            if !self.is_held_up(world, node, strand, &line, Kinds::ANY) {
                return put(world, shove, line);
            }
            pushing.push(line);
            if settings.is_some() && pushing.len() == PUSHING {
                break;
            }
        }
        if let Some(settings) = settings {
            for line in &pushing {
                if Instant::now() > until {
                    return false;
                }
                if shove.lay(world, line, settings) {
                    return true;
                }
            }
        }
        let Some(ends) = ends else { return false };
        shove.try_out(world, |shove, world| {
            let (line, close) = (strand.line.clone(), strand.too_close.clone());
            mend.lead_back(world, shove.current(), line, close, ends)
        })
    }

    /// The ways that keep some of the old one, the best ones first, with what they cost.
    fn old_ways(&self, strand: &Strand, to: Pt) -> Vec<(Line, f64)> {
        const MOST: usize = 32;
        /// What a part of the track costs that is not where it was, for its length.
        const NEW: f64 = 0.02;
        let points = strand.bent.points();
        let Some(&from) = points.last() else { return Vec::new() };
        if to == from {
            return vec![(strand.line.clone(), 0.0)];
        }
        let part = Part { sides: None, ends: [false, true] };
        let corners = self.settings.corners;
        let style = Style {
            width: strand.line.width,
            is_square: matches!(corners, CornerMode::Mitered90 | CornerMode::Rounded90),
            stubs: [strand.stubs, [0; 4]],
            free: (0, points.len() - 1),
            depth: 6,
        };
        let all = ways(points, &part, to - from, &style, [None; 2]);
        let limit = 3.0 * all.first().map_or(0.0, |w| w.cost) + 4e6;
        let line = |points: &[Pt]| {
            strand.line.along(strand.bent.along(points).chain(strand.line.width))
        };
        // Of ways that are about as good, the one that leaves more of the track where it was.
        let is_old = |p: Pt| points.windows(2).any(|w| seg(w[0], w[1]).distance_to(p) <= 2);
        let new = |way: &[Pt]| -> f64 {
            let sides = way.windows(2).filter(|w| !is_old(w[0]) || !is_old(w[1]));
            sides.map(|w| f64::from(distance(w[0], w[1]))).sum()
        };
        let good = all.iter().take(MOST).take_while(|w| w.cost < limit);
        let mut good: Vec<(Line, f64)> =
            good.map(|w| (line(&w.points), w.cost + NEW * new(&w.points))).collect();
        good.sort_by(|a, b| a.1.total_cmp(&b.1));
        good
    }

    /// Whether something is in the way of a strand. What was too close to it from the start may
    /// stay so, but must not touch it.
    fn is_held_up(
        &self,
        world: &World,
        node: NodeId,
        strand: &Strand,
        line: &Line,
        kinds: Kinds,
    ) -> bool {
        let counts = |id: ItemId, t: &Thing| {
            t.kind().any_of(kinds) || (id.is_hole() && world.kind(id.whole()).any_of(kinds))
                || world.item(id).is_locked()
        };
        let is_known = |id: ItemId| strand.too_close.contains(&world.item(id).uid);
        let others = |id: ItemId, t: &Thing| counts(id, t) && !is_known(id);
        let those = |id: ItemId, t: &Thing| counts(id, t) && is_known(id);
        let old = |a: &Thing, b: &Thing| world.old_gap(a, b, |_| true);
        let search = Search { filter: Some(&others), ..Search::any(Kinds::ANY) };
        let touching = Search { filter: Some(&those), clearance: Some(&old), ..search };
        world.line_hit(node, line, &search).is_some()
            || (!strand.too_close.is_empty() && world.line_hit(node, line, &touching).is_some())
    }

    pub fn node(&self) -> NodeId {
        self.last.unwrap_or(ROOT)
    }

    /// What goes along with the parts, besides what was asked for.
    pub fn moved(&self) -> &[Moved] {
        &self.moved
    }

    pub fn is_given(&self, origin: Option<Origin>) -> bool {
        origin.is_some_and(|o| self.given.contains(&o))
    }

    /// Pads and other things that are not joined to the rest of their net any more, as there is
    /// no way.
    pub fn open(&self) -> &[(Net, Pt)] {
        &self.open
    }

    /// The tracks and vias that are in the way of what moved and could not make way.
    pub fn clashes(&self) -> &[ItemId] {
        &self.clashes
    }
}

/// Whether something that goes along with a part is not on what stays.
fn has_room(world: &World, node: NodeId, id: ItemId, along: &[ItemId]) -> bool {
    let stays = |other: ItemId, _: &Thing| {
        world.kind(other.whole()) == Kinds::SOLID && !along.contains(&other.whole())
    };
    let gap = |a: &Thing, b: &Thing| world.old_gap(a, b, |_| true);
    let search = Search { filter: Some(&stays), clearance: Some(&gap), ..Search::any(Kinds::ANY) };
    let own = [Some(world.thing(id)), Thing::hole_of(world.item(id))];
    own.iter().flatten().all(|thing| world.hits(node, thing, &search).is_empty())
}

/// Puts a line on the board that is in nobody's way.
fn put(world: &mut World, shove: &Shove, mut line: Line) -> bool {
    world.add_line(shove.current(), &mut line, false);
    true
}

/// Whether a strand starts where nothing else is.
fn is_loose(world: &World, line: &Line) -> bool {
    let p = line.chain.first();
    let layer = line.layer();
    let is_other = |&id: &ItemId| {
        let item = world.item(id);
        !id.is_hole() && item.net == line.net && has_copper(item, p, layer)
    };
    let here: Vec<ItemId> = world.at_point(ROOT, p).into_iter().filter(is_other).collect();
    here.len() <= 1 && !world.rules.touches_zone(&(&line.track(line.chain.side(0))).into())
}

fn placed(chain: &Chain, pose: &Pose, width: Nm) -> Chain {
    let mut out = Chain::default();
    let mut i = 0;
    while i < chain.sides() {
        if chain.is_arc_side(i)
            && let Some(arc) = chain.arc_at(i)
        {
            let arc = pose.shape(&Shape::arc(arc.arc, width));
            if let Shape::Arc(arc) = &arc {
                out.push_arc(arc);
            }
            i = chain.next_shape(i).unwrap_or(chain.sides());
            continue;
        }
        out.push(pose.point(chain.points()[i]));
        out.push(pose.point(chain.points()[i + 1]));
        i += 1;
    }
    out
}
