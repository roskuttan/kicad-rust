//! How many copper layers a new board gets. The best number is worked out from its parts and taken
//! at once. Above the cut through the board stands why, and what another number would cost; a
//! click takes it, whatever we think of it.

use crate::app::{App, Command};
use crate::document::{Document, Target};
use crate::theme;
use crate::ui::{Area, Side, TextStyle, Ui, text};
use crate::whole::Again;
use ecad_board::{Board, Layer};
use ecad_roles::{Drawn, Roles};
use ecad_stackup::{Choice, MOST, Offer, offer, with_layers};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

const NUMBERS: f32 = 30.0;
const STEP: f32 = 17.0;
const SMALL: TextStyle = text(theme::SMALL, theme::QUIET);
/// The most lines of words.
const LINES: usize = 5;

/// What counts for the choice. Where the parts are does not matter.
#[derive(Clone, Copy, PartialEq)]
struct About {
    parts: usize,
    nets: usize,
    thickness: i32,
}

impl About {
    fn of(board: &Board) -> About {
        About { parts: board.footprints.len(), nets: board.nets.len(), thickness: board.thickness }
    }
}

#[derive(Default)]
pub(crate) struct Layers {
    offer: Option<Arc<Offer>>,
    about: Option<About>,
    work: Option<Receiver<Offer>>,
    /// The new board that gets the best number as soon as it is known.
    new: Option<Weak<Board>>,
    /// More numbers were asked for than are worth a thought.
    most: usize,
    /// Lines that the longest words need. There is always room for them, so that nothing jumps
    /// while one points at numbers.
    lines: usize,
}

/// How the board got what is on it.
pub(crate) enum Made {
    /// There is no copper on it yet.
    Bare,
    /// We made all of it, from this.
    Whole(Again),
    /// We placed its parts, and nothing was changed since.
    Placed,
}

pub(crate) fn count(board: &Board) -> usize {
    board.layers.iter().filter(|l| l.layer.is_copper()).count()
}

fn has_stack(board: &Board) -> bool {
    let doc = &board.doc;
    doc.find(doc.root(), "setup").is_some_and(|s| doc.find(s, "stackup").is_some())
}

/// The number of layers that somebody chose for a board: for a plain one of two layers it is still
/// open.
pub(crate) fn chosen(board: &Board) -> Option<usize> {
    let count = count(board);
    (count > 2 || has_stack(board)).then_some(count)
}

fn is_bare(board: &Board) -> bool {
    let is_area =
        |z: &ecad_board::Zone| z.keepout.is_none() && z.layers.iter().any(Layer::is_copper);
    board.tracks.is_empty() && board.vias.is_empty() && !board.zones.iter().any(is_area)
}

/// Whether the number of layers of a board is open, as nothing was ever put on it.
pub(crate) fn is_open(board: &Board) -> bool {
    let has_edge = board.shapes.iter().any(|s| s.layers.contains(Layer::EDGE));
    board.footprints.is_empty() && is_bare(board) && !has_edge && chosen(board).is_none()
}

/// What there is to say about a number of layers, the most important first.
fn says(offer: &Offer, choice: &Choice) -> Vec<String> {
    let n = choice.layers();
    if n == offer.best().layers() {
        return vec![format!("{n} layers are best: {}.", choice.why)];
    }
    let mut loses = choice.loses.iter();
    let Some(first) = loses.next() else {
        return vec![format!("{n} layers: {}.", choice.why)];
    };
    let but = if n < offer.best().layers() { "cost less" } else { "cost more" };
    let mut rest = first.chars();
    let start = rest.next().map(|c| c.to_ascii_lowercase()).into_iter();
    let first = format!("{n} layers {but}, but {}{}.", start.collect::<String>(), rest.as_str());
    std::iter::once(first).chain(loses.map(|l| format!("{l}."))).collect()
}

