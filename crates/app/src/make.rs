//! Writes the files that a board house needs. Shows first what they will hold, and what does not
//! look finished yet.

use crate::app::{App, Request};
use crate::facts::Unit;
use crate::input::Key;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, text};
use ecad_board::Board;
use ecad_finish::{About, Doubt, Output, doubts, files};
use ecad_guide::{Stage, State};
use ecad_shape::closed::board_area;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};
use std::time::Duration;

/// How far curves may be off when the board's edge is worked out.
const CURVES: i32 = 5_000;
/// The folder for the files, next to the board.
const FOLDER: &str = "fabrication";
/// Files that are written in one go are not further apart.
const TOGETHER: Duration = Duration::from_secs(5);
const ROW: f32 = 28.0;
/// Between the lines of one doubt, and how many it may have.
const STEP: f32 = 18.0;
const MOST: usize = 5;

/// Everything there is to know about a board before it is made.
struct Order {
    /// Width and height, in nanometres.
    size: Option<[i64; 2]>,
    layers: usize,
    holes: usize,
    parts: usize,
    doubts: Vec<Doubt>,
    files: Vec<Output>,
}

/// The page with the files for the board house.
pub struct Making {
    folder: PathBuf,
    order: Option<Order>,
    looking: Option<Receiver<Order>>,
    writing: Option<Receiver<Result<(), String>>>,
    /// They are on the disk.
    written: bool,
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn order(board: &Board, name: &str, old: bool) -> Order {
    let (mut doubts, files) = rayon::join(|| doubts(board, old), || files(board, name));
    for d in doubts.iter_mut().filter(|d| d.about == About::Rules && !d.nodes.is_empty()) {
        d.text += ". F7 lists them";
    }
    let places = format!("{name}-all-pos.csv");
    let places = files.iter().find(|f| f.name == places);
    let parts = places.map_or(0, |f| f.bytes.iter().filter(|b| **b == b'\n').count() - 1);
    let edge = board_area(board, CURVES).area;
    let drilled = board.footprints.iter().flat_map(|f| &f.pads).filter(|p| p.drill.is_some());
    Order {
        size: (!edge.is_empty()).then(|| {
            let (w, h) = edge.bounds().size();
            [w, h]
        }),
        layers: board.layers.iter().filter(|l| l.layer.is_copper()).count(),
        holes: drilled.count() + board.vias.len(),
        parts,
        doubts,
        files,
    }
}

impl Order {
    fn facts(&self, unit: Unit) -> String {
        // Nobody needs to know a board's size to the nanometre.
        let step = if unit == Unit::Millimetre { 10_000 } else { 25_400 };
        let tidy = |nm: i64| ((nm + step / 2) / step * step) as i32;
        let size = self.size.map(|[w, h]| unit.size_of(tidy(w), tidy(h)));
        let rest = [
            count(self.layers, "copper layer", "copper layers"),
            count(self.holes, "hole", "holes"),
            count(self.parts, "part", "parts"),
        ];
        size.into_iter().chain(rest).collect::<Vec<_>>().join("  ·  ")
    }
}

/// Whether nothing in the folder would be missed: only files that are made anew, and nobody has
/// written to one of them since they were made together.
fn is_ours(folder: &Path, files: &[Output]) -> bool {
    let Ok(there) = std::fs::read_dir(folder) else { return !folder.exists() };
    let mut times = Vec::new();
    for entry in there {
        let Ok(entry) = entry else { return false };
        let is_new = files.iter().any(|f| *f.name == *entry.file_name());
        match entry.metadata().and_then(|m| m.modified()) {
            Ok(time) if is_new => times.push(time),
            _ => return false,
        }
    }
    let (first, last) = (times.iter().min(), times.iter().max());
    first.zip(last).is_none_or(|(a, b)| b.duration_since(*a).is_ok_and(|d| d < TOGETHER))
}

impl App {
    /// Opens the page.
    pub(crate) fn make_files(&mut self) {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        let folder = doc.path.parent().map_or(PathBuf::new(), |p| p.join(FOLDER));
        self.palette = None;
        let (order, looking, writing) = (None, None, None);
        self.making = Some(Making { folder, order, looking, writing, written: false });
    }

    /// Works out in the background what belongs on the page, once the copper is as it will be.
    fn look_at_order(&self) -> Option<Receiver<Order>> {
        let doc = self.doc.as_ref().filter(|d| !d.filling.is_busy())?;
        let name = doc.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let (send, looking) = channel();
        let (wake, board, old) = (self.wake.clone(), doc.board.clone(), doc.filling.is_old());
        self.compute.pool.spawn(move || {
            let found = order(&board, &name, old);
            drop(board);
            if send.send(found).is_ok() {
                wake();
            }
        });
        Some(looking)
    }

