//! Changing what is selected: moving it with the pointer, turning, flipping and so on.

use crate::app::App;
use crate::camera::Point;
use crate::change::{Editable, middle};
use crate::document::{Document, Target, footprint_of};
use crate::facts::Unit;
use crate::theme;
use ecad_board::{Board, Edit, EditError, NetId};
use ecad_geom::{Angle, Pt, Rect, pt, round};
use ecad_scene::{Scene, Source, Surface};
use ecad_sexpr::NodeId;
use std::collections::{HashMap, HashSet};

/// Pairs of points looked at for one line to the nearest thing on a net.
const MOST_PAIRS: usize = 200_000;
const MOST_WIRES: usize = 400;

/// A change around a fixed point, made before the move itself.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Step {
    /// In quarter turns, counterclockwise as seen from the front.
    Turn(i32),
    Flip,
}

impl Step {
    fn apply(self, e: &mut Edit, nodes: &[NodeId], about: Pt) -> Result<(), EditError> {
        match self {
            Step::Turn(n) => e.rotate(nodes, about, Angle(90.0 * n as f64)),
            Step::Flip => e.flip(nodes, about),
        }
    }

    fn point(self, p: Pt, about: Pt) -> Pt {
        match self {
            Step::Turn(n) => (p - about).rotated(Angle(90.0 * n as f64)) + about,
            Step::Flip => pt((2 * about.x as i64 - p.x as i64) as i32, p.y),
        }
    }

    /// The same for shapes that are only shown.
    fn show(self, scene: &mut Scene, about: Pt, board: &Board) {
        for s in &mut scene.sheets {
            if let (Step::Flip, Surface::Layer(l)) = (self, s.surface) {
                s.surface = Surface::Layer(board.opposite(l));
            }
            for b in &mut s.bars {
                let c = self.point(pt(b.center[0], b.center[1]), about);
                b.center = [c.x, c.y];
                let [x, y] = b.along;
                b.along = match self {
                    Step::Turn(n) => match n.rem_euclid(4) {
                        0 => [x, y],
                        1 => [y, -x],
                        2 => [-x, -y],
                        _ => [-y, x],
                    },
                    Step::Flip => [-x, y],
                };
            }
            for v in &mut s.vertices {
                let p = self.point(pt(v.at[0], v.at[1]), about);
                v.at = [p.x, p.y];
            }
        }
    }
}

/// Things that follow the pointer. The board itself only changes once they are put down.
pub(crate) struct Moving {
    nodes: Vec<NodeId>,
    pub targets: HashSet<Target>,
    pub items: Vec<u32>,
    /// The point that is kept on the grid, and that they are turned around.
    anchor: Pt,
    /// Where the pointer took hold. `None` until it is over the board.
    grab: Option<Pt>,
    pub by: Pt,
    pub steps: Vec<Step>,
    /// The things stay, and copies of them move.
    pub copy: bool,
    /// The mouse button is down, and letting go puts them down.
    pub held: bool,
    /// What moves, already turned and flipped but not yet moved.
    pub shapes: Scene,
    wires: Vec<Wire>,
    pub title: String,
}

/// A net that joins what moves to what stays.
struct Wire {
    moving: Vec<Pt>,
    staying: Vec<Pt>,
}

impl App {
    /// What a command is about: the selection, or else what the pointer is on.
    fn subject(&mut self) -> Option<Editable> {
        if self.doc.as_ref()?.selection.is_empty()
            && !self.over_ui()
            && let Some(first) = self.pointer.and_then(|p| self.pick(p).first().copied())
        {
            self.select(vec![first]);
        }
        let doc = self.doc.as_ref()?;
        let found = doc.editable(&doc.selection, false);
        let problem = match (found.locked, doc.selection.is_empty()) {
            (0, _) if !found.nodes.is_empty() => return Some(found),
            (0, true) => "Select something first",
            (0, false) => "A net has no place of its own. Select parts or tracks instead",
            (1, _) if found.nodes.is_empty() => "This is locked. Press L to unlock it",
            (_, _) if found.nodes.is_empty() => "These are locked. Press L to unlock them",
            _ => "Locked things stay as they are",
        };
        self.tell(problem.to_owned(), false);
        (!found.nodes.is_empty()).then_some(found)
    }

