//! Changing what is selected: moving it with the pointer, turning, flipping and so on.

use crate::app::{App, Changed, Command};
use crate::aside::Aside;
use crate::camera::Point;
use crate::change::{Editable, middle, nearest};
use crate::clashes::{Clashes, Load, Stand};
use crate::document::{Document, Target};
use crate::facts::Unit;
use crate::follow::{Followers, Way};
use crate::joins::Joints;
use crate::loose::Pulls;
use crate::page_change::{Route, new_names};
use crate::pages::{Owner, PAGE_GRID, What};
use crate::trial::{Attempt, Trial};
use ecad_board::{Board, Edit, EditError};
use ecad_geom::{Angle, Pt, Rect, pt};
use ecad_scene::{Scene, Source, Surface};
use ecad_schematic::EditAll;
use ecad_sexpr::NodeId;
use std::collections::HashSet;
use std::sync::Arc;

/// Seconds that the pointer rests before the nets are looked at.
pub(crate) const REST: f64 = 0.06;

/// A change around a fixed point, made before the move itself.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Step {
    /// In quarter turns, counterclockwise as seen from the front.
    Turn(i32),
    /// Left to right.
    Flip,
    /// Top to bottom.
    Over,
}

impl Step {
    pub fn apply(self, e: &mut Edit, nodes: &[NodeId], about: Pt) -> Result<(), EditError> {
        match self {
            Step::Turn(n) => e.rotate(nodes, about, Angle(90.0 * n as f64)),
            Step::Flip => e.flip(nodes, about),
            Step::Over => {
                e.flip(nodes, about)?;
                e.rotate(nodes, about, Angle(180.0))
            }
        }
    }

    pub fn point(self, p: Pt, about: Pt) -> Pt {
        match self {
            Step::Turn(n) => (p - about).rotated(Angle(90.0 * n as f64)) + about,
            Step::Flip => pt((2 * about.x as i64 - p.x as i64) as i32, p.y),
            Step::Over => pt(p.x, (2 * about.y as i64 - p.y as i64) as i32),
        }
    }

