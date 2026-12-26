//! "What is this?" A small window beside whatever is under the pointer says what it is.

use crate::app::{App, Command};
use crate::document::Target;
use crate::explain::Explained;
use crate::rooms::Rooms;
use crate::theme;
use crate::ui::{Area, Side, text};
use ecad_geom::{Pt, pt};
use ecad_guide::lesson;

const WIDTH: f32 = 320.0;
/// Around the text.
const PAD: f32 = 14.0;
/// Between lines of text.
const STEP: f32 = 19.0;
/// From the pointer.
const GAP: f32 = 18.0;

/// An answer that is shown.
pub(crate) struct Asked {
    what: Explained,
    at: Place,
}

#[derive(Clone, Copy)]
enum Place {
    Design(Pt),
    /// A button.
    Window(Area),
}

impl App {
    /// Says what is under the pointer, or else what is selected. Asked again, it opens the lesson.
    pub(crate) fn ask_what(&mut self) {
        if let Some(asked) = self.asked.take()
            && let Some(id) = asked.what.lesson
        {
            return self.read(id);
        }
        if let Some((area, command)) = self.tipped.filter(|(_, c)| *c != Command::What) {
            let lesson = about(command).and_then(lesson);
            let what = Explained {
                title: command.title(self.doc.as_ref()).to_owned(),
                says: lesson.map(|l| l.short.clone()).into_iter().collect(),
                lesson: lesson.map(|l| l.id),
            };
            self.asked = lesson.map(|_| Asked { what, at: Place::Window(area) });
            return;
        }
        let Some(doc) = &self.doc else { return };
        let under = self.pointer.filter(|p| self.is_on_design(*p));
        let found = under.map(|p| self.pick(p)).unwrap_or_default();
        let explain = |t: &Target| doc.explain(*t, self.unit);
        if let Some(what) = found.iter().find_map(explain) {
            self.asked = Some(Asked { what, at: Place::Design(self.first_place()) });
            return;
        }
        let Some(what) = doc.selection.iter().find_map(explain) else {
            return self.tell("Point at a part, a pin or a track, then ask again.".into(), false);
        };
        let area = doc.bounds_of(&doc.selection);
        let side = if self.camera.flipped() { area.min.x } else { area.max.x };
        let at = Place::Design(pt(side, (area.min.y / 2) + (area.max.y / 2)));
        self.asked = Some(Asked { what, at });
    }

    /// The answer that is shown.
    pub fn asked(&self) -> Option<&Explained> {
        self.asked.as_ref().map(|a| &a.what)
    }

    /// Closes the answer. Gives `false` if there was none.
    pub(crate) fn stop_asking(&mut self) -> bool {
        self.asked.take().is_some()
    }

    pub(crate) fn show_asked(&mut self, rooms: Rooms, window: Area) {
        let Some(Asked { what, at }) = self.asked.take() else { return };
        let title = text(theme::TITLE, theme::TEXT).semibold();
        let body = text(theme::BODY, theme::TEXT);
        let w = WIDTH - 2.0 * PAD;
        let title_step = 22.0;
        let heads = self.ui.wrapped(&what.title, w, 3, title).len() as f32;
        let lines: Vec<f32> =
            what.says.iter().map(|s| self.ui.wrapped(s, w, 12, body).len() as f32).collect();
        let more = what.lesson.and_then(lesson);
        let mut h = 2.0 * PAD + heads * title_step + 4.0;
        h += lines.iter().map(|n| n * STEP + 6.0).sum::<f32>();
        h += if more.is_some() { 34.0 } else { 0.0 };

        // Beside the thing, on the side with more room, and never over it.
        let k = self.ui.scale as f64;
        let (room, near, y) = match at {
            Place::Design(p) => {
                let p = self.camera.to_screen([p.x as f64, p.y as f64]);
                let [x, y] = p.map(|v| (v / k) as f32);
                (rooms.design, Area::new(x - GAP, y, 2.0 * GAP, 0.0), y - 30.0)
            }
            Place::Window(a) => {
                (window, Area { x: a.x - 8.0, w: a.w + 16.0, ..a }, a.bottom() + 8.0)
            }
        };
        let fits_right = near.right() + WIDTH <= room.right() - 8.0;
        let x = if fits_right { near.right() } else { near.x - WIDTH };
        let x = x.min(room.right() - WIDTH - 8.0).max(room.x + 8.0);
        let y = y.min(room.bottom() - h - 8.0).max(room.y + 8.0);
        let area = Area::new(x, y, WIDTH, h);
        let on_design = self.pointer.is_some_and(|p| self.is_on_design(p));
        let pressed = self.ui.input.pressed.is_some() && on_design && !self.ui.hovers(area);
        self.ui.panel(area);

        let mut rest = area.inset(PAD, PAD);
        self.ui.paragraph(rest.cut_top(heads * title_step), &what.title, title_step, title);
        rest.cut_top(4.0);
        for (says, n) in what.says.iter().zip(lines) {
            self.ui.paragraph(rest.cut_top(n * STEP + 1.0), says, STEP, body);
            rest.cut_top(5.0);
        }
        if let Some(more) = more {
            rest.cut_top(6.0);
            let row = rest.cut_top(28.0);
            let row = Area::new(area.x + 4.0, row.y, area.w - 8.0, row.h);
            let clicked = self.ui.button("asked more", row, "", false);
            let mut words = row.inset(PAD - 4.0, 0.0);
            let keys = text(theme::SMALL, theme::QUIET);
            self.ui.text(words.cut_right(24.0), Side::Right, self.keys_for(Command::What), keys);
            let label = format!("Lesson: {}", more.title);
            self.ui.text(words, Side::Left, &label, text(theme::BODY, theme::TEXT).medium());
            if clicked {
                return self.read(more.id);
            }
        }
        // A click elsewhere goes on with the work.
        if !pressed {
            self.asked = Some(Asked { what, at });
        }
    }
}

/// The lesson that belongs to a command.
fn about(command: Command) -> Option<&'static str> {
    use Command::*;
    Some(match command {
        Part => "schematic",
        Wire | Bus | Label | SelectNet => "net",
        Power => "power",
        Unused => "open-pin",
        Number => "reference",
        Value => "value",
        Footprint | Usual => "footprint",
        Update | Switch => "update",
        Track | Pair | Route | NextLoose | Loose => "tracks",
        Lengths => "pairs",
        Zone | Fill => "ground-plane",
        Outline => "edge",
        Arrange => "placement",
        Check => "checks",
        Simulate => "heat",
        Live => "current",
        Make => "files",
        BoardText => "silkscreen",
        Front | Back | Copper | Default | OnFront | OnBack | Flip | Swap => "layers",
        _ => return None,
    })
}
