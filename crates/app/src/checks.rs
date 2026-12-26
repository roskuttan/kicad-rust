//! What is most likely wrong in a schematic, or on a board. It is looked for in the background
//! after each change, and a click on it goes to the place.

use crate::app::{App, Command};
use crate::decided::{Decided, Verdicts};
use crate::document::{Document, Goal, Target};
use crate::guide::Checked;
use crate::icons::Icon;
use crate::keep;
use crate::repair::{self, State};
use crate::theme;
use crate::ui::{Area, Side, Ui, id, text};
use ecad_arrange::tall::too_tall;
use ecad_arrange::wish::misplaced;
use ecad_board::Board;
use ecad_drc::Kind as OnBoard;
use ecad_erc::{Kind as OnPage, Settings, Severity};
use ecad_finding::Involved;
use ecad_geom::{Pt, Rect};
use ecad_guide::{Level, Tip};
use ecad_helper::join::{self, Slip};
use ecad_scene::Source;
use ecad_schematic::{Audience, Component, Design, Nets};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

/// What is wrong.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Page(OnPage),
    /// How chips are joined, which KiCad does not look at.
    Join(Slip),
    Board(OnBoard),
    /// What a person decided about parts, which KiCad does not know.
    Wish(Unmet),
}

/// What is not as a person wants it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unmet {
    Place,
    Height,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Kind::Page(k) => k.title(),
            Kind::Join(k) => k.title(),
            Kind::Board(k) => k.title(),
            Kind::Wish(Unmet::Place) => "Part is not where it is wanted",
            Kind::Wish(Unmet::Height) => "Part is too tall",
        }
    }

    fn place(self) -> (u8, Option<usize>) {
        match self {
            Kind::Page(k) => (1, OnPage::ALL.iter().position(|a| *a == k)),
            Kind::Join(k) => (0, Slip::ALL.iter().position(|a| *a == k)),
            Kind::Board(k) => (0, OnBoard::ALL.iter().position(|a| *a == k)),
            Kind::Wish(k) => (2, Some(k as usize)),
        }
    }
}

pub type Finding = ecad_finding::Finding<Kind>;

/// So many of the things that are different are listed.
const MOST_DETAILS: usize = 8;
/// Between lines of a finding, and around it.
const STEP: f32 = 19.0;
const GAP: f32 = 7.0;
/// Of a kind, as long as nobody asks for more.
const FEW: usize = 8;
/// What is shown around a place on a board that has nothing to select, in nanometres.
const NEAR: i32 = 3_000_000;

/// What a list belongs to. Each change makes another one.
#[derive(Default)]
enum Seen {
    #[default]
    Nothing,
    Page(Weak<Nets>),
    /// With the schematic that it was compared with.
    Board(Weak<Board>, Option<Weak<Nets>>),
}

fn is_same<T>(seen: &Weak<T>, now: &Arc<T>) -> bool {
    std::ptr::eq(seen.as_ptr(), Arc::as_ptr(now))
}

impl Seen {
    fn of(doc: &Document, other: Option<&Document>) -> Seen {
        match &doc.pages {
            Some(p) => Seen::Page(Arc::downgrade(&p.nets)),
            None => {
                let nets = nets_of(other).map(Arc::downgrade);
                Seen::Board(Arc::downgrade(&doc.board), nets)
            }
        }
    }

    fn is(&self, doc: &Document, other: Option<&Document>) -> bool {
        match (self, &doc.pages) {
            (Seen::Page(seen), Some(p)) => is_same(seen, &p.nets),
            (Seen::Board(seen, nets), None) => {
                let is_other = match (nets, nets_of(other)) {
                    (Some(seen), Some(now)) => !is_same(seen, now),
                    (None, None) => false,
                    _ => true,
                };
                is_same(seen, &doc.board) && !is_other
            }
            _ => false,
        }
    }
}

fn nets_of(doc: Option<&Document>) -> Option<&Arc<Nets>> {
    Some(&doc?.pages.as_ref()?.nets)
}

/// What a schematic asks its board to have. Changes of the board leave it as it is.
type Wanted = (Weak<Nets>, Arc<Vec<Component>>);

/// The findings of one half of the project, the worst first.
#[derive(Default)]
struct List {
    /// Of the state that is shown, or of the one before the last change.
    found: Option<Vec<Finding>>,
    /// Those that someone looked at and decided to leave.
    fine: Vec<Finding>,
    /// Kinds that nobody wants to hear of here.
    hidden: Vec<Kind>,
    /// Those of which all are listed, although they are many.
    whole: Vec<Kind>,
    /// Something is wrong with the rules themselves.
    trouble: Option<String>,
    /// The state that was looked at last.
    seen: Seen,
    running: Option<Receiver<Looked>>,
    /// The one that was gone to last.
    shown: Option<usize>,
}

#[derive(Default)]
pub struct Checks {
    pub open: bool,
    page: List,
    board: List,
    wanted: Option<Wanted>,
    /// What was left out is listed, too.
    shows_fine: bool,
    /// What is not checked yet is listed.
    shows_missing: bool,
    is_page: bool,
}

/// What one can do about a finding.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Decision {
    /// This one is fine.
    Leave(usize),
    /// None of its kind matters here.
    Hide(usize),
    /// Takes back that one is fine.
    Mind(usize),
    /// Takes back that a kind is hidden.
    Unhide(usize),
    /// The part goes where it is wanted.
    Put(usize),
    /// The part is wanted where it is.
    Keep(usize),
    /// Shows how tall parts may be.
    Heights,
    /// Takes the repair that is shown.
    Repair,
    /// Another command settles it.
    Run(Command),
}

