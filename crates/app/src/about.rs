//! What the app is called, which version it is, and whose work is in it.

use crate::app::App;
use crate::input::Key;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, id, text};

const SAYS: [(&str, &str); 3] = [
    ("", "From a schematic to a board that is ready for the factory."),
    (
        "Free software",
        "Anyone may use, study, share and change it, under the GNU General Public License, version 3 \
         or later. It comes without any warranty.",
    ),
    (
        "Built on the work of KiCad",
        "It reads and writes KiCad's files and follows its rules, and the part libraries inside are \
         by the KiCad library team (CC-BY-SA 4.0). Falkonda is a project of its own: it is not \
         connected with the KiCad project, nor endorsed by it.",
    ),
];

impl App {
    pub fn is_about_open(&self) -> bool {
        self.about_open
    }

    pub(crate) fn open_about(&mut self) {
        self.palette = None;
        self.prefs_open = false;
        self.about_open = true;
    }

    pub(crate) fn show_about(&mut self, window: Area) {
        if !self.about_open {
            return;
        }
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.45));
        let mut close = std::mem::take(&mut self.ui.input.keys)
            .into_iter()
            .any(|k| matches!(k, Key::Escape | Key::Enter));
        let (w, h) = (460.0f32.min(window.w - 24.0), 370.0f32.min(window.h - 16.0));
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(8.0), w, h);
        // A click next to the page closes it too.
        let around = self.ui.sense(id("around the about page"), window);
        close |= around.clicked && !self.ui.hovers(area);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 20.0);
        let mut foot = rest.cut_bottom(34.0);
        rest.cut_bottom(12.0);

        let name = text(theme::LARGE, theme::TEXT).semibold();
        let mut head = rest.cut_top(28.0);
        let mark = self.ui.mark(head, 22.0, theme::TEXT);
        head.cut_left(mark);
        self.ui.text(head, Side::Left, crate::NAME, name);
        let small = text(theme::SMALL, theme::QUIET);
        let version = format!("Version {}", crate::VERSION);
        self.ui.text(rest.cut_top(20.0), Side::Left, &version, small);
        rest.cut_top(10.0);
        for (head, says) in SAYS {
            if !head.is_empty() && rest.h > 40.0 {
                self.ui.text(rest.cut_top(22.0), Side::Left, head, small.medium());
            }
            if rest.h > 20.0 {
                let used = self.ui.paragraph(rest, says, 20.0, text(theme::BODY, theme::TEXT));
                rest.cut_top(used + 12.0);
            }
        }
        close |= self.ui.main_button("Done", foot.cut_right(90.0));
        self.about_open = !close;
    }
}
