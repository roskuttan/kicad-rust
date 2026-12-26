//! Connections that a board still needs, as thin lines between the places that belong together.

use crate::app::App;
use crate::document::{Document, Target, footprint_of};
use crate::fanout::Fanout;
use crate::follow::Followers;
use crate::theme;
use ecad_board::{Board, NetId, PadKind};
use ecad_connect::{Anchor, Gap, GapEnd, Groups, Network, Part, Place, anchors_in, missing};
use ecad_geom::{Pt, Rect};
use ecad_scene::Source;
use ecad_sexpr::NodeId;
use ecad_shape::item::Outlines;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// How far curves may be off when it is worked out what touches.
const CURVES: i32 = 5_000;
/// Pairs of places looked at while something moves. A net that has more shows no lines meanwhile.
const MOST_PAIRS: usize = 10_000_000;

/// One connection that is missing.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub net: NetId,
    pub ends: [End; 2],
}

/// Where a missing connection ends. On a copper area that is the nearest place of its edge.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct End {
    pub node: NodeId,
    pub at: Pt,
    /// As in [`Anchor`].
    group: u32,
}

impl Line {
    fn length(&self) -> f64 {
        (self.ends[0].at.distance_sq(self.ends[1].at) as f64).sqrt()
    }
}

/// Everything about a board that is not connected yet.
#[derive(Default)]
pub struct Loose {
    nets: HashMap<NetId, Vec<Anchor>>,
    /// The shortest first.
    pub lines: Vec<Line>,
    /// The one that was gone to last.
    shown: Option<usize>,
}

impl Loose {
    pub(crate) fn of(board: &Board) -> Loose {
        let outlines = Outlines::without_rules(board, CURVES);
        let network = Network::new(&outlines);
        let (nets, gaps) = rayon::join(|| anchors_in(&network, None), || network.gaps());
        let groups: HashMap<Part, u32> = (0..)
            .zip(network.clusters())
            .flat_map(|(g, all)| all.into_iter().map(move |p| (p, g)))
            .collect();
        let end = |e: GapEnd| {
            Some(End { node: network.node(e.part)?, at: e.at, group: *groups.get(&e.part)? })
        };
        let line = |g: &Gap| Some(Line { net: g.net, ends: [end(g.ends[0])?, end(g.ends[1])?] });
        let mut lines: Vec<Line> = gaps.iter().filter_map(line).collect();
        let nodes = |l: &Line| l.ends.map(|e| e.node);
        lines.sort_by(|a, b| a.length().total_cmp(&b.length()).then(nodes(a).cmp(&nodes(b))));
        Loose { nets, lines, shown: None }
    }

    /// Whether there is anything to connect at all.
    pub fn has_nets(&self) -> bool {
        !self.nets.is_empty()
    }

    /// All that a net connects.
    pub(crate) fn places_of(&self, net: NetId) -> &[Anchor] {
        self.nets.get(&net).map_or(&[], Vec::as_slice)
    }

    /// How many connections a net still needs.
    pub fn count_of(&self, net: NetId) -> usize {
        self.lines.iter().filter(|l| l.net == net).count()
    }
}

/// How far that is worked out for a board.
#[derive(Default)]
pub(crate) enum Search {
    /// The board has changed since.
    #[default]
    Due,
    Running(Receiver<Loose>),
    Done,
}

/// The connections of what moves, as they are while it does.
#[derive(Default)]
pub(crate) struct Pulls {
    nets: Vec<Pull>,
    /// Nets whose lines are drawn from here and not as the board has them.
    pub touched: HashSet<NetId>,
    pub lines: Vec<[Pt; 2]>,
}

struct Pull {
    /// These have not moved yet.
    moving: Vec<Place>,
    staying: Vec<Place>,
    groups: usize,
    /// What would be needed within each of the two.
    among: [Vec<[usize; 2]>; 2],
}