#[derive(Default)]
struct Looked {
    found: Vec<Finding>,
    fine: Vec<Finding>,
    hidden: Vec<Kind>,
    trouble: Option<String>,
    wanted: Option<Wanted>,
}

/// The same finding with another way to name its kind.
pub(crate) fn renamed<A, B>(f: ecad_finding::Finding<A>, kind: B) -> ecad_finding::Finding<B> {
    ecad_finding::Finding {
        kind,
        severity: f.severity,
        message: f.message,
        at: f.at,
        sheet: f.sheet,
        layer: f.layer,
        items: f.items,
        rule: f.rule,
        wanted: f.wanted,
        actual: f.actual,
        path: f.path,
        details: f.details,
        excluded: f.excluded,
    }
}

impl Looked {
    fn sorted(mut self) -> Looked {
        self.found.sort_by_key(|f| (Reverse(f.severity), f.kind.place(), f.sheet));
        self
    }

    fn at_pages(design: &Design, nets: &Nets) -> Looked {
        let settings = Settings::of(design);
        let mut found = ecad_erc::check(design, &settings, None);
        found.retain(|f| f.severity != Severity::Ignore);
        let found = found.into_iter().map(|f| {
            let kind = Kind::Page(f.kind);
            renamed(f, kind)
        });
        let (mut fine, mut found): (Vec<_>, Vec<_>) = found.partition(|f| f.excluded.is_some());
        let decided = Decided::of(design);
        for f in join::slips(design, nets) {
            let slip = f.kind;
            let f = renamed(f, Kind::Join(slip));
            match decided.is_fine(slip, &f) {
                _ if decided.is_hidden(slip) => {}
                true => fine.push(f),
                false => found.push(f),
            }
        }
        let usual = Settings::default();
        let is_hidden = |k: &OnPage| usual.wants(*k) && !settings.wants(*k);
        let hidden = OnPage::ALL.iter().copied().filter(is_hidden).map(Kind::Page);
        let hidden = hidden.chain(decided.hidden()).collect();
        Looked { found, fine, hidden, ..Looked::default() }.sorted()
    }

    fn at_board(board: &Board, wanted: Option<Wanted>) -> Looked {
        let components = wanted.as_ref().map(|w| w.1.as_slice());
        let checked = ecad_drc::check_against(board.clone(), components, false);
        // What is still to be connected is work, not a mistake, and has lines and a count.
        let found = checked.findings.into_iter().filter(|f| f.kind != OnBoard::UnconnectedItems);
        let found = found.filter(|f| f.severity != Severity::Ignore).map(|f| {
            let kind = Kind::Board(f.kind);
            renamed(f, kind)
        });
        let (fine, mut found): (Vec<_>, Vec<_>) = found.partition(|f| f.excluded.is_some());
        found.extend(unmet(board));
        let trouble =
            checked.rule_error.map(|e| format!("The file with the rules is not used: {e}"));
        let more = checked.left_out;
        let too_many = format!("{more} more things are too close to each other than listed here");
        let trouble = trouble.or((more > 0).then_some(too_many));
        let hidden = checked.hidden.into_iter().map(Kind::Board).collect();
        Looked { found, fine, hidden, trouble, wanted }.sorted()
    }
}

/// The parts that are not where a person wants them, or taller than they may be.
fn unmet(board: &Board) -> impl Iterator<Item = Finding> {
    let places = misplaced(board).into_iter().map(|b| (Unmet::Place, b));
    let all = places.chain(too_tall(board).into_iter().map(|b| (Unmet::Height, b)));
    all.filter_map(|(kind, b)| {
        let f = board.footprints.iter().find(|f| f.node == b.node)?;
        let at = f.transform.translate;
        let mut finding = Finding::new(Kind::Wish(kind), Severity::Error, b.text, at);
        let name = f.reference().to_owned();
        finding.items.push(Involved { node: b.node, uuid: String::new(), sheet: None, at, name });
        Some(finding)
    })
}

/// What to do about a finding, for kinds that come up often.
fn remedy_of(f: &Finding) -> Option<&'static str> {
    if f.kind == Kind::Board(OnBoard::Clearance) && is_within_part(f) {
        return Some(
            "Both pads belong to one part, whose footprint is made like that. Say that this is fine, or \
             choose another footprint.",
        );
    }
    remedy(f.kind)
}

/// Whether it is about two pads of the same part, as in "Pad 2 [GND] of JP1 on F.Cu".
fn is_within_part(f: &Finding) -> bool {
    let part = |name: &str| {
        let (_, after) = name.strip_prefix("Pad ")?.rsplit_once(" of ")?;
        after.split(" on ").next().map(str::to_owned)
    };
    match f.items.as_slice() {
        [a, b] => part(&a.name).is_some_and(|p| Some(p) == part(&b.name)),
        _ => false,
    }
}

