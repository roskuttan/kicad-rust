//! What is most likely wrong in a schematic. It is looked for in the background after each change,
//! and a click on it goes to the place.

use crate::app::{App, Command};
use crate::document::Goal;
use crate::guide_view::LINE;
use crate::icons::Icon;
use crate::panels::BAR;
use crate::theme;
use crate::ui::{Area, Side, id, text};
use ecad_erc::{Kind, Settings, Severity};
use ecad_scene::Source;
use ecad_schematic::Nets;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

pub type Finding = ecad_erc::Finding<Kind>;

const WIDTH: f32 = 340.0;
const ROW: f32 = 46.0;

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

    /// Room that the list takes next to the tools, in points.
    pub(crate) fn checks_room(&self) -> f32 {
        if self.shows_checks() { WIDTH + theme::MARGIN } else { 0.0 }
    }

    fn shows_checks(&self) -> bool {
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

    /// How many findings there are, next to `area`. Gives where that ends.
    pub(crate) fn finding_count(&mut self, area: Area) -> f32 {
        let Some(found) = self.checks.found.as_ref().filter(|_| self.on_schematic()) else {
            return area.right();
        };
        let (words, color) = match (count(found, Severity::Error), found.len()) {
            (_, 0) => ("No mistakes found".to_owned(), theme::ACCENT),
            (0, 1) => ("1 thing to look at".to_owned(), theme::WARNING),
            (0, n) => (format!("{n} things to look at"), theme::WARNING),
            (1, _) => ("1 mistake".to_owned(), theme::ERROR),
            (n, _) => (format!("{n} mistakes"), theme::ERROR),
        };
        let style = text(theme::SMALL, theme::TEXT);
        let w = self.ui.width(&words, style) + 38.0;
        let place = Area::new(area.right() + 8.0, area.y, w, area.h);
        self.ui.panel(place);
        let r = self.ui.sense(id("findings"), place);
        if r.hovered || self.checks.open {
            self.ui.fill(place.inset(3.0, 3.0), theme::SMALL_RADIUS, theme::HOVER);
        }
        self.ui.fill(Area::new(place.x + 12.0, place.y + 11.0, 6.0, 6.0), 3.0, color);
        let mut inner = place;
        inner.cut_left(26.0);
        self.ui.text(inner, Side::Left, &words, style);
        if r.clicked {
            self.run(Command::Check);
        }
        place.right()
    }

    pub(crate) fn show_checks(&mut self, window: Area) {
        if !self.shows_checks() {
            return;
        }
        let tools = if self.panels { 46.0 + theme::MARGIN } else { 0.0 };
        let y = 2.0 * theme::MARGIN + BAR;
        let bottom = window.h - 2.0 * theme::MARGIN - LINE - self.scripts.height();
        let empty = Vec::new();
        let found = self.checks.found.as_ref().unwrap_or(&empty);
        let h = 42.0 + (found.len().max(1) as f32 * ROW) + 8.0;
        let area = Area::new(theme::MARGIN + tools, y, WIDTH, h.min(bottom - y).max(42.0 + ROW));
        self.ui.panel(area);
        let mut rest = area;
        let mut head = rest.cut_top(42.0).inset(theme::PADDING, 6.0);
        let close = self.ui.icon_button("close checks", head.cut_right(30.0), Icon::Close, false);
        let title = text(theme::BODY, theme::TEXT).semibold();
        self.ui.text(head, Side::Left, "What to look at", title);
        rest.h -= 8.0;
        let (body, small) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
        if found.is_empty() {
            let words = match self.checks.found {
                Some(_) => "Nothing looks wrong",
                None => "Looking at the schematic…",
            };
            self.ui.text(rest.inset(theme::PADDING, 0.0), Side::Left, words, small);
        }
        let pages = self.doc.as_ref().and_then(|d| d.pages.as_ref());
        let mut go = None;
        self.ui.scrolled("checks", rest, |ui, at| {
            for (i, f) in found.iter().enumerate() {
                let area = Area::new(at.x + 6.0, at.y + i as f32 * ROW, at.w - 12.0, ROW);
                if area.bottom() < rest.y || area.y > rest.bottom() {
                    continue;
                }
                let r = ui.sense(id(("finding", i)), area);
                if self.checks.shown == Some(i) {
                    ui.fill(area, theme::SMALL_RADIUS, theme::PRESSED);
                } else if r.hovered {
                    ui.fill(area, theme::SMALL_RADIUS, theme::HOVER);
                }
                if r.clicked {
                    go = Some(i);
                }
                let mut inner = area.inset(6.0, 4.0);
                let dot = inner.cut_left(16.0);
                let color = match f.severity {
                    Severity::Error => theme::ERROR,
                    _ => theme::WARNING,
                };
                ui.fill(Area::new(dot.x + 2.0, dot.y + 7.0, 6.0, 6.0), 3.0, color);
                ui.text(inner.cut_top(20.0), Side::Left, &f.message, body);
                // Only on another sheet one needs to know which.
                let other = pages.filter(|p| f.sheet.is_some_and(|s| s != p.sheet));
                if let Some(name) =
                    other.and_then(|p| p.design.sheets.get(f.sheet?)).map(|s| &s.own_name)
                {
                    let w = ui.width(name, small).min(110.0);
                    ui.text(inner.cut_right(w), Side::Right, name, small);
                    inner.cut_right(8.0);
                }
                let names: Vec<&str> = f.items.iter().map(|n| n.name.as_str()).collect();
                ui.text(inner, Side::Left, &names.join(", "), small);
            }
            found.len() as f32 * ROW
        });
        if close {
            self.checks.open = false;
        }
        if let Some(i) = go {
            self.show_finding(i);
        }
    }
}
