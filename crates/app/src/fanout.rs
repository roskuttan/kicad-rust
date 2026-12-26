//! The tool that leads all pads of a chip out at once. What it found lies on the board as a
//! picture until one takes it. The search runs beside the window.

use crate::app::{App, Command, Wake};
use crate::beside::{self, News};
use crate::camera::Point;
use crate::document::{Document, Target};
use crate::drawing::Drawing;
use crate::icons::Icon;
use crate::input::Key;
use crate::lane::{blank_like, draw};
use crate::routing::{Ghost, VIAS, WIDTHS, step};
use crate::theme;
use crate::ui::{Area, Side, Ui, id, text};
use ecad_advice::Advisor;
use ecad_board::{Board, Layer, NetId, PadKind};
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_route::{Escape, Escaped, Idea, Place, Router, Settings, Trouble, What, ideas};
use ecad_rules::{Item, Rules};
use ecad_scene::{Scene, Source};
use ecad_shape::Places;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const LABEL: &str = "Lead pads out";
/// How long the search may take. The largest chips need a few seconds.
const PATIENCE: Duration = Duration::from_secs(30);
/// How long a frame waits for it, so that small chips are there at once.
const WAIT: Duration = Duration::from_millis(4);
/// How far tracks go past the last pads.
const BEYOND: [Nm; 8] =
    [300_000, 500_000, 800_000, 1_000_000, 1_500_000, 2_000_000, 3_000_000, 5_000_000];
/// Parts with fewer pads on their side of the board don't need this.
const LEAST_PADS: usize = 8;
/// So many of their pads have to be open for the panel to offer it.
const LEAST_OPEN: usize = 4;

/// A chip that takes less than this part of the view is shown larger.
const NEAR: f64 = 0.4;

/// The tool in use.
#[derive(Default)]
pub(crate) struct Fanout {
    /// None until a chip is chosen.
    pads: Vec<Place>,
    name: String,
    /// What the user wants to be otherwise than it came out.
    wish: Escape,
    lane: Option<beside::Lane<Escape, Heard, ()>>,
    found: Option<Found>,
}

/// What came out.
struct Found {
    out: Escaped,
    head: Scene,
    says: Vec<String>,
    open: Vec<Trouble>,
    /// What would lead more pads out. None while that is being tried.
    ideas: Option<Vec<Idea>>,
}

enum Heard {
    Found(Box<Found>),
    Ideas(Vec<Idea>),
}

/// What was pressed in the panel.
enum Pressed {
    Close,
    Put,
    Wish(Escape),
    Go(Place),
}

/// Searches for whatever was wished last.
fn work(
    board: &Board,
    pads: &[Place],
    asked: &Receiver<Escape>,
    tell: &mut dyn FnMut(Heard, usize) -> bool,
) {
    let rules = Rules::load(board, &Places::new(board));
    let places = Places::with_rules(board, &rules);
    let advisor = Advisor::new(board, &rules);
    let new = || {
        let mut router = Router::new(rules.on(board, &places), Settings::default());
        router.add_pairs(advisor.intent.pairs());
        router
    };
    let mut blank = blank_like(board);
    let mut count = 0;
    let mut next = None;
    while let Some(first) = next.take().or_else(|| asked.recv().ok()) {
        let all = std::iter::once(first).chain(asked.try_iter());
        let Some(wish) = all.inspect(|_| count += 1).last() else { return };
        let out = new().escape(pads, &wish, PATIENCE);
        let left = out.open().count();
        let found = Found {
            head: draw(&mut blank, out.changes.shown().cloned().collect()),
            says: out.says(board),
            open: out.troubles(board),
            ideas: (left == 0).then(Vec::new),
            out,
        };
        if !tell(Heard::Found(Box::new(found)), count) {
            return;
        }
        next = asked.try_recv().ok();
        if left > 0 && next.is_none() {
            let tried = ideas(new, pads, &wish, left, PATIENCE);
            next = asked.try_recv().ok();
            if next.is_none() && !tell(Heard::Ideas(tried), count) {
                return;
            }
        }
    }
}

impl Fanout {
    pub fn is_due(&self) -> bool {
        let waits = self.lane.as_ref().is_some_and(|l| !l.waiting().is_empty());
        waits || self.found.as_ref().is_some_and(|f| f.ideas.is_none())
    }

    /// Whether what is found counts more now than the rest of the board.
    pub fn is_focused(&self) -> bool {
        self.found.as_ref().is_some_and(|f| !f.out.changes.is_empty())
    }

