//! Finished boards side by side, all at the same scale: the one there is, and smaller, cheaper and
//! cooler ones, which are made in the background. Taking one is a single change: with it go finer
//! rules, and smaller packages in the schematic, and one undo brings all of that back.

use crate::app::{App, Command};
use crate::document::Document;
use crate::input::Key;
use crate::mini::Mini;
use crate::theme;
use crate::ui::{Area, Side, TextStyle, Ui, id, text};
use crate::whole::{Outcome, facts as in_words};
use ecad_board::{Beside, Board};
use ecad_finish::{Aim, Allowed, Ask, Doubt, Facts, Layout, Swap, aims, is_open, layouts};
use ecad_library::Libraries;
use ecad_outline::Kind;
use ecad_schematic::{Audience, Design};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

/// What the change is called.
const LABEL: &str = "Take another board";
/// Around the boards and between them.
const GAP: f32 = 28.0;
/// A board with its words is at least so wide.
const LEAST: f32 = 148.0;
/// For the words below a board.
const WORDS: f32 = 66.0;
/// Around a board in its field.
const AROUND: f32 = 14.0;
const STEP: f32 = 18.0;
const BODY: TextStyle = text(theme::BODY, theme::TEXT);
const QUIET: TextStyle = text(theme::SMALL, theme::QUIET);

/// One of the boards.
struct One {
    board: Arc<Board>,
    /// The files next to it are only there while boards are made.
    beside: Beside,
    mini: Option<Mini>,
    facts: Facts,
    doubts: Vec<Doubt>,
    uses: Allowed,
    why: Vec<String>,
    extras: Vec<String>,
    swaps: Vec<Swap>,
}

struct Running {
    watch: Arc<ecad_compute::Watch>,
    since: Instant,
    /// Each board as soon as it is done, and at the end why there are no more.
    found: Receiver<Result<One, Option<String>>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.watch.stop();
    }
}

/// The boards to choose from.
pub(crate) struct Compared {
    /// The board that all are compared with was this version, and the schematic this one.
    version: usize,
    pages: usize,
    /// The schematic that the boards are made of.
    design: Arc<Design>,
    /// The first is the board that was there before.
    all: Vec<One>,
    picked: usize,
    /// Somebody picked it, so it stays.
    is_picked: bool,
    /// The one that was taken, and whether it is on the board: an undo takes it off.
    taken: Option<usize>,
    is_on: bool,
    is_shown: bool,
    /// What may be given up, and what the search was allowed to.
    allowed: Allowed,
    asked: Allowed,
    /// The cheap and the cool one are known.
    has_others: bool,
    running: Option<Running>,
    /// What there is to say about all of them.
    notes: Vec<String>,
}

/// Smaller packages that came to the schematic with a version of the board.
pub(crate) struct Along {
    version: usize,
    swaps: Vec<Swap>,
}

impl Compared {
    /// The one that is on the board now, if none of us changed it.
    fn on_board(&self, version: usize) -> Option<usize> {
        match self.is_on {
            true => self.taken.filter(|_| version == self.version + 1),
            false => (version == self.version).then_some(0),
        }
    }

    /// Those that give up nothing that shall stay, from the largest to the smallest, and what each is
    /// the best at.
    fn seen(&self) -> Vec<(usize, Vec<Aim>)> {
        let fits = |(i, o): &(usize, &One)| *i == 0 || is_within(o.uses, self.allowed);
        let seen: Vec<_> = self.all.iter().enumerate().filter(fits).collect();
        let aims = aims(&seen.iter().map(|s| &s.1.facts).collect::<Vec<_>>());
        let mut seen: Vec<_> = seen.iter().map(|s| s.0).zip(aims).collect();
        seen.sort_by(|a, b| self.all[b.0].facts.area.total_cmp(&self.all[a.0].facts.area));
        seen
    }

    /// Goes to the next larger or smaller one.
    fn step(&mut self, by: isize) {
        let seen = self.seen();
        let now = seen.iter().position(|s| s.0 == self.picked).unwrap_or(0);
        let next = now.saturating_add_signed(by).min(seen.len().saturating_sub(1));
        self.picked = seen.get(next).map_or(0, |s| s.0);
        self.is_picked = true;
    }