impl Document {
    /// Takes the same board with other layers. The parts are still there, in the same order, so
    /// they stay selected.
    fn take_layers(&mut self, board: Board, label: String) {
        let mut selection = std::mem::take(&mut self.selection);
        selection.retain(|t| matches!(t, Target::Part(_)));
        let old = Board::clone(&self.board);
        self.take_board(board.in_place_of(old, label));
        self.selection = selection;
    }
}

impl App {
    /// How the board that is shown got what is on it. `None` if it is not only our work.
    pub(crate) fn made(&self) -> Option<Made> {
        let doc = self.doc.as_ref().filter(|d| !d.is_schematic())?;
        let is_busy = self.is_making_whole() || self.layouts.is_placing();
        if doc.board.footprints.is_empty() || self.looks_only() || is_busy {
            return None;
        }
        let version = doc.versions.now();
        if is_bare(&doc.board) {
            Some(Made::Bare)
        } else if let Some(again) = self.whole.again(version) {
            Some(Made::Whole(again.clone()))
        } else {
            self.layouts.made(version).then_some(Made::Placed)
        }
    }

    fn offers_layers(&self) -> bool {
        self.layers.offer.is_some() && self.made().is_some()
    }

    /// The number of layers that somebody took instead of the best one.
    pub(crate) fn own_layers(&self) -> Option<usize> {
        let now = count(&self.doc.as_ref()?.board);
        let best = self.layers.offer.as_ref()?.best().layers();
        (now != best).then_some(now)
    }

    /// The height of the numbers of layers above the cut through the board, if they are there.
    pub(crate) fn layers_height(&self) -> Option<f32> {
        let lines = if self.layers.lines == 0 { LINES } else { self.layers.lines };
        self.offers_layers().then_some(NUMBERS + 22.0 + lines as f32 * STEP)
    }

    /// The board that is not shown now, or is, just got its first parts: it gets its layers too.
    pub(crate) fn choose_layers_for_new(&mut self) {
        let board = self.halves().find(|d| !d.is_schematic()).map(|d| Arc::downgrade(&d.board));
        self.layers = Layers { new: board, ..Layers::default() };
    }

