//! The jobs in their order, from the schematic to the files, in a row of their own under the bar.
//! Each one opens a list of all it can do, in plain words, so that nothing has to be known by its
//! key. What is not a job of its own is under "More".

use crate::app::{App, Command};
use crate::document::{Document, Target};
use crate::icons::Icon;
use crate::input::Key;
use crate::theme;
use crate::ui::{Area, Side, TextStyle, Ui, id, text};
use ecad_guide::{Stage, State};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Job {
    Schematic,
    Place,
    Route,
    Check,
    Simulate,
    Make,
    More,
}

/// What a line of a list does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Does {
    Run(Command),
    /// All parts, whatever is selected.
    PlaceAll,
    /// Only the selected ones.
    PlaceSome,
}

pub struct Entry {
    pub does: Does,
    title: &'static str,
    says: &'static str,
}

const fn run(command: Command, title: &'static str, says: &'static str) -> Entry {
    Entry { does: Does::Run(command), title, says }
}

const SCHEMATIC: &[Entry] = &[
    run(
        Command::Part,
        "Place a part",
        "Search for LED, USB or anything else, and click where it goes",
    ),
    run(Command::Wire, "Draw a wire", "Click on one pin, then on the other"),
    run(
        Command::Around,
        "Draw what a chip needs",
        "Its capacitors and resistors, with their wires",
    ),
    run(Command::Power, "Place a power symbol", "Ground, 3V3 and other supplies"),
    run(Command::Label, "Name a net", "Wires with the same name belong together"),
    run(Command::Unused, "Mark a pin as unused", "It stays open on purpose"),
    run(
        Command::Blocks,
        "Make or place a block",
        "A circuit to use again, such as a USB plug with all it needs",
    ),
    run(Command::Number, "Number the parts", "R? becomes R1, R2 and so on"),
    run(Command::Tidy, "Tidy up the page", "Parts and wires in good order"),
    run(Command::Signal, "Follow a signal", "Through all sheets, from its source to its end"),
    run(Command::MakePart, "Make a part from its datasheet", "Reads pins and size from the PDF"),
    run(Command::AddParts, "Add downloaded parts", "Files from a maker or a library site"),
    run(
        Command::Packs,
        "Your parts and packs",
        "What you added, packs from others, and sharing your own",
    ),
];

const PLACE: &[Entry] = &[
    Entry {
        does: Does::PlaceAll,
        title: "Place all parts",
        says: "Finds the best place for each one. Lays no tracks",
    },
    Entry {
        does: Does::PlaceSome,
        title: "Place only the selected parts",
        says: "All others stay where they are",
    },
    run(
        Command::Whole,
        "Place and route in one go",
        "Places the parts, lays the tracks and checks the board",
    ),
    run(
        Command::Update,
        "Bring over what changed in the schematic",
        "New parts wait beside the board",
    ),
    run(Command::Usual, "Choose the usual footprints", "For all parts that have none yet"),
    run(
        Command::Outline,
        "Shape and size of the board",
        "Round, square or any other, also from a drawing of the case",
    ),
    run(Command::Keep, "Keep the selected part here", "All others go around it"),
    run(
        Command::Compare,
        "Smaller, cheaper or cooler boards",
        "Makes some and shows them side by side",
    ),
];

const ROUTE: &[Entry] = &[
    run(Command::Route, "Route all connections", "Lays the tracks that are missing. Moves no part"),
    run(
        Command::Wanted,
        "What I want of the tracks",
        "Layers, order, nets to leave alone. Nothing has to be set",
    ),
    run(
        Command::Track,
        "Lay a track by hand",
        "Click on a pad and lead the track to the other one",
    ),
    run(Command::Pair, "Lay a pair by hand", "Two lines side by side, as USB needs them"),
    run(
        Command::Lengths,
        "Match the lengths of tracks",
        "For signals that have to arrive together",
    ),
    run(
        Command::Fanout,
        "Lead all pads of a chip out",
        "For chips with rows of pads below them. Then the rest is easy to route",
    ),
    run(Command::Zone, "Fill an area with copper", "Mostly for ground"),
    run(Command::Fill, "Fill all copper areas again", "After tracks or parts have moved"),
    run(Command::NextLoose, "Go to the next open connection", "What is not joined yet"),
    run(Command::Loose, "Hide or show open connections", "The thin lines from pad to pad"),
];

