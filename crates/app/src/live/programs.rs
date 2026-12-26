//! The processors of a running board: their programs, and the text that they write and read.

use super::{Live, Typed};
use super::list::{GAP, STEP, head, hertz, note};
use super::run::{Order, Worker};
use crate::app::{App, Request};
use crate::document::Document;
use crate::input::Key;
use crate::line::Line;
use crate::theme;
use crate::ui::{Area, Side, Ui, id, text};
use ecad_bench::Doing;
use std::path::PathBuf;

/// So many lines of what a processor said are seen.
const LINES: usize = 9;

impl App {
    /// Takes a file with a program, plugs the board in if need be, and lets it run.
    pub(crate) fn take_program(&mut self, path: PathBuf) {
        if self.doc.is_none() {
            return self.tell("Open the board first that this program is for.".into(), true);
        }
        let live = &mut self.live;
        let part = live.asks.take();
        live.programs.retain(|p| p.0 != part);
        live.programs.push((part.clone(), path.clone()));
        if live.open {
            live.send(Order::Load(part, path));
        } else {
            self.plug_in_or_not();
        }
    }

    pub(crate) fn ask_for_program(&mut self) {
        if std::mem::take(&mut self.live.wants_file) {
            let folder = self.doc.as_ref().and_then(|d| d.path.parent()).map(ToOwned::to_owned);
            self.requests.push(Request::ChooseProgram(folder));
        }
        if let Some(address) = self.live.opens.take() {
            self.requests.push(Request::Show(address.into()));
        }
    }
}

impl Live {
    pub(crate) fn is_typing(&self) -> bool {
        self.open && self.typing.is_some()
    }

    /// Takes what is typed to a processor or about the router.
    pub(super) fn hear(&mut self, ui: &mut Ui) {
        if ui.blocked {
            return;
        }
        let Some((what, line)) = &mut self.typing else { return };
        let what = *what;
        let typed = std::mem::take(&mut ui.input.text);
        if !typed.is_empty() {
            line.insert(&typed);
        }
        for key in std::mem::take(&mut ui.input.keys) {
            match key {
                Key::Escape => return self.typing = None,
                Key::Letter(k @ ('c' | 'd')) if ui.input.mods.command && self.shown.takes_python(what) => {
                    // What a terminal sends for them: stop, and begin anew.
                    let (Typed::Say(part), Some(table)) = (what, &self.table) else { return };
                    table.send(Order::Say(part, if k == 'c' { "\x03" } else { "\x04" }.into()));
                }
                Key::Enter => {
                    let Typed::Say(part) = what else { return self.settle_wifi() };
                    let end = if self.shown.takes_python(what) { "\r" } else { "\n" };
                    let words = format!("{}{end}", line.text());
                    *line = Line::new(String::new());
                    if let Some(table) = &self.table {
                        table.send(Order::Say(part, words));
                    }
                }
                key => drop(line.key(key, ui.input.mods)),
            }
        }
    }

    pub(super) fn workers(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32) {
        let workers = self.shown.workers.clone();
        if workers.is_empty() {
            return;
        }
        head(ui, at, y, if workers.len() == 1 { "Program" } else { "Programs" });
        for w in &workers {
            self.worker(ui, doc, at, y, w);
        }
    }