    /// The same for shapes that are only shown.
    fn show(self, scene: &mut Scene, about: Pt, board: &Board) {
        for s in &mut scene.sheets {
            if let (Step::Flip | Step::Over, Surface::Layer(l)) = (self, s.surface) {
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
                    Step::Over => [x, -y],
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
    found: Editable,
    /// What moves as it is: the things themselves and what they carry along.
    nodes: Vec<NodeId>,
    pub targets: HashSet<Target>,
    /// Everything that is not shown in its place meanwhile, in order.
    pub items: Vec<u32>,
    /// Tracks that stay joined to what moves.
    followers: Arc<Followers>,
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
    /// What moves, already turned and flipped but not yet moved. Empty on a schematic.
    pub shapes: Scene,
    /// On a schematic, how it looks with the things where the pointer is.
    pub trial: Option<Trial>,
    /// When its effect on the nets is worked out, unless it changes before.
    look_at: f64,
    route: Route,
    pub pulls: Pulls,
    /// On a board, what would be too close. Set once things have left their place.
    pub clashes: Option<Clashes>,
    /// The router, for parts on a board that take their tracks along.
    pub aside: Option<Aside>,
    /// It is put down, and only waits for the router.
    pub lands: bool,
    /// The router has said something, so what goes along is not among the shapes any more.
    is_led: bool,
    /// What the change is called, if that does not follow from how it moved.
    label: Option<&'static str>,
    pub title: String,
}

impl Moving {
    fn new(doc: &Document, found: Editable, copy: bool, follow: bool) -> Moving {
        let title = match found.targets.as_slice() {
            [one] => doc.brief(*one),
            all => format!("{} things", all.len()),
        };
        if let Some(pages) = &doc.pages {
            let page = pages.design.sheets[pages.sheet].page;
            let names =
                if copy { new_names(&pages.design, page, &found.nodes) } else { Vec::new() };
            // Fields and drawings are joined to nothing.
            let joins =
                |n: &NodeId| !matches!(pages.what(*n), Some(What::Field(..) | What::Drawing(_)));
            let wired = found.nodes.iter().any(joins);
            let nodes = found.nodes.clone();
            let route = Route { nodes, copy, follow, wired, names, ..Route::default() };
            return Moving {
                nodes: Vec::new(),
                items: Vec::new(),
                anchor: pt(0, 0),
                grab: None,
                by: pt(0, 0),
                steps: Vec::new(),
                copy,
                held: false,
                shapes: doc.extract(&[]),
                trial: None,
                look_at: 0.0,
                route,
                pulls: Pulls::default(),
                targets: found.targets.iter().copied().collect(),
                found,
                followers: Arc::default(),
                clashes: None,
                aside: None,
                lands: false,
                is_led: false,
                label: None,
                title,
            };
        }
        let mut items = doc.items_of(&found.targets);
        let followers =
            if follow && !copy { Followers::of(doc, &items) } else { Followers::default() };
        let mut nodes = found.nodes.clone();
        nodes.extend(followers.carried.iter().map(|&i| doc.node(Target::Item(i))));
        let mut targets = found.targets.clone();
        targets.extend(followers.carried.iter().map(|&i| Target::Item(i)));
        items.extend(followers.carried.iter().chain(&followers.replaced));
        items.sort_unstable();
        items.dedup();
        Moving {
            nodes,
            items,
            anchor: pt(0, 0),
            grab: None,
            by: pt(0, 0),
            steps: Vec::new(),
            copy,
            held: false,
            shapes: doc.extract(&targets),
            trial: None,
            look_at: 0.0,
            route: Route::default(),
            pulls: Pulls::of(doc, &targets, &followers, false),
            targets: targets.into_iter().collect(),
            found,
            followers: Arc::new(followers),
            clashes: None,
            aside: None,
            lands: false,
            is_led: false,
            label: None,
            title,
        }
    }

    /// Changes what is shown around the anchor.
    fn step(&mut self, step: Step, doc: &Document) {
        if !doc.is_schematic() {
            step.show(&mut self.shapes, self.anchor, &doc.board);
        }
        self.steps.push(step);
        if step != Step::Turn(1) && step != Step::Turn(-1) {
            self.pull_again(doc);
        }
        self.pull();
    }

    /// Finds out anew what connections go from what moves to what stays.
    fn pull_again(&mut self, doc: &Document) {
        if !doc.is_schematic() && !self.copy {
            let targets: Vec<Target> = self.targets.iter().copied().collect();
            self.pulls = Pulls::of(doc, &targets, &self.followers, self.way().flips());
        }
    }

    /// Brings the lines to what stays up to date.
    fn pull(&mut self) {
        let mut pulls = std::mem::take(&mut self.pulls);
        let way = self.way();
        pulls.follow(|p| way.of(p));
        self.pulls = pulls;
    }

    fn way(&self) -> Way<'_> {
        Way { steps: &self.steps, about: self.anchor, by: self.by }
    }

    pub fn stand(&self) -> Stand {
        Stand { by: self.by, steps: self.steps.clone() }
    }

    pub fn load(&self) -> Load {
        let (nodes, followers) = (self.nodes.clone(), self.followers.clone());
        Load { nodes, followers, about: self.anchor, copy: self.copy }
    }

    /// The place that follows the pointer.
    pub fn held_at(&self) -> Pt {
        self.grab.unwrap_or(self.anchor) + self.by
    }

    /// How far the shapes that are shown are from where they should be.
    pub fn offset(&self) -> Pt {
        if self.trial.is_some() { pt(0, 0) } else { self.by }
    }

    fn route(&self) -> Route {
        let (about, by, steps) = (self.anchor, self.by, self.steps.clone());
        Route { about, by, steps, ..self.route.clone() }
    }

    /// On a schematic, tries out how it looks now.
    fn try_out(&mut self, doc: &Document) -> Result<(), EditError> {
        let Some(pages) = &doc.pages else { return Ok(()) };
        let route = self.route();
        match &mut self.trial {
            Some(t) => t.show(&route)?,
            None => self.trial = Some(Trial::new(pages, &route)?),
        }
        Ok(())
    }

    /// The tracks that follow, as they run now, and those that make way.
    pub fn following(&self) -> Option<Scene> {
        if let Some(shown) = self.aside.as_ref().and_then(Aside::shown) {
            return Some(shown.clone());
        }
        (!self.followers.is_empty()).then(|| self.followers.shapes(&self.way()))
    }

    /// What was asked to move, without what goes along.
    pub fn asked_for(&self) -> &[Target] {
        &self.found.targets
    }

    pub fn anchor(&self) -> Pt {
        self.anchor
    }

    /// Shows the tracks as the router lays them, instead of what simply follows.
    pub fn take_answer(&mut self, doc: &Document) {
        let Some(answer) = self.aside.as_ref().and_then(|a| a.answer.as_ref()) else { return };
        let mut items = doc.items_of(&self.found.targets);
        items.extend(answer.changes().hidden().filter_map(|p| doc.item_of(p)));
        items.sort_unstable();
        items.dedup();
        self.items = items;
        if !self.is_led {
            self.is_led = true;
            self.shapes = doc.extract(&self.found.targets);
            for step in &self.steps {
                step.show(&mut self.shapes, self.anchor, &doc.board);
            }
        }
    }

    pub fn label(&self) -> &'static str {
        match (self.copy, self.by == pt(0, 0)) {
            (true, _) => "Duplicate",
            (false, true) => self.label.unwrap_or("Rotate or flip"),
            (false, false) => "Move",
        }
    }
}

impl App {
    /// What a command is about: the selection, or else what the pointer is on.
    fn subject(&mut self, copy: bool) -> Option<Editable> {
        if self.doc.as_ref()?.selection.is_empty()
            && !self.over_ui()
            && let Some(first) = self.pointer.and_then(|p| self.pick(p).first().copied())
        {
            self.select(vec![first]);
        }
        let doc = self.doc.as_ref()?;
        if let Some(pages) = &doc.pages {
            let found = doc.editable_on_page(&doc.selection, copy);
            let is_sheet = |t: &Target| matches!(*t, Target::Part(p) if matches!(pages.owner(p), Owner::Sheet(_)));
            let problem = match (found.nodes.is_empty(), doc.selection.is_empty()) {
                (_, true) => "Select something first",
                (true, _) => "A net has no place of its own. Select parts or wires instead",
                _ if copy && found.targets.iter().any(is_sheet) => {
                    "Sheets cannot be duplicated yet"
                }
                _ => return Some(found),
            };
            self.tell(problem.to_owned(), false);
            return None;
        }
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
        self.settle_move();
        if self.moving.is_some() || self.refuses() {
            return;
        }
        let Some(found) = self.subject(copy) else { return };
        if !copy
            && self.take_tracks
            && let Some(what) = self.all_copper(&found.targets)
        {
            return self.drag_copper(what, found.targets, held_at);
        }
        self.move_these(found, copy, held_at);
    }