impl Pulls {
    /// `flipped` if what moves is on the other side now, where only tracks at holes follow it.
    pub fn of(doc: &Document, targets: &[Target], followers: &Followers, flipped: bool) -> Pulls {
        let Some(loose) = &doc.loose else { return Pulls::default() };
        let mut moved: HashMap<NodeId, bool> = HashMap::new();
        let mut nets: HashSet<NetId> = HashSet::new();
        // Tracks that move keep the pads that move with them together.
        let mut has_tracks = false;
        let items = doc.items_of(targets);
        for &i in &items {
            let item = doc.item(i);
            let tied = match item.source {
                Source::Pad { footprint, pad } => {
                    let kind = doc.board.footprints[footprint as usize].pads[pad as usize].kind;
                    followers.tied.contains(&(footprint, pad))
                        && (!flipped || kind == PadKind::ThroughHole)
                }
                Source::Track(_) | Source::Via(_) => {
                    has_tracks = true;
                    !flipped && !followers.is_empty()
                }
                _ => continue,
            };
            moved.insert(doc.node(Target::Item(i)), tied);
            nets.insert(item.net);
        }
        nets.remove(&NetId::NONE);
        let redrawn: HashSet<NodeId> =
            followers.replaced.iter().map(|&i| doc.node(Target::Item(i))).collect();
        let pulls = nets.iter().filter_map(|n| {
            let all = loose.nets.get(n)?.iter().filter(|a| !redrawn.contains(&a.node));
            let mut keys: HashMap<(u32, Option<NodeId>), u32> = HashMap::new();
            let (mut moving, mut staying) = (Vec::new(), Vec::new());
            for a in all {
                // Copper areas flow around parts anew, so what they join stays joined.
                let key = match moved.get(&a.node) {
                    None => (a.group, None),
                    Some(tied) if *tied || a.poured => (a.group, None),
                    Some(_) if has_tracks => (a.group, Some(doc.board.doc.root())),
                    Some(_) => (a.group, Some(a.node)),
                };
                let next = keys.len() as u32;
                let place = (a.at, *keys.entry(key).or_insert(next));
                let list = if moved.contains_key(&a.node) { &mut moving } else { &mut staying };
                list.push(place);
            }
            let pairs = moving.len() * staying.len();
            (keys.len() > 1 && pairs <= MOST_PAIRS).then(|| Pull {
                among: [missing(&moving), missing(&staying)],
                moving,
                staying,
                groups: keys.len(),
            })
        });
        Pulls { nets: pulls.collect(), touched: nets, lines: Vec::new() }
    }

    /// Finds the lines anew. `now` tells where a point that moves is.
    pub fn follow(&mut self, now: impl Fn(Pt) -> Pt + Sync) {
        let lines = |p: &Pull| p.lines(&now);
        self.lines = self.nets.iter().flat_map(lines).collect();
    }
}

impl Pull {
    fn lines(&self, now: impl Fn(Pt) -> Pt) -> Vec<[Pt; 2]> {
        let moving: Vec<Place> = self.moving.iter().map(|&(p, g)| (now(p), g)).collect();
        // The shortest set of lines only has lines that are the shortest between two groups.
        let nearest = |&(a, group): &Place| {
            let mut best: HashMap<u32, (f64, Pt, Pt)> = HashMap::new();
            for &(b, other) in self.staying.iter().filter(|s| s.1 != group) {
                let (x, y) = ((a.x as f64 - b.x as f64), (a.y as f64 - b.y as f64));
                let d = x * x + y * y;
                let to = best.entry(other).or_insert((f64::INFINITY, a, b));
                if d < to.0 {
                    *to = (d, a, b);
                }
            }
            best.into_iter().map(|(other, (d, a, b))| (d, group, other, [a, b])).collect::<Vec<_>>()
        };
        let mut edges: Vec<(f64, u32, u32, [Pt; 2])> =
            moving.par_iter().with_min_len(16).flat_map_iter(nearest).collect();
        for (list, places) in self.among.iter().zip([&moving, &self.staying]) {
            edges.extend(list.iter().map(|ends| {
                let [a, b] = ends.map(|i| places[i]);
                (a.0.distance_sq(b.0) as f64, a.1, b.1, [a.0, b.0])
            }));
        }
        let key = |e: &[Pt; 2]| e.map(|p| (p.x, p.y));
        edges.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(key(&a.3).cmp(&key(&b.3))));
        let mut groups = Groups::new(self.groups);
        let mut out = Vec::new();
        for (_, a, b, line) in edges {
            let (a, b) = (a as usize, b as usize);
            if groups.of(a) != groups.of(b) {
                groups.join(a, b);
                out.push(line);
            }
        }
        out
    }
}