    /// The board alone cannot tell that the schematic has more parts.
    fn not_on_board(&self) -> Option<Doubt> {
        let step = self.guide.path()?.step(Stage::Parts);
        let left = step.total.saturating_sub(step.done);
        let text = count(left, "part of the schematic is", "parts of the schematic are");
        (step.state == State::Open && left > 0).then(|| Doubt {
            text: format!("{text} not on the board"),
            nodes: Vec::new(),
            about: About::Schematic,
        })
    }

    /// What does not look finished, once it was looked for.
    pub fn doubts(&self) -> Option<&[Doubt]> {
        Some(&self.making.as_ref()?.order.as_ref()?.doubts)
    }

    /// Whether the files on the disk are those of the board as it is now.
    pub fn has_made_files(&self) -> bool {
        let board = self.halves().find(|d| !d.is_schematic());
        let board = board.map(|d| Arc::downgrade(&d.board));
        board.zip(self.made.as_ref()).is_some_and(|(now, made)| Weak::ptr_eq(&now, made))
    }

    /// Whether they are being written.
    pub fn is_writing_files(&self) -> bool {
        self.making.as_ref().is_some_and(|m| m.writing.is_some())
    }

    fn write_files(&mut self, making: &mut Making) {
        let Some(order) = &mut making.order else { return };
        let (files, folder) = (std::mem::take(&mut order.files), making.folder.clone());
        order.files = files
            .iter()
            .map(|f| Output { name: f.name.clone(), about: f.about, bytes: Vec::new() })
            .collect();
        let (send, writing) = channel();
        let wake = self.wake.clone();
        self.compute.pool.spawn(move || {
            let write = || {
                std::fs::create_dir_all(&folder)?;
                files.iter().try_for_each(|f| std::fs::write(folder.join(&f.name), &f.bytes))
            };
            if send.send(write().map_err(|e: std::io::Error| e.to_string())).is_ok() {
                wake();
            }
        });
        making.writing = Some(writing);
    }