    fn is_looking(&self) -> bool {
        self.lane.as_ref().is_some_and(|l| !l.waiting().is_empty())
    }

    pub fn ghost(&self) -> Ghost<'_> {
        let head = self.found.as_ref().map(|f| &f.head);
        Ghost { head, pushed: None, hidden: &[], is_ok: true, is_on: head.is_some() }
    }

    fn begin(board: Arc<Board>, pads: Vec<Place>, name: String, wake: Wake) -> Fanout {
        let own = pads.clone();
        let mut lane = beside::Lane::new(wake, move |asked, tell| {
            work(&board, &own, asked, tell);
            None
        });
        lane.ask(Escape::default());
        Fanout { pads, name, lane: Some(lane), ..Fanout::default() }
    }
}

/// All pads of a part that could need a way out.
fn pads_of(board: &Board, part: u32) -> Vec<Place> {
    let pads = (0..).zip(&board.footprints[part as usize].pads);
    let pads = pads.filter(|(_, p)| p.kind != PadKind::Mechanical && p.net != NetId::NONE);
    pads.map(|(i, _)| Place::Pad(part, i)).collect()
}

impl App {
    pub(crate) fn fanout(&self) -> Option<&Fanout> {
        self.drawing.as_ref()?.fanout.as_ref()
    }

    fn fanout_mut(&mut self) -> Option<&mut Fanout> {
        self.drawing.as_mut()?.fanout.as_mut()
    }

    /// Takes up the tool with the chip or the pads that are selected, or puts it away.
    pub(crate) fn take_fanout(&mut self) {
        if self.fanout().is_some() {
            self.drop_tool();
            return;
        }
        let Some(doc) = &self.doc else { return };
        let mut pads = Vec::new();
        for t in &doc.selection {
            match *t {
                Target::Part(p) => pads.extend(pads_of(&doc.board, p)),
                Target::Item(i) => match doc.item(i).source {
                    Source::Pad { footprint, pad } => pads.push(Place::Pad(footprint, pad)),
                    _ => continue,
                },
                Target::Net(_) => {}
            }
        }
        self.select(Vec::new());
        self.hover(None);
        self.drag = None;
        self.panels = true;
        self.drawing = Some(Drawing::fanning(Fanout::default()));
        if !pads.is_empty() {
            self.fan(pads);
        }
    }

    /// Begins to look for ways out for these pads.
    fn fan(&mut self, pads: Vec<Place>) {
        let Some(doc) = &self.doc else { return };
        let mut parts: Vec<u32> = pads.iter().filter_map(part_of).collect();
        parts.dedup();
        let named = |&p: &u32| doc.board.footprints[p as usize].reference().to_owned();
        let names: Vec<String> = parts.iter().map(named).collect();
        let is_whole = parts.iter().map(|&p| pads_of(&doc.board, p).len()).sum::<usize>() == pads.len();
        let name = match (is_whole, pads.len()) {
            (true, _) => names.join(", "),
            (false, 1) => format!("1 pad of {}", names.join(", ")),
            (false, n) => format!("{n} pads of {}", names.join(", ")),
        };
        let at = pads.iter().filter_map(|p| match p.on(&doc.board) {
            Item::Pad(_, pad) => Some(pad.position),
            _ => None,
        });
        let area = Rect::of(at);
        let new = Fanout::begin(doc.board.clone(), pads, name, self.wake.clone());
        if let Some(f) = self.fanout_mut() {
            *f = new;
        }
        // Closer, if one could not tell its tracks apart.
        let [left, top, right, bottom] = self.insets();
        let [w, h] = self.camera.size();
        let room = (w - left - right).min(h - top - bottom);
        let (wide, high) = area.size();
        if wide.max(high) as f64 * self.camera.scale() < room * NEAR {
            self.zoom_to(area);
        }
        self.changed.all();
    }

    /// The chip at a place on the screen.
    fn chip_at(&self, p: Point) -> Option<u32> {
        let doc = self.doc.as_ref()?;
        self.pick(p).into_iter().find_map(|t| match t {
            Target::Part(p) => Some(p),
            Target::Item(i) => match doc.item(i).source {
                Source::Pad { footprint, .. } => Some(footprint),
                _ => None,
            },
            Target::Net(_) => None,
        })
    }

