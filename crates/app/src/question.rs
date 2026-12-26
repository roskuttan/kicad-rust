//! Questions that must be answered before work could get lost.

use crate::app::{App, Request};
use crate::document::Document;
use crate::input::Key;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, text};
use std::path::PathBuf;

/// What was asked for, and waits for the answer.
#[derive(Clone, PartialEq, Debug)]
pub enum Next {
    Close,
    Open(PathBuf),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Question {
    /// The board has changes that are not in its file.
    Unsaved(Next),
    /// Another program has written the file.
    ChangedElsewhere(Option<Next>),
    /// The program ended before this was saved.
    Lost,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Answer {
    Save,
    Leave,
    Cancel,
}

impl App {
    /// Leaves the project, but asks first if changes would be lost.
    pub fn leave(&mut self, next: Next) {
        self.cancel_move();
        self.put_back();
        self.palette = None;
        if let Next::Open(path) = &next
            && self.other.as_ref().is_some_and(|o| o.doc.path == *path)
        {
            return self.switch();
        }
        if self.is_unsaved() {
            self.question = Some(Question::Unsaved(next));
        } else {
            self.go_on(next);
        }
    }

    fn go_on(&mut self, next: Next) {
        match next {
            Next::Close => self.requests.push(Request::Close),
            Next::Open(path) => self.open(path),
        }
    }

    /// Saves as soon as the copper that belongs to the last change is there.
    pub(crate) fn save(&mut self, next: Option<Next>) {
        if self.copper_is_coming() {
            self.saving = Some(next);
            return;
        }
        let written = |(i, d): (usize, &Document)| i == 0 || d.is_unsaved();
        let conflict = self.halves().enumerate().any(|h| written(h) && h.1.changed_elsewhere());
        if conflict {
            self.question = Some(Question::ChangedElsewhere(next));
        } else {
            self.write(next);
        }
    }

    /// Goes on with saving that has waited.
    pub(crate) fn save_at_last(&mut self) {
        if self.saving.is_some()
            && !self.copper_is_coming()
            && let Some(next) = self.saving.take()
        {
            self.save(next);
        }
    }

    /// Saves what is shown, and the other half of the project if it was changed.
    fn write(&mut self, next: Option<Next>) {
        let Some(doc) = &mut self.doc else { return };
        let other = self.other.as_mut().map(|o| &mut o.doc).filter(|d| d.is_unsaved());
        match doc.save().and_then(|()| other.map_or(Ok(()), Document::save)) {
            Ok(()) => {
                self.save_wishes();
                self.retitle();
                self.tell("Saved".to_owned(), false);
                if let Some(next) = next {
                    self.go_on(next);
                }
            }
            Err(e) => self.tell(format!("Could not save: {e}"), true),
        }
    }

    pub(crate) fn ask(&mut self, window: Area) {
        let Some(question) = self.question.clone() else { return };
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.45));
        let name = self.doc.as_ref().map(|d| d.name()).unwrap_or_default();
        let note;
        let (title, note, choices): (_, &str, &[(&str, Answer)]) = match question {
            Question::Unsaved(_) => (
                format!("Save the changes to {name}?"),
                "Without saving they are lost.",
                &[
                    ("Save", Answer::Save),
                    ("Don't save", Answer::Leave),
                    ("Cancel", Answer::Cancel),
                ],
            ),
            Question::ChangedElsewhere(_) => (
                format!("{name} was changed by another program"),
                "Saving replaces what that program wrote.",
                &[("Save anyway", Answer::Save), ("Cancel", Answer::Cancel)],
            ),
            Question::Lost => {
                let Some(lost) = self.rescue.as_ref().and_then(|r| r.lost.first()) else {
                    self.question = None;
                    return;
                };
                note = format!("The program stopped {}, before you saved.", lost.age());
                (
                    format!("Bring back your changes to {}?", lost.name()),
                    &note,
                    &[
                        ("Bring them back", Answer::Save),
                        ("Throw away", Answer::Leave),
                        ("Later", Answer::Cancel),
                    ],
                )
            }
        };
        let head = text(theme::TITLE, theme::TEXT).semibold();
        let quiet = text(theme::BODY, theme::QUIET);
        let button = text(theme::BODY, theme::INK).semibold();
        let row: f32 = choices.iter().map(|c| self.ui.width(c.0, button) + 40.0).sum();
        let inside = self.ui.width(&title, head).max(self.ui.width(note, quiet)).max(row - 8.0);
        let w = (inside + 49.0).max(380.0).min(window.w - 24.0);
        let h = 146.0;
        let area = Area::new((window.w - w) / 2.0, (window.h - h) * 0.4, w, h);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 20.0);
        self.ui.text(rest.cut_top(22.0), Side::Left, &title, head);
        self.ui.text(rest.cut_top(26.0), Side::Left, note, quiet);
        rest.cut_top(24.0);
        let mut row = rest.cut_top(34.0);

        let mut answer = None;
        for key in std::mem::take(&mut self.ui.input.keys) {
            answer = match key {
                Key::Enter => Some(Answer::Save),
                Key::Escape => Some(Answer::Cancel),
                _ => answer,
            };
        }
        for (i, (label, choice)) in choices.iter().enumerate() {
            let place = row.cut_right(self.ui.width(label, button) + 32.0);
            row.cut_right(8.0);
            let clicked = if i == 0 {
                self.ui.main_button(label, place)
            } else {
                self.ui.side_button(label, place, label)
            };
            if clicked {
                answer = Some(*choice);
            }
        }
        let Some(answer) = answer else { return };
        self.question = None;
        match (answer, question) {
            (Answer::Cancel, Question::Lost) => self.ask_later(),
            (Answer::Leave, Question::Lost) => self.throw_away(),
            (Answer::Save, Question::Lost) => self.bring_back(),
            (Answer::Cancel, _) => {}
            (Answer::Leave, Question::Unsaved(next)) => self.go_on(next),
            (Answer::Leave, Question::ChangedElsewhere(_)) => {}
            (Answer::Save, Question::Unsaved(next)) => self.save(Some(next)),
            (Answer::Save, Question::ChangedElsewhere(next)) => self.write(next),
        }
    }
}