    fn take_in(&mut self, new: One) {
        let is_small = new.facts.area < self.all[0].facts.area;
        // Another search finds some of them again.
        match self.all.iter().skip(1).position(|o| o.why == new.why) {
            Some(i) if self.taken != Some(i + 1) => self.all[i + 1] = new,
            _ => self.all.push(new),
        }
        if !self.is_picked {
            self.picked = self.seen().last().map_or(0, |s| s.0);
        }
        self.has_others |= is_small;
    }
}

fn is_within(uses: Allowed, allowed: Allowed) -> bool {
    (allowed.small_parts || !uses.small_parts)
        && (allowed.both_sides || !uses.both_sides)
        && (allowed.fine || !uses.fine)
        && (allowed.layers || !uses.layers)
}

/// A size in millimetres or inches.
fn size(f: &Facts, unit: crate::facts::Unit) -> String {
    let nm = f.size.map(|mm| (mm * 10.0).round() as i32 * 100_000);
    unit.size_of(nm[0], nm[1])
}

/// How much smaller or larger a board is than another one.
fn share(f: &Facts, than: &Facts) -> Option<String> {
    let part = f.area / than.area.max(1e-9) - 1.0;
    let what = if part < 0.0 { "smaller" } else { "larger" };
    (part.abs() >= 0.01).then(|| format!("{:.0} % {what}", 100.0 * part.abs()))
}

fn title(is_first: bool, aims: &[Aim]) -> String {
    let first = is_first.then_some("Yours");
    let words = aims.iter().filter_map(|a| match a {
        Aim::Usual => None,
        Aim::Smallest => Some("smallest"),
        Aim::Cheapest => Some("cheapest"),
        Aim::Coolest => Some("coolest"),
    });
    let all = first.into_iter().chain(words).collect::<Vec<_>>().join(", ");
    let mut letters = all.chars();
    letters.next().map_or(String::new(), |c| c.to_uppercase().chain(letters).collect())
}

/// The settings and rules that a board goes by.
fn rules_beside(board: &Board) -> Beside {
    if board.beside.settings.is_some() {
        return board.beside.clone();
    }
    let rules = std::fs::read_to_string(board.path.with_extension("kicad_dru"));
    Beside {
        settings: Some(ecad_finish::sizes_beside(board).into()),
        rules: Some(rules.unwrap_or_default().into()),
    }
}

fn one(l: &Layout) -> One {
    One {
        beside: rules_beside(&l.built.board),
        mini: Mini::of_board(&l.built.board),
        board: Arc::new(l.built.board.clone()),
        facts: l.facts.clone(),
        doubts: l.built.doubts.clone(),
        uses: l.uses,
        why: l.why.clone(),
        extras: l.extras.clone(),
        swaps: l.built.swaps.clone(),
    }
}

/// How large one millimetre is drawn, so that all boards with their words fit into a room, and the
/// field of each.
fn fields(sizes: &[[f64; 2]], room: Area) -> (f32, Vec<Area>) {
    let lay = |k: f32| {
        let (mut all, mut rows): (Vec<Area>, Vec<(usize, f32, f32)>) = Default::default();
        let (mut x, mut tall, mut from) = (0.0, 0.0f32, 0);
        for (i, [w, h]) in sizes.iter().enumerate() {
            let w = (*w as f32 * k + 2.0 * AROUND).max(LEAST);
            if x > 0.0 && x + w > room.w {
                rows.push((from, x - GAP, tall));
                (x, tall, from) = (0.0, 0.0, i);
            }
            all.push(Area::new(x, 0.0, w, 0.0));
            x += w + GAP;
            tall = tall.max(*h as f32 * k + 2.0 * AROUND + WORDS);
        }
        rows.push((from, x - GAP, tall));
        let height = rows.iter().map(|r| r.2 + GAP).sum::<f32>() - GAP;
        let wide = rows.iter().map(|r| r.1).fold(0.0, f32::max);
        let mut y = room.y + (room.h - height).max(0.0) / 2.0;
        for (n, &(from, w, h)) in rows.iter().enumerate() {
            let to = rows.get(n + 1).map_or(all.len(), |r| r.0);
            for a in &mut all[from..to] {
                *a = Area::new(room.x + (room.w - w) / 2.0 + a.x, y, a.w, h);
            }
            y += h + GAP;
        }
        (height <= room.h && wide <= room.w, all)
    };
    let (mut low, mut high) = (0.0, 40.0);
    for _ in 0..24 {
        let k = (low + high) / 2.0;
        if lay(k).0 { low = k } else { high = k }
    }
    (low, lay(low).1)
}

