//! Preferences: how the app looks and how much of the computer it may use. They are kept in a
//! small text file.

use crate::app::{App, Request};
use crate::colors::Paints;
use crate::facts::Unit;
use crate::film::Films;
use crate::input::Key;
use crate::origin::Origin;
use crate::recent::own_file;
use crate::theme::{self, Color, Shade};
use crate::ui::{Area, Side, id, text};
use ecad_compute::Choice;
use std::num::NonZeroUsize;
use std::path::PathBuf;

/// Sizes of the interface to choose from, in percent.
const SIZES: [u32; 7] = [80, 90, 100, 110, 125, 150, 200];

#[derive(Clone, PartialEq, Debug)]
pub struct Prefs {
    /// The tool that one knows: its keys work here. Nobody was asked yet if there is none.
    pub origin: Option<Origin>,
    pub unit: Unit,
    /// Of the whole interface, in percent of what the system wants.
    pub size: u32,
    /// What work in the background may use.
    pub compute: Choice,
    /// How the pictures at the tools are shown. As the system wants it if there is none.
    pub films: Option<Films>,
    /// The colours of the window, and of the design in it.
    pub shade: Shade,
    pub paints: Paints,
    /// The parts that a project uses are copied into its folder when it is saved.
    pub keep_parts: bool,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            origin: None,
            unit: Unit::default(),
            size: 100,
            compute: Choice::default(),
            films: None,
            shade: Shade::default(),
            paints: Paints::default(),
            keep_parts: true,
        }
    }
}

/// A graphics card.
#[derive(Clone, PartialEq, Debug)]
pub struct Card {
    pub name: String,
    /// The processor does its work.
    pub software: bool,
    /// It draws this window.
    pub draws: bool,
}

impl Prefs {
    /// One setting on each line. What cannot be understood stays as it is by default.
    pub fn read(text: &str) -> Prefs {
        let mut p = Prefs::default();
        for (name, value) in text.lines().filter_map(|l| l.trim().split_once(' ')) {
            match name {
                "unit" => {
                    let unit = Unit::ALL.into_iter().find(|u| u.name() == value);
                    p.unit = unit.unwrap_or(p.unit);
                }
                "keys" => p.origin = Origin::ALL.into_iter().find(|o| o.code() == value),
                "size" => p.size = value.parse().ok().filter(|s| SIZES.contains(s)).unwrap_or(100),
                "cores" => p.compute.cores = value.parse().ok(),
                "pictures" => p.films = Films::ALL.into_iter().find(|f| f.name() == value),
                "colors" => {
                    let shade = Shade::ALL.into_iter().find(|s| s.code() == value);
                    p.shade = shade.unwrap_or_default();
                }
                "design" => p.paints = Paints::read(value),
                "parts" => p.keep_parts = value != "elsewhere",
                _ => {}
            }
        }
        p
    }

    pub fn write(&self) -> String {
        let cores = self.compute.cores.map_or("automatic".to_owned(), |n| n.to_string());
        let keys = self.origin.map_or(String::new(), |o| format!("keys {}\n", o.code()));
        let films = self.films.map_or(String::new(), |f| format!("pictures {}\n", f.name()));
        let colors = format!("colors {}\n{}", self.shade.code(), self.paints.write());
        let (unit, size) = (self.unit.name(), self.size);
        let parts = if self.keep_parts { "" } else { "parts elsewhere\n" };
        format!("{keys}unit {unit}\nsize {size}\ncores {cores}\n{films}{parts}{colors}")
    }
}

fn file() -> Option<PathBuf> {
    own_file("preferences", "XDG_CONFIG_HOME", ".config")
}

pub fn load() -> Prefs {
    let text = file().and_then(|f| std::fs::read_to_string(f).ok());
    text.map_or(Prefs::default(), |t| Prefs::read(&t))
}

/// Without a file they last until the app is closed.
pub fn save(prefs: &Prefs) {
    let Some(file) = file() else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, prefs.write());
}