    fn worker(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32, w: &Worker) {
        let name = doc.board.footprints[w.is.part as usize].reference().to_owned();
        let small = text(theme::SMALL, theme::QUIET);
        let mut row = Area::new(at.x, *y, at.w, theme::ROW).inset(14.0, 0.0);
        *y += theme::ROW;
        let state = match &w.is.does {
            Doing::Nothing => "No program".to_owned(),
            Doing::Held => "Held in reset".to_owned(),
            Doing::Learns(done) => format!("Gets its files, {done} %"),
            Doing::Runs => format!("Runs at {}", hertz(w.is.hertz)),
            Doing::Sleeps => "Sleeps".to_owned(),
            Doing::Other => "Waits for BOOT0".to_owned(),
            Doing::Waits => "Waits for GPIO9".to_owned(),
            Doing::Lost(_) => "Failed".to_owned(),
        };
        ui.text(row.cut_right(110.0), Side::Right, &state, small);
        let used = ui.text(row, Side::Left, &name, text(theme::BODY, theme::TEXT));
        row.cut_left(used + 8.0);
        ui.text(row, Side::Left, w.file.as_deref().unwrap_or(w.is.name), small);

        if let Some(trouble) = &w.trouble {
            note(ui, at, y, trouble);
        } else if let Doing::Lost(why) = &w.is.does {
            let words = format!(
                "{why}. The program may have a mistake, be damaged, or be made for another processor."
            );
            note(ui, at, y, &words);
        } else if w.is.does == Doing::Other {
            let words = "Its pin BOOT0 is high, so it waits for a new program over its serial port \
                         and doesn't run this one. Set the jumper at BOOT0 to low, then press reset.";
            note(ui, at, y, words);
        } else if w.is.does == Doing::Waits {
            let words = "Its pin GPIO9 was low when it started, so it waits for a new program over \
                         a cable. Let go of the button BOOT, then press reset.";
            note(ui, at, y, words);
        } else if w.file.is_none() {
            let words = if w.python.is_some() {
                "Drop its program on the window, as .py, .elf or .bin. One in the folder of the \
                 project is taken by itself, and again whenever you save or build it anew."
            } else {
                "Drop its program on the window, as .hex, .elf or .bin. One in the folder of the \
                 project is taken by itself, and again whenever you build it anew."
            };
            note(ui, at, y, words);
        }
        if let Some(python) = w.python {
            let row = Area::new(at.x, *y, at.w, theme::BUTTON).inset(14.0, 0.0);
            *y += theme::BUTTON + GAP;
            self.mark(ui, format!("python for {name}"), row);
            let megabytes = python.size as f64 / 1e6;
            let words = match (w.is_loading, python.kept_here()) {
                (true, _) => "Loading MicroPython ...".to_owned(),
                (_, true) => "Start MicroPython".to_owned(),
                _ => format!("Load MicroPython {}, {megabytes:.0} MB", python.version),
            };
            if ui.side_button(&format!("python {name}"), row, &words) && !w.is_loading {
                self.send(Order::Python(w.is.part));
            }
        }
        let mut row = Area::new(at.x, *y, at.w, theme::BUTTON).inset(14.0, 0.0);
        *y += theme::BUTTON + GAP;
        let choose = if w.file.is_some() { row.cut_left(row.w / 2.0 - 3.0) } else { row };
        self.mark(ui, format!("choose for {name}"), choose);
        if ui.side_button(&format!("choose {name}"), choose, "Choose a program") {
            (self.asks, self.wants_file) = (Some(name.clone()), true);
        }
        if w.file.is_none() {
            return;
        }
        row.cut_left(6.0);
        self.mark(ui, format!("restart {name}"), row);
        if ui.side_button(&format!("restart {name}"), row, "Start again") {
            self.send(Order::Restart(w.is.part));
        }
        self.talk(ui, at, y, w, &name);
    }

    /// What it said, and a field to type something to it.
    fn talk(&mut self, ui: &mut Ui, at: Area, y: &mut f32, w: &Worker, name: &str) {
        let place = at.inset(14.0, 0.0);
        let body = text(theme::SMALL, theme::TEXT);
        if !w.said.is_empty() {
            let lines: Vec<&str> = w.said.trim_end_matches('\n').rsplit('\n').take(LINES).collect();
            let h = lines.len() as f32 * STEP + 2.0 * GAP;
            let frame = Area { y: *y, h, ..place };
            ui.frame(frame, theme::SMALL_RADIUS, theme::FIELD, theme::CONTROL);
            for (i, line) in lines.iter().rev().enumerate() {
                let row = Area { y: *y + GAP + i as f32 * STEP, h: STEP, ..frame.inset(8.0, 0.0) };
                ui.text(row, Side::Left, line, body);
            }
            *y += h + GAP;
        }
        let field = Area { y: *y, h: theme::BUTTON, ..place };
        *y += theme::BUTTON + GAP;
        self.mark(ui, format!("say to {name}"), field);
        let r = ui.sense(id(("say", name)), field);
        let is_now = self.typing.as_ref().is_some_and(|t| t.0 == Typed::Say(w.is.part));
        let edge = if is_now { ui.light } else { theme::CONTROL };
        ui.frame(field, theme::SMALL_RADIUS, theme::FIELD, edge);
        let inner = field.inset(8.0, 0.0);
        if let Some((_, line)) = self.typing.as_mut().filter(|_| is_now) {
            ui.typed(id(("say typed", name)), inner, line, 20.0, body);
            if ui.input.pressed.is_some() && !r.hovered {
                self.typing = None;
            }
            return;
        }
        let words = if w.is_python {
            format!("Type Python to {name}. Ctrl+C stops its program")
        } else {
            format!("Type to the serial port of {name}")
        };
        ui.text(inner, Side::Left, &words, text(theme::SMALL, theme::QUIET));
        if r.clicked {
            self.typing = Some((Typed::Say(w.is.part), Line::new(String::new())));
        }
    }
}