const CHECK: &[Entry] = &[
    run(
        Command::Check,
        "Look for mistakes",
        "Distances, holes and connections, with a way to put them right",
    ),
    run(Command::Repair, "Repair mistakes", "All that the app can put right by itself"),
    run(
        Command::Signals,
        "Signals and radio noise",
        "Do clocks ring, does fast data arrive, and how loud is it for FCC and CE",
    ),
    run(
        Command::Returns,
        "Where the current flows",
        "Every signal sends a current back. See its way, and whether a gap is in it",
    ),
    run(Command::What, "What is this, and why?", "For the part, track or place under the pointer"),
    run(Command::Space, "See the board in 3D", "As it will look when it is made"),
];

const SIMULATE: &[Entry] = &[
    run(
        Command::Live,
        "Switch the board on and try it out",
        "Press its buttons, see its lights, measure its voltages",
    ),
    run(Command::Simulate, "Power and heat", "How warm it gets, and where voltage is lost"),
    run(Command::Analyzer, "Network analyzer", "Measures antennas, coils and fast lines"),
];

const MAKE: &[Entry] = &[
    run(
        Command::Make,
        "Make the files for the board house",
        "Copper, holes, mask and part places in one folder",
    ),
    run(Command::Space, "See the board in 3D", "As it will look when it is made"),
    run(Command::Print, "Print or export a PDF", "The schematic, or layers of the board"),
    run(Command::Variants, "Choose or make a variant", "The same board with other parts on it"),
];

/// What is not a job of its own, in columns.
const MORE: [(&str, &[Command]); 4] = [
    (
        "File",
        &[
            Command::New,
            Command::Open,
            Command::Window,
            Command::Start,
            Command::Save,
            Command::Reload,
            Command::Bring,
            Command::Script,
            Command::Look,
            Command::Units,
            Command::Colors,
            Command::Preferences,
            Command::About,
            Command::Guide,
            Command::Search,
        ],
    ),
    (
        "Edit",
        &[
            Command::Undo,
            Command::Redo,
            Command::Copy,
            Command::Cut,
            Command::Paste,
            Command::Duplicate,
            Command::Delete,
            Command::Lock,
            Command::Follow,
            Command::SelectNet,
        ],
    ),
    (
        "Selection",
        &[
            Command::Move,
            Command::Turn,
            Command::TurnBack,
            Command::Swap,
            Command::Edit,
            Command::Value,
            Command::Footprint,
            Command::Fields,
            Command::ZoomToSelection,
            Command::OpenSheet,
        ],
    ),
    (
        "View",
        &[
            Command::Switch,
            Command::Fit,
            Command::Closer,
            Command::Further,
            Command::Flip,
            Command::Front,
            Command::Back,
            Command::Copper,
            Command::Default,
            Command::OnFront,
            Command::OnBack,
            Command::Panels,
            Command::SheetAbove,
            Command::NextSheet,
            Command::PreviousSheet,
        ],
    ),
];

const ROW: f32 = 46.0;
const WIDE: f32 = 460.0;
const COLUMN: f32 = 292.0;

impl Job {
    pub const ALL: [Job; 7] =
        [Job::Schematic, Job::Place, Job::Route, Job::Check, Job::Simulate, Job::Make, Job::More];

    fn name(self) -> &'static str {
        match self {
            Job::Schematic => "Schematic",
            Job::Place => "Place",
            Job::Route => "Route",
            Job::Check => "Check",
            Job::Simulate => "Simulate",
            Job::Make => "Make",
            Job::More => "More",
        }
    }

    /// All it can do, what one most likely wants first.
    pub fn entries(self) -> &'static [Entry] {
        match self {
            Job::Schematic => SCHEMATIC,
            Job::Place => PLACE,
            Job::Route => ROUTE,
            Job::Check => CHECK,
            Job::Simulate => SIMULATE,
            Job::Make => MAKE,
            Job::More => &[],
        }
    }

    /// The commands that can be reached from the lists.
    pub fn commands() -> impl Iterator<Item = Command> {
        let own = |e: &Entry| match e.does {
            Does::Run(c) => c,
            Does::PlaceAll | Does::PlaceSome => Command::Arrange,
        };
        let more = MORE.iter().flat_map(|(_, all)| all.iter().copied());
        Job::ALL.into_iter().flat_map(Job::entries).map(own).chain(more)
    }

    /// The steps of the way that belong to it.
    fn stages(self) -> &'static [Stage] {
        match self {
            Job::Schematic => &[Stage::Schematic],
            Job::Place => &[Stage::Parts, Stage::Placement],
            Job::Route => &[Stage::Tracks],
            Job::Check => &[Stage::Check],
            Job::Make => &[Stage::Make],
            Job::Simulate | Job::More => &[],
        }
    }
}