impl App {
    /// Shows the boards to choose from, and begins to make them if that was not done yet.
    pub(crate) fn compare(&mut self) {
        if let Some(c) = &mut self.compared {
            c.is_shown = !c.is_shown || self.doc.as_ref().is_some_and(Document::is_schematic);
            if c.is_shown {
                self.show_boards();
            }
            return;
        }
        if self.refuses() || self.whole_is_in_the_way() {
            return;
        }
        if let Some(loading) = &mut self.loading_other {
            loading.then = Some(Command::Compare);
            return;
        }
        let pages = self.halves().find_map(|d| Some((d.versions.now(), d.pages.as_ref()?)));
        let Some((pages, design)) = pages.map(|(v, p)| (v, p.design.clone())) else {
            return self.tell("There is no schematic next to this board".to_owned(), false);
        };
        let doc = self.halves().find(|d| !d.is_schematic());
        let Some(doc) = doc.filter(|d| !is_open(&d.board)) else {
            let keys = self.keys_for(Command::Whole);
            return self.tell(format!("First there has to be a board. {keys} makes it"), false);
        };
        let kind = ecad_outline::find(&doc.board).map(|f| f.form.map(|f| f.kind()));
        let mut notes = Vec::new();
        if !matches!(kind, None | Some(Some(Kind::Rectangle | Kind::Circle))) {
            notes.push("The others are rectangles. Yours has a shape of its own.".to_owned());
        }
        let first = One {
            board: doc.board.clone(),
            beside: Beside::default(),
            mini: Mini::of_board(&doc.board),
            facts: Facts::default(),
            doubts: Vec::new(),
            uses: Allowed::NONE,
            why: Vec::new(),
            extras: Vec::new(),
            swaps: Vec::new(),
        };
        self.compared = Some(Compared {
            version: doc.versions.now(),
            pages,
            design: Arc::new(design),
            all: vec![first],
            picked: 0,
            is_picked: false,
            taken: None,
            is_on: false,
            is_shown: true,
            allowed: Allowed::ALL,
            asked: Allowed::ALL,
            has_others: false,
            running: None,
            notes,
        });
        self.search_boards();
        self.show_boards();
    }

    /// Makes room for them.
    fn show_boards(&mut self) {
        self.cancel_move();
        self.select(Vec::new());
        self.leave_space();
        if self.on_schematic() {
            self.switch();
        }
        self.panels = true;
        self.notice = None;
    }