impl App {
    /// Works out in the background what is not connected, whenever the board has changed.
    pub(crate) fn look_for_loose(&mut self) {
        let Some(doc) = self.doc.as_mut().filter(|d| !d.is_schematic()) else { return };
        match &doc.search {
            Search::Done => {}
            Search::Due => {
                let (send, result) = channel();
                let (wake, board) = (self.wake.clone(), doc.board.clone());
                self.compute.pool.spawn(move || {
                    let found = Loose::of(&board);
                    // Before the answer, so that the next change need not copy the board.
                    drop(board);
                    if send.send(found).is_ok() {
                        wake();
                    }
                });
                doc.search = Search::Running(result);
            }
            Search::Running(result) => match result.try_recv() {
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => doc.search = Search::Done,
                Ok(found) => {
                    (doc.loose, doc.search) = (Some(found), Search::Done);
                    self.pull_again();
                    self.pass(0.0);
                }
            },
        }
    }

    /// The lines from what moves, as they are now.
    pub fn pulled(&self) -> &[[Pt; 2]] {
        self.moving.as_ref().map_or(&[], |m| &m.pulls.lines)
    }

    pub fn is_looking_for_loose(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| !d.is_schematic() && !matches!(d.search, Search::Done))
    }

    /// Goes to the next connection that is missing, the shortest first.
    pub(crate) fn next_loose(&mut self) {
        let Some(doc) = &mut self.doc else { return };
        let Some(loose) = &mut doc.loose else { return };
        if loose.lines.is_empty() {
            return self.tell("Everything is connected".to_owned(), false);
        }
        let count = loose.lines.len();
        let next = loose.shown.map_or(0, |i| (i + 1) % count);
        loose.shown = Some(next);
        let line = loose.lines[next];
        let ends = line.ends.map(|e| doc.item_at(e.node));
        let area = || "the copper area".to_owned();
        let name = |t: Option<Target>| t.map_or_else(area, |t| doc.place_name(t));
        let (from, to) = (name(ends[0]), name(ends[1]));
        let (net, length) = (
            doc.net_name(line.net).to_owned(),
            self.unit.length((line.length() / 1e4).round() * 1e4),
        );
        let ends: Vec<Target> = ends.into_iter().flatten().collect();
        let around =
            line.ends.iter().fold(doc.bounds_of(&ends), |area, e| area.union(Rect::of([e.at])));
        self.select(ends);
        match self.in_space() {
            true => self.zoom_to_selection(),
            false => self.zoom_to(around),
        }
        self.loose = true;
        self.tell(format!("{} of {count}: {net} from {from} to {to}, {length}", next + 1), false);
    }

    /// Draws a line for each connection that is missing.
    pub(crate) fn loose_lines(&mut self) {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        let pulls = self.moving.as_ref().filter(|m| !m.copy).map(|m| &m.pulls);
        let mut lines: Vec<([Pt; 2], f32, theme::Color)> = Vec::new();
        if let Some(loose) = doc.loose.as_ref().filter(|_| self.loose) {
            let marked = self.marked(doc);
            let nets = self.focus();
            let fans = self.fanout().is_some_and(Fanout::is_focused);
            let quiet = theme::QUIET.fade(if fans {
                0.15
            } else if marked.is_empty() && nets.is_empty() {
                0.75
            } else {
                0.4
            });
            // A track that is being laid takes the lines from its start along.
            let goals = self.track_goals();
            let is_there = |l: &Line| {
                let is_it = |(net, group, _): &(NetId, u32, _)| {
                    l.net == *net && l.ends.iter().any(|e| e.group == *group)
                };
                !goals.iter().any(is_it)
            };
            let to = goals.iter().filter_map(|g| g.2);
            lines.extend(to.map(|l| (l, 1.25, self.ui.light.fade(0.85))));
            let is_still =
                |l: &&Line| is_there(l) && pulls.is_none_or(|p| !p.touched.contains(&l.net));
            for l in loose.lines.iter().filter(is_still) {
                let bright =
                    nets.contains(&l.net) || l.ends.iter().any(|e| marked.contains(&e.node));
                let (width, color) =
                    if bright { (1.5, self.ui.light.fade(0.9)) } else { (1.0, quiet) };
                lines.push((l.ends.map(|e| e.at), width, color));
            }
        }
        if let Some(p) = pulls {
            lines.extend(p.lines.iter().map(|l| (*l, 1.25, self.ui.light.fade(0.85))));
        }
        self.draw_lines(lines);
    }

    /// Draws lines between places on the board, with their widths on screen.
    pub(crate) fn draw_lines(
        &mut self,
        lines: impl IntoIterator<Item = ([Pt; 2], f32, theme::Color)>,
    ) {
        let k = self.ui.scale;
        let [w, h] = self.camera.size();
        for (ends, width, color) in lines {
            let ends = ends.map(|p| self.camera.to_screen([p.x as f64, p.y as f64]));
            let Some(ends) = clipped(ends, [w, h]) else { continue };
            let [a, b] = ends.map(|p| p.map(|v| v as f32 / k));
            self.ui.line(a, b, width, color);
        }
    }

    /// The pads of the parts that are selected or that the pointer is on.
    fn marked(&self, doc: &Document) -> HashSet<NodeId> {
        let all = doc.selection.iter().chain(&doc.hover);
        let targets: Vec<Target> = all.copied().filter(|t| !matches!(t, Target::Net(_))).collect();
        let items = doc.items_of(&targets).into_iter();
        let ends = items.filter(|&i| {
            matches!(doc.item(i).source, Source::Pad { .. } | Source::Track(_) | Source::Via(_))
        });
        ends.map(|i| doc.node(Target::Item(i))).collect()
    }
}