#[derive(Default)]
pub(crate) struct Jobs {
    pub open: Option<Job>,
    /// The line that the keys are on.
    chosen: usize,
    /// Where each one was drawn last.
    places: Vec<(Job, Area)>,
}

/// How a job stands.
struct Shown {
    job: Job,
    stage: Option<Stage>,
    state: State,
    note: String,
}

fn name_style() -> TextStyle {
    text(theme::BODY, theme::TEXT).medium()
}

impl App {
    /// Opens the list of a job, or closes it.
    pub fn open_job(&mut self, job: Option<Job>) {
        (self.jobs.open, self.jobs.chosen) = (job, 0);
        self.watch(None);
    }

    /// Whether the list of a job is open.
    pub(crate) fn has_list(&self) -> bool {
        self.jobs.open.is_some()
    }

    fn how_it_stands(&self, job: Job) -> Option<Shown> {
        let shown = |stage, state, note| Some(Shown { job, stage, state, note });
        let Some(path) = self.guide.path() else {
            return shown(None, State::Ahead, String::new());
        };
        let own = job.stages().iter().map(|s| path.step(*s));
        let mut there = own.filter(|s| s.state != State::Missing).peekable();
        if job.stages().is_empty() {
            let is_on = job == Job::Simulate
                && (self.shows_live() || self.shows_power() || self.shows_analyzer());
            return shown(None, State::Ahead, if is_on { "on".to_owned() } else { String::new() });
        }
        // A project without a file for it has nothing to do there.
        there.peek()?;
        let mut all = there.collect::<Vec<_>>();
        // What is open comes first, then what has a tip.
        let first = all.iter().position(|s| s.state == State::Open);
        let first = first.or_else(|| all.iter().position(|s| !s.tips.is_empty()));
        let step = all.swap_remove(first.unwrap_or(all.len() - 1));
        if let Some(making) = self.whole_stage() {
            // The board on the way is further than the one that is shown.
            let state = match step.stage {
                _ if job.stages().contains(&making) => State::Open,
                s if s < making => State::Done,
                _ => State::Ahead,
            };
            return shown(Some(step.stage), state, String::new());
        }
        let is_done = step.state == State::Done && step.tips.is_empty();
        shown(Some(step.stage), step.state, if is_done { String::new() } else { step.note() })
    }