    /// Works out in the background which numbers of layers there are for the board.
    pub(crate) fn look_at_layers(&mut self) {
        if let Some(work) = &self.layers.work {
            match work.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.layers.work = None,
                Ok(offer) => {
                    self.layers.work = None;
                    self.layers.offer = Some(Arc::new(offer));
                    self.layers.lines = 0;
                    self.give_new_layers();
                }
            }
        }
        if self.made().is_none() {
            return;
        }
        let Some(doc) = &self.doc else { return };
        let about = Some(About::of(&doc.board));
        if self.layers.about == about {
            return;
        }
        self.layers.about = about;
        let design = self.halves().find_map(|d| d.pages.as_ref()).map(|p| p.design.clone());
        let (board, wake) = (doc.board.clone(), self.wake.clone());
        let (send, work) = channel();
        self.compute.pool.spawn(move || {
            let drawn = design.map_or_else(Drawn::default, |d| Drawn::of(&d));
            let offer = offer(&board, &Roles::with_hints(&board, &drawn));
            drop(board);
            if send.send(offer).is_ok() {
                wake();
            }
        });
        self.layers.work = Some(work);
    }

    /// Gives the best number of layers to a new board, as a part of the change that brought its
    /// parts.
    fn give_new_layers(&mut self) {
        let Some(new) = self.layers.new.take() else { return };
        let Some(offer) = self.layers.offer.clone().filter(|o| o.best().layers() > 2) else {
            return;
        };
        let Some(doc) = self.doc.as_mut().filter(|d| new.ptr_eq(&Arc::downgrade(&d.board))) else {
            return;
        };
        let with_layers = with_layers(&doc.board, offer.best());
        let selection = std::mem::take(&mut doc.selection);
        if let Some(label) = doc.undo() {
            doc.take_layers(with_layers, label);
        }
        doc.selection = selection;
        let notice = self.notice.take();
        self.after_change();
        self.notice = notice;
    }

    /// Takes another number of copper layers. A board that we made is made again with it.
    pub fn take_layers(&mut self, n: usize) {
        if self.refuses() || self.whole_is_in_the_way() {
            return;
        }
        let Some(choice) = self.layers.offer.as_ref().map(|o| o.with(n)) else { return };
        match self.made() {
            None => {}
            Some(Made::Bare) => self.lay_layers(&choice),
            Some(Made::Whole(again)) => self.make_again(again, &choice),
            Some(Made::Placed) => {
                self.run(Command::Undo);
                self.lay_layers(&choice);
                self.run(Command::Arrange);
            }
        }
    }

    fn lay_layers(&mut self, choice: &Choice) {
        let Some(doc) = &mut self.doc else { return };
        let label = format!("Take {} copper layers", choice.layers());
        doc.take_layers(with_layers(&doc.board, choice), label);
        self.after_change();
    }

    /// The numbers of layers to choose from, and what there is to say about one of them.
    pub(crate) fn layer_numbers(&mut self, area: Area) {
        let (Some(offer), Some(made), Some(doc)) = (&self.layers.offer, self.made(), &self.doc)
        else {
            return;
        };
        let (offer, now) = (offer.clone(), count(&doc.board));
        let best = offer.best().layers();
        let last = offer.choices.last().map_or(2, Choice::layers);
        let most = last.max(self.layers.most).max(now);
        let mut rest = area.inset(14.0, 8.0);
        let is_bare = matches!(made, Made::Bare);
        let words = |n: usize| {
            let again = (n != now && !is_bare).then(|| "Makes the board again.".to_owned());
            again.into_iter().chain(says(&offer, &offer.with(n))).collect::<Vec<_>>()
        };
        if self.layers.lines == 0 {
            let all = (2..=most).step_by(2);
            let lines = all.map(|n| lines(&mut self.ui, rest.w, &words(n)).len()).max();
            self.layers.lines = lines.unwrap_or(1);
        }
        let mut row = rest.cut_top(NUMBERS);
        let mut hovered = None;
        let mut taken = None;
        for n in (2..=most).step_by(2) {
            let label = if n == best { format!("{n}  best") } else { n.to_string() };
            let style = text(theme::BODY, theme::TEXT);
            let place = row.cut_left(self.ui.width(&label, style) + 20.0);
            row.cut_left(4.0);
            // Beyond this there is no room for more.
            if row.w < 30.0 {
                break;
            }
            if self.ui.button(&format!("layers {n}"), place, &label, n == now) && n != now {
                taken = Some(n);
            }
            if self.ui.hovers(place) {
                hovered = Some(n);
            }
        }
        if most < MOST
            && row.w > 30.0
            && self.ui.button("more layers", row.cut_left(28.0), "+", false)
        {
            (self.layers.most, self.layers.lines) = (most + 2, 0);
        }
        rest.cut_top(4.0);
        for line in lines(&mut self.ui, rest.w, &words(hovered.unwrap_or(now))) {
            self.ui.text(rest.cut_top(STEP), Side::Left, &line, SMALL);
        }
        if let Some(n) = taken {
            self.take_layers(n);
        }
    }

    /// What is offered: the numbers of layers, and the best of them.
    pub fn layers_offered(&self) -> Option<(Vec<usize>, usize)> {
        let offer = self.layers.offer.as_ref().filter(|_| self.offers_layers())?;
        Some((offer.choices.iter().map(Choice::layers).collect(), offer.best().layers()))
    }

    /// Whether that is still being worked out.
    pub fn is_choosing_layers(&self) -> bool {
        self.layers.work.is_some()
    }
}

/// As many whole sentences as there is room for.
fn lines(ui: &mut Ui, w: f32, words: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    for n in 1..=words.len() {
        let longer = ui.wrapped(&words[..n].join(" "), w, LINES + 1, SMALL);
        if n > 1 && longer.len() > LINES {
            break;
        }
        lines = longer;
    }
    lines.truncate(LINES);
    lines
}