    /// Lights the chip that a click would take.
    pub(crate) fn fan_to(&mut self, p: Point) {
        let chip = self.chip_at(p).map(Target::Part);
        self.hover(chip.filter(|_| self.fanout().is_some_and(|f| f.pads.is_empty())));
    }

    pub(crate) fn fan_down(&mut self, p: Point) {
        let Some(doc) = &self.doc else { return };
        let Some(chip) = self.chip_at(p) else {
            if self.fanout().is_some_and(|f| f.pads.is_empty()) {
                self.tell("Click on a chip".to_owned(), false);
            }
            return;
        };
        let pads = pads_of(&doc.board, chip);
        if self.fanout().is_some_and(|f| f.pads == pads) {
            return;
        }
        if pads.is_empty() {
            let name = doc.board.footprints[chip as usize].reference();
            return self.tell(format!("The pads of {name} are connected to nothing"), false);
        }
        self.hover(None);
        self.fan(pads);
    }

    /// Gives `false` for keys that mean nothing here.
    pub(crate) fn fan_key(&mut self, key: Key) -> bool {
        let (shift, alt) = (self.ui.input.mods.shift, self.ui.input.mods.alt);
        let Some(f) = self.fanout() else { return false };
        let mut wish = f.wish.clone();
        match key {
            Key::Escape => {
                self.drop_tool();
                return true;
            }
            Key::Enter if f.pads.is_empty() => {
                if let Some(p) = self.pointer {
                    self.fan_down(p);
                }
                return true;
            }
            Key::Enter => {
                self.put_fanout();
                return true;
            }
            _ if alt => return false,
            Key::Letter('v') => wish.vias_in_pads = !wish.vias_in_pads,
            Key::Letter('w') => {
                let now = wish.width.or(f.found.as_ref().map(|f| f.out.widths[0]));
                let Some(next) = now.and_then(|now| step(&WIDTHS, now, !shift)) else { return true };
                wish.width = Some(next);
            }
            _ => return false,
        }
        self.wish_fanout(wish);
        true
    }

    /// Looks again with other wishes.
    fn wish_fanout(&mut self, wish: Escape) {
        let Some(f) = self.fanout_mut().filter(|f| f.wish != wish) else { return };
        f.wish = wish.clone();
        if let Some(lane) = &mut f.lane {
            lane.ask(wish);
        }
    }