    /// Begins to make boards in the background, with what may be given up now.
    fn search_boards(&mut self) {
        let Some(c) = &mut self.compared else { return };
        let design = c.design.clone();
        let Some(project) = design.pages.first().map(|p| p.0.clone()) else { return };
        let own = c.all[0].board.clone();
        let only_smaller = c.has_others;
        let allowed = c.allowed;
        c.asked = allowed;
        let watch = Arc::new(ecad_compute::Watch::default());
        let (send, found) = channel();
        c.running = Some(Running { watch: watch.clone(), since: Instant::now(), found });
        let (compute, wake) = (self.compute.clone(), self.wake.clone());
        // Its own thread, as the work itself spreads over the pool.
        std::thread::spawn(move || {
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let n = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("ecad-boards-{}-{n}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            // The board is to be free for changes meanwhile.
            let own = Board::clone(&own);
            let libraries = Libraries::for_project(project.parent().unwrap_or(Path::new("")));
            let found = ecad_outline::find(&own).and_then(|f| f.form);
            let form = match found.map(|f| f.kind()) {
                Some(Kind::Circle) => ecad_arrange::Form::Round,
                _ => ecad_arrange::Form::default(),
            };
            let ask = Ask { form, allowed, begin: Some(&own), only_smaller };
            let mut made = |l: &Layout| {
                // Nobody listens any more if the search was given up.
                if send.send(Ok(one(l))).is_ok() {
                    wake();
                }
            };
            let all =
                layouts(&design, &project, &folder, &libraries, ask, &compute, &watch, &mut made);
            let _ = std::fs::remove_dir_all(&folder);
            if send.send(Err(all.err().map(|e| e.to_string()))).is_ok() {
                wake();
            }
        });
    }

    /// Whether the boards to choose from are what one sees.
    pub fn is_comparing(&self) -> bool {
        self.compared.as_ref().is_some_and(|c| c.is_shown)
            && !self.on_schematic()
            && !self.in_space()
    }

    /// Whether more boards are being made.
    pub fn is_making_boards(&self) -> bool {
        self.compared.as_ref().is_some_and(|c| c.running.is_some())
    }

    /// Width and height of the boards one sees, in millimetres.
    pub fn boards_compared(&self) -> Vec<[f64; 2]> {
        let Some(c) = &self.compared else { return Vec::new() };
        c.seen().iter().map(|s| c.all[s.0].facts.size).collect()
    }

    pub(crate) fn time_to_compare(&self) -> Option<f64> {
        self.is_making_boards().then_some(0.5)
    }

    pub(crate) fn look_at_boards(&mut self) {
        let Some(c) = &self.compared else { return };
        let board = self.halves().find(|d| !d.is_schematic()).map(|d| d.versions.now());
        let pages = self.halves().find(|d| d.is_schematic()).map(|d| d.versions.now());
        let is_same = pages.is_none_or(|v| v == c.pages);
        let is_ours = board.is_some_and(|v| c.on_board(v).is_some()) && is_same;
        if !is_ours {
            // They were made for something else.
            self.compared = None;
            return;
        }
        let is_seen = self.is_comparing();
        let Some(c) = &mut self.compared else { return };
        let Some(running) = &c.running else { return };
        let mut end = None;
        let mut new = Vec::new();
        loop {
            match running.found.try_recv() {
                Ok(Ok(one)) => new.push(one),
                Ok(Err(failure)) => end = Some(failure),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    end.get_or_insert(Some("this program has a fault there".to_owned()));
                    break;
                }
            }
        }
        let is_stopped = running.watch.is_stopped();
        for one in new {
            // The first is the board that was there.
            if one.why.is_empty() {
                let own = &mut c.all[0];
                (own.facts, own.doubts, own.extras) = (one.facts, one.doubts, one.extras);
            } else {
                c.take_in(one);
            }
        }
        let Some(failure) = end else { return };
        c.has_others |= !is_stopped;
        c.running = None;
        let count = c.seen().len() - 1;
        if let Some(e) = failure {
            return self.tell(format!("The other boards could not be made: {e}"), true);
        }
        if !is_seen && count > 0 {
            let keys = self.keys_for(Command::Compare);
            self.tell(format!("Other boards are ready. {keys} shows them side by side"), false);
        }
    }

    /// Hides the boards. Those that are being made come later. Says whether there was something.
    pub(crate) fn hide_boards(&mut self) -> bool {
        let is_shown = self.is_comparing();
        if let Some(c) = &mut self.compared {
            c.is_shown = false;
        }
        is_shown
    }

    /// Whether a key was for the boards side by side.
    pub(crate) fn compare_key(&mut self, key: Key) -> bool {
        if !self.is_comparing() || self.ui.input.mods.command || self.ui.input.mods.alt {
            return false;
        }
        let Some(c) = &mut self.compared else { return false };
        match key {
            Key::Left | Key::Up => c.step(-1),
            Key::Right | Key::Down => c.step(1),
            Key::Enter => self.take_picked(),
            Key::Escape => drop(self.hide_boards()),
            _ => return false,
        }
        true
    }