    /// The same without the router.
    pub(crate) fn move_alone(&mut self, held_at: Option<Point>) {
        if let Some(found) = self.subject(false) {
            self.move_these(found, false, held_at);
        }
    }

    fn move_these(&mut self, found: Editable, copy: bool, held_at: Option<Point>) {
        let grab = held_at.or(self.pointer.filter(|_| !self.over_ui()));
        let grab = grab.map(|p| self.board_point(p));
        let Some(doc) = &self.doc else { return };
        let bounds = doc.bounds_of(&found.targets);
        let near = grab.unwrap_or(middle(bounds));
        // What the pointer is on decides, or else the first.
        let body = |t: &Target| match *t {
            Target::Part(f) => doc.body(f),
            _ => doc.bounds_of(&[*t]),
        };
        let lead = found.targets.iter().find(|t| body(t).contains(near));
        let Some(&lead) = lead.or(found.targets.first()) else { return };
        let targets = found.targets.clone();
        let mut moving = Moving::new(doc, found, copy, self.take_tracks);
        moving.anchor = doc.anchor(lead, near);
        // Taken from afar, they jump to the pointer.
        moving.grab = grab.filter(|g| bounds.contains(*g));
        moving.held = held_at.is_some();
        self.select(targets);
        self.hover(None);
        moving.pull();
        if let Some(doc) = &self.doc {
            self.make_way(doc, &mut moving);
        }
        self.moving = Some(moving);
        self.changed = Changed { board: self.changed.board, ..Changed::ALL };
        self.drag = None;
        self.try_out();
    }