/// What to do about a kind of finding.
fn remedy(kind: Kind) -> Option<&'static str> {
    let kind = match kind {
        Kind::Page(k) => k,
        Kind::Join(k) => return Some(k.remedy()),
        Kind::Board(k) => return remedy_on_board(k),
        Kind::Wish(Unmet::Place) => return None,
        Kind::Wish(Unmet::Height) => {
            return Some(
                "Take a lower part, put it on the other side, or allow more height at the board's edge (O).",
            );
        }
    };
    Some(match kind {
        OnPage::PinNotConnected => {
            "Draw a wire to it. If it stays open on purpose, put a “Not used” mark on it."
        }
        OnPage::PinNotDriven => {
            "This input gets no signal. Join it to an output, or to a supply through a resistor."
        }
        OnPage::PowerPinNotDriven => {
            "Nothing says where this supply comes from. Place the power symbol PWR_FLAG where power \
             enters the board, such as at a connector."
        }
        OnPage::PinToPin => "Two pins of these types work against each other on one net.",
        OnPage::HierLabelMismatch => {
            "The label on the page and the pin of the sheet symbol above need the same name."
        }
        OnPage::LabelDangling => "Move the label onto a wire or a pin.",
        OnPage::IsolatedPinLabel => {
            "Nothing else has this name. Check the spelling, or label the other end, too."
        }
        OnPage::NoConnectConnected => "Take away the mark, or the wire at this pin.",
        OnPage::NoConnectDangling => "This mark belongs on the end of a pin. Move or delete it.",
        OnPage::WireDangling => {
            "This wire leads nowhere. Join its ends to something, or delete it."
        }
        OnPage::UnconnectedWireEndpoint => {
            "One end hangs free. Join it to something, or shorten it."
        }
        OnPage::EndpointOffGrid => {
            "It may look joined and not be. Move it onto the grid, where all pins meet."
        }
        OnPage::Unannotated => "Number the parts to give each one a name of its own.",
        OnPage::DuplicateReference => "Two parts have one name. Rename one, or number the parts.",
        OnPage::MultipleNetNames => "Only one of these names is used for the net. Keep that one.",
        OnPage::SimilarLabels | OnPage::SimilarPower | OnPage::SimilarLabelAndPower => {
            "These names differ only in capital letters, so they are two nets. Is one meant?"
        }
        OnPage::MissingUnit | OnPage::MissingPowerPin | OnPage::MissingInputPin => {
            "A part of this chip is not on any page. Place it, so that its pins are connected."
        }
        _ => return None,
    })
}

fn remedy_on_board(kind: OnBoard) -> Option<&'static str> {
    Some(match kind {
        OnBoard::Clearance => "These are too close, and could touch once made. Move one away.",
        OnBoard::Creepage => {
            "Dirt and damp can let current creep along the surface here. Move them apart, or put a \
             slot between them."
        }
        OnBoard::ShortingItems | OnBoard::TracksCrossing => {
            "Copper of two nets touches here. Move one away, or change to another layer with a via."
        }
        OnBoard::CopperEdgeClearance => {
            "Copper this near to the edge can be cut when boards are separated. Move it inwards."
        }
        OnBoard::HoleClearance | OnBoard::HoleToHole => {
            "Drills wander a little. Leave more room around this hole."
        }
        OnBoard::HolesCoLocated => "One hole lies in another. Delete one of them.",
        OnBoard::TrackDangling => "This track ends nowhere. Go on with it, or delete the rest.",
        OnBoard::ViaDangling => "This via joins nothing on one side. Use it, or delete it.",
        OnBoard::TrackWidth => "This width is outside of the rules for its net. Set another one.",
        OnBoard::AnnularWidth => {
            "Too little copper is left around the hole. Make the pad or via larger, or the hole \
             smaller."
        }
        OnBoard::DrillOutOfRange => "The board house may not have this drill. Set another size.",
        OnBoard::CourtyardsOverlap => {
            "These parts need the same room, and may not fit both. Move them apart."
        }
        OnBoard::StarvedThermal => {
            "Few bridges join this pad to the area around it. Give them room to reach it."
        }
        OnBoard::IsolatedCopper => "This piece of an area is joined to nothing.",
        OnBoard::SolderMaskBridge => {
            "No mask is left between these pads, so solder can flow from one to the other."
        }
        OnBoard::SilkOverCopper | OnBoard::SilkEdgeClearance => {
            "The print is cut off here. Move the text if one should be able to read it."
        }
        OnBoard::SilkOverlap => "Two prints lie on each other. Move one to keep both readable.",
        OnBoard::InvalidOutline => "The outline has to be one closed line. Join its open ends.",
        OnBoard::MissingFootprint => {
            "The schematic has this part and the board does not. Update the board to bring it over."
        }
        OnBoard::ExtraFootprint => {
            "The schematic does not have this part. Add it there, or delete it here."
        }
        OnBoard::DuplicateFootprints => {
            "Two parts have one name. Delete the copy, or give it a name of its own."
        }
        OnBoard::NetConflict => {
            "This pad is connected in another way than in the schematic. Update the board to bring \
             it over."
        }
        OnBoard::FootprintSymbolMismatch | OnBoard::FootprintSymbolFieldMismatch => {
            "Board and schematic say different things about this part. Update the board to take \
             over what the schematic says."
        }
        OnBoard::FootprintFiltersMismatch => {
            "The symbol lists which footprints fit, and this is none of them. Compare the pins \
             before you keep it."
        }
        OnBoard::LibFootprintIssues => {
            "So nobody can tell whether this footprint is up to date. The board can be made \
             without it."
        }
        OnBoard::LibFootprintMismatch => {
            "Fine if you changed it on purpose. Otherwise the library may have a newer one."
        }
        _ => return None,
    })
}

impl Checks {
    /// The finding that is shown, if it is about this very state.
    pub(crate) fn shown_on(
        &self,
        doc: &Document,
        other: Option<&Document>,
    ) -> Option<(usize, &Finding)> {
        let list = self.list();
        let i = list.shown.filter(|_| list.running.is_none() && list.seen.is(doc, other))?;
        Some((i, list.found.as_ref()?.get(i)?))
    }