    /// Puts the picked board in place of the one there is.
    fn take_picked(&mut self) {
        if self.refuses() || self.whole_is_in_the_way() {
            return;
        }
        let version = self.doc.as_ref().map_or(0, |d| d.versions.now());
        let Some(c) = &self.compared else { return };
        let (picked, first) = (c.picked, c.on_board(version) != Some(0));
        if c.on_board(version) == Some(picked) {
            self.hide_boards();
            return;
        }
        if first {
            // Whichever is taken, one undo leads back to the first.
            self.run(Command::Undo);
        }
        if picked > 0 {
            self.put_board(picked);
        }
        self.hide_boards();
        self.run(Command::Fit);
        self.notice = None;
    }

    fn put_board(&mut self, i: usize) {
        let unit = self.unit;
        let (Some(c), Some(doc)) = (&mut self.compared, &mut self.doc) else { return };
        let one = &c.all[i];
        let mut old = Board::clone(&doc.board);
        let mut new = Board::clone(&one.board);
        (new.path, new.project) = (old.path.clone(), old.project.clone());
        // Each of the two keeps its own rules, whatever is undone and saved.
        old.beside = rules_beside(&old);
        new.beside = one.beside.clone();
        doc.selection.clear();
        doc.take_board(new.in_place_of(old, LABEL));
        let version = doc.versions.now();
        let facts = in_words(&doc.board, None, unit);
        let is_ready = one.doubts.is_empty();
        let swaps = one.swaps.clone();
        (c.taken, c.is_on, c.is_picked) = (Some(i), true, true);
        self.whole.outcome = Some(Outcome { version, facts, is_ready });
        self.along.retain(|a| a.version < version);
        self.give_packages(&swaps, false);
        self.along.push(Along { version, swaps });
        self.after_change();
    }

    /// After an undo or redo on the board: the schematic goes along.
    pub(crate) fn go_along(&mut self, label: &str, back: bool) {
        if label != LABEL || self.on_schematic() {
            return;
        }
        let now = self.doc.as_ref().map_or(0, |d| d.versions.now()) + usize::from(back);
        if let Some(c) = &mut self.compared {
            c.is_on = !back;
        }
        let along = self.along.iter().find(|a| a.version == now);
        if let Some(swaps) = along.map(|a| a.swaps.clone()) {
            self.give_packages(&swaps, back);
        }
    }

    /// Writes other packages into the schematic, or the ones from before.
    fn give_packages(&mut self, swaps: &[Swap], back: bool) {
        let all = self.doc.iter_mut().chain(self.other.iter_mut().map(|o| &mut o.doc));
        let Some(doc) = all.into_iter().find(|d| d.is_schematic()) else { return };
        let Some(pages) = &doc.pages else { return };
        let design = &pages.design;
        let mut given = Vec::new();
        for c in design.components(&pages.nets, Audience::Board) {
            let Some(s) = swaps.iter().find(|s| s.reference == c.reference) else { continue };
            let (from, to) = if back { (&s.to, &s.from) } else { (&s.from, &s.to) };
            // Somebody may have chosen another one meanwhile.
            if c.footprint != *from {
                continue;
            }
            for &p in &c.parts {
                let part = &design.parts[p];
                let page = design.sheets[part.sheet].page;
                given.push((page, design.symbol(part).node, to.clone()));
            }
        }
        given.sort_by_key(|g| (g.0, g.1));
        given.dedup_by_key(|g| (g.0, g.1));
        if given.is_empty() {
            return;
        }
        let label = if back { "Take the larger packages back" } else { "Take smaller packages" };
        let done = doc.change_design(label, |all, _| {
            for (page, node, footprint) in given {
                all.page(page).set_field(node, "Footprint", &footprint)?;
            }
            Ok(None)
        });
        if let Some(c) = &mut self.compared {
            c.pages = doc.versions.now();
        }
        if let Err(e) = done {
            self.tell(format!("The schematic keeps its packages: {e}"), true);
        }
    }

