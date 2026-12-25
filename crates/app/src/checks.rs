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

/// The list, the worst first.
#[derive(Default)]
pub struct Checks {
    pub open: bool,
    /// Of the schematic that is shown, or was shown before the last change.
    found: Option<Vec<Finding>>,
    /// The state that was looked at last. Each change makes new nets.
    seen: Weak<Nets>,
    running: Option<Receiver<Vec<Finding>>>,
    /// The one that was gone to last.
    shown: Option<usize>,
}

impl Checks {
    /// What was found in the schematic as it is now, or `None` while that is not known.
    pub fn found(&self) -> Option<&[Finding]> {
        self.found.as_deref().filter(|_| self.running.is_none())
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
            Some(Ok(found)) => {
                (checks.running, checks.found, checks.shown) = (None, Some(found), None);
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
            let mut found = ecad_erc::check(&design, &Settings::of(&design), None);
            found.retain(|f| f.excluded.is_none() && f.severity != Severity::Ignore);
            found.sort_by_key(|f| (std::cmp::Reverse(f.severity), f.sheet));
            if send.send(found).is_ok() {
                wake();
            }
        });
        checks.running = Some(running);
    }

    /// Lets go of what was found in another schematic.
    pub(crate) fn forget_checks(&mut self) {
        self.checks = Checks { open: self.checks.open, ..Checks::default() };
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
        let mut go = None;
        self.ui.scrolled("checks", rest, |ui, at| {
            let mut y = at.y;
            for (i, f) in found.iter().enumerate() {
                let lines = ui.wrapped(&f.message, at.w - 44.0, 3, body);
                let h = (lines.len() + 1) as f32 * STEP + 2.0 * GAP;
                let area = Area::new(at.x, y, at.w, h);
                y += h;
                if area.bottom() < rest.y || area.y > rest.bottom() {
                    continue;
                }
                let r = ui.sense(id(("finding", i)), area);
                if shown == Some(i) {
                    ui.fill(area, 0.0, theme::PRESSED);
                } else if r.hovered {
                    ui.fill(area, 0.0, theme::HOVER);
                }
                if r.clicked {
                    go = Some(i);
                }
                let mut inner = area.inset(14.0, GAP);
                let dot = inner.cut_left(16.0);
                let color = match f.severity {
                    Severity::Error => theme::ERROR,
                    _ => theme::WARNING,
                };
                ui.fill(Area::new(dot.x, dot.y + 6.0, 7.0, 7.0), 3.5, color);
                for line in &lines {
                    ui.text(inner.cut_top(STEP), Side::Left, line, body);
                }
                // Only on another sheet one needs to know which.
                let other = pages.filter(|p| f.sheet.is_some_and(|s| s != p.sheet));
                let other = other.and_then(|p| p.design.sheets.get(f.sheet?));
                if let Some(name) = other.map(|s| &s.own_name) {
                    let w = ui.width(name, small).min(110.0);
                    ui.text(inner.cut_right(w), Side::Right, name, small);
                    inner.cut_right(8.0);
                }
                let names: Vec<&str> = f.items.iter().map(|n| n.name.as_str()).collect();
                ui.text(inner, Side::Left, &names.join(", "), small);
            }
            y - at.y
        });
        if close {
            self.checks.open = false;
        }
        if let Some(i) = go {
            self.show_finding(i);
        }
    }
}