    /// Takes over what was found out about the connections of the board.
    pub(crate) fn pull_again(&mut self) {
        if let (Some(m), Some(doc)) = (&mut self.moving, &self.doc) {
            m.pull_again(doc);
            m.pull();
        }
    }

    /// Shows on a schematic how it will look. If that cannot be done, nothing moves.
    fn try_out(&mut self) {
        let (Some(m), Some(doc)) = (&mut self.moving, &self.doc) else { return };
        if !doc.is_schematic() {
            return;
        }
        let tried = m.try_out(doc);
        m.look_at = self.now + REST;
        self.changed.all();
        if let Err(e) = tried {
            self.cancel_move();
            self.tell(format!("This cannot be moved: {e}"), true);
        }
    }

    /// Works out what the move does to the nets once the pointer rests.
    pub(crate) fn look_at_nets(&mut self) {
        if let Some(d) = self.drawing.as_mut().filter(|d| d.look_at <= self.now) {
            if d.look() {
                self.pass(0.0);
            }
            return;
        }
        let Some(m) = self.moving.as_mut().filter(|m| m.look_at <= self.now) else { return };
        let route = m.route();
        if let Some(t) = m.trial.as_mut().filter(|t| t.stale) {
            t.look(&route);
            self.pass(0.0);
        }
    }

    /// Seconds until then.
    pub(crate) fn time_to_look(&self) -> Option<f64> {
        self.trial().filter(|t| t.stale)?;
        let at = self.drawing.as_ref().map(|d| d.look_at);
        let at = at.or(self.moving.as_ref().map(|m| m.look_at))?;
        Some((at - self.now).max(0.0))
    }

    /// Whether tracks stay joined to what moves, from now on.
    pub(crate) fn follow_or_not(&mut self) {
        self.take_tracks = !self.take_tracks;
        // A track goes on alone now, or goes back to the router.
        let copper = self.moving.as_ref().filter(|m| !m.copy);
        let copper = copper.is_some_and(|m| self.all_copper(&m.found.targets).is_some());
        if copper || self.is_dragging_copper() {
            let held = self.drawing.as_ref().is_some_and(|d| d.held);
            let held = held || self.moving.as_ref().is_some_and(|m| m.held);
            self.cancel_move();
            self.drop_tool();
            self.pick_up(false, self.pointer.filter(|_| held));
        }
        if let (Some(m), Some(doc)) = (self.moving.take(), &self.doc) {
            let mut new = Moving::new(doc, m.found, m.copy, self.take_tracks);
            (new.anchor, new.grab, new.by, new.held) = (m.anchor, m.grab, m.by, m.held);
            for step in m.steps {
                new.step(step, doc);
            }
            new.pull();
            self.make_way(doc, &mut new);
            self.moving = Some(new);
            self.changed.all();
            self.try_out();
        }
        let what = if self.on_schematic() { "Wires" } else { "Tracks" };
        let now = if self.take_tracks { "follow what moves" } else { "stay where they are" };
        self.tell(format!("{what} {now}"), false);
    }

    /// Lets what moves follow the pointer.
    pub(crate) fn follow(&mut self, p: Point) {
        let at = self.board_point(p);
        let (step, mods) = (self.snap_step(), self.ui.input.mods);
        let Some(m) = self.moving.as_mut().filter(|m| !m.lands) else { return };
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
        if m.by != by {
            m.by = by;
            m.pull();
            self.changed.hover = true;
            self.try_out();
        }
    }