impl App {
    pub(crate) fn open_prefs(&mut self) {
        self.palette = None;
        self.prefs_open = true;
        if self.cards.is_none() {
            self.requests.push(Request::FindCards);
        }
    }

    pub(crate) fn show_prefs(&mut self, window: Area) {
        if !self.prefs_open {
            return;
        }
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.45));
        let mut close = std::mem::take(&mut self.ui.input.keys)
            .into_iter()
            .any(|k| matches!(k, Key::Escape | Key::Enter));
        let mut new = self.prefs.clone();
        let cards = self.cards.clone();
        let rows = cards.as_ref().map_or(1, |c| c.len().max(1)) as f32;
        let (w, h) = (520.0f32.min(window.w - 24.0), 576.0 + rows * 24.0);
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(8.0), w, h);
        // A click next to the page closes it too.
        let around = self.ui.sense(id("around the preferences"), window);
        close |= around.clicked && !self.ui.hovers(area);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 18.0);
        let title = text(theme::TITLE, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(24.0), Side::Left, "Preferences", title);
        let head = text(theme::SMALL, theme::QUIET).medium();
        let body = text(theme::BODY, theme::TEXT);
        let small = text(theme::SMALL, theme::QUIET);

        rest.cut_top(12.0);
        let mut row = rest.cut_top(32.0);
        let names = Unit::ALL.map(|u| (u.name().to_owned(), u));
        if let Some(unit) = self.one_of("units", row.cut_right(168.0), &names, new.unit) {
            new.unit = unit;
        }
        self.ui.text(row, Side::Left, "Units", body);
        rest.cut_top(8.0);
        let mut row = rest.cut_top(32.0);
        let at = SIZES.iter().position(|s| *s == new.size).unwrap_or(2);
        let label = format!("{} %", new.size);
        if let Some(i) = self.stepper("size", row.cut_right(168.0), &label, at, 0..SIZES.len()) {
            new.size = SIZES[i];
        }
        self.ui.text(row, Side::Left, "Size of the interface", body);
        rest.cut_top(8.0);
        let mut row = rest.cut_top(32.0);
        let names = Films::ALL.map(|f| (f.name().to_owned(), f));
        if let Some(films) = self.one_of("pictures", row.cut_right(200.0), &names, self.films()) {
            new.films = Some(films);
        }
        self.ui.text(row, Side::Left, "Pictures at the tools", body);
        rest.cut_top(8.0);
        let mut row = rest.cut_top(32.0);
        let label = format!("{}…", new.shade.name());
        let colors = self.ui.side_button("choose colours", row.cut_right(168.0), &label);
        self.ui.text(row, Side::Left, "Colours", body);

        rest.cut_top(16.0);
        self.ui.text(rest.cut_top(20.0), Side::Left, "Keys as in", head);
        rest.cut_top(6.0);
        let names = Origin::ALL.map(|o| (o.name().to_owned(), o));
        let now = new.origin.unwrap_or(Origin::Here);
        if let Some(origin) = self.one_of("keys as in", rest.cut_top(32.0), &names, now) {
            new.origin = Some(origin);
        }

        rest.cut_top(16.0);
        self.ui.text(rest.cut_top(20.0), Side::Left, "Projects", head);
        rest.cut_top(4.0);
        let label = "Keep the parts in the project, so that it opens on any computer";
        if self.ui.check("keep parts", rest.cut_top(28.0), label, new.keep_parts) {
            new.keep_parts = !new.keep_parts;
        }

        rest.cut_top(20.0);
        self.ui.text(rest.cut_top(20.0), Side::Left, "Work in the background", head);
        rest.cut_top(6.0);
        let all = ecad_compute::cores();
        let mut row = rest.cut_top(32.0);
        let used = new.compute.cores_here();
        let label = format!("{used} of {all}");
        if let Some(n) = self.stepper("cores", row.cut_right(168.0), &label, used, 1..all + 1) {
            new.compute.cores = NonZeroUsize::new(n);
        }
        self.ui.text(row, Side::Left, "Processor cores", body);
        rest.cut_top(4.0);
        let automatic = new.compute.cores.is_none();
        let label = "Automatic: all but one, so that the window stays quick";
        if self.ui.check("automatic cores", rest.cut_top(28.0), label, automatic) {
            new.compute.cores = if automatic { NonZeroUsize::new(used) } else { None };
        }

        rest.cut_top(16.0);
        self.ui.text(rest.cut_top(20.0), Side::Left, "Graphics cards", head);
        rest.cut_top(4.0);
        match cards.as_deref() {
            None => drop(self.ui.text(rest.cut_top(24.0), Side::Left, "Looking for them…", small)),
            Some([]) => drop(self.ui.text(rest.cut_top(24.0), Side::Left, "None found", small)),
            Some(cards) => {
                for card in cards {
                    let mut row = rest.cut_top(24.0);
                    let note = match (card.draws, card.software) {
                        (true, true) => "draws the window, without a real card",
                        (true, false) => "draws the window",
                        (false, true) => "not a real card",
                        (false, false) => "",
                    };
                    let room = self.ui.width(note, small) + 12.0;
                    self.ui.text(row.cut_right(room), Side::Right, note, small);
                    self.ui.text(row, Side::Left, &card.name, body);
                }
            }
        }

        rest.cut_top(20.0);
        close |= self.ui.main_button("Done", rest.cut_top(34.0).cut_right(90.0));
        if new != self.prefs {
            self.set_prefs(new);
            self.requests.push(Request::Prefs);
        }
        self.prefs_open = !close;
        if colors {
            self.open_colors();
        }
    }

    /// Words next to each other, one of which is chosen.
    pub(crate) fn one_of<T: Copy + PartialEq>(
        &mut self,
        name: &str,
        mut area: Area,
        choices: &[(String, T)],
        now: T,
    ) -> Option<T> {
        self.ui.frame(area, theme::SMALL_RADIUS, theme::FIELD, theme::PANEL_EDGE);
        area = area.inset(3.0, 3.0);
        let w = area.w / choices.len() as f32;
        let mut chosen = None;
        for (label, value) in choices {
            let place = area.cut_left(w);
            if self.ui.button(&format!("{name} {label}"), place, label, *value == now) {
                chosen = Some(*value);
            }
        }
        chosen
    }

    /// A number with a button on each side. Gives the new place in `range`.
    fn stepper(
        &mut self,
        name: &str,
        area: Area,
        label: &str,
        at: usize,
        range: std::ops::Range<usize>,
    ) -> Option<usize> {
        self.ui.frame(area, theme::SMALL_RADIUS, theme::FIELD, theme::PANEL_EDGE);
        let mut row = area.inset(3.0, 3.0);
        let less = self.ui.button(&format!("{name} less"), row.cut_left(32.0), "−", false);
        let more = self.ui.button(&format!("{name} more"), row.cut_right(32.0), "+", false);
        self.ui.text(row, Side::Center, label, text(theme::BODY, theme::TEXT));
        let new = if less { at.checked_sub(1)? } else { at + more as usize };
        (new != at && range.contains(&new)).then_some(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_can_be_read() {
        let compute = Choice { cores: NonZeroUsize::new(3) };
        for p in [
            Prefs::default(),
            Prefs {
                origin: Some(Origin::EasyEda),
                unit: Unit::Inch,
                size: 125,
                compute,
                films: Some(Films::Still),
                shade: Shade::Light,
                paints: Paints::File("/a b/c d.json".into()),
                keep_parts: true,
            },
            Prefs {
                shade: Shade::Strong,
                paints: Paints::KiCad,
                keep_parts: false,
                ..Prefs::default()
            },
        ] {
            assert_eq!(Prefs::read(&p.write()), p);
        }
        // From another version of the app, or changed by hand.
        let odd = Prefs::read("unit furlong\nsize 7\nkeys quill\ncores 0\nnonsense\ntheme light\n");
        assert_eq!(odd, Prefs::default());
    }
}