    /// Takes findings off the list at once that a repair has settled. The next look finds the rest.
    pub(crate) fn settle(&mut self, mut is_settled: impl FnMut(usize, &Finding) -> bool) {
        let list = self.list_mut();
        list.shown = None;
        let mut at = 0;
        list.found.iter_mut().for_each(|all| {
            all.retain(|f| {
                at += 1;
                !is_settled(at - 1, f)
            })
        });
    }

    fn list(&self) -> &List {
        if self.is_page { &self.page } else { &self.board }
    }

    fn list_mut(&mut self) -> &mut List {
        if self.is_page { &mut self.page } else { &mut self.board }
    }

    /// What was found in what is shown as it is now, or `None` while that is not known.
    pub fn found(&self) -> Option<&[Finding]> {
        let list = self.list();
        list.found.as_deref().filter(|_| list.running.is_none())
    }

    /// How many are left out of the list by decisions: single ones, and kinds.
    pub fn left_out(&self) -> [usize; 2] {
        [self.list().fine.len(), self.list().hidden.len()]
    }
}

/// Harmless ones that one command settles all together.
fn is_quiet(f: &Finding) -> bool {
    matches!(f.kind, Kind::Board(_)) && f.severity != Severity::Error && settles(f.kind).is_some()
}

/// How many things there are to look at. What one command settles is one thing.
fn to_look_at<'a>(all: impl Iterator<Item = &'a Finding>) -> usize {
    let (quiet, rest): (Vec<_>, Vec<_>) = all.partition(|f| is_quiet(f));
    rest.len() + usize::from(!quiet.is_empty())
}

fn count(all: &[Finding], severity: Severity) -> usize {
    all.iter().filter(|f| f.severity == severity).count()
}