    pub(crate) fn show_making(&mut self, window: Area) {
        let Some(mut making) = self.making.take() else { return };
        if making.order.is_none() && making.looking.is_none() {
            making.looking = self.look_at_order();
        }
        match making.looking.as_ref().map(Receiver::try_recv) {
            Some(Ok(mut order)) => {
                order.doubts.extend(self.not_on_board());
                let is_good = order.doubts.is_empty();
                let is_safe = is_ours(&making.folder, &order.files);
                (making.order, making.looking) = (Some(order), None);
                if is_good && is_safe {
                    self.write_files(&mut making);
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                return self.tell("The files could not be made".to_owned(), true);
            }
            _ => {}
        }
        if let Some(Ok(done)) = making.writing.as_ref().map(Receiver::try_recv) {
            making.writing = None;
            if let Err(e) = done {
                return self.tell(format!("The files could not be written: {e}"), true);
            }
            making.written = true;
            self.made = self.doc.as_ref().map(|d| Arc::downgrade(&d.board));
            self.unsettle();
        }
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.45));
        let (mut go, mut close) = (false, false);
        for key in std::mem::take(&mut self.ui.input.keys) {
            match key {
                Key::Enter => go = true,
                Key::Escape => close = true,
                _ => {}
            }
        }
        let order = making.order.as_ref();
        let doubts = order.map_or(&[][..], |o| &o.doubts);
        let files = order.map_or(&[][..], |o| &o.files);
        let w = 600.0f32.min(window.w - 24.0);
        let body = text(theme::BODY, theme::TEXT);
        let can_fill = |d: &Doubt| d.about == About::Copper && !making.written;
        let mut wrapped = |d: &Doubt| {
            let buttons = f32::from(u8::from(!d.nodes.is_empty()) + u8::from(can_fill(d))) * 60.0;
            self.ui.wrapped(&d.text, w - 48.0 - 18.0 - 6.0 - buttons, MOST, body)
        };
        let told: Vec<Vec<String>> = doubts.iter().map(&mut wrapped).collect();
        let more: usize = told.iter().map(|lines| lines.len() - 1).sum();
        let lists = doubts.len().max(1) as f32 * ROW + more as f32 * STEP + files.len().max(1) as f32 * ROW;
        let h = 36.0 + 22.0 + 22.0 + 14.0 + lists + 14.0 + 10.0 + 20.0 + 24.0 + 20.0 + 34.0;
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(8.0), w, h);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 18.0);
        let head = text(theme::TITLE, theme::TEXT).semibold();
        let quiet = text(theme::BODY, theme::QUIET);
        let small = text(theme::SMALL, theme::QUIET);
        self.ui.text(rest.cut_top(22.0), Side::Left, "Files for the board house", head);
        let is_filling = making.looking.is_none();
        let wait =
            if is_filling { "Filling the copper areas…" } else { "Looking at the board…" };
        let facts = order.map_or(wait.to_owned(), |o| o.facts(self.unit));
        self.ui.text(rest.cut_top(22.0), Side::Left, &facts, quiet);
        rest.cut_top(14.0);

        let (mut show, mut fill) = (None, false);
        for (i, (d, lines)) in doubts.iter().zip(&told).enumerate() {
            let mut row = rest.cut_top(ROW);
            let color = if d.about == About::Isolation { theme::ERROR } else { theme::WARNING };
            let dot = row.cut_left(18.0);
            self.ui.fill(Area::new(dot.x + 1.0, dot.y + 11.0, 6.0, 6.0), 3.0, color);
            if !d.nodes.is_empty() {
                let place = row.cut_right(60.0).inset(0.0, 1.0);
                if self.ui.button(&format!("show doubt {i}"), place, "Show", false) {
                    show = Some(d.nodes.clone());
                }
            }
            if can_fill(d) {
                let place = row.cut_right(60.0).inset(0.0, 1.0);
                fill |= self.ui.button(&format!("fill {i}"), place, "Fill", false);
            }
            for (n, line) in lines.iter().enumerate() {
                let place = Area::new(row.x, row.y + n as f32 * STEP, row.w, row.h);
                self.ui.text(place, Side::Left, line, body);
            }
            rest.cut_top((lines.len() - 1) as f32 * STEP);
        }
        if doubts.is_empty() {
            let mut row = rest.cut_top(ROW);
            if order.is_some() {
                let dot = row.cut_left(18.0);
                self.ui.fill(Area::new(dot.x + 1.0, dot.y + 11.0, 6.0, 6.0), 3.0, self.ui.light);
                let words = "Everything is connected, and the outline is closed";
                self.ui.text(row, Side::Left, words, body);
            }
        }
        rest.cut_top(14.0);
        for f in files {
            let mut row = rest.cut_top(ROW);
            let room = self.ui.width(f.about, small) + 12.0;
            self.ui.text(row.cut_right(room), Side::Right, f.about, small);
            self.ui.text(row, Side::Left, &f.name, body);
        }
        if files.is_empty() {
            rest.cut_top(ROW);
        }
        rest.cut_top(10.0);
        let place = rest.cut_top(20.0);
        let words = if making.written { "They are in" } else { "They go to" };
        let words = format!("{words} the folder “{FOLDER}” next to the board");
        self.ui.text(place, Side::Left, &words, small);
        let words = "Some kinds of mistakes are not checked yet. F7 lists which";
        self.ui.text(rest.cut_top(24.0), Side::Left, words, text(theme::SMALL, theme::FAINT));

        rest.cut_top(20.0);
        let mut row = rest.cut_top(34.0);
        if making.written {
            close |= self.ui.main_button("Done", row.cut_right(90.0)) || go;
            row.cut_right(8.0);
            let place = row.cut_right(120.0);
            self.ui.frame(place, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
            if self.ui.button("Show the folder", place, "Show the folder", false) {
                self.requests.push(Request::Show(making.folder.clone()));
            }
        } else {
            let ready = making.order.is_some() && making.writing.is_none();
            if ready {
                let label = if doubts.is_empty() { "Make the files" } else { "Make them anyway" };
                let place = row.cut_right(160.0);
                // Nothing that can kill is what one does next.
                go = if doubts.iter().any(|d| d.about == About::Isolation) {
                    self.ui.frame(place, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
                    self.ui.button(label, place, label, false)
                } else {
                    self.ui.main_button(label, place) || go && doubts.is_empty()
                };
                row.cut_right(8.0);
            }
            let place = row.cut_right(90.0);
            self.ui.frame(place, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
            close |= self.ui.button("Cancel", place, "Cancel", false);
            if go && ready {
                self.write_files(&mut making);
            }
        }
        if let Some(nodes) = show {
            let targets = self.doc.as_ref().map(|d| d.targets_of(&nodes));
            self.select(targets.unwrap_or_default());
            return self.zoom_to_selection();
        }
        if fill {
            making.order = None;
            self.fill_copper();
        }
        if !close {
            self.making = Some(making);
        }
    }
}