    /// Makes the selection, or copies of it, follow the pointer.
    pub(crate) fn pick_up(&mut self, copy: bool, held_at: Option<Point>) {
        if self.moving.is_some() {
            return;
        }
        let Some(found) = self.subject() else { return };
        let grab = held_at.or(self.pointer.filter(|_| !self.over_ui()));
        let grab = grab.map(|p| self.board_point(p));
        let Some(doc) = &self.doc else { return };
        let items = doc.items_of(&found.targets);
        let bounds = doc.bounds_of(&found.targets);
        let near = grab.unwrap_or(middle(bounds));
        // What the pointer is on decides, or else the first.
        let body = |t: &Target| match *t {
            Target::Footprint(f) => doc.body(f),
            _ => doc.bounds_of(&[*t]),
        };
        let lead = found.targets.iter().find(|t| body(t).contains(near));
        let Some(&lead) = lead.or(found.targets.first()) else { return };
        let title = match found.targets.as_slice() {
            [one] => doc.brief(*one),
            all => format!("{} things", all.len()),
        };
        let moving = Moving {
            anchor: doc.anchor(lead, near),
            // Taken from afar, they jump to the pointer.
            grab: grab.filter(|g| bounds.contains(*g)),
            by: pt(0, 0),
            steps: Vec::new(),
            copy,
            held: held_at.is_some(),
            shapes: doc.extract(&found.targets),
            wires: wires(doc, &found.targets),
            targets: found.targets.iter().copied().collect(),
            items,
            nodes: found.nodes,
            title,
        };
        self.select(found.targets);
        self.moving = Some(moving);
        self.changed.selection = true;
        self.changed.board |= !copy;
        self.drag = None;
        self.hover(None);
    }

    /// Lets what moves follow the pointer.
    pub(crate) fn follow(&mut self, p: Point) {
        let at = self.board_point(p);
        let (step, mods) = (self.snap_step(), self.ui.input.mods);
        let Some(m) = &mut self.moving else { return };
        let grab = *m.grab.get_or_insert(m.anchor);
        let mut by = at - grab;
        if mods.shift {
            // Along one axis only.
            if by.x.abs() >= by.y.abs() { by.y = 0 } else { by.x = 0 }
        }
        if !mods.alt {
            let snap = |anchor: i32, by: i32| {
                if by == 0 { 0 } else { nearest(anchor as f64 + by as f64, step) - anchor }
            };
            by = pt(snap(m.anchor.x, by.x), snap(m.anchor.y, by.y));
        }
        m.by = by;
    }

    /// The grid that things are put on: the visible one, but never too coarse to work with.
    fn snap_step(&self) -> f64 {
        let most = if self.unit == Unit::Millimetre { 1e6 } else { 1.27e6 };
        self.grid_step().min(most)
    }

    /// Changes what moves around its anchor.
    fn step_moving(&mut self, step: Step) {
        let (Some(m), Some(doc)) = (&mut self.moving, &self.doc) else { return };
        step.show(&mut m.shapes, m.anchor, &doc.board);
        for p in m.wires.iter_mut().flat_map(|w| &mut w.moving) {
            *p = step.point(*p, m.anchor);
        }
        m.steps.push(step);
        self.changed.selection = true;
    }

    /// Drops what moves where it was. Gives `false` if nothing moves.
    pub(crate) fn cancel_move(&mut self) -> bool {
        let Some(m) = self.moving.take() else { return false };
        self.changed.selection = true;
        self.changed.board |= !m.copy;
        true
    }