    /// The boards at the same scale, from the largest to the smallest.
    pub(crate) fn show_compared(&mut self, area: Area) {
        if !self.is_comparing() {
            return;
        }
        let unit = self.unit;
        let Some(c) = &mut self.compared else { return };
        let ui = &mut self.ui;
        ui.fill(area, 0.0, theme::GROUND);
        ui.covered |= ui.hovers(area);
        let seen = c.seen();
        if !seen.iter().any(|s| s.0 == c.picked) {
            c.picked = 0;
        }
        let mut room = area.inset(GAP, 20.0);
        let foot = room.cut_bottom(24.0);
        room.cut_bottom(8.0);
        let first = &c.all[0];
        // Until it was measured, only its drawing is known.
        let extent = |o: &One| match o.facts.area > 0.0 {
            true => o.facts.size,
            false => ecad_outline::find(&o.board).map_or([50.0, 40.0], |f| {
                let (w, h) = f.bounds.size();
                [w as f64 / 1e6, h as f64 / 1e6]
            }),
        };
        let sizes: Vec<_> = seen.iter().map(|s| extent(&c.all[s.0])).collect();
        let (k, places) = fields(&sizes, room);
        let mut picked = None;
        for (((i, aims), size_of), place) in seen.iter().zip(&sizes).zip(places) {
            let one = &c.all[*i];
            let r = ui.sense(id(("board", *i)), place);
            let is_picked = *i == c.picked;
            if is_picked || r.hovered {
                let color = if is_picked { theme::PRESSED } else { theme::HOVER };
                ui.fill(place, 0.0, color);
            }
            if is_picked {
                let line = Area { y: place.bottom() - 3.0, h: 3.0, ..place };
                ui.fill(line, 0.0, ui.light);
            }
            if r.clicked {
                picked = Some(*i);
            }
            let mut rest = place;
            let mut words = rest.cut_bottom(WORDS).inset(AROUND, 0.0);
            let [w, h] = size_of.map(|v| v as f32 * k);
            if let Some(mini) = &one.mini {
                let y = rest.bottom() - h;
                mini.draw(ui, Area::new(rest.x + (rest.w - w) / 2.0, y, w, h));
            }
            words.cut_top(8.0);
            let head = title(*i == 0, aims);
            let than = share(&one.facts, &first.facts).filter(|_| *i > 0);
            let lines = match (head.is_empty(), than) {
                (true, than) => [than.unwrap_or_default(), String::new()],
                (false, than) => [head, than.unwrap_or_default()],
            };
            let bold = if is_picked { BODY.semibold() } else { BODY.medium() };
            ui.text(words.cut_top(STEP), Side::Center, &lines[0], bold);
            if one.facts.area > 0.0 {
                ui.text(words.cut_top(STEP), Side::Center, &size(&one.facts, unit), QUIET);
            }
            ui.text(words.cut_top(STEP), Side::Center, &lines[1], QUIET);
        }
        scale(ui, foot, k);
        if let Some(i) = picked {
            (c.picked, c.is_picked) = (i, true);
        }
    }

