//! Asks for the name of a new board. One that is free stands there already, so Enter is enough.

use crate::app::{App, Request};
use crate::input::Key;
use crate::line::Line;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, id, text};
use std::path::{Path, PathBuf};

const FIELD: f32 = 34.0;

pub(crate) struct Naming {
    name: Line,
    /// Where the folder of the new project goes.
    folder: PathBuf,
}

impl Naming {
    pub fn line(&mut self) -> &mut Line {
        &mut self.name
    }

    fn path(&self) -> PathBuf {
        self.folder.join(self.name.text().trim())
    }

    /// Why this name does not work.
    fn trouble(&self) -> Option<String> {
        let name = self.name.text().trim();
        if name.is_empty() {
            return Some("Type a name".to_owned());
        }
        if let Some(c) = name.chars().find(|c| "/\\:*?\"<>|".contains(*c)) {
            return Some(format!("A name of a file cannot have {c} in it"));
        }
        if name.starts_with('.') || name.ends_with('.') {
            return Some("A name cannot begin or end with a dot".to_owned());
        }
        self.path().exists().then(|| format!("There is a {name} already. Type another name"))
    }
}

/// `Board 1`, or the next number that is free.
fn free_name(folder: &Path) -> String {
    let names = (1..).map(|n| format!("Board {n}"));
    names.into_iter().find(|n| !folder.join(n).exists()).unwrap_or_default()
}

/// As one reads it: from the home folder on.
fn shown(folder: &Path) -> String {
    let home = std::env::home_dir().filter(|h| !h.as_os_str().is_empty());
    match home.and_then(|h| folder.strip_prefix(h).ok().map(Path::to_owned)) {
        Some(rest) if rest.as_os_str().is_empty() => "your home folder".to_owned(),
        Some(rest) => rest.display().to_string(),
        None => folder.display().to_string(),
    }
}

impl App {
    /// Begins a new board, next to the folder of the project that is open or where boards go.
    pub(crate) fn name_board(&mut self) {
        let beside = self.doc.as_ref().and_then(|d| d.path.parent()?.parent());
        let beside = beside.filter(|p| !p.as_os_str().is_empty()).map(Path::to_owned);
        self.palette = None;
        let Some(folder) = beside.or_else(|| self.home.clone()) else {
            return self.requests.push(Request::NameProject);
        };
        self.naming = Some(Naming { name: Line::new(free_name(&folder)), folder });
    }

    pub(crate) fn show_naming(&mut self, window: Area) {
        let Some(mut naming) = self.naming.take() else { return };
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.45));
        let (mut go, mut close, mut elsewhere) = (false, false, false);
        let typed = std::mem::take(&mut self.ui.input.text);
        if !typed.is_empty() {
            naming.name.insert(&typed);
        }
        let mods = self.ui.input.mods;
        for key in std::mem::take(&mut self.ui.input.keys) {
            match key {
                Key::Enter if self.ui.focus().is_some() => self.ui.press_focus(),
                Key::Enter => go = true,
                Key::Escape => close = true,
                Key::Tab => self.ui.focus_next(mods.shift),
                key => {
                    naming.name.key(key, mods);
                }
            }
        }
        let w = 460.0f32.min(window.w - 24.0);
        let h = 40.0 + 22.0 + 14.0 + FIELD + 8.0 + 20.0 + 22.0 + 34.0;
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(8.0), w, h);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 20.0);
        let title = text(theme::TITLE, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(22.0), Side::Left, "Name your new board", title);
        rest.cut_top(14.0);
        let field = rest.cut_top(FIELD);
        self.ui.frame(field, theme::SMALL_RADIUS, theme::FIELD, theme::CONTROL);
        let style = text(theme::BODY, theme::TEXT);
        self.ui.typed(id("board name"), field.inset(10.0, 0.0), &mut naming.name, FIELD, style);
        rest.cut_top(8.0);
        let trouble = naming.trouble();
        let (words, color) = match &trouble {
            Some(why) => (why.clone(), theme::WARNING),
            None => (format!("It gets a folder in {}", shown(&naming.folder)), theme::QUIET),
        };
        self.ui.text(rest.cut_top(20.0), Side::Left, &words, text(theme::SMALL, color));
        rest.cut_top(22.0);
        let mut row = rest.cut_top(34.0);
        if trouble.is_none() {
            go |= self.ui.main_button("Begin", row.cut_right(90.0));
            row.cut_right(8.0);
        }
        close |= self.ui.side_button("Cancel new board", row.cut_right(90.0), "Cancel");
        elsewhere |= self.ui.side_button("elsewhere", row.cut_left(130.0), "Another folder");
        if go && trouble.is_none() {
            self.create(&naming.path());
        } else if elsewhere {
            self.requests.push(Request::NameProject);
        } else if !close {
            self.naming = Some(naming);
        }
    }
}