impl App {
    /// Looks at what is shown in the background if it has changed.
    pub(crate) fn look_at_checks(&mut self) {
        let Some(doc) = &self.doc else { return };
        let other = self.other.as_ref().map(|o| &o.doc);
        let checks = &mut self.checks;
        checks.is_page = doc.is_schematic();
        let list = checks.list_mut();
        match list.running.as_ref().map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => return,
            Some(Err(TryRecvError::Disconnected)) => (list.running, list.found) = (None, None),
            Some(Ok(new)) => {
                (list.running, list.found, list.shown) = (None, Some(new.found), None);
                (list.fine, list.hidden, list.trouble) = (new.fine, new.hidden, new.trouble);
                checks.wanted = new.wanted.or(checks.wanted.take());
                self.guide.is_checked |= !doc.is_schematic();
            }
            None => {}
        }
        // Nothing is checked in the middle of a move, as a design is only tried out then.
        if checks.list().seen.is(doc, other) || self.moving.is_some() {
            return;
        }
        // Copper that is about to change would be looked at in vain, and so would be a board
        // whose schematic is about to come.
        let is_soon_other =
            self.copper_is_coming() || self.auto.is_busy() || self.is_loading_other();
        if !doc.is_schematic() && is_soon_other {
            return;
        }
        let (send, running) = channel();
        let wake = self.wake.clone();
        let is_schematic = doc.is_schematic();
        let nets = nets_of(other);
        let known = self.checks.wanted.clone().filter(|w| nets.is_some_and(|n| is_same(&w.0, n)));
        let list = self.checks.list_mut();
        list.seen = Seen::of(doc, other);
        list.running = Some(running);
        // The other half is only read again if it has changed.
        let half = if is_schematic { Some(doc) } else { other.filter(|_| known.is_none()) };
        let pages = half.and_then(|d| d.pages.as_ref());
        let design = pages.map(|p| (p.design.clone(), p.nets.clone()));
        let board = doc.board.clone();
        self.compute.pool.spawn(move || {
            let looked = match design {
                Some((design, nets)) if is_schematic => Looked::at_pages(&design, &nets),
                design => {
                    let read = |(design, nets): (Design, Arc<Nets>)| {
                        let all = design.components(&nets, Audience::Board);
                        (Arc::downgrade(&nets), Arc::new(all))
                    };
                    Looked::at_board(&board, known.or(design.map(read)))
                }
            };
            // Whoever changes the board next need not copy it.
            drop(board);
            if send.send(looked).is_ok() {
                wake();
            }
        });
    }

    /// What the way to a finished board says about mistakes on it: one tip for each kind.
    pub(crate) fn mistakes(&self) -> Option<Checked> {
        let found = self.checks.board.found.as_ref()?;
        // The step for placing the parts tells already where the board is behind the schematic.
        let is_told = |f: &Finding| {
            matches!(f.kind, Kind::Board(OnBoard::MissingFootprint | OnBoard::NetConflict))
        };
        let found: Vec<&Finding> = found.iter().filter(|f| !is_told(f)).collect();
        let tips = found.chunk_by(|a, b| a.kind == b.kind).filter_map(|group| {
            let first = group[0];
            let Kind::Board(kind) = first.kind else { return None };
            let is_error = first.severity == Severity::Error;
            let level = if is_error { Level::Problem } else { Level::Advice };
            let title = match group.len() {
                1 => kind.title().to_owned(),
                n => format!("{}, {n} times", kind.title()),
            };
            let help = remedy_of(first).unwrap_or_default();
            let mut tip = Tip::new(kind.key(), level, title).lesson("checks");
            tip.says = format!("{}. {help}", first.message);
            tip.nodes = first.items.iter().map(|i| i.node).collect();
            tip.at = Some(first.at);
            Some(tip)
        });
        let errors = found.iter().filter(|f| f.severity == Severity::Error).count();
        let places = if errors == 0 { to_look_at(found.iter().copied()) } else { errors };
        Some((tips.collect(), places))
    }

    /// Lets go of what was found in another project.
    pub(crate) fn forget_checks(&mut self) {
        let old = std::mem::take(&mut self.checks);
        let (page, board) = Default::default();
        self.checks = Checks { page, board, wanted: None, ..old };
    }

    pub(crate) fn shows_checks(&self) -> bool {
        self.checks.open && self.doc.is_some() && !self.is_at_start()
    }

    /// Selects what a finding is about, and brings it into view.
    pub fn show_finding(&mut self, i: usize) {
        let Some(doc) = &self.doc else { return };
        // Sheets may have gone since.
        let other = self.other.as_ref().map(|o| &o.doc);
        let found = self.checks.found().filter(|_| self.checks.list().seen.is(doc, other));
        let Some(f) = found.and_then(|all| all.get(i)) else { return };
        if doc.is_schematic() {
            let there = |sheet, node| Goal::There(sheet, Source::Node(node));
            let goals = f.items.iter().filter_map(|n| Some(there(n.sheet.or(f.sheet)?, n.node)));
            let goals: Vec<Goal> = goals.collect();
            self.checks.list_mut().shown = Some(i);
            return self.go_to_all(goals);
        }
        // What the board lacks has no place on it.
        if f.kind == Kind::Board(OnBoard::MissingFootprint) {
            self.checks.list_mut().shown = Some(i);
            return;
        }
        let targets: Vec<Target> = f.items.iter().filter_map(|n| doc.item_at(n.node)).collect();
        let place = Rect::of(f.path.iter().copied().chain([f.at])).grown(NEAR);
        self.leave_space();
        self.checks.list_mut().shown = Some(i);
        self.select(targets);
        // A track may cross the whole board. The place matters.
        self.camera.fly(place, self.insets(), f64::MAX);
    }

    /// Draws the way that was measured for the finding that is shown.
    pub(crate) fn measured_way(&mut self) {
        let Some(doc) = &self.doc else { return };
        let (list, other) = (self.checks.list(), self.other.as_ref().map(|o| &o.doc));
        if !self.checks.open || !list.seen.is(doc, other) {
            return;
        }
        let shown = self.checks.found().zip(list.shown).and_then(|(all, i)| all.get(i));
        let lines: Vec<[Pt; 2]> =
            shown.iter().flat_map(|f| f.path.windows(2)).map(|w| [w[0], w[1]]).collect();
        self.draw_lines(lines.into_iter().map(|l| (l, 2.0, theme::WARNING)));
    }

    /// Brings together where a part is and where it is wanted.
    fn settle_wish(&mut self, what: Decision) {
        match what {
            Decision::Put(i) | Decision::Keep(i) => {
                self.show_finding(i);
                if self.picked().is_empty() {
                    return;
                }
                match what {
                    Decision::Put(_) => self.put_there(),
                    _ => drop(self.set_place(keep::HERE)),
                }
            }
            _ => self.run(Command::Outline),
        }
    }

    /// Looks again, as something beside the board has changed.
    pub(crate) fn check_again(&mut self) {
        let list = self.checks.list_mut();
        (list.seen, list.shown) = (Seen::Nothing, None);
    }

    /// Saves a decision with the project, as KiCad does, and looks again.
    pub fn decide(&mut self, what: Decision) {
        if self.refuses() {
            return;
        }
        let Some(doc) = &self.doc else { return };
        let list = self.checks.list_mut();
        let other = self.other.as_ref().map(|o| &o.doc);
        // Names of things are only good for the state in which they were found.
        if list.running.is_some() || !list.seen.is(doc, other) {
            return;
        }
        let found = list.found.get_or_insert_default();
        let mut verdicts = Verdicts::of(doc);
        let words = match what {
            Decision::Leave(i) if i < found.len() => {
                verdicts.set_fine(found.remove(i), true);
                "Left out. It stays at the end of the list".to_owned()
            }
            Decision::Hide(i) if i < found.len() => {
                let kind = found[i].kind;
                verdicts.set_hidden(kind, true);
                found.retain(|f| f.kind != kind);
                format!("Hidden in this project: {}", kind.title())
            }
            Decision::Mind(i) if i < list.fine.len() => {
                verdicts.set_fine(list.fine.remove(i), false);
                "Back in the list".to_owned()
            }
            Decision::Unhide(i) if i < list.hidden.len() => {
                let kind = list.hidden.remove(i);
                verdicts.set_hidden(kind, false);
                format!("Back in the list: {}", kind.title())
            }
            _ => return,
        };
        let saved = verdicts.save();
        (list.seen, list.shown) = (Seen::Nothing, None);
        match saved {
            Ok(()) => self.tell(words, false),
            Err(e) => self.tell(format!("The project file could not be written: {e}"), true),
        }
    }

    /// How many findings there are, at the start of `rest`.
    pub(crate) fn finding_count(&mut self, rest: &mut Area) {
        let found = self.checks.list().found.as_ref();
        let Some(found) = found else { return };
        // On a board they are a step of the way.
        let is_on_way = self.panels && self.guide.path().is_some();
        if is_on_way && !self.on_schematic() && !self.checks.open {
            return;
        }
        // Open pins are counted at the step for the schematic already. What else is wrong with
        // them, such as that nothing feeds them, comes from that.
        let is_pin = |f: &&Finding| f.kind == Kind::Page(OnPage::PinNotConnected);
        let open_at: HashSet<_> = found.iter().filter(is_pin).map(|f| (f.sheet, f.at)).collect();
        // KiCad wants a flag wherever power comes in through a connector. The step for the
        // schematic knows connectors, and tells which supplies nothing feeds.
        let is_told = is_on_way && !self.checks.open;
        let is_open = |f: &&Finding| {
            let is_supply = f.kind == Kind::Page(OnPage::PowerPinNotDriven);
            open_at.contains(&(f.sheet, f.at)) || (is_told && is_supply)
        };
        let open = found.iter().filter(is_open).count();
        if found.len() == open && !self.checks.open {
            return;
        }
        let errors = count(found, Severity::Error);
        let open_errors = found.iter().filter(is_open);
        let open_errors = open_errors.filter(|f| f.severity == Severity::Error).count();
        let (words, color) = match (errors - open_errors, found.len() - open) {
            (_, 0) if self.on_schematic() => ("No other mistakes".to_owned(), theme::QUIET),
            (_, 0) => ("No mistakes".to_owned(), theme::QUIET),
            (0, _) => {
                let n = to_look_at(found.iter().filter(|f| !is_open(f)));
                (format!("{n} to look at"), theme::WARNING)
            }
            (1, _) => ("1 mistake".to_owned(), theme::ERROR),
            (n, _) => (format!("{n} mistakes"), theme::ERROR),
        };
        let is_good = found.len() == open;
        let style = text(theme::SMALL, theme::TEXT);
        let place = rest.cut_left(self.ui.width(&words, style) + 38.0);
        let r = self.ui.sense(id("findings"), place);
        if r.hovered || self.checks.open {
            self.ui.fill(place.inset(0.0, 3.0), theme::SMALL_RADIUS, theme::HOVER);
        }
        self.pad(Area { w: 26.0, ..place }, is_good, color);
        self.ui.text(Area { x: place.x + 27.0, ..place }, Side::Left, &words, style);
        if r.hovered {
            self.tip = Some((place, Command::Check));
        }
        if r.clicked {
            self.run(Command::Check);
        }
    }

    pub(crate) fn show_checks(&mut self, area: Area) {
        if area.w <= 0.0 || !self.shows_checks() {
            return;
        }
        self.dock(area);
        let mut rest = area;
        let mut head = rest.cut_top(40.0).inset(14.0, 5.0);
        let close = self.ui.icon_button("close checks", head.cut_right(30.0), Icon::Close, false);
        let title = text(theme::BODY, theme::TEXT).semibold();
        self.ui.text(head, Side::Left, "Mistakes", title);
        let (body, small) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
        let light = text(theme::SMALL, theme::TEXT);
        let pages = self.doc.as_ref().and_then(|d| d.pages.as_ref());
        let has_schematic = pages.is_some() || self.has_other_half();
        let list = self.checks.list();
        let empty = Vec::new();
        let found = list.found.as_ref().unwrap_or(&empty);
        let shown = list.shown;
        let (mut go, mut decision, mut more) = (None, None, None);
        let state = shown.and_then(|i| self.repairs.state(i));
        let progress = self.repairs.progress();
        let may_help = found.iter().filter(|f| repair::may_help(f)).count();
        let mut shows_fine = self.checks.shows_fine;
        let mut shows_missing = self.checks.shows_missing;
        self.ui.scrolled("checks", rest, |ui, at| {
            let mut y = at.y;
            let says = |ui: &mut Ui, y: &mut f32, words: &str, color| {
                let place = Area::new(at.x + 14.0, *y, at.w - 28.0, 1e4);
                *y += ui.paragraph(place, words, STEP, text(theme::SMALL, color)) + GAP;
            };
            if let Some(trouble) = &list.trouble {
                says(ui, &mut y, trouble, theme::WARNING);
            }
            match (&list.found, pages) {
                (None, Some(_)) => says(ui, &mut y, "Looking at the schematic…", theme::QUIET),
                (None, None) => says(ui, &mut y, "Looking at the board…", theme::QUIET),
                (Some(f), _) if f.is_empty() => {
                    let words = "None found. This list follows each change you make.";
                    says(ui, &mut y, words, theme::QUIET);
                }
                _ => {}
            }
            // What the program can do by itself comes first.
            if let Some((done, total)) = progress {
                let words = format!("Repairing, {done} of {total} looked at");
                says(ui, &mut y, &words, theme::QUIET);
                let row = Area::new(at.x, y, at.w, theme::BUTTON).inset(14.0, 0.0);
                y += theme::BUTTON + GAP;
                if ui.side_button("stop repairs", row, "Stop and keep these") {
                    decision = Some(Decision::Run(Command::Repair));
                }
            } else if may_help > 1 {
                let row = Area::new(at.x, y, at.w, theme::BUTTON).inset(14.0, 0.0);
                y += theme::BUTTON + GAP;
                if ui.side_button("repair all", row, "Repair all that can be") {
                    decision = Some(Decision::Run(Command::Repair));
                }
            }
            let mut start = 0;
            for group in found.chunk_by(|a, b| a.kind == b.kind) {
                let (kind, from) = (group[0].kind, start);
                start += group.len();
                // Those of a kind stand together, under what is wrong with them.
                let lines = ui.wrapped(kind.title(), at.w - 80.0, 3, body.medium());
                let h = lines.len() as f32 * STEP + 2.0 * GAP;
                let mut inner = Area::new(at.x, y, at.w, h).inset(14.0, GAP);
                y += h;
                let dot = inner.cut_left(16.0);
                let is_quiet = is_quiet(&group[0]);
                let color = match group[0].severity {
                    Severity::Error => theme::ERROR,
                    _ if is_quiet => theme::QUIET,
                    _ => theme::WARNING,
                };
                ui.fill(Area::new(dot.x, dot.y + 6.0, 7.0, 7.0), 3.5, color);
                let place = Area { h: STEP, ..inner.cut_right(34.0) };
                ui.text(place, Side::Right, &group.len().to_string(), small);
                for line in &lines {
                    ui.text(inner.cut_top(STEP), Side::Left, line, body.medium());
                }
                if let Some((label, way)) = settles(kind).filter(|_| is_quiet) {
                    let words =
                        "The board differs from the schematic. The update shows each change first.";
                    let row = Area::new(at.x + 30.0, y, at.w - 44.0, 1e4);
                    y += ui.paragraph(row, words, STEP, small) + GAP;
                    let place =
                        Area { h: theme::BUTTON, w: ui.width(label, body) + 20.0, y, ..row };
                    y += theme::BUTTON + GAP;
                    if ui.side_button(&format!("settle {from}"), place, label) {
                        decision = Some(way);
                    }
                }
                let most = if is_quiet { 0 } else { FEW };
                let is_short = !is_quiet && group.len() <= FEW + 1;
                let is_whole = is_short || list.whole.contains(&kind);
                let few = if is_whole { group.len() } else { most };
                for (i, f) in (from..).zip(&group[..few]) {
                    let is_shown = shown == Some(i);
                    let names: Vec<&str> = f.items.iter().map(|n| n.name.as_str()).collect();
                    let names = if names.is_empty() { f.message.clone() } else { names.join(", ") };
                    let wide = at.w - 44.0;
                    let (mut lines, mut help) = (vec![names], Vec::new());
                    if is_shown {
                        lines = ui.wrapped(&lines[0], wide, 6, body);
                        // On a board the message has the sizes.
                        let words = match (remedy_of(f), kind) {
                            (Some(r), Kind::Board(_) | Kind::Join(_) | Kind::Wish(_)) => {
                                format!("{}. {r}", f.message)
                            }
                            (Some(r), _) => r.to_owned(),
                            (None, _) => f.message.clone(),
                        };
                        help = ui.wrapped(&words, wide, 8, small);
                        for detail in f.details.iter().take(MOST_DETAILS) {
                            help.extend(ui.wrapped(detail, wide, 3, small));
                        }
                        if f.details.len() > MOST_DETAILS {
                            help.push(format!("And {} more.", f.details.len() - MOST_DETAILS));
                        }
                    }
                    let own = state.as_ref().filter(|_| is_shown);
                    let repair = match own {
                        Some(State::Ready(words)) => ui.wrapped(words, wide, 4, light),
                        Some(State::Working) => vec!["Looking for a repair…".to_owned()],
                        Some(State::No(why)) => ui.wrapped(why, wide, 4, small),
                        None => Vec::new(),
                    };
                    let is_ready = matches!(own, Some(State::Ready(_)));
                    let mut tall = (lines.len() + help.len() + repair.len()) as f32 * STEP;
                    tall += if repair.is_empty() { 0.0 } else { GAP };
                    tall += if is_ready { theme::BUTTON + 2.0 * GAP } else { 0.0 };
                    let h = if is_shown { tall + theme::BUTTON + 3.0 * GAP } else { theme::ROW };
                    let area = Area::new(at.x, y, at.w, h);
                    y += h;
                    if area.bottom() < rest.y || area.y > rest.bottom() {
                        continue;
                    }
                    let r = ui.sense(id(("finding", i)), area);
                    if is_shown {
                        ui.fill(area, 0.0, theme::PRESSED);
                    } else if r.hovered {
                        ui.fill(area, 0.0, theme::HOVER);
                    }
                    if r.clicked {
                        go = Some(i);
                    }
                    let mut inner = area.inset(14.0, if is_shown { GAP } else { 0.0 });
                    inner.cut_left(16.0);
                    if !is_shown {
                        // Only on another sheet one needs to know which.
                        let other = pages.filter(|p| f.sheet.is_some_and(|s| s != p.sheet));
                        let other = other.and_then(|p| p.design.sheets.get(f.sheet?));
                        if let Some(name) = other.map(|s| &s.own_name) {
                            let w = ui.width(name, small).min(90.0);
                            ui.text(inner.cut_right(w), Side::Right, name, small);
                            inner.cut_right(8.0);
                        }
                        ui.text(inner, Side::Left, &lines[0], body);
                        continue;
                    }
                    for line in &lines {
                        ui.text(inner.cut_top(STEP), Side::Left, line, body);
                    }
                    for line in &help {
                        ui.text(inner.cut_top(STEP), Side::Left, line, small);
                    }
                    inner.cut_top(GAP);
                    for line in &repair {
                        let style = if is_ready { light } else { small };
                        ui.text(inner.cut_top(STEP), Side::Left, line, style);
                    }
                    if is_ready {
                        inner.cut_top(GAP);
                        if ui.main_button("Repair", inner.cut_top(theme::BUTTON)) {
                            decision = Some(Decision::Repair);
                        }
                        inner.cut_top(GAP);
                    }
                    inner.cut_top(if repair.is_empty() { 0.0 } else { GAP });
                    let choices: &[(&str, Decision)] = match kind {
                        Kind::Wish(Unmet::Place) => &[
                            ("Put it there", Decision::Put(i)),
                            ("Keep it here", Decision::Keep(i)),
                        ],
                        Kind::Wish(Unmet::Height) => &[("Free height", Decision::Heights)],
                        _ => match settles(kind) {
                            Some(way) => &[way, ("This is fine", Decision::Leave(i))],
                            None => &[
                                ("This is fine", Decision::Leave(i)),
                                ("Hide this kind", Decision::Hide(i)),
                            ],
                        },
                    };
                    for &(label, choice) in choices {
                        let w = ui.width(label, body) + 20.0;
                        if ui.side_button(label, inner.cut_left(w), label) {
                            decision = Some(choice);
                        }
                        inner.cut_left(8.0);
                    }
                }
                if !is_whole {
                    let row = Area::new(at.x, y, at.w, theme::ROW);
                    y += theme::ROW;
                    let r = ui.sense(id(("more findings", from)), row);
                    if r.hovered {
                        ui.fill(row, 0.0, theme::HOVER);
                    }
                    if r.clicked {
                        more = Some(kind);
                    }
                    let mut inner = row.inset(14.0, 0.0);
                    inner.cut_left(16.0);
                    let words = match (is_quiet, group.len() - most) {
                        (true, 1) => "Show it".to_owned(),
                        (true, n) => format!("Show all {n}"),
                        (false, n) => format!("{n} more"),
                    };
                    ui.text(inner, Side::Left, &words, small);
                }
            }

            let left_out = list.fine.len() + list.hidden.len();
            y += GAP;
            if left_out > 0
                && fold(ui, at, &mut y, &format!("{left_out} left out"), &mut shows_fine)
            {
                let kinds = list.hidden.iter().enumerate();
                let kinds =
                    kinds.map(|(i, k)| (Decision::Unhide(i), format!("All: {}", k.title())));
                let single = list.fine.iter().enumerate();
                let single = single.map(|(i, f)| (Decision::Mind(i), f.message.clone()));
                for (n, (choice, words)) in kinds.chain(single).enumerate() {
                    let lines = ui.wrapped(&words, at.w - 44.0, 3, small);
                    let h = lines.len() as f32 * STEP + theme::BUTTON + 3.0 * GAP;
                    let area = Area::new(at.x, y, at.w, h);
                    y += h;
                    if area.bottom() < rest.y || area.y > rest.bottom() {
                        continue;
                    }
                    let mut inner = area.inset(14.0, GAP);
                    inner.cut_left(16.0);
                    for line in &lines {
                        ui.text(inner.cut_top(STEP), Side::Left, line, small);
                    }
                    inner.cut_top(GAP);
                    let label = "Show again";
                    let place = inner.cut_top(theme::BUTTON).cut_left(ui.width(label, body) + 20.0);
                    if ui.side_button(&format!("show again {n}"), place, label) {
                        decision = Some(choice);
                    }
                }
            }
            // A short list must not look like a promise.
            if !has_schematic {
                let words = "There is no schematic next to this board, so nobody compared the two.";
                says(ui, &mut y, words, theme::QUIET);
            }
            let missing: Vec<&str> = match pages {
                None => ecad_drc::unchecked().map(OnBoard::title).collect(),
                Some(_) => Vec::new(),
            };
            let words = match missing.len() {
                1 => "1 kind is not checked yet".to_owned(),
                n => format!("{n} kinds are not checked yet"),
            };
            if !missing.is_empty() && fold(ui, at, &mut y, &words, &mut shows_missing) {
                for title in missing {
                    let mut row = Area::new(at.x, y, at.w, STEP).inset(14.0, 0.0);
                    row.cut_left(16.0);
                    y += STEP;
                    ui.text(row, Side::Left, title, small);
                }
                y += GAP;
            }
            y - at.y
        });
        (self.checks.shows_fine, self.checks.shows_missing) = (shows_fine, shows_missing);
        if let Some(kind) = more {
            self.checks.list_mut().whole.push(kind);
        }
        if close {
            self.checks.open = false;
        }
        if let Some(decision @ (Decision::Put(_) | Decision::Keep(_) | Decision::Heights)) =
            decision
        {
            self.settle_wish(decision);
        } else if decision == Some(Decision::Repair) {
            self.repair();
        } else if let Some(Decision::Run(command)) = decision {
            self.run(command);
        } else if let Some(decision) = decision {
            self.decide(decision);
        } else if let Some(i) = go {
            self.show_finding(i);
        }
    }
}

