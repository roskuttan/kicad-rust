//! "What is this?" A small window beside whatever is under the pointer says what it is.

use crate::app::{App, Command};
use crate::document::Target;
use crate::explain::{CLOSE, Explained};
use crate::guide::points;
use crate::rooms::Rooms;
use crate::theme;
use crate::ui::{Area, Side, Ui, text};
use crate::why::{About, Why};
use ecad_advice::{Because, Flaw, Judgement};
use ecad_board::Layer;
use ecad_geom::{Pt, Rect, pt};
use ecad_guide::lesson;
use ecad_scene::Source;
use ecad_sexpr::NodeId;

const WIDTH: f32 = 320.0;
/// Of the judgement of a whole board.
const WIDE: f32 = 460.0;
/// Flaws that are listed at once.
const FEW: usize = 6;
const ROW: f32 = 26.0;
/// What is shown around a track or via that is gone to, in nanometres.
const AROUND: i32 = 6_000_000;
/// Around the text.
const PAD: f32 = 14.0;
/// Between lines of text.
const STEP: f32 = 19.0;
/// The place of the sign before a reason.
const SIGN: f32 = 20.0;
const BUTTON: f32 = 28.0;
/// From the pointer.
const GAP: f32 = 18.0;

/// An answer that is shown.
pub(crate) struct Asked {
    what: Explained,
    at: Place,
    /// Why it is as it is, for copper and parts.
    pub why: Option<Why>,
    /// What one may want to do with it.
    offer: Option<Command>,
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
            let at = Place::Window(area);
            self.asked = lesson.map(|_| Asked { what, at, why: None, offer: None });
            return;
        }
        let under = self.pointer.filter(|p| self.is_on_design(*p));
        let found = under.map(|p| self.pick(p)).unwrap_or_default();
        if let Some((what, why, offer)) = found.iter().find_map(|t| self.explain(*t)) {
            self.asked = Some(Asked { what, at: Place::Design(self.first_place()), why, offer });
            return;
        }
        if self.ask_about_selection(Rect::EMPTY) {
            return;
        }
        if self.doc.is_none() {
            return;
        }
        if self.on_schematic() {
            let say = "Point at a part, a pin or a wire, then ask again.";
            return self.tell(say.into(), false);
        }
        let what = Explained { title: "This board".into(), says: Vec::new(), lesson: None };
        let (at, why) = (Place::Design(self.first_place()), self.begin_why(About::Board));
        self.asked = Some(Asked { what, at, why, offer: None });
    }

    /// What something is, the way to its reasons, and what one may want to do with it.
    fn explain(&self, target: Target) -> Option<(Explained, Option<Why>, Option<Command>)> {
        let doc = self.doc.as_ref()?;
        let mut what = doc.explain(target, self.unit)?;
        let why = match target {
            Target::Item(i) => self.begin_why(About::Copper(doc.item(i).source)),
            Target::Part(i) => self.begin_why(About::Part(i)),
            _ => None,
        };
        if why.as_ref().is_some_and(|w| w.is_part) {
            // The reasons say better what it is close to, and whether that is close enough.
            what.says.retain(|s| !s.ends_with(CLOSE));
        }
        let is_edge = match target {
            Target::Item(i) => match doc.item(i).source {
                Source::Shape(s) => doc.board.shapes[s as usize].layers.contains(Layer::EDGE),
                _ => false,
            },
            _ => false,
        };
        if is_edge {
            what.says.push(self.why_so_large(&doc.board));
        }
        let can_shrink = is_edge && self.halves().any(|d| d.is_schematic()) && !self.looks_only();
        Some((what, why, can_shrink.then_some(Command::Compare)))
    }

    /// Says what is selected, beside it and `around`. Gives `false` if nothing is.
    fn ask_about_selection(&mut self, around: Rect) -> bool {
        let Some(doc) = &self.doc else { return false };
        let found = doc.selection.iter().find_map(|t| self.explain(*t));
        let Some((what, why, offer)) = found else {
            return false;
        };
        let area = doc.bounds_of(&doc.selection).union(around);
        let side = if self.camera.flipped() { area.min.x } else { area.max.x };
        let at = Place::Design(pt(side, (area.min.y / 2) + (area.max.y / 2)));
        self.asked = Some(Asked { what, at, why, offer });
        true
    }

    /// Goes to a track or a via, and says why it is as it is.
    pub fn ask_about(&mut self, node: NodeId) {
        let Some(doc) = &self.doc else { return };
        let targets = doc.targets_of(&[node]);
        // With what is wrong there.
        let flaws = self.judgement().into_iter().flat_map(|j| &j.flaws).filter(|f| f.node == node);
        let marks = flaws.flat_map(|f| &f.because.marks).flat_map(|m| points(&m.shape));
        let area = doc.bounds_of(&targets).union(Rect::of(marks));
        self.leave_space();
        self.select(targets);
        if !area.is_empty() {
            let closest = 24.0 * self.ui.scale as f64 / 1e6;
            self.camera.fly(area.grown(AROUND), self.insets(), closest);
        }
        self.ask_about_selection(area);
    }

    /// The answer that is shown.
    pub fn asked(&self) -> Option<&Explained> {
        self.asked.as_ref().map(|a| &a.what)
    }

    /// The reasons that are shown with it, as far as they are known.
    pub fn why(&self) -> &[Because] {
        self.asked.as_ref().and_then(|a| a.why.as_ref()).map_or(&[], |w| &w.all)
    }

    /// What is thought of the whole board, if that was asked for.
    pub fn judgement(&self) -> Option<&Judgement> {
        self.asked.as_ref()?.why.as_ref()?.judged.as_ref()
    }

    /// Closes the answer. Gives `false` if there was none.
    pub(crate) fn stop_asking(&mut self) -> bool {
        self.asked.take().is_some()
    }

    pub(crate) fn show_asked(&mut self, rooms: Rooms, window: Area) {
        let Some(Asked { what, at, why, offer }) = self.asked.take() else { return };
        let title = text(theme::TITLE, theme::TEXT).semibold();
        let body = text(theme::BODY, theme::TEXT);
        let is_board = why.as_ref().is_some_and(|w| w.judged.is_some());
        let is_part = why.as_ref().is_some_and(|w| w.is_part);
        let width = if is_board { WIDE } else { WIDTH };
        let w = width - 2.0 * PAD;
        let title_step = 22.0;
        let heads = self.ui.wrapped(&what.title, w, 3, title).len() as f32;
        let reasons = why.as_ref().map_or(&[][..], |w| &w.all);
        // The reasons say in detail what follows the first sentence.
        let first = what.says.first().map(|s| s.split_once(". ").map_or(&**s, |s| s.0));
        let judged = why.as_ref().and_then(|w| w.judged.as_ref());
        let says: Vec<String> = match (first, reasons.is_empty()) {
            _ if judged.is_some() => judged.map(crate::why::summary).into_iter().collect(),
            (Some(first), false) if !is_part => {
                vec![format!("{}.", first.trim_end_matches('.'))]
            }
            _ => what.says.clone(),
        };
        let lines: Vec<f32> =
            says.iter().map(|s| self.ui.wrapped(s, w, 12, body).len() as f32).collect();
        let of_reason =
            |ui: &mut Ui, b: &Because| ui.wrapped(&b.says, w - SIGN, 12, body).len() as f32;
        let counts: Vec<f32> = reasons.iter().map(|b| of_reason(&mut self.ui, b)).collect();
        let is_working = why.as_ref().is_some_and(|w| w.is_working() && w.is_empty());
        let judged = why.as_ref().and_then(|w| w.judged.as_ref());
        let shown = judged.map_or(&[][..], |j| &j.flaws[why.as_ref().map_or(0, |w| w.from)..]);
        let shown = &shown[..shown.len().min(FEW)];
        let is_more = judged.is_some_and(|j| j.flaws.len() > FEW);
        let more = what.lesson.and_then(lesson);
        let mut h = 2.0 * PAD + heads * title_step + 4.0;
        h += lines.iter().map(|n| n * STEP + 6.0).sum::<f32>();
        h += counts.iter().map(|n| n * STEP + 6.0).sum::<f32>();
        h += reasons.iter().filter(|b| b.fix.is_some()).count() as f32 * (BUTTON + 8.0);
        h += shown.len() as f32 * ROW + if is_more { ROW + 6.0 } else { 0.0 };
        h += if offer.is_some() { BUTTON + 12.0 } else { 0.0 };
        h += if is_working { STEP + 6.0 } else { 0.0 };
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
        let fits_right = near.right() + width <= room.right() - 8.0;
        let x = if fits_right { near.right() } else { near.x - width };
        let x = x.min(room.right() - width - 8.0).max(room.x + 8.0);
        let y = y.min(room.bottom() - h - 8.0).max(room.y + 8.0);
        let area = Area::new(x, y, width, h);
        let on_design = self.pointer.is_some_and(|p| self.is_on_design(p));
        let pressed = self.ui.input.pressed.is_some() && on_design && !self.ui.hovers(area);
        self.ui.panel(area);

        let mut rest = area.inset(PAD, PAD);
        self.ui.paragraph(rest.cut_top(heads * title_step), &what.title, title_step, title);
        rest.cut_top(4.0);
        for (says, n) in says.iter().zip(lines) {
            self.ui.paragraph(rest.cut_top(n * STEP + 1.0), says, STEP, body);
            rest.cut_top(5.0);
        }
        let mut settled = None;
        for (i, (because, n)) in reasons.iter().zip(counts).enumerate() {
            let mut row = rest.cut_top(n * STEP + 1.0);
            let sign = Area { h: STEP, ..row.cut_left(SIGN) };
            crate::why::sign(&mut self.ui, Area { w: SIGN - 6.0, ..sign }, because.verdict);
            self.ui.paragraph(row, &because.says, STEP, body);
            rest.cut_top(5.0);
            if let Some(fix) = &because.fix {
                let mut row = rest.cut_top(BUTTON);
                row.cut_left(SIGN);
                let wide = self.ui.width(&fix.label, body) + 28.0;
                let name = format!("why {i}");
                if self.ui.side_button(&name, row.cut_left(wide), &fix.label) {
                    settled = Some(i);
                }
                rest.cut_top(8.0);
            }
        }
        let quiet = text(theme::BODY, theme::QUIET);
        if is_working {
            self.ui.text(rest.cut_top(STEP), Side::Left, "Working out why…", quiet);
            rest.cut_top(6.0);
        }
        let mut taken = None;
        if let Some(command) = offer {
            rest.cut_top(2.0);
            let mut row = rest.cut_top(BUTTON);
            let label = "Show smaller boards";
            let wide = self.ui.width(label, body) + 28.0;
            if self.ui.side_button(label, row.cut_left(wide), label) {
                taken = Some(command);
            }
            let keys = text(theme::SMALL, theme::QUIET);
            row.cut_left(10.0);
            self.ui.text(row, Side::Left, self.keys_for(command), keys);
            rest.cut_top(10.0);
        }
        let (mut goal, mut turns) = (None, false);
        for Flaw { node, part, net, because, .. } in shown {
            let row = rest.cut_top(ROW);
            let row = Area { x: area.x + 4.0, w: area.w - 8.0, ..row };
            if self.ui.button(&format!("flaw {node:?} {}", because.says), row, "", false) {
                goal = Some(*node);
            }
            let mut row = row.inset(PAD - 4.0, 0.0);
            let sign = Area { w: SIGN - 6.0, ..row.cut_left(SIGN) };
            crate::why::sign(&mut self.ui, sign, because.verdict);
            let net = self.doc.as_ref().map_or(String::new(), |d| match part {
                Some(i) => d.board.footprints[*i as usize].reference().to_owned(),
                None => d.net_name(*net).to_owned(),
            });
            let wide = self.ui.width(&net, quiet).min(row.w * 0.4);
            self.ui.text(row.cut_right(wide), Side::Right, &net, quiet);
            row.cut_right(10.0);
            self.ui.text(row, Side::Left, &because.says, body);
        }
        if let Some(j) = judged.filter(|_| is_more) {
            rest.cut_top(6.0);
            let row = rest.cut_top(ROW);
            let row = Area { x: area.x + 4.0, w: area.w - 8.0, ..row };
            turns = self.ui.button("more flaws", row, "", false);
            let from = why.as_ref().map_or(0, |w| w.from);
            let count = format!("{} to {} of {}", from + 1, from + shown.len(), j.flaws.len());
            let mut words = row.inset(PAD - 4.0, 0.0);
            self.ui.text(words.cut_right(110.0), Side::Right, &count, quiet);
            self.ui.text(words, Side::Left, "Show the next ones", body.medium());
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
        if let Some(node) = goal {
            self.asked = Some(Asked { what, at, why, offer });
            return self.ask_about(node);
        }
        let mut why = why;
        if let Some(why) = why.as_mut().filter(|_| turns) {
            why.turn(FEW);
        }
        // A click elsewhere goes on with the work.
        if let Some(command) = taken {
            return self.run(command);
        }
        if !pressed {
            self.asked = Some(Asked { what, at, why, offer });
        }
        if let Some(i) = settled {
            self.settle_why(i);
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
        Track | Pair | Fanout | Route | NextLoose | Loose => "tracks",
        Lengths => "pairs",
        Zone | Fill => "ground-plane",
        Outline => "edge",
        Arrange | Keep => "placement",
        Check => "checks",
        Simulate => "heat",
        Live => "current",
        Make => "files",
        BoardText => "silkscreen",
        Front | Back | Copper | Default | OnFront | OnBack | Flip | Swap => "layers",
        _ => return None,
    })
}
