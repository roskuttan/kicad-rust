//! Writes the files that a board house needs. Shows first what they will hold, and what does not
//! look finished yet.

use crate::app::{App, Request};
use crate::facts::Unit;
use crate::input::Key;
use crate::loose::Loose;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, text};
use ecad_board::{Board, LayerSet, NetId};
use ecad_connect::pieces;
use ecad_fab::{ExcellonOptions, GerberOptions, Job, Stamp};
use ecad_guide::{Stage, State};
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::closed::{FaultKind, board_area};
use ecad_shape::item::Outlines;
use rayon::prelude::*;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

/// How far curves may be off when it is worked out what touches.
const CURVES: i32 = 5_000;
/// The folder for the files, next to the board.
const FOLDER: &str = "fabrication";
const ROW: f32 = 28.0;

/// Something about the board that is most likely not meant.
#[derive(Clone, PartialEq, Debug)]
pub struct Doubt {
    pub text: String,
    /// What it is about.
    nodes: Vec<NodeId>,
    /// Filling the copper areas puts it right.
    pub can_fill: bool,
}

/// A finished file that is not written yet.
struct Output {
    name: String,
    /// What it is for.
    about: &'static str,
    bytes: Vec<u8>,
}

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

/// Areas that were never filled, and those whose copper touches something of another net because
/// it was moved or drawn there later.
fn bad_areas(board: &Board) -> [Vec<NodeId>; 2] {
    let is_copper = |l: LayerSet| !(l & LayerSet::ALL_COPPER).is_empty();
    let areas = board.zones.iter().filter(|z| z.keepout.is_none() && is_copper(z.layers));
    let empty = areas.filter(|z| z.fills.is_empty()).map(|z| z.node).collect();

    let outlines = Outlines::without_rules(board, CURVES);
    let all = pieces(board);
    let used: HashSet<_> = all.iter().map(|p| p.layer).collect();
    let touching = used.into_par_iter().flat_map_iter(|layer| {
        let others: Vec<_> = outlines
            .on(layer)
            .filter_map(|i| match i {
                // A hole that belongs to no net does no harm.
                Item::Pad(_, p) if p.net == NetId::NONE => None,
                Item::Track(t) => Some((t.node, t.net, i)),
                Item::Via(v) => Some((v.node, v.net, i)),
                Item::Pad(_, p) => Some((p.node, p.net, i)),
                _ => None,
            })
            .map(|(node, net, i)| {
                let shape = outlines.shape(i, layer);
                (node, net, shape.bounds(), shape)
            })
            .collect();
        let here = all.iter().filter(move |p| p.layer == layer);
        here.flat_map(move |p| {
            let area = p.copper.bounds();
            let near = others.iter().filter(move |o| o.1 != p.net && o.2.touches(&area));
            near.filter(|o| p.copper.touches(&o.3, 0)).map(|o| o.0).collect::<Vec<_>>()
        })
        .collect::<Vec<_>>()
    });
    let mut touching: Vec<NodeId> = touching.collect();
    touching.sort_unstable();
    touching.dedup();
    [empty, touching]
}

/// `old` if the copper areas may have been filled before the last change.
fn doubts(board: &Board, old: bool) -> Vec<Doubt> {
    let mut out = Vec::new();
    let mut add = |text: String, nodes: Vec<NodeId>, can_fill: bool| {
        out.push(Doubt { text, nodes, can_fill })
    };
    let edge = board_area(board, CURVES);
    if let Some(fault) = edge.faults.first() {
        let what = match fault.kind {
            FaultKind::Open => "The board's outline is not closed",
            _ => "Lines of the board's outline cross each other",
        };
        add(what.to_owned(), fault.drawings.iter().flatten().copied().collect(), false);
    } else if edge.area.is_empty() {
        add("The board has no outline yet".to_owned(), Vec::new(), false);
    }
    let loose = Loose::of(board).lines;
    let [empty, touching] = bad_areas(board);
    let (broken, places) = crate::checks::broken_rules(board, &touching);
    if broken > 0 {
        let n = count(broken, "place breaks", "places break");
        add(format!("{n} the rules of this board. F7 lists them"), places, false);
    }
    if let Some(first) = loose.first() {
        let n = count(loose.len(), "connection is", "connections are");
        add(format!("{n} missing"), first.ends.map(|e| e.node).to_vec(), false);
    }
    if old && empty.is_empty() && touching.is_empty() {
        let text = "The copper areas may be older than the last changes";
        add(text.to_owned(), Vec::new(), true);
    }
    if !empty.is_empty() {
        let n = count(empty.len(), "copper area is", "copper areas are");
        add(format!("{n} not filled, so that copper will be missing"), empty, true);
    }
    if !touching.is_empty() {
        let n = count(touching.len(), "place", "places");
        add(format!("Copper areas touch another net in {n}"), touching, true);
    }
    out
}