/// The command that settles all findings of a kind.
fn settles(kind: Kind) -> Option<(&'static str, Decision)> {
    use OnBoard::*;
    let behind =
        [MissingFootprint, NetConflict, FootprintSymbolMismatch, FootprintSymbolFieldMismatch];
    match kind {
        Kind::Board(k) if behind.contains(&k) => {
            Some(("Update the board", Decision::Run(Command::Update)))
        }
        Kind::Page(OnPage::Unannotated | OnPage::DuplicateReference) => {
            Some(("Number the parts", Decision::Run(Command::Number)))
        }
        _ => None,
    }
}

/// A row that opens and closes what follows. Gives whether that is open.
fn fold(ui: &mut Ui, at: Area, y: &mut f32, words: &str, open: &mut bool) -> bool {
    let row = Area::new(at.x, *y, at.w, theme::ROW);
    *y += theme::ROW;
    let r = ui.sense(id(("fold", words)), row);
    if r.hovered {
        ui.fill(row, 0.0, theme::HOVER);
    }
    *open ^= r.clicked;
    let mut inner = row.inset(14.0, 0.0);
    let sign = if *open { Icon::Below } else { Icon::After };
    ui.icon(inner.cut_left(16.0), sign, 14.0, theme::QUIET);
    ui.text(inner, Side::Left, words, text(theme::SMALL, theme::QUIET));
    *open
}