impl Document {
    /// The ends of the open connection that was gone to, as long as they are selected.
    pub(crate) fn shown_ends(&self) -> Option<[Pt; 2]> {
        let loose = self.loose.as_ref()?;
        let line = loose.lines.get(loose.shown?)?;
        let ends = line.ends.map(|e| self.item_at(e.node));
        let is_shown = |t: &Target| ends.contains(&Some(*t));
        let shown = !self.selection.is_empty() && self.selection.iter().all(is_shown);
        shown.then(|| line.ends.map(|e| e.at))
    }

    /// What was drawn for a pad, track or via.
    pub(crate) fn item_at(&self, node: NodeId) -> Option<Target> {
        let mut items = (0u32..).zip(&self.scene.items);
        let is_it = |(i, item): &(u32, &ecad_scene::Item)| {
            let conducts =
                matches!(item.source, Source::Pad { .. } | Source::Track(_) | Source::Via(_));
            conducts && self.node(Target::Item(*i)) == node
        };
        items.find(is_it).map(|(i, _)| Target::Item(i))
    }

    /// `R1.2` for a pad, or what it is.
    fn place_name(&self, t: Target) -> String {
        let source = match t {
            Target::Item(i) => self.item(i).source,
            _ => return String::new(),
        };
        match (source, footprint_of(source)) {
            (Source::Pad { pad, .. }, Some(f)) => {
                let part = &self.board.footprints[f as usize];
                format!("{}.{}", part.reference(), part.pads[pad as usize].number)
            }
            (Source::Via(_), _) => "a via".to_owned(),
            _ => "a track".to_owned(),
        }
    }
}

/// The part of a line inside a picture of this size, if there is any.
fn clipped(ends: [[f64; 2]; 2], size: [f64; 2]) -> Option<[[f64; 2]; 2]> {
    let [a, b] = ends;
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for i in 0..2 {
        let d = b[i] - a[i];
        let (low, high) = (-a[i], size[i] - a[i]);
        if d == 0.0 {
            if low > 0.0 || high < 0.0 {
                return None;
            }
            continue;
        }
        let (s, t) = (low / d, high / d);
        from = from.max(s.min(t));
        to = to.min(s.max(t));
    }
    let on = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    (from <= to).then(|| [on(from), on(to)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_end_at_the_edge_of_the_picture() {
        let size = [100.0, 50.0];
        assert_eq!(clipped([[10.0, 10.0], [20.0, 30.0]], size), Some([[10.0, 10.0], [20.0, 30.0]]));
        assert_eq!(
            clipped([[-100.0, 20.0], [300.0, 20.0]], size),
            Some([[0.0, 20.0], [100.0, 20.0]])
        );
        assert_eq!(clipped([[-10.0, 0.0], [-10.0, 40.0]], size), None);
        assert_eq!(clipped([[-10.0, 5.0], [5.0, -10.0]], size), None);
    }
}