    /// What there is to say about the picked board, and what may be given up.
    pub(crate) fn compared_panel(&mut self, area: Area) {
        let unit = self.unit;
        let version = self.doc.as_ref().map_or(0, |d| d.versions.now());
        let Some(c) = &mut self.compared else { return };
        let ui = &mut self.ui;
        let mut rest = area.inset(14.0, 10.0);
        let mut row = rest.cut_top(theme::BUTTON);
        let is_closed =
            ui.icon_button("close boards", row.cut_right(28.0), crate::icons::Icon::Close, false);
        let seen = c.seen();
        let aims = seen.iter().find(|s| s.0 == c.picked).map_or(&[][..], |s| &s.1);
        let (one, own) = (&c.all[c.picked], &c.all[0]);
        let is_own = c.picked == 0;
        let head = title(is_own, aims);
        let than = share(&one.facts, &own.facts).filter(|_| !is_own);
        let head = if head.is_empty() { than.clone().unwrap_or_default() } else { head };
        ui.text(row, Side::Left, &head, text(theme::TITLE, theme::TEXT).semibold());

        let mut below = rest.cut_bottom(foot_height(c));
        let is_known = one.facts.area > 0.0;
        if is_known {
            let place = Area { x: area.x, w: area.w, ..rest };
            ui.scrolled("board facts", place, |ui, at| {
                let mut at = Area { x: at.x + 14.0, w: at.w - 28.0, ..at };
                let top = at.y;
                at.h = f32::MAX / 4.0;
                table(ui, &mut at, &one.facts, (!is_own).then_some(&own.facts), unit);
                said(ui, &mut at, one, own, &c.notes, is_own);
                at.y - top
            });
        } else {
            ui.text(rest.cut_top(STEP), Side::Left, "Measuring your board", QUIET);
        }

        ui.fill(Area { x: area.x, w: area.w, h: 1.0, ..below }, 0.0, theme::PANEL_EDGE);
        below.cut_top(10.0);
        let (mut takes, mut searches, mut stops) = (false, false, false);
        let button = below.cut_top(theme::BUTTON);
        if c.on_board(version) == Some(c.picked) {
            ui.text(button, Side::Center, "This one is on the board", QUIET);
        } else {
            takes = ui.main_button("Take this board", button);
        }
        below.cut_top(12.0);
        ui.text(below.cut_top(STEP), Side::Left, "May be given up for a smaller one", QUIET);
        below.cut_top(2.0);
        let a = &mut c.allowed;
        let ticks: [(&str, &mut bool); 4] = [
            ("Parts easy to solder by hand", &mut a.small_parts),
            ("All parts on one side", &mut a.both_sides),
            ("Wide tracks and large vias", &mut a.fine),
            ("Few copper layers", &mut a.layers),
        ];
        for (label, is) in ticks {
            if ui.check(label, below.cut_top(theme::ROW), label, *is) {
                *is = !*is;
            }
        }
        below.cut_top(8.0);
        if let Some(running) = &c.running {
            let s = running.since.elapsed().as_secs();
            let time = format!("{}:{:02} min", s / 60, s % 60);
            let mut row = below.cut_top(theme::BUTTON);
            let is_stopped = running.watch.is_stopped();
            let label = if is_stopped { "Stopping…" } else { "Stop" };
            stops = ui.side_button("stop boards", row.cut_right(76.0), label);
            ui.text(row.cut_top(14.0), Side::Left, "Making more boards", QUIET);
            ui.text(row, Side::Left, &time, text(theme::SMALL, theme::FAINT));
        } else if c.allowed != c.asked {
            let row = below.cut_top(theme::BUTTON);
            searches = ui.side_button("search boards", row, "Look for more");
        } else {
            let words = match seen.len() {
                1 => "Nothing better was found: yours is it",
                _ => "These are the best that were found",
            };
            ui.text(below.cut_top(theme::BUTTON), Side::Left, words, QUIET);
        }

        if stops && let Some(r) = &c.running {
            r.watch.stop();
        }
        if searches {
            self.search_boards();
        } else if takes {
            self.take_picked();
        } else if is_closed {
            self.hide_boards();
        }
    }
}

/// Of the button, the ticks and the progress.
fn foot_height(_: &Compared) -> f32 {
    10.0 + theme::BUTTON + 12.0 + STEP + 2.0 + 4.0 * theme::ROW + 8.0 + theme::BUTTON
}

/// A length that all boards can be measured by.
fn scale(ui: &mut Ui, area: Area, k: f32) {
    let Some(mm) = [100.0, 50.0, 20.0, 10.0, 5.0, 2.0].into_iter().find(|mm| mm * k <= 120.0)
    else {
        return;
    };
    let y = area.y + area.h / 2.0;
    let end = area.x + mm * k;
    ui.line([area.x, y], [end, y], 1.6, theme::CONTROL);
    for x in [area.x, end] {
        ui.line([x, y - 4.0], [x, y + 4.0], 1.6, theme::CONTROL);
    }
    let words = Area { x: end + 10.0, w: (area.right() - end - 10.0).max(0.0), ..area };
    ui.text(words, Side::Left, &format!("{mm} mm, all at the same scale"), QUIET);
}

