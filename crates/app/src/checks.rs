//! What is most likely wrong in a schematic. It is looked for in the background after each change,
//! and a click on it goes to the place.

use crate::app::{App, Command};
use crate::document::Goal;
use crate::icons::Icon;
use crate::theme;
use crate::ui::{Area, Side, id, text};
use ecad_erc::{Kind, Settings, Severity};
use ecad_scene::Source;
use ecad_schematic::Nets;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

pub type Finding = ecad_erc::Finding<Kind>;

/// Between lines of a finding, and around it.
const STEP: f32 = 19.0;
const GAP: f32 = 7.0;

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
}

struct Looked {
    found: Vec<Finding>,
    fine: Vec<Finding>,
    hidden: Vec<Kind>,
}

/// The list, the worst first.
#[derive(Default)]
pub struct Checks {
    pub open: bool,
    /// Of the schematic that is shown, or was shown before the last change.
    found: Option<Vec<Finding>>,
    /// Those that someone looked at and decided to leave.
    fine: Vec<Finding>,
    /// Kinds that nobody wants to hear of here.
    hidden: Vec<Kind>,
    /// Both of these are listed, too.
    shows_fine: bool,
    /// The state that was looked at last. Each change makes new nets.
    seen: Weak<Nets>,
    running: Option<Receiver<Looked>>,
    /// The one that was gone to last.
    shown: Option<usize>,
}

/// What to do about a kind of finding, for those that come up often.
fn remedy(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::PinNotConnected => {
            "Draw a wire to it. If it stays open on purpose, put a “Not used” mark on it."
        }
        Kind::PinNotDriven => {
            "This input gets no signal. Join it to an output, or to a supply through a resistor."
        }
        Kind::PowerPinNotDriven => {
            "Nothing says where this supply comes from. Place the power symbol PWR_FLAG where power \
             enters the board, such as at a connector."
        }
        Kind::PinToPin => "Two pins of these types work against each other on one net.",
        Kind::HierLabelMismatch => {
            "The label on the page and the pin of the sheet symbol above need the same name."
        }
        Kind::LabelDangling => "Move the label onto a wire or a pin.",
        Kind::IsolatedPinLabel => {
            "Nothing else has this name. Check the spelling, or label the other end, too."
        }
        Kind::NoConnectConnected => "Take away the mark, or the wire at this pin.",
        Kind::NoConnectDangling => "This mark belongs on the end of a pin. Move or delete it.",
        Kind::WireDangling => "This wire leads nowhere. Join its ends to something, or delete it.",
        Kind::UnconnectedWireEndpoint => "One end hangs free. Join it to something, or shorten it.",
        Kind::EndpointOffGrid => {
            "It may look joined and not be. Move it onto the grid, where all pins meet."
        }
        Kind::Unannotated => "Number the parts to give each one a name of its own.",
        Kind::DuplicateReference => "Two parts have one name. Rename one, or number the parts.",
        Kind::MultipleNetNames => "Only one of these names is used for the net. Keep that one.",
        Kind::SimilarLabels | Kind::SimilarPower | Kind::SimilarLabelAndPower => {
            "These names differ only in capital letters, so they are two nets. Is one meant?"
        }
        Kind::MissingUnit | Kind::MissingPowerPin | Kind::MissingInputPin => {
            "A part of this chip is not on any page. Place it, so that its pins are connected."
        }
        _ => return None,
    })
}

impl Checks {
    /// What was found in the schematic as it is now, or `None` while that is not known.
    pub fn found(&self) -> Option<&[Finding]> {
        self.found.as_deref().filter(|_| self.running.is_none())
    }

    /// How many are left out of the list by decisions: single ones, and kinds.
    pub fn left_out(&self) -> [usize; 2] {
        [self.fine.len(), self.hidden.len()]
    }
}

fn count(all: &[Finding], severity: Severity) -> usize {
    all.iter().filter(|f| f.severity == severity).count()
}

