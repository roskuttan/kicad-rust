//! Only looking at a design: nothing can change it, neither a slip of the hand nor a key.

use crate::app::{App, Command};
use crate::icons::Icon;
use crate::theme;
use crate::ui::{Area, Side, id, text};
use std::io::ErrorKind;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Looking {
    /// Changes are allowed.
    #[default]
    No,
    /// Asked for, for all that is opened in this window.
    Chosen,
    /// The file that is open cannot be written.
    Sealed,
}

/// Whether this file is there but must not be written.
fn is_sealed(file: &Path) -> bool {
    let opened = std::fs::OpenOptions::new().append(true).open(file);
    let sealed = [ErrorKind::PermissionDenied, ErrorKind::ReadOnlyFilesystem];
    opened.is_err_and(|e| sealed.contains(&e.kind()))
}

impl App {
    pub fn looks_only(&self) -> bool {
        self.looking != Looking::No
    }

    /// Whether changes are not allowed now. Then it says so.
    pub(crate) fn refuses(&mut self) -> bool {
        if self.looks_only() {
            let keys = self.keys_for(Command::Look);
            self.tell(format!("You are only looking. {keys} allows changes"), false);
        }
        self.looks_only()
    }

    pub(crate) fn look_or_not(&mut self) {
        if self.looks_only() {
            self.looking = Looking::No;
            return self.tell("Changes are allowed".to_owned(), false);
        }
        self.settle();
        self.cancel_move();
        self.drop_tool();
        // What still runs would change it later.
        (self.auto, self.layouts, self.tidying, self.around) = Default::default();
        self.looking = Looking::Chosen;
        self.tell("Now nothing can be changed by accident".to_owned(), false);
    }

    /// Looks at whether a file that was just opened can be written at all.
    pub(crate) fn look_at_seal(&mut self, file: &Path) {
        if self.looking == Looking::Chosen {
            return;
        }
        self.looking = if is_sealed(file) { Looking::Sealed } else { Looking::No };
        if self.looking == Looking::Sealed {
            self.tell("This file cannot be written, so you can only look".to_owned(), false);
        }
    }

    /// Says in the bar at the top that nothing can be changed, and leads out of it.
    pub(crate) fn looking_sign(&mut self, row: &mut Area) {
        let style = text(theme::BODY, theme::TEXT).medium();
        let words = if row.w > 420.0 { "Only looking" } else { "" };
        let w = self.ui.width(words, style) + if words.is_empty() { 32.0 } else { 46.0 };
        let place = row.cut_right(w + 8.0).inset(0.0, 6.0);
        let place = Area { w, ..place };
        let r = self.ui.sense(id("only looking"), place);
        let lit = self.ui.glide(id("only looking lit"), r.hovered as u8 as f32);
        let edge = theme::PANEL_EDGE.mix(theme::CONTROL, lit);
        self.ui.frame(place, theme::SMALL_RADIUS, theme::PANEL.mix(theme::HOVER, lit), edge);
        let mut inner = place;
        self.ui.icon(inner.cut_left(32.0), Icon::Eye, 16.0, theme::TEXT);
        self.ui.text(inner, Side::Left, words, style);
        if r.hovered {
            self.tip = Some((place, Command::Look));
        }
        if r.clicked {
            self.run(Command::Look);
        }
    }
}