    /// Puts what moves down.
    pub(crate) fn put_down(&mut self) {
        if self.moving.as_ref().is_some_and(|m| !m.copy && m.by == pt(0, 0) && m.steps.is_empty()) {
            self.cancel_move();
            return;
        }
        let Some(m) = self.moving.take() else { return };
        let label = match (m.copy, m.by == pt(0, 0)) {
            (true, _) => "Duplicate",
            (false, true) => "Rotate or flip",
            (false, false) => "Move",
        };
        self.change(label, |e| {
            let copies = if m.copy { Some(e.duplicate(&m.nodes)?) } else { None };
            let nodes = copies.as_deref().unwrap_or(&m.nodes);
            for step in &m.steps {
                step.apply(e, nodes, m.anchor)?;
            }
            if m.by != pt(0, 0) {
                e.translate(nodes, m.by)?;
            }
            Ok(copies)
        });
    }

    /// Changes the board and shows the outcome.
    fn change(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut Edit) -> Result<Option<Vec<NodeId>>, EditError>,
    ) {
        let Some(doc) = &mut self.doc else { return };
        if let Err(e) = doc.change(label, f) {
            self.tell(format!("{label} did not work: {e}"), true);
        }
        self.after_change();
    }

    pub(crate) fn after_change(&mut self) {
        self.drag = None;
        self.changed.all();
        self.retitle();
    }

    pub(crate) fn turn_or_flip(&mut self, step: Step) {
        // Seen from the back, a turn goes the other way.
        let step = match step {
            Step::Turn(n) if self.camera.flipped() => Step::Turn(-n),
            s => s,
        };
        if self.moving.is_some() {
            return self.step_moving(step);
        }
        let Some(found) = self.subject() else { return };
        let Some(doc) = &self.doc else { return };
        let about = match *found.targets.as_slice() {
            [t @ Target::Footprint(_)] => doc.anchor(t, pt(0, 0)),
            [t @ Target::Item(i)]
                if matches!(doc.item(i).source, Source::Via(_) | Source::Text(_)) =>
            {
                doc.anchor(t, pt(0, 0))
            }
            _ => {
                let body = |t: &Target| match *t {
                    Target::Footprint(f) => doc.body(f),
                    _ => doc.bounds_of(&[*t]),
                };
                let all = found.targets.iter().fold(Rect::EMPTY, |r, t| r.union(body(t)));
                // Things on the grid stay on it.
                let (at, step) = (middle(all), self.snap_step());
                pt(nearest(at.x as f64, step), nearest(at.y as f64, step))
            }
        };
        let label = if step == Step::Flip { "Flip" } else { "Rotate" };
        self.change(label, |e| step.apply(e, &found.nodes, about).map(|()| None));
    }

    pub(crate) fn delete(&mut self) {
        let Some(doc) = &self.doc else { return };
        if doc.selection.is_empty() {
            return self.tell("Select something first".to_owned(), false);
        }
        let found = doc.editable(&doc.selection, false);
        let mut nodes = doc.routes(&doc.selection);
        let routes = nodes.len();
        nodes.extend(found.nodes);
        if nodes.is_empty() {
            let why = if found.locked > 0 {
                "This is locked. Press L to unlock it"
            } else {
                "This net has no tracks to delete"
            };
            return self.tell(why.to_owned(), false);
        }
        self.change("Delete", |e| e.delete(&nodes).map(|()| None));
        if routes > 0 {
            let s = if routes == 1 { "track or via" } else { "tracks and vias" };
            self.tell(format!("Deleted {routes} {s}. Ctrl Z brings them back"), false);
        } else if found.locked > 0 {
            self.tell("Locked things stay as they are".to_owned(), false);
        }
    }

    pub(crate) fn lock_or_unlock(&mut self) {
        let Some(doc) = &self.doc else { return };
        let found = doc.editable(&doc.selection, true);
        if found.nodes.is_empty() {
            return self.tell("Select parts or tracks first".to_owned(), false);
        }
        let lock = !found.targets.iter().all(|t| doc.is_locked(*t));
        let label = if lock { "Lock" } else { "Unlock" };
        self.change(label, |e| {
            for &n in &found.nodes {
                e.set_locked(n, lock)?;
            }
            Ok(None)
        });
        self.tell(if lock { "Locked" } else { "Unlocked" }.to_owned(), false);
    }

    pub(crate) fn undo_or_redo(&mut self, back: bool) {
        let Some(doc) = &mut self.doc else { return };
        let (done, word) = if back { (doc.undo(), "Undone") } else { (doc.redo(), "Done again") };
        match done {
            Some(label) => {
                self.after_change();
                self.tell(format!("{word}: {label}"), false);
            }
            None => {
                let none = if back { "Nothing to undo" } else { "Nothing to redo" };
                self.tell(none.to_owned(), false);
            }
        }
    }

    /// Lines from what moves to the nearest place where each net goes on.
    pub(crate) fn wires(&mut self) {
        let Some(m) = &self.moving else { return };
        if m.copy {
            return;
        }
        let k = self.ui.scale;
        let mut lines = Vec::new();
        for w in &m.wires {
            let pairs =
                w.moving.iter().flat_map(|a| w.staying.iter().map(move |b| (*a + m.by, *b)));
            let Some((a, b)) = pairs.min_by_key(|(a, b)| a.distance_sq(*b)) else { continue };
            let on = |p: Pt| self.camera.to_screen([p.x as f64, p.y as f64]).map(|v| v as f32 / k);
            lines.push((on(a), on(b)));
        }
        for (a, b) in lines {
            self.ui.line(a, b, 1.25, theme::ACCENT.fade(0.85));
        }
    }

    /// The shapes that follow the pointer, and how far they are from their place.
    pub fn in_motion(&self) -> Option<(&Scene, Pt)> {
        self.moving.as_ref().map(|m| (&m.shapes, m.by))
    }

    /// What is said about the move in the status line.
    pub(crate) fn moving_note(&self) -> Option<String> {
        let m = self.moving.as_ref()?;
        let [x, y] = [m.by.x, m.by.y].map(|v| self.unit.place(v as f64));
        let what = if m.copy { "Copy of " } else { "" };
        Some(format!("{what}{}   Δ {x}, {y}   R turns, F flips, Esc cancels", m.title))
    }
}