    /// The jobs in a row, joined by a track as far as they are done, and by a thin line where a
    /// track is still to come.
    pub(crate) fn jobs_row(&mut self, area: Area) {
        self.jobs.places.clear();
        if area.w <= 0.0 || area.h <= 0.0 {
            return;
        }
        self.dock(area);
        let mut rest = area.inset(8.0, 0.0);
        let all: Vec<Shown> = Job::ALL.into_iter().filter_map(|j| self.how_it_stands(j)).collect();
        let current = self.whole_stage().or(self.guide.path().and_then(|p| p.stage()));
        let is_current = |s: &Shown| s.stage.is_some() && s.stage == current;
        self.next_button(&mut rest);
        let small = text(theme::SMALL, theme::QUIET);
        // As much as fits: all names and notes, then the note of the current one alone, then no
        // notes, then only marks for the others.
        let words = |tight: u8, s: &Shown| {
            let name = tight < 3 || is_current(s) || s.job == Job::More;
            let note = tight == 0 || tight == 1 && is_current(s);
            (
                if name { s.job.name() } else { "" },
                if note { s.note.clone() } else { String::new() },
            )
        };
        let sign = |s: &Shown| if s.job == Job::More { 8.0 } else { 26.0 };
        let width = |ui: &mut Ui, s: &Shown, (name, note): &(&str, String)| {
            let gap = |w: f32| if w > 0.0 { w + 6.0 } else { 0.0 };
            let below = if name.is_empty() { 0.0 } else { 18.0 };
            sign(s) + gap(ui.width(name, name_style())) + gap(ui.width(note, small)) + below
        };
        let joint = 20.0;
        let ui = &mut self.ui;
        let mut total = |tight: u8| -> f32 {
            all.iter().map(|s| width(ui, s, &words(tight, s)) + joint).sum::<f32>()
        };
        let tight = (0..3).find(|t| total(*t) <= rest.w).unwrap_or(3);
        for (i, s) in all.iter().enumerate() {
            let shown = words(tight, s);
            if i > 0 {
                let line = rest.cut_left(joint).inset(1.0, 0.0);
                let is_joined = all[i - 1].state == State::Done;
                let thick = if is_joined { 3.0 } else { 1.0 };
                let y = line.y + ((line.h - thick) / 2.0).floor();
                let color = if is_joined { theme::QUIET } else { theme::CONTROL };
                if s.job != Job::More {
                    self.ui.fill(Area { y, h: thick, ..line }, thick / 2.0, color);
                }
            }
            let own = rest.cut_left(width(&mut self.ui, s, &shown));
            if own.w <= 0.0 {
                break;
            }
            self.jobs.places.push((s.job, own));
            let (name, note) = shown;
            let r = self.ui.sense(id(("job", s.job as u8)), own);
            let lit = self.ui.glide(id(("job lit", s.job as u8)), r.hovered as u8 as f32);
            let is_open = self.jobs.open == Some(s.job);
            let back = if is_open { theme::PRESSED } else { theme::HOVER.fade(lit) };
            self.ui.fill(own.inset(0.0, 3.0), theme::SMALL_RADIUS, back);
            let mut inner = own;
            let mark = inner.cut_left(sign(s));
            let is_current = is_current(s);
            if s.job != Job::More {
                let is_on = s.stage.is_none() && !s.note.is_empty();
                let color = match s.state {
                    _ if is_current || is_on => self.ui.light,
                    State::Open => theme::WARNING,
                    State::Done => theme::QUIET,
                    _ => theme::CONTROL,
                };
                self.pad(mark, s.state == State::Done || is_current || is_on, color);
            }
            let style = name_style();
            let style = if is_current { style.semibold() } else { style };
            let used = self.ui.text(inner, Side::Left, name, style);
            if used > 0.0 {
                inner.cut_left(used + 6.0);
            }
            let used = self.ui.text(inner, Side::Left, &note, small);
            if used > 0.0 {
                inner.cut_left(used + 4.0);
            }
            if !name.is_empty() {
                let color = theme::QUIET.mix(theme::TEXT, lit);
                self.ui.icon(inner.cut_left(14.0), Icon::Below, 13.0, color);
            }
            if r.clicked {
                self.open_job(if is_open { None } else { Some(s.job) });
            }
        }
    }