    /// Takes over what was found.
    pub(crate) fn hear_fanout(&mut self) {
        let until = Instant::now() + WAIT;
        let mut heard = false;
        while let Some(f) = self.fanout_mut() {
            let Some(lane) = &mut f.lane else { break };
            match lane.hear(until) {
                Ok(News::Now(Heard::Found(found), _)) => f.found = Some(*found),
                Ok(News::Now(Heard::Ideas(ideas), _)) => {
                    if let Some(found) = &mut f.found {
                        found.ideas = Some(ideas);
                    }
                }
                Ok(News::Done(..)) | Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    self.drop_tool();
                    self.tell("The search for ways out stopped unexpectedly".to_owned(), true);
                }
            }
            heard = true;
        }
        if heard {
            self.changed.all();
            self.pass(0.0);
        }
    }

    /// Puts what is shown on the board.
    fn put_fanout(&mut self) {
        let Some(f) = self.drawing.as_mut().and_then(|d| d.fanout.as_mut()) else { return };
        if f.is_looking() {
            return self.tell("Still looking for ways out".to_owned(), false);
        }
        let Some(found) = f.found.take() else { return };
        if found.out.changes.is_empty() {
            let words = format!("{}: {}", f.name, found.out.headline());
            f.found = Some(found);
            return self.tell(words, false);
        }
        let words = format!("{}: {}. Shift W routes the rest", f.name, found.out.headline());
        self.drop_tool();
        self.change(LABEL, |e| {
            found.out.changes.apply(e)?;
            Ok(Some(Vec::new()))
        });
        self.tell(words, false);
    }

    /// What the foot says about the tool.
    pub fn fan_note(&self) -> String {
        let Some(f) = self.fanout() else { return String::new() };
        let words = match &f.found {
            _ if f.pads.is_empty() => "Lead pads out   Click on a chip   Esc puts the tool away",
            _ if f.is_looking() => "Looking for a way out for each pad…",
            Some(found) if !found.out.changes.is_empty() => {
                "Enter puts it on the board   W width   V vias in pads   Esc leaves the board as it was"
            }
            _ => "Click on another chip   Esc puts the tool away",
        };
        words.to_owned()
    }

    /// Rings around the pads that have no way out.
    pub(crate) fn fan_mark(&mut self) {
        let Some(doc) = &self.doc else { return };
        let Some(found) = self.fanout().and_then(|f| f.found.as_ref()) else { return };
        let k = self.ui.scale as f64;
        let mut rings = Vec::new();
        for (place, _) in found.open.iter().flat_map(|o| &o.pads) {
            let Item::Pad(_, pad) = place.on(&doc.board) else { continue };
            let [x, y] = self.camera.to_screen([pad.position.x as f64, pad.position.y as f64]);
            let size = pad.stack.on(Layer::F_CU).size;
            let r = (size.x.max(size.y) as f64 * self.camera.scale() / k / 2.0 + 3.0).max(4.0) as f32;
            rings.push(Area::new((x / k) as f32 - r, (y / k) as f32 - r, 2.0 * r, 2.0 * r));
        }
        for ring in rings {
            self.ui.frame(ring, ring.w / 2.0, theme::WARNING.fade(0.15), theme::WARNING);
        }
    }

    /// What came out, why it is so, and what can be chosen.
    pub(crate) fn fanout_panel(&mut self, area: Area) {
        let mut rest = area;
        let (Some(f), Some(doc)) =
            (self.drawing.as_ref().and_then(|d| d.fanout.as_ref()), &self.doc)
        else {
            return;
        };
        let mut pressed = None;
        let head = rest.cut_top(62.0).inset(theme::PADDING, 0.0);
        let kind = Area { y: head.y + 10.0, h: 18.0, ..head };
        self.ui.text(kind, Side::Left, LABEL, text(theme::SMALL, theme::QUIET));
        let title = Area { y: head.y + 29.0, h: 22.0, w: head.w - 28.0, ..head };
        let name = if f.pads.is_empty() { "Which chip?" } else { &f.name };
        self.ui.text(title, Side::Left, name, text(theme::TITLE, theme::TEXT).semibold());
        let close = Area::new(area.right() - 36.0, area.y + 8.0, 28.0, 28.0);
        if self.ui.icon_button("no way out", close, Icon::Close, false) {
            pressed = Some(Pressed::Close);
        }
        let looks_only = self.looks_only();
        let unit = self.unit;
        self.ui.scrolled("ways out", rest, |ui, at| {
            let mut view = View { ui, doc, f, rest: Area { h: f32::MAX, ..at }, pressed: None };
            view.outcome(looks_only);
            view.ideas();
            view.choices(|v| unit.length(f64::from(v)));
            view.open(area);
            view.rest.cut_top(8.0);
            let bottom = view.rest.y - at.y;
            pressed = view.pressed.or(pressed.take());
            bottom
        });
        match pressed {
            None => {}
            Some(Pressed::Close) => drop(self.drop_tool()),
            Some(Pressed::Put) => self.put_fanout(),
            Some(Pressed::Wish(wish)) => self.wish_fanout(wish),
            Some(Pressed::Go(place)) => {
                if let Item::Pad(_, pad) = place.on(&doc.board) {
                    let room = pt(500_000, 500_000);
                    self.zoom_to(Rect::of([pad.position - room, pad.position + room]));
                }
            }
        }
    }

    /// Whether the selection is one chip with so many open pads that this helps.
    pub(crate) fn is_worth_fanning(&self) -> bool {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return false };
        let [Target::Part(part)] = *doc.selection.as_slice() else { return false };
        let is_flat = |p: &&ecad_board::Pad| p.kind == PadKind::Smd && p.net != NetId::NONE;
        let pads = doc.board.footprints[part as usize].pads.iter().filter(is_flat);
        let nodes: HashSet<_> = pads.map(|p| p.node).collect();
        if nodes.len() < LEAST_PADS {
            return false;
        }
        let Some(loose) = &doc.loose else { return false };
        let ends = loose.lines.iter().flat_map(|l| &l.ends).filter(|e| nodes.contains(&e.node));
        ends.take(LEAST_OPEN).count() == LEAST_OPEN
    }

    /// The button that takes the tool up for the chip that is selected.
    pub(crate) fn offer_fanout(&mut self, row: Area) {
        if self.ui.side_button("lead pads out", row, "Lead all pads out") {
            self.run(Command::Fanout);
        }
    }
}

fn part_of(place: &Place) -> Option<u32> {
    match *place {
        Place::Pad(f, _) => Some(f),
        _ => None,
    }
}

