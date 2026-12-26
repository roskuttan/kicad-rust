//! How near to the real ones the chips of a running board are: a sign on the board for those that
//! are simpler or missing, and a list with the reasons.

use super::Live;
use super::list::{GAP, List, head, note};
use crate::app::App;
use crate::document::Document;
use crate::theme;
use crate::ui::{Area, Side, Ui, id, text};
use ecad_bench::{Likeness, Mark};
use ecad_board::Layer;

/// The size of a sign, and that of the smallest part that gets one on the board, in points.
const SIGN: f32 = 15.0;
const LEAST: f32 = 22.0;
/// So many names of alike parts stand in one row.
const NAMES: usize = 3;

/// In one or two words.
fn word(like: Likeness) -> &'static str {
    match like {
        Likeness::Program => "Real program",
        Likeness::Sheet => "By data sheet",
        Likeness::Typical => "Not checked",
        Likeness::Near => "Approximated",
        Likeness::Not => "Not simulated",
    }
}

/// `?` for what is missing, `~` for what is simpler, and a dot for the rest, hollow if nobody has
/// checked its figures.
fn sign(ui: &mut Ui, at: [f32; 2], like: Likeness) {
    let area = Area::new(at[0] - SIGN / 2.0, at[1] - SIGN / 2.0, SIGN, SIGN);
    let (letter, ink, back) = match like {
        Likeness::Not => ("?", theme::INK, theme::WARNING),
        Likeness::Near => ("~", theme::TEXT, theme::PANEL),
        Likeness::Typical => {
            let dot = area.inset(4.5, 4.5);
            return ui.frame(dot, dot.w / 2.0, theme::PANEL, theme::QUIET);
        }
        _ => return ui.fill(area.inset(4.5, 4.5), SIGN, theme::QUIET),
    };
    ui.frame(area, SIGN / 2.0, back, if back == theme::PANEL { theme::CONTROL } else { back });
    ui.text(area, Side::Center, letter, text(theme::SMALL, ink).semibold());
}

/// Parts that are alike in all that is said, the least real first.
fn alike<'a>(doc: &Document, marks: &'a [Mark]) -> Vec<(&'a Mark, Vec<u32>)> {
    let value = |p: u32| doc.board.footprints[p as usize].value();
    let mut out: Vec<(&Mark, Vec<u32>)> = Vec::new();
    for m in marks {
        let is_same = |o: &&mut (&Mark, Vec<u32>)| {
            (o.0.like, &o.0.says, value(o.0.part)) == (m.like, &m.says, value(m.part))
        };
        match out.iter_mut().find(is_same) {
            Some(own) => own.1.push(m.part),
            None => out.push((m, vec![m.part])),
        }
    }
    out.sort_by_key(|o| std::cmp::Reverse(o.0.like));
    out
}

/// What is said of a part, as a sentence.
fn sentence(mark: &Mark) -> String {
    let first = match mark.like {
        Likeness::Program => "Runs its real program, instruction by instruction",
        Likeness::Sheet => "Works as its data sheet says",
        Likeness::Typical if mark.sheet.is_some() => "Works by its data sheet as far as that goes",
        Likeness::Typical => {
            "Works as its data sheet says, but with typical values that nobody has checked against it yet"
        }
        Likeness::Near => "Works in a simpler way than the real one",
        Likeness::Not => "What it does is missing here",
    };
    let mut all = first.to_owned();
    if !mark.says.is_empty() {
        all = format!("{all}: {}", mark.says);
    }
    match (mark.like, &mark.sheet) {
        (Likeness::Near, None) => format!("{all}. Its values are typical ones, not checked."),
        (_, Some(sheet)) => format!("{all}. Compared with {sheet}."),
        _ => format!("{all}."),
    }
}

impl Live {
    pub(super) fn chips(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32) {
        let marks = self.shown.marks.clone();
        if marks.is_empty() {
            return;
        }
        head(ui, at, y, "How real the chips are");
        let all = alike(doc, &marks);
        for (mark, parts) in all.iter().take(self.few(List::Chips, all.len())) {
            let row = Area::new(at.x, *y, at.w, theme::ROW);
            *y += theme::ROW;
            let part = &doc.board.footprints[mark.part as usize];
            self.mark(ui, format!("chip {}", part.reference()), row);
            let r = ui.sense(id(("live chip", mark.part)), row);
            if r.hovered {
                ui.fill(row, 0.0, theme::HOVER);
            }
            let is_open = self.told_of == Some(mark.part);
            if r.clicked {
                self.told_of = (!is_open).then_some(mark.part);
            }
            let mut inner = row.inset(14.0, 0.0);
            let place = inner.cut_left(20.0);
            sign(ui, [place.x + SIGN / 2.0, place.y + place.h / 2.0], mark.like);
            let small = text(theme::SMALL, theme::QUIET);
            ui.text(inner.cut_right(94.0), Side::Right, word(mark.like), small);
            let name = |p: &u32| doc.board.footprints[*p as usize].reference();
            let mut names: Vec<&str> = parts.iter().take(NAMES).map(name).collect();
            let more = format!("+{}", parts.len().saturating_sub(NAMES));
            if parts.len() > NAMES {
                names.push(&more);
            }
            let used =
                ui.text(inner, Side::Left, &names.join(", "), text(theme::BODY, theme::TEXT));
            inner.cut_left(used + 8.0);
            if inner.w > 24.0 {
                ui.text(inner, Side::Left, part.value(), small);
            }
            if is_open {
                note(ui, at, y, &sentence(mark));
                *y += GAP;
            }
        }
        self.rest(ui, at, y, List::Chips, all.len());
    }
}

impl App {
    /// Puts signs at the parts on the board that aren't as real ones. Gives the words for the one
    /// under the pointer.
    pub(super) fn draw_marks(
        &mut self,
        doc: &Document,
        marks: &[Mark],
        design: Area,
        pointer: Option<[f32; 2]>,
    ) -> Option<(Area, String)> {
        let mut near = None;
        for mark in marks.iter().filter(|m| m.like >= Likeness::Near) {
            let Some(footprint) = doc.board.footprints.get(mark.part as usize) else { continue };
            if (footprint.side == Layer::B_CU) != self.camera.flipped() {
                continue;
            }
            let body = self.on_screen(doc.body(mark.part));
            if body.w.min(body.h) < LEAST {
                continue;
            }
            let at = [body.right() - SIGN * 0.6, body.y + SIGN * 0.6];
            self.ui.clipped(design, |ui| sign(ui, at, mark.like));
            let area = Area::new(at[0] - SIGN / 2.0, at[1] - SIGN / 2.0, SIGN, SIGN);
            if pointer.is_some_and(|p| area.has(p)) {
                near = Some((area, format!("{}: {}", footprint.reference(), sentence(mark))));
            }
        }
        near
    }
}