fn order(board: &Board, name: &str, old: bool) -> Order {
    let stamp = &Stamp::now();
    let job = Job { board, name, stamp };
    let (doubts, (plots, holes)) = rayon::join(
        || doubts(board, old),
        || {
            let plots = || ecad_fab::gerbers(&job, &GerberOptions::to_make());
            rayon::join(plots, || ecad_fab::excellon(&job, &ExcellonOptions::default()))
        },
    );
    let archive: Vec<_> = plots.into_iter().chain(holes).collect();
    let mut files = vec![Output {
        name: format!("{name}-gerber.zip"),
        about: "Copper, mask, silkscreen, outline and holes",
        bytes: ecad_fab::zip(&archive, stamp),
    }];
    let builds = ecad_fab::assembly(&job, Default::default());
    let parts = builds[0].places.text.lines().count().saturating_sub(1);
    for b in builds {
        let both = [(b.places, "Where the machine puts the parts"), (b.parts, "Parts to buy")];
        for (file, about) in both {
            // Without a row under its head it says nothing.
            if file.text.lines().nth(1).is_some() {
                files.push(Output { name: file.name, about, bytes: file.text.into_bytes() });
            }
        }
    }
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

impl App {
    /// Opens the page.
    pub(crate) fn make_files(&mut self) {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        let folder = doc.path.parent().map_or(PathBuf::new(), |p| p.join(FOLDER));
        self.palette = None;
        self.making =
            Some(Making { folder, order: None, looking: None, writing: None, written: false });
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
            can_fill: false,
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
                (making.order, making.looking) = (Some(order), None);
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
        let lists = doubts.len().max(1) as f32 * ROW + files.len().max(1) as f32 * ROW;
        let h = 36.0 + 22.0 + 22.0 + 14.0 + lists + 14.0 + 10.0 + 20.0 + 24.0 + 20.0 + 34.0;
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(8.0), w, h);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 18.0);
        let head = text(theme::TITLE, theme::TEXT).semibold();
        let (body, quiet) = (text(theme::BODY, theme::TEXT), text(theme::BODY, theme::QUIET));
        let small = text(theme::SMALL, theme::QUIET);
        self.ui.text(rest.cut_top(22.0), Side::Left, "Files for the board house", head);
        let is_filling = making.looking.is_none();
        let wait =
            if is_filling { "Filling the copper areas…" } else { "Looking at the board…" };
        let facts = order.map_or(wait.to_owned(), |o| o.facts(self.unit));
        self.ui.text(rest.cut_top(22.0), Side::Left, &facts, quiet);
        rest.cut_top(14.0);

        let (mut show, mut fill) = (None, false);
        for (i, d) in doubts.iter().enumerate() {
            let mut row = rest.cut_top(ROW);
            let dot = row.cut_left(18.0);
            self.ui.fill(Area::new(dot.x + 1.0, dot.y + 11.0, 6.0, 6.0), 3.0, theme::WARNING);
            if !d.nodes.is_empty() {
                let place = row.cut_right(60.0).inset(0.0, 1.0);
                if self.ui.button(&format!("show doubt {i}"), place, "Show", false) {
                    show = Some(d.nodes.clone());
                }
            }
            if d.can_fill && !making.written {
                let place = row.cut_right(60.0).inset(0.0, 1.0);
                fill |= self.ui.button(&format!("fill {i}"), place, "Fill", false);
            }
            self.ui.text(row, Side::Left, &d.text, body);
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
                go = self.ui.main_button(label, row.cut_right(160.0)) || go && doubts.is_empty();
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