impl App {
    /// Looks at the schematic in the background if it has changed.
    pub(crate) fn look_at_checks(&mut self) {
        let checks = &mut self.checks;
        match checks.running.as_ref().map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => return,
            Some(Err(TryRecvError::Disconnected)) => {
                (checks.running, checks.found) = (None, None);
            }
            Some(Ok(new)) => {
                (checks.running, checks.found, checks.shown) = (None, Some(new.found), None);
                (checks.fine, checks.hidden) = (new.fine, new.hidden);
            }
            None => {}
        }
        // Nothing is checked in the middle of a move, as the design is only tried out then.
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        if std::ptr::eq(checks.seen.as_ptr(), Arc::as_ptr(&pages.nets)) || self.moving.is_some() {
            return;
        }
        checks.seen = Arc::downgrade(&pages.nets);
        let (send, running) = channel();
        let (design, wake) = (pages.design.clone(), self.wake.clone());
        self.compute.pool.spawn(move || {
            let settings = Settings::of(&design);
            let mut found = ecad_erc::check(&design, &settings, None);
            found.retain(|f| f.severity != Severity::Ignore);
            let place = |k: Kind| Kind::ALL.iter().position(|a| *a == k);
            found.sort_by_key(|f| (std::cmp::Reverse(f.severity), place(f.kind), f.sheet));
            let (fine, found) = found.into_iter().partition(|f| f.excluded.is_some());
            let usual = Settings::default();
            let is_hidden = |k: &Kind| usual.wants(*k) && !settings.wants(*k);
            let hidden = Kind::ALL.iter().copied().filter(is_hidden).collect();
            if send.send(Looked { found, fine, hidden }).is_ok() {
                wake();
            }
        });
        checks.running = Some(running);
    }

    /// Lets go of what was found in another schematic.
    pub(crate) fn forget_checks(&mut self) {
        self.checks = Checks {
            open: self.checks.open,
            shows_fine: self.checks.shows_fine,
            ..Checks::default()
        };
    }

    pub(crate) fn shows_checks(&self) -> bool {
        self.checks.open && self.on_schematic() && !self.is_at_start()
    }

    /// Selects what a finding is about, and brings it into view.
    pub fn show_finding(&mut self, i: usize) {
        let pages = self.doc.as_ref().and_then(|d| d.pages.as_ref());
        // Sheets may have gone since.
        let is_new =
            pages.is_some_and(|p| std::ptr::eq(self.checks.seen.as_ptr(), Arc::as_ptr(&p.nets)));
        let found = self.checks.found().filter(|_| is_new);
        let Some(f) = found.and_then(|all| all.get(i)) else { return };
        let there = |sheet, node| Goal::There(sheet, Source::Node(node));
        let goals = f.items.iter().filter_map(|n| Some(there(n.sheet.or(f.sheet)?, n.node)));
        let goals: Vec<Goal> = goals.collect();
        self.checks.shown = Some(i);
        self.go_to_all(goals);
    }

    /// Saves a decision with the project, as KiCad does, and looks again.
    pub fn decide(&mut self, what: Decision) {
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let design = &pages.design;
        let checks = &mut self.checks;
        // Names of things are only good for the state in which they were found.
        let is_new = std::ptr::eq(checks.seen.as_ptr(), Arc::as_ptr(&pages.nets));
        if checks.running.is_some() || !is_new {
            return;
        }
        let found = checks.found.get_or_insert_default();
        // Read again, as KiCad may have changed them.
        let mut settings = Settings::of(design);
        let words = match what {
            Decision::Leave(i) if i < found.len() => {
                settings.exclude(design, &found.remove(i), "");
                "Left out of the list. The end of the list has it".to_owned()
            }
            Decision::Hide(i) if i < found.len() => {
                let kind = found[i].kind;
                settings.set_severity(kind, Severity::Ignore);
                found.retain(|f| f.kind != kind);
                format!("Hidden in this project: {}", kind.title())
            }
            Decision::Mind(i) if i < checks.fine.len() => {
                settings.include(design, &checks.fine.remove(i));
                "Back in the list".to_owned()
            }
            Decision::Unhide(i) if i < checks.hidden.len() => {
                let kind = checks.hidden.remove(i);
                settings.set_severity(kind, Settings::default().severity(kind));
                format!("Back in the list: {}", kind.title())
            }
            _ => return,
        };
        let saved = settings.save(design);
        (checks.seen, checks.shown) = (Weak::new(), None);
        match saved {
            Ok(()) => self.tell(words, false),
            Err(e) => self.tell(format!("The project file could not be written: {e}"), true),
        }
    }

    /// How many findings there are, at the start of `rest`.
    pub(crate) fn finding_count(&mut self, rest: &mut Area) {
        let found = self.checks.found.as_ref().filter(|_| self.on_schematic());
        let Some(found) = found else { return };
        // Open pins are counted at the step for the schematic already.
        let is_open = |f: &&Finding| f.kind == Kind::PinNotConnected;
        let open = found.iter().filter(is_open).count();
        if found.len() == open && !self.checks.open {
            return;
        }
        let errors = count(found, Severity::Error);
        let open_errors = found.iter().filter(is_open);
        let open_errors = open_errors.filter(|f| f.severity == Severity::Error).count();
        let (words, color) = match (errors - open_errors, found.len() - open) {
            (_, 0) => ("No other mistakes".to_owned(), theme::QUIET),
            (0, n) => (format!("{n} to look at"), theme::WARNING),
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
        if area.w <= 0.0 {
            return;
        }
        self.dock(area);
        let mut rest = area;
        let mut head = rest.cut_top(40.0).inset(14.0, 5.0);
        let close = self.ui.icon_button("close checks", head.cut_right(30.0), Icon::Close, false);
        let title = text(theme::BODY, theme::TEXT).semibold();
        self.ui.text(head, Side::Left, "Mistakes", title);
        let (body, small) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
        let empty = Vec::new();
        let found = self.checks.found.as_ref().unwrap_or(&empty);
        if found.is_empty() {
            let words = match self.checks.found {
                Some(_) => "None found. This list follows each change you make.",
                None => "Looking at the schematic…",
            };
            self.ui.paragraph(rest.inset(14.0, 0.0), words, STEP, small);
        }
        let pages = self.doc.as_ref().and_then(|d| d.pages.as_ref());
        let shown = self.checks.shown;
        let (mut go, mut decision) = (None, None);
        let (fine, hidden) = (&self.checks.fine, &self.checks.hidden);
        let mut unfolded = self.checks.shows_fine;
        self.ui.scrolled("checks", rest, |ui, at| {
            let mut y = at.y;
            for (i, f) in found.iter().enumerate() {
                let is_shown = shown == Some(i);
                // Those of a kind stand together, under what is wrong with them.
                if i == 0 || found[i - 1].kind != f.kind {
                    let lines = ui.wrapped(f.kind.title(), at.w - 74.0, 3, body);
                    let h = lines.len() as f32 * STEP + 2.0 * GAP;
                    let mut inner = Area::new(at.x, y, at.w, h).inset(14.0, GAP);
                    y += h;
                    let dot = inner.cut_left(16.0);
                    let color = match f.severity {
                        Severity::Error => theme::ERROR,
                        _ => theme::WARNING,
                    };
                    ui.fill(Area::new(dot.x, dot.y + 6.0, 7.0, 7.0), 3.5, color);
                    let count = found[i..].iter().take_while(|o| o.kind == f.kind).count();
                    let place = Area { h: STEP, ..inner.cut_right(30.0) };
                    ui.text(place, Side::Right, &count.to_string(), small);
                    for line in &lines {
                        ui.text(inner.cut_top(STEP), Side::Left, line, body.medium());
                    }
                }
                let names: Vec<&str> = f.items.iter().map(|n| n.name.as_str()).collect();
                let names = if names.is_empty() { f.message.clone() } else { names.join(", ") };
                let wide = at.w - 44.0;
                let (mut lines, mut help) = (vec![names], Vec::new());
                if is_shown {
                    lines = ui.wrapped(&lines[0], wide, 6, body);
                    let words = remedy(f.kind).map_or(f.message.clone(), str::to_owned);
                    help = ui.wrapped(&words, wide, 6, small);
                }
                let tall = (lines.len() + help.len()) as f32 * STEP;
                let h = match is_shown {
                    true => tall + theme::BUTTON + 3.0 * GAP,
                    false => theme::ROW,
                };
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
                // Only on another sheet one needs to know which.
                let other = pages.filter(|p| f.sheet.is_some_and(|s| s != p.sheet));
                let other = other.and_then(|p| p.design.sheets.get(f.sheet?));
                if let Some(name) = other.map(|s| &s.own_name).filter(|_| !is_shown) {
                    let w = ui.width(name, small).min(90.0);
                    ui.text(inner.cut_right(w), Side::Right, name, small);
                    inner.cut_right(8.0);
                }
                if !is_shown {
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
                let choices =
                    [("This is fine", Decision::Leave(i)), ("Hide this kind", Decision::Hide(i))];
                for (label, choice) in choices {
                    let w = ui.width(label, body) + 20.0;
                    if ui.side_button(label, inner.cut_left(w), label) {
                        decision = Some(choice);
                    }
                    inner.cut_left(8.0);
                }
            }
            let count = fine.len() + hidden.len();
            if count == 0 {
                return y - at.y;
            }
            y += GAP;
            let head = Area::new(at.x, y, at.w, theme::ROW);
            y += theme::ROW;
            let r = ui.sense(id("left out"), head);
            if r.hovered {
                ui.fill(head, 0.0, theme::HOVER);
            }
            unfolded ^= r.clicked;
            let mut inner = head.inset(14.0, 0.0);
            let sign = if unfolded { Icon::Below } else { Icon::After };
            ui.icon(inner.cut_left(16.0), sign, 14.0, theme::QUIET);
            ui.text(inner, Side::Left, &format!("{count} left out"), small);
            if !unfolded {
                return y - at.y;
            }
            let kinds = hidden.iter().enumerate();
            let kinds = kinds.map(|(i, k)| (Decision::Unhide(i), format!("All: {}", k.title())));
            let single = fine.iter().enumerate();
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
                let place = inner.cut_top(theme::BUTTON).cut_left(ui.width(label, body) + 24.0);
                if ui.side_button(&format!("show again {n}"), place, label) {
                    decision = Some(choice);
                }
            }
            y - at.y
        });
        self.checks.shows_fine = unfolded;
        if let Some(decision) = decision {
            return self.decide(decision);
        }
        if close {
            self.checks.open = false;
        }
        if let Some(i) = go {
            self.show_finding(i);
        }
    }
}