    /// Moves the selection by a little, in one go.
    pub(crate) fn nudge(&mut self, by: Pt) {
        if self.moving.is_none() {
            let pointer = self.pointer.take();
            self.pick_up(false, None);
            self.pointer = pointer;
        }
        let Some(m) = &mut self.moving else { return };
        m.by = m.by + by;
        m.lands = false;
        m.pull();
        self.try_out();
        self.put_down();
    }

    /// The grid that things are put on: the visible one, but never too coarse to work with.
    pub(crate) fn snap_step(&self) -> f64 {
        if self.on_schematic() {
            return PAGE_GRID;
        }
        let most = if self.unit == Unit::Millimetre { 1e6 } else { 1.27e6 };
        self.grid_step().min(most)
    }

    /// Changes what moves around its anchor.
    fn step_moving(&mut self, step: Step) {
        let (Some(m), Some(doc)) = (&mut self.moving, &self.doc) else { return };
        m.step(step, doc);
        self.changed.selection = true;
        self.changed.hover = true;
        self.try_out();
    }

    /// Drops what moves where it was. Gives `false` if nothing moves.
    pub(crate) fn cancel_move(&mut self) -> bool {
        if self.moving.as_ref().is_some_and(|m| m.lands) {
            self.settle_move();
            return true;
        }
        let Some(m) = self.moving.take() else { return false };
        self.changed.selection = true;
        self.changed.hover = true;
        self.changed.board |= m.trial.is_some();
        self.changed.hidden |= !m.copy;
        true
    }

    /// Puts what moves down.
    pub(crate) fn put_down(&mut self) {
        if self.moving.as_ref().is_some_and(|m| !m.copy && m.by == pt(0, 0) && m.steps.is_empty()) {
            self.cancel_move();
            return;
        }
        if self.moving.as_ref().is_some_and(|m| m.aside.is_some()) {
            return self.begin_landing();
        }
        let Some(m) = self.moving.take() else { return };
        self.put(m);
    }

    pub(crate) fn put(&mut self, m: Moving) {
        let label = m.label();
        if self.on_schematic() {
            let route = m.route();
            return self.commit(label, &route, |new| route.copy.then_some(new));
        }
        let held = if m.copy { Vec::new() } else { self.held(&m.nodes) };
        if let Some(answer) = m.aside.as_ref().and_then(|a| a.at(&m.stand())) {
            self.change(label, |e| {
                // They are numbered as on the board now, so they come first.
                answer.changes().apply(e)?;
                m.way().apply(e, &m.found.nodes)?;
                Ok(None)
            });
            return self.keep_up(label, held);
        }
        self.change(label, |e| {
            m.followers.apply(e, &m.way())?;
            let copies = if m.copy { Some(e.duplicate(&m.nodes)?) } else { None };
            if let Some(copies) = &copies {
                e.number_copies(copies)?;
            }
            m.way().apply(e, copies.as_deref().unwrap_or(&m.nodes))?;
            Ok(copies)
        });
        self.keep_up(label, held);
    }

    /// Makes a change that was tried out, and says what it did to the nets. `chosen` gives what
    /// is selected afterwards, or `None` to keep the selection.
    pub(crate) fn commit(
        &mut self,
        label: &str,
        what: &dyn Attempt,
        chosen: impl FnOnce(Vec<NodeId>) -> Option<Vec<NodeId>>,
    ) {
        let before = self.doc.as_ref().and_then(|d| d.pages.as_ref().map(Joints::of));
        self.change_design(label, |all, page| Ok(chosen(what.make(all, page)?)));
        let now = self.doc.as_ref().and_then(|d| d.pages.as_ref());
        if let (Some(before), Some(now), true) = (before, now, what.is_wired()) {
            let rewired = what.judge(before.compare(&now.design, &now.nets));
            if let Some(words) = rewired.words(true) {
                self.tell(format!("{words}. Ctrl Z takes it back"), true);
            }
        }
    }