/// The numbers of a board beside those of another one.
fn table(ui: &mut Ui, at: &mut Area, f: &Facts, own: Option<&Facts>, unit: crate::facts::Unit) {
    let both = |of: &dyn Fn(&Facts) -> f64| of(f) > 0.0 || own.is_some_and(|o| of(o) > 0.0);
    let warm = |f: &Facts| f.warmth.as_ref().map_or(0.0, |w| w.part.max(w.board));
    type Row<'a> = (&'a str, &'a dyn Fn(&Facts) -> String, bool);
    let count = |n: usize| n.to_string();
    let rows: [Row; 9] = [
        ("Size", &|f| size(f, unit), true),
        ("Copper layers", &|f| count(f.layers), true),
        ("Tracks", &|f| unit.length((f.length.round() * 1e6).round()), true),
        ("Vias", &|f| count(f.vias), true),
        ("Parts on the back", &|f| count(f.on_back), both(&|f| f.on_back as f64)),
        ("Warmest, above the air", &|f| format!("{:.0} °C", warm(f)), both(&warm)),
        ("Open connections", &|f| count(f.open), both(&|f| f.open as f64)),
        ("Broken rules", &|f| count(f.faults), both(&|f| f.faults as f64)),
        ("Tips about signals", &|f| count(f.tips), both(&|f| f.tips as f64)),
    ];
    for (name, of, _) in rows.into_iter().filter(|r| r.2) {
        let mut row = at.cut_top(22.0);
        // The size is too long to stand beside another one.
        let than = own.map(of).filter(|o| *o != of(f) && name != "Size");
        let faint = text(theme::SMALL, theme::FAINT);
        let than = than.map(|t| format!("not {t}"));
        let w = than.as_ref().map_or(0.0, |t| ui.width(t, faint) + 8.0);
        let old = row.cut_right(w);
        ui.text(row, Side::Left, name, QUIET);
        ui.text(row, Side::Right, &of(f), BODY);
        if let Some(than) = than {
            ui.text(old, Side::Right, &than, faint);
        }
    }
}

/// What makes a board what it is, and what it costs.
fn said(ui: &mut Ui, at: &mut Area, one: &One, own: &One, notes: &[String], is_own: bool) {
    let mut lines: Vec<(bool, String)> = Vec::new();
    let upper = |s: &str| {
        let mut letters = s.chars();
        letters
            .next()
            .map_or(String::new(), |c| c.to_uppercase().chain(letters).collect::<String>())
    };
    lines.extend(one.why.iter().map(|w| (false, format!("{}.", upper(w)))));
    if !one.swaps.is_empty() {
        let mut names: Vec<_> = one.swaps.iter().map(|s| s.reference.as_str()).collect();
        let more = names.len().saturating_sub(6);
        names.truncate(6);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        let text = format!(
            "{}{more} change in the schematic too. Order them in their new size.",
            names.join(", ")
        );
        lines.push((true, text));
    }
    let new = |e: &&String| is_own || !own.extras.contains(e);
    let extras = one.extras.iter().filter(new);
    lines.extend(extras.map(|e| (true, format!("Costs more: {e}."))));
    if !is_own {
        let lost = lost(&own.board, &one.board);
        lines.extend(lost.map(|l| (true, l)));
        lines.extend(notes.iter().map(|n| (false, n.clone())));
    }
    if !lines.is_empty() {
        at.cut_top(10.0);
    }
    let indent = if lines.iter().any(|l| l.0) { 18.0 } else { 0.0 };
    for (is_price, line) in lines {
        let mut words = Area { x: at.x + indent, w: at.w - indent, ..*at };
        if is_price {
            let sign = Area { w: 14.0, h: STEP, ..*at };
            ui.text(sign, Side::Left, "!", text(theme::BODY, theme::WARNING).semibold());
        }
        let wrapped = ui.wrapped(&line, words.w, 6, QUIET);
        for l in &wrapped {
            ui.text(words.cut_top(STEP), Side::Left, l, QUIET);
        }
        at.cut_top(wrapped.len() as f32 * STEP + 6.0);
    }
}

/// What somebody put on a board and the schematic knows nothing of, so that another one lacks it.
fn lost(own: &Board, other: &Board) -> Option<String> {
    let has = |r: &str| other.footprints.iter().any(|f| f.reference() == r);
    let parts = own.footprints.iter().map(|f| f.reference()).filter(|r| !has(r));
    let mut names: Vec<String> = parts.take(4).map(str::to_owned).collect();
    let texts = own.texts.len().saturating_sub(other.texts.len());
    match texts {
        0 => {}
        1 => names.push("a text".to_owned()),
        n => names.push(format!("{n} texts")),
    }
    (!names.is_empty())
        .then(|| format!("Not on it, as the schematic lacks it: {}.", names.join(", ")))
}