    /// Why this cannot be done now, if so.
    pub(crate) fn what_lacks(&self, does: Does) -> Option<&'static str> {
        let board = self.halves().find(|d| !d.is_schematic());
        let has_pages = self.halves().any(Document::is_schematic) || self.is_loading_other();
        let has_parts = board.is_some_and(|d| !d.board.footprints.is_empty());
        let is_part = |t: &Target| matches!(t, Target::Part(_));
        let on_board = !self.on_schematic();
        let picked = self.doc.as_ref().is_some_and(|d| d.selection.iter().any(is_part));
        let command = match does {
            Does::Run(c) => c,
            _ => Command::Arrange,
        };
        if self.looks_only() && !command.only_looks() {
            return Some("You only look now. Under More changes are allowed again");
        }
        match does {
            Does::PlaceAll => (!has_parts && !has_pages).then_some("There are no parts yet"),
            Does::PlaceSome | Does::Run(Command::Keep) => {
                (!on_board || !picked).then_some("Select one on the board first")
            }
            Does::Run(c) if c.is_for_schematic() || c == Command::Whole => {
                (!has_pages).then_some("This board has no schematic beside it")
            }
            Does::Run(Command::Outline | Command::Zone) => {
                board.is_none().then_some("There is no board yet. Place the parts first")
            }
            Does::Run(c) if c.is_for_board() || c == Command::Space => {
                (!has_parts && !self.is_loading_other()).then_some("Place the parts first")
            }
            Does::Run(_) => None,
        }
    }

    fn does(&mut self, does: Does) {
        match does {
            Does::Run(c) => self.do_next(c),
            Does::PlaceAll => {
                if !self.on_schematic() {
                    self.select(Vec::new());
                }
                self.run(Command::Arrange);
            }
            Does::PlaceSome => self.run(Command::Arrange),
        }
    }

    /// The list that is open, over everything else.
    pub(crate) fn show_job(&mut self, window: Area) {
        let Some(mut job) = self.jobs.open else { return };
        // As in any menu, the pointer leads from one list to the next.
        let over = self.jobs.places.iter().find(|(_, a)| self.ui.hovers(*a)).map(|p| p.0);
        if let Some(other) = over.filter(|o| *o != job) {
            self.open_job(Some(other));
            job = other;
        }
        let place = self.jobs.places.iter().find(|p| p.0 == job).map(|p| p.1);
        let Some(under) = place.filter(|_| self.panels) else {
            return self.open_job(None);
        };
        self.ui.covered = true;
        let is_long = job == Job::More;
        let own = job.entries();
        let left = self.how_it_stands(job).filter(|s| s.stage.is_some() && !s.note.is_empty());
        // What is open comes first. Tips can wait.
        let is_urgent = left.as_ref().is_some_and(|l| l.state != State::Done);
        let mut lines: Vec<Option<usize>> = (0..own.len()).map(Some).collect();
        if left.is_some() {
            lines.insert(if is_urgent { 0 } else { own.len() }, None);
        }
        let columns =
            if is_long { ((window.w - 24.0) / COLUMN).floor().clamp(1.0, 4.0) } else { 1.0 };
        let shown: Vec<(&str, Vec<Command>)> = if is_long {
            let doc = self.doc.as_ref();
            let fits = |all: &[Command]| all.iter().copied().filter(|c| c.fits(doc)).collect();
            MORE.iter().map(|(name, all)| (*name, fits(all))).collect()
        } else {
            Vec::new()
        };
        let group = |n: usize| (n as f32 + 1.0) * theme::ROW + 8.0;
        let tall = if is_long && columns < 4.0 {
            shown.iter().map(|g| group(g.1.len())).sum()
        } else if is_long {
            shown.iter().map(|g| group(g.1.len())).fold(0.0, f32::max)
        } else {
            lines.len() as f32 * ROW
        };
        // Where not all columns fit, one below the other is easier to follow than two halves.
        let columns = if columns < 4.0 { 1.0 } else { columns };
        let w = if is_long { columns * COLUMN + 10.0 } else { WIDE }.min(window.w - 12.0);
        let y = under.bottom() + 2.0;
        let h = (tall + 10.0).min(window.h - y - 8.0);
        let x = (under.x - 4.0).min(window.w - 6.0 - w).max(6.0);
        if w < 40.0 || h < 20.0 {
            return self.open_job(None);
        }
        let area = Area::new(x, y, w, h);
        let mut commands: Vec<Command> = Vec::new();
        for (_, all) in &shown {
            commands.extend(all);
        }
        let count = if is_long { commands.len() } else { lines.len() };
        let last = count.saturating_sub(1);
        let (mut take, mut done, mut step) = (false, false, 0);
        let mut pointed = None;
        let before = self.jobs.chosen;
        for key in std::mem::take(&mut self.ui.input.keys) {
            match key {
                Key::Escape => done = true,
                Key::Enter => take = true,
                Key::Down => self.jobs.chosen = (self.jobs.chosen + 1).min(last),
                Key::Up => self.jobs.chosen = self.jobs.chosen.saturating_sub(1),
                Key::Right => step = 1,
                Key::Left => step = self.jobs.places.len() - 1,
                _ => {}
            }
        }
        std::mem::take(&mut self.ui.input.text);
        let mut chosen = self.jobs.chosen.min(last);
        if !is_long {
            let top = chosen as f32 * ROW;
            self.ui.reveal(job.name(), h - 10.0, top, top + ROW);
        }
        self.ui.panel(area);
        let title = text(theme::BODY, theme::TEXT).medium();
        let quiet = text(theme::SMALL, theme::QUIET);
        let faint = text(theme::SMALL, theme::FAINT);
        let lacks: Vec<Option<&str>> = own.iter().map(|e| self.what_lacks(e.does)).collect();
        let keys = |c: Command| self.keys_for(c);
        let of_own: Vec<&'static str> = own
            .iter()
            .map(|e| match e.does {
                Does::Run(c) => keys(c),
                Does::PlaceAll => keys(Command::Arrange),
                Does::PlaceSome => "",
            })
            .collect();
        let of_more: Vec<&'static str> = commands.iter().map(|c| keys(*c)).collect();
        let doc = self.doc.as_ref();
        let place = area.inset(0.0, 5.0);
        self.ui.scrolled(job.name(), place, |ui, at| {
            let mut row = |ui: &mut Ui, i: usize, row: Area| {
                let r = ui.sense(id(("job row", job as u8, i)), row);
                if r.hovered {
                    pointed = Some(i);
                }
                if r.hovered || i == chosen {
                    let back = if r.hovered { theme::PRESSED } else { theme::HOVER };
                    ui.fill(row, theme::SMALL_RADIUS, back);
                }
                if r.clicked {
                    (chosen, take) = (i, true);
                }
                row.inset(12.0, 0.0)
            };
            if is_long {
                let mut i = 0;
                let mut top = at.y;
                for (n, (name, all)) in shown.iter().enumerate() {
                    let x = if columns > 1.0 { at.x + n as f32 * COLUMN } else { at.x };
                    let mut y = if columns > 1.0 { at.y } else { top };
                    let head = Area::new(x + 5.0, y, COLUMN - 10.0, theme::ROW);
                    ui.text(head.inset(12.0, 0.0), Side::Left, name, quiet);
                    y += theme::ROW;
                    for c in all {
                        let line = Area::new(x + 5.0, y, (at.w / columns) - 10.0, theme::ROW);
                        let mut inner = row(ui, i, line);
                        let used = ui.text(inner, Side::Right, of_more[i], faint);
                        inner.cut_right(used + 8.0);
                        ui.text(inner, Side::Left, c.title(doc), text(theme::BODY, theme::TEXT));
                        y += theme::ROW;
                        i += 1;
                    }
                    top = y + 8.0;
                }
                return tall;
            }
            for (i, own_line) in lines.iter().enumerate() {
                let line = Area::new(at.x + 5.0, at.y + i as f32 * ROW, at.w - 10.0, ROW);
                let mut inner = row(ui, i, line).inset(0.0, 4.0);
                let (name, says, key, is_off) = match *own_line {
                    Some(i) => {
                        let says = lacks[i].unwrap_or(own[i].says);
                        (own[i].title, says, of_own[i], lacks[i].is_some())
                    }
                    None => {
                        let name = if is_urgent { "Show what is open" } else { "Show the tips" };
                        (name, left.as_ref().map_or("", |l| &l.note), "", false)
                    }
                };
                let mut first = inner.cut_top(20.0);
                let used = ui.text(first, Side::Right, key, faint);
                first.cut_right(used + 8.0);
                let color = if is_off { theme::FAINT } else { theme::TEXT };
                ui.text(first, Side::Left, name, TextStyle { color, ..title });
                let is_warning = own_line.is_none() && is_urgent;
                let color = if is_warning { theme::WARNING } else { quiet.color };
                ui.text(inner.cut_top(17.0), Side::Left, says, TextStyle { color, ..quiet });
            }
            tall
        });
        // The picture goes with the pointer, and else with the keys.
        let by_keys = (chosen != before || self.watched().is_none()).then_some(chosen);
        if let Some(i) = pointed.or(by_keys)
            && !is_long
        {
            self.watch(lines.get(i).copied().flatten().map(|i| own[i].does));
        }
        self.jobs.chosen = chosen;
        self.film_at_list(area, window);
        if step > 0 {
            let all: Vec<Job> = self.jobs.places.iter().map(|p| p.0).collect();
            let i = all.iter().position(|j| *j == job).unwrap_or(0);
            return self.open_job(Some(all[(i + step) % all.len()]));
        }
        if take {
            if is_long {
                let command = commands.get(chosen).copied();
                self.open_job(None);
                if let Some(c) = command {
                    self.run(c);
                }
            } else if lines.get(chosen) == Some(&None) {
                let stage = left.and_then(|l| l.stage);
                self.open_job(None);
                if let Some(stage) = stage {
                    self.guide.shown = false;
                    self.look_at_stage(stage);
                }
            } else if let Some(Some(i)) = lines.get(chosen).copied()
                && lacks.get(i).is_some_and(Option::is_none)
            {
                self.open_job(None);
                self.does(own[i].does);
            }
            return;
        }
        if done || self.ui.input.pressed.is_some() && !self.ui.hovers(area) {
            self.open_job(None);
        }
    }
}