    /// Changes the board and shows the outcome.
    pub(crate) fn change(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut Edit) -> Result<Option<Vec<NodeId>>, EditError>,
    ) {
        if self.refuses() {
            return;
        }
        let Some(doc) = &mut self.doc else { return };
        if let Err(e) = doc.change(label, f) {
            self.tell(format!("{label} did not work: {e}"), true);
        }
        self.after_change();
    }

    /// Changes the page that is shown.
    pub(crate) fn change_page(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut ecad_schematic::Edit) -> Result<Option<Vec<NodeId>>, EditError>,
    ) {
        self.change_design(label, |all, page| f(&mut all.page(page)));
    }

    /// The same for changes that need to know the whole design.
    pub(crate) fn change_design(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut EditAll, usize) -> Result<Option<Vec<NodeId>>, EditError>,
    ) {
        if self.refuses() {
            return;
        }
        let Some(doc) = &mut self.doc else { return };
        if let Err(e) = doc.change_design(label, f) {
            self.tell(format!("{label} did not work: {e}"), true);
        }
        self.behind = true;
        self.after_change();
    }

    pub(crate) fn after_change(&mut self) {
        self.drag = None;
        (self.typing, self.menu) = (None, None);
        self.drop_begun();
        self.copper_is_old();
        self.changed.all();
        self.unsettle();
        self.retitle();
    }

    pub(crate) fn turn_or_flip(&mut self, step: Step) {
        // Seen from the back, a turn goes the other way.
        let step = match step {
            Step::Turn(n) if self.camera.flipped() => Step::Turn(-n),
            s => s,
        };
        if let Some(lands) = self.moving.as_ref().map(|m| m.lands) {
            self.step_moving(step);
            // Turned again before it was down.
            return if lands { self.begin_landing() };
        }
        let Some(found) = self.subject(false) else { return };
        let Some(doc) = &self.doc else { return };
        let has_place = |s: Source| {
            let on_page = match (&doc.pages, s) {
                (Some(p), Source::Node(n)) => !matches!(p.what(n), Some(What::Line(_))),
                _ => false,
            };
            on_page || matches!(s, Source::Via(_) | Source::Text(_))
        };
        let about = match *found.targets.as_slice() {
            [t @ Target::Part(p)] if !doc.pages.as_ref().is_some_and(|s| is_sheet(s.owner(p))) => {
                doc.anchor(t, pt(0, 0))
            }
            [t @ Target::Item(i)] if has_place(doc.item(i).source) => doc.anchor(t, pt(0, 0)),
            _ => {
                let body = |t: &Target| match *t {
                    Target::Part(f) => doc.body(f),
                    _ => doc.bounds_of(&[*t]),
                };
                let all = found.targets.iter().fold(Rect::EMPTY, |r, t| r.union(body(t)));
                // Things on the grid stay on it.
                let (at, step) = (middle(all), self.snap_step());
                pt(nearest(at.x as f64, step), nearest(at.y as f64, step))
            }
        };
        let label = match step {
            Step::Flip | Step::Over if doc.is_schematic() => "Mirror",
            Step::Flip | Step::Over => "Flip",
            Step::Turn(_) => "Rotate",
        };
        let mut moving = Moving::new(doc, found, false, self.take_tracks);
        moving.anchor = about;
        moving.label = Some(label);
        self.make_way(doc, &mut moving);
        if moving.aside.is_none() {
            moving.steps.push(step);
            return self.put(moving);
        }
        moving.step(step, doc);
        self.moving = Some(moving);
        self.begin_landing();
    }

    /// Puts the names and values of the selected symbols where nothing is in the way.
    pub(crate) fn place_fields(&mut self) {
        let Some(doc) = &self.doc else { return };
        let Some(pages) = &doc.pages else { return };
        let found = doc.editable_on_page(&doc.selection, true).nodes;
        let is_symbol = |n: &NodeId| pages.page().symbols.iter().any(|s| s.node == *n);
        let nodes: Vec<NodeId> = found.into_iter().filter(is_symbol).collect();
        if nodes.is_empty() {
            return self.tell("Select a part first".to_owned(), false);
        }
        self.change_design("Place names and values", |all, page| {
            ecad_scene::place_fields(all, page, &nodes, true)?;
            Ok(None)
        });
    }

    fn delete_on_page(&mut self) {
        let Some(doc) = &self.doc else { return };
        let mut nodes = doc.wiring(&doc.selection);
        let wires = nodes.len();
        nodes.extend(doc.editable_on_page(&doc.selection, false).nodes);
        if nodes.is_empty() {
            return self.tell("This net has no wires on this sheet".to_owned(), false);
        }
        self.change_page("Delete", |e| {
            e.delete(&nodes)?;
            e.tidy()?;
            Ok(None)
        });
        if wires > 0 {
            self.tell("Deleted the wires of the net. Ctrl Z brings them back".to_owned(), false);
        }
    }

    pub(crate) fn delete(&mut self) {
        let Some(doc) = &self.doc else { return };
        if doc.selection.is_empty() {
            return self.tell("Select something first".to_owned(), false);
        }
        if doc.is_schematic() {
            return self.delete_on_page();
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
        let before = doc.pages.as_ref().map(|p| p.path().to_owned());
        let unsure = doc.filling.is_old() || doc.filling.is_busy();
        let (done, word) = if back { (doc.undo(), "Undone") } else { (doc.redo(), "Done again") };
        match done {
            Some(label) => {
                // The change may have been on another sheet.
                if let Some(before) = before {
                    self.look_at_sheet(&before);
                }
                self.behind |= self.on_schematic();
                self.go_along(&label, back);
                self.places_go_along(&label, back);
                self.after_change();
                self.copper_is_back(unsure);
                self.tell(format!("{word}: {label}"), false);
            }
            None => {
                let none = if back { "Nothing to undo" } else { "Nothing to redo" };
                self.tell(none.to_owned(), false);
            }
        }
    }

    /// How far things have moved so far.
    pub(crate) fn moved_by(&self) -> Option<Pt> {
        self.moving.as_ref().map(|m| m.by)
    }

    /// The shapes that follow the pointer, and how far they are from their place.
    pub fn in_motion(&self) -> Option<(&Scene, Pt)> {
        self.moving.as_ref().map(|m| (&m.shapes, m.by))
    }

    /// What is tried out at the moment.
    pub(crate) fn trial(&self) -> Option<&Trial> {
        match &self.drawing {
            Some(d) => d.trial.as_ref(),
            None => self.moving.as_ref()?.trial.as_ref(),
        }
    }

    /// The page as it would be if what moves were put down now, or what is drawn were done.
    pub fn on_trial(&self) -> Option<&Scene> {
        self.trial().map(|t| &t.scene)
    }

    /// What the change that is tried out would do to the nets, or what is in its way on a board.
    pub fn move_warning(&self) -> Option<String> {
        self.trial().map_or_else(|| self.clash_warning(), |t| t.rewired.words(false))
    }

    /// What is said about the move in the status line.
    pub(crate) fn moving_note(&self) -> Option<String> {
        let m = self.moving.as_ref()?;
        if m.lands {
            return Some(format!("{}   Finding room for the tracks… Esc takes them as they are", m.title));
        }
        let [x, y] = [m.by.x, m.by.y].map(|v| self.unit.place(v as f64));
        let what = if m.copy { "Copy of " } else { "" };
        let on_page = self.on_schematic();
        let tracks = match (self.take_tracks, m.followers.is_empty()) {
            _ if on_page && m.copy => "",
            (true, _) if on_page => "T leaves wires, ",
            (false, _) if on_page => "T takes wires along, ",
            (true, false) => "T leaves tracks, ",
            (false, _) if !m.copy => "T takes tracks along, ",
            _ => "",
        };
        let flips = if on_page { "mirrors" } else { "flips" };
        let [turn, flip] = [Command::Turn, Command::Swap].map(|c| self.keys_for(c));
        let keys = format!("{turn} turns, {flip} {flips}, {tracks}Esc cancels");
        Some(format!("{what}{}   Δ {x}, {y}   {keys}", m.title))
    }
}

fn is_sheet(o: Owner) -> bool {
    matches!(o, Owner::Sheet(_))
}