/// What the panel shows, from top to bottom.
struct View<'a> {
    ui: &'a mut Ui,
    doc: &'a Document,
    f: &'a Fanout,
    rest: Area,
    pressed: Option<Pressed>,
}

/// The first letter as a sentence begins.
fn sentence(words: &str) -> String {
    let mut all = words.chars();
    all.next().map_or(String::new(), |c| c.to_uppercase().collect::<String>() + all.as_str())
}

impl View<'_> {
    fn words(&mut self, words: &str, size: f32, color: theme::Color) {
        let place = Area { h: 400.0, ..self.rest.inset(theme::PADDING, 0.0) };
        let step = if size > theme::SMALL { 20.0 } else { 18.0 };
        let used = self.ui.paragraph(place, words, step, text(size, color));
        self.rest.cut_top(used + 6.0);
    }

    fn caption(&mut self, words: &str) {
        let row = self.rest.cut_top(26.0).inset(theme::PADDING, 0.0);
        let row = Area { y: row.y + 3.0, ..row };
        self.ui.text(row, Side::Left, words, text(theme::SMALL, theme::QUIET));
    }

    fn outcome(&mut self, looks_only: bool) {
        if self.f.pads.is_empty() {
            return self.words(
                "Click on a chip. Every pad gets a short way out: supplies down to the copper that \
                 fills a layer, signals past the last pads, where the next tracks find them.",
                theme::SMALL,
                theme::QUIET,
            );
        }
        if self.f.is_looking() {
            self.words("Looking for a way out for each pad…", theme::SMALL, theme::QUIET);
        }
        let Some(found) = &self.f.found else { return };
        let color = if found.open.is_empty() { theme::TEXT } else { theme::WARNING };
        self.words(&sentence(&found.out.headline()), theme::BODY, color);
        if !found.out.changes.is_empty() && !looks_only && !self.f.is_looking() {
            let row = self.rest.cut_top(theme::BUTTON).inset(theme::PADDING, 0.0);
            if self.ui.main_button("Put it on the board", row) {
                self.pressed = Some(Pressed::Put);
            }
            self.rest.cut_top(8.0);
        }
        for line in &found.says {
            self.words(&sentence(line), theme::SMALL, theme::QUIET);
        }
    }

    /// What would help the pads without a way out.
    fn ideas(&mut self) {
        let Some(found) = self.f.found.as_ref().filter(|f| !f.open.is_empty()) else { return };
        match &found.ideas {
            None => self.words("Trying what would help…", theme::SMALL, theme::QUIET),
            Some(ideas) if ideas.is_empty() => {
                self.words(&sentence(found.out.last_word()), theme::SMALL, theme::QUIET);
            }
            Some(ideas) => {
                for idea in ideas {
                    self.words(&sentence(&idea.says()), theme::SMALL, theme::TEXT);
                    let label = match idea.what {
                        What::ViasInPads => "Put vias in the pads",
                        What::OwnVia => "Take vias that fit",
                        What::OwnWidth => "Take tracks that fit",
                        What::AllLayers => "Use all layers",
                    };
                    let row = self.rest.cut_top(theme::BUTTON).inset(theme::PADDING, 0.0);
                    if self.ui.side_button(label, row, label) {
                        self.pressed = Some(Pressed::Wish(idea.wish.clone()));
                    }
                    self.rest.cut_top(8.0);
                }
            }
        }
    }

    /// The pads without a way out, and why.
    fn open(&mut self, seen: Area) {
        let open = self.f.found.iter().flat_map(|f| &f.open);
        for open in open {
            self.rest.cut_top(10.0);
            let n = open.pads.len();
            let count = if n == 1 { "1 pad stays".to_owned() } else { format!("{n} pads stay") };
            self.words(&format!("{count} open, as {}. A click goes there.", open.why), theme::SMALL, theme::QUIET);
            for (place, name) in &open.pads {
                let row = self.rest.cut_top(theme::ROW);
                if row.bottom() < seen.y || row.y > seen.bottom() {
                    continue;
                }
                let r = self.ui.sense(id(("open pad", *place)), row);
                if r.hovered {
                    self.ui.fill(row, 0.0, theme::HOVER);
                }
                let row = row.inset(theme::PADDING, 0.0);
                self.ui.text(row, Side::Left, name, text(theme::BODY, theme::TEXT));
                if r.clicked {
                    self.pressed = Some(Pressed::Go(*place));
                }
            }
        }
    }

    fn choices(&mut self, say: impl Fn(Nm) -> String) {
        let Some(found) = &self.f.found else { return };
        let (out, wish) = (&found.out, &self.f.wish);
        let mut new = wish.clone();
        self.rest.cut_top(4.0);
        self.caption("If you want it otherwise");
        let width = wish.width.unwrap_or(out.widths[0]);
        if let Some(to) = self.size("Track width", wish.width.is_some(), &say(width)) {
            new.width = to.map_or(None, |up| step(&WIDTHS, width, up).or(wish.width));
        }
        let via = wish.via.unwrap_or(out.via);
        let bare = say(via.0);
        let bare = bare.split(' ').next().unwrap_or("");
        if let Some(to) = self.size("Via", wish.via.is_some(), &format!("{bare} / {}", say(via.1))) {
            new.via = to.map_or(None, |up| step(&VIAS, via, up).or(wish.via));
        }
        let beyond = wish.beyond.map_or("Auto".to_owned(), &say);
        if let Some(to) = self.size("Past the last pads", wish.beyond.is_some(), &beyond) {
            let now = wish.beyond.unwrap_or(out.pitch * 3 / 2);
            new.beyond = to.map_or(None, |up| step(&BEYOND, now, up).or(wish.beyond));
        }
        let row = self.rest.cut_top(theme::ROW).inset(theme::PADDING, 0.0);
        if self.ui.check("vias in pads", row, "Vias may stand in the pads", wish.vias_in_pads) {
            new.vias_in_pads = !wish.vias_in_pads;
        }
        self.caption("Tracks may run on");
        let used = wish.layers.clone().unwrap_or(out.layers.clone());
        for layer in self.doc.board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()) {
            let row = self.rest.cut_top(theme::ROW).inset(theme::PADDING, 0.0);
            let on = used.contains(&layer);
            let name = self.doc.layer_name(layer).to_owned();
            if self.ui.check(&format!("way out on {name}"), row, &name, on) {
                let mut layers = used.clone();
                match on {
                    true => layers.retain(|l| *l != layer),
                    false => layers.push(layer),
                }
                if !layers.is_empty() {
                    new.layers = Some(layers);
                }
            }
        }
        if wish.layers.is_some() {
            let row = self.rest.cut_top(theme::BUTTON).inset(theme::PADDING, 1.0);
            if self.ui.side_button("own layers", row, "Choose the layers itself") {
                new.layers = None;
            }
        }
        if new != *wish {
            self.pressed = Some(Pressed::Wish(new));
        }
    }

    /// A size with buttons for less and more, and one to go back to what fits.
    fn size(&mut self, label: &str, is_chosen: bool, value: &str) -> Option<Option<bool>> {
        let mut row = self.rest.cut_top(theme::BUTTON).inset(theme::PADDING, 1.0);
        let more = row.cut_right(24.0);
        let mut place = row;
        let used = self.ui.text(place, Side::Left, label, text(theme::BODY, theme::QUIET));
        place.cut_left(used + 10.0);
        let mut out = None;
        let style = text(theme::BODY, theme::TEXT);
        let w = self.ui.width(value, style) + 8.0;
        let value_at = place.cut_right(w);
        let less = place.cut_right(24.0);
        if is_chosen {
            let auto = place.cut_right(40.0);
            if self.ui.button(&format!("{label} way auto"), auto, "Auto", false) {
                out = Some(None);
            }
        }
        self.ui.text(value_at, Side::Center, value, style);
        if self.ui.button(&format!("{label} way less"), less, "−", false) {
            out = Some(Some(false));
        }
        if self.ui.button(&format!("{label} way more"), more, "+", false) {
            out = Some(Some(true));
        }
        out
    }
}

/// For those who test it.
impl App {
    /// The tracks and vias that are shown and not on the board yet.
    pub fn laid_head(&self) -> Option<&Scene> {
        self.ghost()?.head
    }

    /// Where the pads without a way out are.
    pub fn fan_open(&self) -> Vec<Pt> {
        let Some((f, doc)) = self.fanout().zip(self.doc.as_ref()) else { return Vec::new() };
        let pads = f.found.iter().flat_map(|f| &f.open).flat_map(|o| &o.pads);
        let at = |(p, _): &(Place, String)| match p.on(&doc.board) {
            Item::Pad(_, pad) => Some(pad.position),
            _ => None,
        };
        pads.filter_map(at).collect()
    }
}
