//! Designs of other programs: they become a project of their own, and a page says what did not
//! come over as it was.

use crate::app::{App, Request};
use crate::document::Document;
use crate::input::Key;
use crate::project::file_of;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, text};
use ecad_formats::{Goal, Imported, Level, Report, import};
use std::path::Path;

const LINE: f32 = 19.0;

/// What there is to say about a design that was brought over.
pub struct Arrival(Imported);

/// Opens a file. A design of another program becomes a project first, next to it, or in `home`
/// if nothing can be written there.
pub(crate) fn open(
    path: &Path,
    home: Option<&Path>,
) -> Result<(Document, Option<Imported>), String> {
    let is_ours = path.extension().is_some_and(|e| e.to_string_lossy().starts_with("kicad_"));
    let imported = match is_ours {
        true => None,
        false => import(path, Goal::Beside(home)).map_err(|e| e.to_string())?,
    };
    let doc = match &imported {
        Some(i) => Document::open(&file_of(i.project.clone()))?,
        None => Document::open(path)?,
    };
    Ok((doc, imported))
}

impl App {
    pub(crate) fn arrive(&mut self, new: Imported) {
        let name = new.folder.file_name().unwrap_or_default().to_string_lossy();
        if new.report.notes.is_empty() {
            let words = format!("Everything came over. The project is in the new folder {name}");
            return self.tell(words, false);
        }
        self.arrival = Some(Arrival(new));
    }

    /// What is said about a design that was just brought over.
    pub fn import_report(&self) -> Option<&Report> {
        self.arrival.as_ref().map(|a| &a.0.report)
    }

    pub(crate) fn show_arrival(&mut self, window: Area) {
        let Some(arrival) = self.arrival.take() else { return };
        let Arrival(new) = &arrival;
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.45));
        let mut close = false;
        for key in std::mem::take(&mut self.ui.input.keys) {
            close |= matches!(key, Key::Enter | Key::Escape);
        }
        let w = 600.0f32.min(window.w - 24.0);
        let inside = w - 48.0;
        let tall = notes(&mut self.ui, &new.report, Area::new(0.0, -1e6, inside, 0.0));
        let list = tall.min((window.h - 210.0).max(LINE));
        let h = 36.0 + 22.0 + 22.0 + 14.0 + list + 18.0 + 34.0;
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(8.0), w, h);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 18.0);
        let head = text(theme::TITLE, theme::TEXT).semibold();
        let title = format!("Brought over from {}", new.source);
        self.ui.text(rest.cut_top(22.0), Side::Left, &title, head);
        let name = new.folder.file_name().unwrap_or_default().to_string_lossy();
        let words = format!("The project is in the new folder “{name}”, and these notes too");
        let quiet = text(theme::BODY, theme::QUIET);
        self.ui.text(rest.cut_top(22.0), Side::Left, &words, quiet);
        rest.cut_top(14.0);
        let place = rest.cut_top(list);
        self.ui.scrolled("import notes", place, |ui, at| notes(ui, &new.report, at));

        rest.cut_top(18.0);
        let mut row = rest.cut_top(34.0);
        close |= self.ui.main_button("Go on", row.cut_right(90.0));
        row.cut_right(8.0);
        let place = row.cut_right(120.0);
        self.ui.frame(place, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
        if self.ui.button("Show the folder", place, "Show the folder", false) {
            self.requests.push(Request::Show(new.folder.clone()));
        }
        if !close {
            self.arrival = Some(arrival);
        }
    }
}

/// Writes all notes from the top of an area on, and gives their height.
fn notes(ui: &mut Ui, report: &Report, at: Area) -> f32 {
    let mut y = at.y;
    for (level, title) in Report::TITLES {
        let mut all = report.notes.iter().filter(|n| n.level == level).peekable();
        if all.peek().is_none() {
            continue;
        }
        if y > at.y {
            y += 10.0;
        }
        let head = text(theme::BODY, theme::TEXT).medium();
        ui.text(Area::new(at.x, y, at.w, 24.0), Side::Left, title, head);
        y += 24.0;
        let color = if level == Level::Lost { theme::WARNING } else { theme::FAINT };
        for n in all {
            ui.fill(Area::new(at.x + 1.0, y + 7.0, 6.0, 6.0), 3.0, color);
            let place = Area::new(at.x + 18.0, y, at.w - 18.0 - 10.0, 40.0 * LINE);
            y += ui.paragraph(place, &n.line(), LINE, text(theme::BODY, theme::QUIET)) + 5.0;
        }
    }
    y - at.y
}