fn nearest(v: f64, step: f64) -> i32 {
    round((v / step).round() * step)
}

/// The nets that lead from what moves to what stays. Those with a zone are joined by it anyway.
fn wires(doc: &Document, targets: &[Target]) -> Vec<Wire> {
    let b = &doc.board;
    let moved: HashSet<Target> = targets.iter().copied().collect();
    let poured: HashSet<NetId> = b.zones.iter().map(|z| z.net).collect();
    let mut nets: HashMap<NetId, Vec<Pt>> = HashMap::new();
    for t in targets {
        let Target::Footprint(f) = *t else { continue };
        for p in &b.footprints[f as usize].pads {
            if p.net != NetId::NONE && !poured.contains(&p.net) {
                nets.entry(p.net).or_default().push(p.position);
            }
        }
    }
    if nets.len() > MOST_WIRES {
        return Vec::new();
    }
    let wire = |(net, moving): (NetId, Vec<Pt>)| {
        let mut staying = Vec::new();
        for &i in doc.net_items(net) {
            let source = doc.item(i).source;
            let whole = footprint_of(source).map_or(Target::Item(i), Target::Footprint);
            if moved.contains(&whole) {
                continue;
            }
            match source {
                Source::Pad { footprint, pad } => {
                    staying.push(b.footprints[footprint as usize].pads[pad as usize].position);
                }
                Source::Track(t) => {
                    let t = &b.tracks[t as usize];
                    staying.extend([t.start, t.end]);
                }
                Source::Via(v) => staying.push(b.vias[v as usize].position),
                _ => {}
            }
        }
        (!staying.is_empty() && moving.len() * staying.len() <= MOST_PAIRS)
            .then_some(Wire { moving, staying })
    };
    nets.into_iter().filter_map(wire).collect()
}
