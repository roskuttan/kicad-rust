//! The panel to write scripts in and run them. A script works on a copy in the background; what
//! comes of it is taken over as one change, so it can be taken back like any other.

use crate::app::{App, Request};
use crate::book::{Book, Store, plain, read};
use crate::document::Target;
use crate::guide_view::LINE;
use crate::icons::Icon;
use crate::input::{Cursor, Key, Mods};
use crate::line::Line;
use crate::panels::SIDE;
use crate::text::Boldness;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, TextStyle, Ui, id, text};
use ecad_board::Board;
use ecad_schematic::{Design, Nets};
use ecad_script::Answer;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

const HEAD: f32 = 40.0;
/// From one line of a script to the next.
const STEP: f32 = 18.0;
/// The numbers of the lines.
const NUMBERS: f32 = 38.0;
/// A script may call itself many times, and needs room for that.
const STACK: usize = 64 << 20;
const INDENT: &str = "    ";
const LETTERS: TextStyle = TextStyle { boldness: Boldness::Code, ..text(12.5, theme::TEXT) };

const KEYWORD: Color = Color::hex(0xC9A7FF);
const CALL: Color = Color::hex(0x7CC4FF);
const STRING: Color = Color::hex(0xA8D98B);
const NUMBER: Color = Color::hex(0xFFC46B);
const KEYWORDS: &str = "and assert break continue def elif else False for if in is lambda None not \
                        or pass return True while";

/// The first line is the name.
const FOR_BOARDS: [&str; 5] = [
    r##"# List the parts
for p in parts(): print(p.ref,p.value,p.at,p.footprint)
"##,
    r##"# Put the selected parts in a row
gap=1
row=parts(selected)
if len(row)<2: print("Select some parts first")
for i,p in enumerate(row):
    if i==0:
        y=p.at[1]
    else:
        p.move(x+gap-p.box[0],y-p.at[1])
    x=p.box[2]
"##,
    r##"# Give the board round corners
[x0,y0,x1,y1]=board.box
edge(rect([x0,y0],[x1,y1],r=3))
"##,
    r##"# Measure the nets
for n in nets("*"):
    if n.length>0: print(n.name,round(n.length,1),"mm")
"##,
    r##"# Check the board
board
print("parts that overlap:",overlaps())
print("connections to make:",len(missing()))
"##,
];

const FOR_SHEETS: [&str; 5] = [
    r##"# List the parts
for p in parts(): print(p.ref,p.value,p.lib,p.sheet)
"##,
    r##"# Count the parts by value
kinds=[]
for p in parts():
    if p.value not in kinds: kinds.append(p.value)
for k in kinds:
    same=parts(value=k)
    print(len(same),k,same)
"##,
    r##"# Find parts without a footprint
for p in parts():
    if p.footprint=="": print(p.ref,p.value)
"##,
    r##"# Set a field on the selected parts
chosen=parts(selected)
if len(chosen)==0: print("Select some parts first")
for p in chosen: p.set("MPN","RC0402FR-0710KL")
"##,
    r##"# Check the schematic
sheet()
print("open pins:",unconnected())
print("parts that overlap:",overlaps())
"##,
];

/// A script by its first line, without the sign of a comment.
fn name_of(script: &str) -> &str {
    let mut lines = script.lines().map(|l| l.trim_start_matches(['#', ' ']).trim_end());
    lines.find(|l| !l.is_empty()).unwrap_or("Nothing")
}

fn stem(file: &Path) -> &str {
    file.file_stem().and_then(|s| s.to_str()).unwrap_or("Script")
}

/// What the right half shows.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum View {
    Answer,
    Guide,
    #[default]
    Scripts,
}

/// Scripts for boards and for schematics are kept apart, as their words differ.
#[derive(Default)]
struct Slot {
    line: Line,
    book: Book,
    /// How far long lines are scrolled to the side.
    shift: f32,
    view: View,
    answer: Option<Answer>,
    /// It was not shown yet.
    is_new: bool,
    /// The line with the mistake, from 0, until the script changes.
    mistake: Option<usize>,
    /// The right half in lines that fit, and what it was made for.
    rows: Vec<Row>,
    laid: Option<(View, u32)>,
}

struct Row {
    text: String,
    look: Look,
    h: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Code,
    Plain(Color),
    Prose,
    Head,
}

/// What the script worked on. It takes over only if that is still there.
enum Before {
    Board(Arc<Board>),
    Sheets(Arc<Nets>),
}

enum After {
    Board(Box<Board>),
    /// With the pages that changed.
    Sheets(Box<Design>, Vec<usize>),
}

type Outcome = (Answer, Option<After>);

struct Running {
    before: Before,
    result: Receiver<Outcome>,
}

#[derive(Default)]
pub struct Scripts {
    open: bool,
    /// Letters go into the script.
    focused: bool,
    slots: [Slot; 2],
    /// The one of them for what is open.
    shown: usize,
    running: Option<Running>,
    store: Store,
    /// The books as they were written down last, and when that is due again.
    kept: [Book; 2],
    due: Option<f64>,
    /// Scripts that were thrown away.
    gone: Vec<String>,
    /// The slot that a file is asked for.
    asked: usize,
    /// Where the panel is, while it is open.
    place: Option<Area>,
}

impl Slot {
    fn new_answer(&mut self, answer: Answer) {
        let line = |t: &str| t.strip_prefix("line ")?.split_once(':')?.0.parse::<usize>().ok();
        self.mistake = if answer.ok { None } else { answer.text.lines().find_map(line) };
        self.mistake = self.mistake.and_then(|n| n.checked_sub(1));
        (self.answer, self.is_new) = (Some(answer), true);
        self.look_at(View::Answer);
    }

    fn look_at(&mut self, view: View) {
        (self.view, self.laid) = (view, None);
    }

    /// Changes the script. A mistake that was marked is another then.
    fn edit(&mut self, change: impl FnOnce(&mut Line)) {
        let before = self.line.text().to_owned();
        self.line.tall = true;
        change(&mut self.line);
        if self.line.text() != before {
            self.mistake = None;
        }
    }

    /// The book with the text as it is now.
    fn book(&mut self) -> &mut Book {
        if self.book.text != self.line.text() {
            self.line.text().clone_into(&mut self.book.text);
        }
        &mut self.book
    }

    /// Goes on with another script. What was here is put aside if it is in no file.
    fn take(&mut self, new: &str, file: Option<PathBuf>, is_saved: bool) {
        self.book().replace(plain(new), file, is_saved);
        self.show_book();
    }

    fn show_book(&mut self) {
        let text = self.book.text.clone();
        self.edit(|l| {
            l.put(0, false);
            l.put(usize::MAX, true);
            l.insert(&text);
        });
        // Signs that cannot be shown were left out.
        if self.book.saved == text {
            self.line.text().clone_into(&mut self.book.saved);
        }
        (self.shift, self.answer) = (0.0, None);
        if self.view == View::Answer {
            self.look_at(View::Answer);
        }
    }

    /// What it is called: by its file, or else by its first line.
    fn name(&self) -> &str {
        match self.book.file.as_deref() {
            Some(file) => stem(file),
            None => "Script",
        }
    }

    fn key(&mut self, key: Key, mods: Mods) {
        self.edit(|l| match key {
            Key::Enter => {
                let before = &l.text()[..l.picked().start];
                let row = before.rsplit('\n').next().unwrap_or("");
                let indent = row.len() - row.trim_start_matches(' ').len();
                let more = if row.trim_end().ends_with(':') { INDENT } else { "" };
                l.insert(&format!("\n{}{more}", " ".repeat(indent)));
            }
            Key::Tab => indent(l, mods.shift),
            Key::PageUp | Key::PageDown => {
                let key = if key == Key::PageUp { Key::Up } else { Key::Down };
                for _ in 0..10 {
                    l.key(key, mods);
                }
            }
            _ => {
                l.key(key, mods);
            }
        });
    }
}

/// Moves lines to the right, or back to the left. A caret alone just moves on.
fn indent(l: &mut Line, back: bool) {
    let picked = l.picked();
    if !back && !l.text()[picked.clone()].contains('\n') {
        return l.insert(INDENT);
    }
    let start = l.text()[..picked.start].rfind('\n').map_or(0, |i| i + 1);
    let end = l.text()[picked.end..].find('\n').map_or(l.text().len(), |i| picked.end + i);
    let moved = |row: &str| match back {
        true => {
            let spaces = row.len() - row.trim_start_matches(' ').len();
            row[spaces.min(INDENT.len())..].to_owned()
        }
        false if row.is_empty() => String::new(),
        false => format!("{INDENT}{row}"),
    };
    let new: Vec<String> = l.text()[start..end].split('\n').map(moved).collect();
    let new = new.join("\n");
    l.put(start, false);
    l.put(end, true);
    l.insert(&new);
    if !picked.is_empty() {
        l.put(start, false);
        l.put(start + new.len(), true);
    }
}

/// The parts of a line of a script that have a colour of their own.
fn colors(line: &str) -> Vec<(Range<usize>, Color)> {
    let mut all: Vec<(Range<usize>, Color)> = Vec::new();
    let mut at = 0;
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    while let Some(c) = line[at..].chars().next() {
        let rest = &line[at..];
        let until = |end: Option<usize>| end.map_or(line.len(), |i| at + i);
        let (end, color) = match c {
            '#' => (line.len(), theme::FAINT),
            '"' | '\'' => {
                let mut skip = false;
                let closes = |&(i, d): &(usize, char)| {
                    let is_end = i > 0 && d == c && !skip;
                    skip = d == '\\' && !skip;
                    is_end
                };
                (until(rest.char_indices().find(closes).map(|(i, _)| i + 1)), STRING)
            }
            _ if c.is_ascii_digit() => {
                (until(rest.find(|d: char| !is_word(d) && d != '.')), NUMBER)
            }
            _ if is_word(c) => {
                let end = until(rest.find(|d| !is_word(d)));
                let color = match &line[at..end] {
                    w if KEYWORDS.split(' ').any(|k| k == w) => KEYWORD,
                    _ if line[end..].starts_with('(') => CALL,
                    _ => theme::TEXT,
                };
                (end, color)
            }
            ' ' => {
                at += 1;
                continue;
            }
            _ => (at + c.len_utf8(), theme::QUIET),
        };
        match all.last_mut() {
            // Fewer pieces to lay out.
            Some((r, last)) if *last == color && r.end == at => r.end = end,
            _ => all.push((at..end, color)),
        }
        at = end;
    }
    all
}

/// Cuts a line where it no longer fits, between words if they are short enough.
fn cut(line: &str, columns: usize) -> Vec<String> {
    let mut rest: Vec<char> = line.chars().collect();
    let mut rows = Vec::new();
    while rest.len() > columns {
        let space = rest[..columns].iter().rposition(|c| *c == ' ');
        let at = space.map_or(columns, |i| i + 1);
        let at = if at * 3 < columns * 2 { columns } else { at };
        let after = rest.split_off(at);
        rows.push(rest.into_iter().collect());
        rest = after;
    }
    rows.push(rest.into_iter().collect());
    rows
}

impl Scripts {
    pub(crate) fn has_focus(&self) -> bool {
        self.open && self.focused
    }

    /// The script that letters go into.
    pub(crate) fn line(&mut self) -> Option<&mut Line> {
        let is_open = self.has_focus();
        let shown = self.shown;
        self.slots.get_mut(shown).filter(|_| is_open).map(|s| &mut s.line)
    }

    /// Whether this key is for the script, and not a command.
    pub(crate) fn takes(&self, key: Key, mods: Mods) -> bool {
        let is_command = mods.command && matches!(key, Key::Letter(l) if l != 'a');
        self.has_focus()
            && !is_command
            && !matches!(key, Key::F1 | Key::F5 | Key::F(7) | Key::F8 | Key::F9)
    }

    /// Room that it takes above the status line, in points.
    pub(crate) fn height(&self) -> f32 {
        self.place.filter(|_| self.open).map_or(0.0, |a| a.h + 8.0)
    }

    pub(crate) fn top(&self) -> Option<f32> {
        self.place.filter(|_| self.open).map(|a| a.y)
    }

    pub(crate) fn left(&self) -> Option<f32> {
        self.place.filter(|_| self.open).map(|a| a.x)
    }

    pub(crate) fn hide(&mut self) {
        (self.open, self.focused, self.place) = (false, false, None);
    }

    /// Letters no longer go into the script.
    pub(crate) fn let_go(&mut self) {
        self.focused = false;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The script for what is open, and what came of it.
    pub fn text(&self) -> &str {
        self.slots[self.shown].line.text()
    }

    pub fn answer(&self) -> Option<&Answer> {
        self.slots[self.shown].answer.as_ref()
    }

    /// Its name, and whether it would have to be saved.
    pub fn name(&self) -> (&str, bool) {
        let slot = &self.slots[self.shown];
        (slot.name(), slot.line.text() != slot.book.saved)
    }

    /// Takes up the scripts from the last time, and keeps them in this file from now on.
    pub fn load(&mut self, file: PathBuf) {
        let (store, books) = Store::open(file);
        self.store = store;
        for ((slot, mut book), all) in
            self.slots.iter_mut().zip(books).zip([FOR_BOARDS, FOR_SHEETS])
        {
            if all.contains(&book.text.as_str()) {
                book.saved.clone_from(&book.text);
            }
            slot.book = book;
            slot.show_book();
            slot.line.put(0, false);
        }
        self.kept = self.books();
    }

    fn books(&mut self) -> [Book; 2] {
        self.slots.each_mut().map(|s| s.book().clone())
    }

    /// Writes all scripts down if they changed since the last time.
    pub fn keep(&mut self) {
        self.due = None;
        let mut books = self.books();
        if books == self.kept {
            return;
        }
        self.store.keep(&mut books, &self.gone);
        for (slot, book) in self.slots.iter_mut().zip(&books) {
            slot.book.clone_from(book);
        }
        self.kept = books;
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }
}

/// What was clicked in the panel.
enum Click {
    Close,
    Run,
    Stop,
    Copy(String, &'static str),
    Open,
    Save,
    Take(Pick),
    /// Takes it off the list.
    Forget(Pick),
}

/// A row in the list of scripts.
#[derive(Clone, Copy)]
enum Pick {
    New,
    File(usize),
    Aside(usize),
    Example(usize),
}

impl App {
    /// Opens the panel, goes back into it, or closes it.
    pub(crate) fn script_or_not(&mut self) {
        if self.doc.is_none() {
            return;
        }
        self.at_start = false;
        let shown = self.on_schematic() as usize;
        let s = &mut self.scripts;
        if s.open && s.focused {
            return s.hide();
        }
        (s.open, s.focused) = (true, true);
        s.shown = shown;
        // Both would stand at the same place.
        self.guide.shown = false;
        (self.typing, self.menu) = (None, None);
    }

    /// Opens a file in the panel.
    pub(crate) fn open_script(&mut self, file: &Path) {
        if self.doc.is_none() {
            return self.tell("Open a board or a schematic first".to_owned(), true);
        }
        match read(file) {
            Ok(text) => {
                self.scripts.focused = false;
                self.script_or_not();
                let slot = &mut self.scripts.slots[self.scripts.shown];
                let file = std::path::absolute(file).unwrap_or_else(|_| file.to_owned());
                slot.take(&text, Some(file), true);
                slot.line.put(0, false);
            }
            Err(e) => self.tell(format!("The script cannot be read: {e}"), true),
        }
    }

    /// Writes the script to a file. `chosen` if a person just chose it.
    pub(crate) fn save_script(&mut self, mut file: PathBuf, chosen: bool) {
        let shown = if chosen { self.scripts.asked } else { self.scripts.shown };
        let slot = &mut self.scripts.slots[shown];
        if file.extension().is_none_or(|e| e != "kern") {
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            file.set_file_name(format!("{name}.kern"));
            // Nobody was asked whether this one may be replaced.
            if file.exists() && slot.book.file.as_ref() != Some(&file) {
                let name = stem(&file);
                return self
                    .tell(format!("{name}.kern is there already. Choose it to replace it"), true);
            }
        }
        let name = stem(&file).to_owned();
        match slot.book().save(file) {
            Ok(false) => self.tell(format!("Saved {name}"), false),
            Ok(true) => {
                let text =
                    "Another program had changed it: that text is in the list under Not saved";
                self.tell(format!("Saved {name}. {text}"), false);
            }
            Err(e) => self.tell(format!("The script cannot be saved: {e}"), true),
        }
    }

    /// Has the scripts written down a moment after they changed.
    pub(crate) fn watch_scripts(&mut self) {
        let s = &mut self.scripts;
        let is_same = |(slot, kept): (&mut Slot, &Book)| *slot.book() == *kept;
        match s.due {
            Some(due) if due <= self.now => {
                s.due = None;
                self.requests.push(Request::KeepScripts);
            }
            None if !s.slots.iter_mut().zip(&s.kept).all(is_same) => s.due = Some(self.now + 1.0),
            _ => {}
        }
    }

    pub(crate) fn time_to_keep_scripts(&self) -> Option<f64> {
        self.scripts.due.map(|due| (due - self.now).max(0.0))
    }

    /// Where to look for scripts first: next to the last one, or in the project.
    fn script_folder(&self) -> Option<PathBuf> {
        let book = &self.scripts.slots[self.scripts.shown].book;
        let last = book.file.as_ref().or(book.files.first()).and_then(|f| f.parent());
        let own = || self.doc.as_ref()?.path.parent();
        last.filter(|f| f.is_dir()).or_else(own).map(Path::to_owned)
    }

    fn take_script(&mut self, pick: Pick) {
        let shown = self.scripts.shown;
        let slot = &mut self.scripts.slots[shown];
        match pick {
            Pick::New => slot.take("", None, true),
            Pick::Example(i) => slot.take([FOR_BOARDS, FOR_SHEETS][shown][i], None, true),
            Pick::Aside(i) => {
                let text = slot.book.aside[i].clone();
                slot.take(&text, None, false);
            }
            Pick::File(i) => {
                let file = slot.book.files[i].clone();
                self.open_script(&file);
            }
        }
        self.scripts.focused = true;
    }

    fn run_script(&mut self) {
        if self.scripts.running.is_some() {
            return;
        }
        // A file that is edited in another program is run as it is there.
        let slot = &mut self.scripts.slots[self.scripts.shown];
        if !slot.book().is_unsaved()
            && let Some(file) = slot.book.file.clone()
            && let Some(new) = read(&file).ok().filter(|t| *t != slot.book.saved)
        {
            slot.take(&new, Some(file), true);
        }
        let Some(doc) = &self.doc else { return };
        let script = self.scripts.text().to_owned();
        if script.trim().is_empty() {
            return self.scripts.slots[self.scripts.shown].look_at(View::Scripts);
        }
        let things = doc.selection.iter().filter(|t| !matches!(t, Target::Net(_)));
        let selected: Vec<_> = things.map(|t| doc.node(*t)).collect();
        let (send, result) = channel();
        let wake = self.wake.clone();
        let (before, work): (Before, Box<dyn FnOnce() -> Outcome + Send>) = match &doc.pages {
            None => {
                let board = doc.board.clone();
                let work = move || {
                    let mut new = Box::new((*board).clone());
                    let answer = ecad_script::run(&mut new, &script, &selected);
                    let after = answer.changed.then_some(After::Board(new));
                    (answer, after)
                };
                (Before::Board(doc.board.clone()), Box::new(work))
            }
            Some(pages) => {
                let (mut new, sheet) = (Box::new(pages.design.clone()), pages.sheet);
                let work = move || {
                    let answer = ecad_script::run_on_sheets(&mut new, &script, sheet, &selected);
                    if !answer.changed {
                        return (answer, None);
                    }
                    // Taking it back and making it again tells which pages it is about.
                    let changed = new.undo().map(|(pages, _)| pages).unwrap_or_default();
                    new.redo();
                    (answer, Some(After::Sheets(new, changed)))
                };
                (Before::Sheets(pages.nets.clone()), Box::new(work))
            }
        };
        let run = move || {
            let result = work();
            if send.send(result).is_ok() {
                wake();
            }
        };
        match std::thread::Builder::new().stack_size(STACK).spawn(run) {
            Ok(_) => self.scripts.running = Some(Running { before, result }),
            Err(e) => self.tell(format!("The script could not start: {e}"), true),
        }
    }

    /// Takes over what a script did, once it is done.
    pub(crate) fn finish_script(&mut self) {
        // These would lose what they are about.
        if self.review.is_some() || self.chooser.is_some() || self.question.is_some() {
            return;
        }
        let Some(running) = &self.scripts.running else { return };
        let (answer, after) = match running.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                let text = "the script stopped because of a fault in this program\n".to_owned();
                (Answer { text, ok: false, changed: false }, None)
            }
        };
        let Some(Running { before, .. }) = self.scripts.running.take() else { return };
        let slot = matches!(before, Before::Sheets(_)) as usize;
        let is_same = self.doc.as_ref().is_some_and(|d| match (&before, &d.pages) {
            (Before::Board(b), None) => Arc::ptr_eq(b, &d.board),
            (Before::Sheets(n), Some(p)) => Arc::ptr_eq(n, &p.nets),
            _ => false,
        });
        drop(before);
        let Some(after) = after else { return self.scripts.slots[slot].new_answer(answer) };
        if !is_same {
            let text =
                "the design changed while the script ran, so nothing was done. Run it again\n";
            let answer = Answer { text: text.to_owned(), ok: false, changed: false };
            return self.scripts.slots[slot].new_answer(answer);
        }
        self.cancel_move();
        self.drop_tool();
        let Some(doc) = &mut self.doc else { return };
        match after {
            After::Board(new) => doc.take_board(*new),
            After::Sheets(new, changed) => doc.take_design(*new, &changed),
        }
        self.after_change();
        self.scripts.slots[slot].new_answer(answer);
    }

    pub(crate) fn show_script(&mut self, window: Area) {
        if !self.scripts.open {
            return;
        }
        let shown = self.on_schematic() as usize;
        self.scripts.shown = shown;
        let status = window.h - theme::MARGIN - LINE;
        let bottom = self.guide.top.filter(|_| self.panels).unwrap_or(status) - 8.0;
        let (mut left, mut right) = (theme::MARGIN, window.w - theme::MARGIN);
        if self.panels {
            left += 46.0 + theme::MARGIN;
            right -= SIDE + theme::MARGIN;
        }
        if right - left < 420.0 {
            (left, right) = (theme::MARGIN, window.w - theme::MARGIN);
        }
        let h = (window.h * 0.38).clamp(220.0, 420.0).min((bottom - 68.0).max(HEAD));
        let area = Area::new(left, bottom - h, right - left, h);
        self.scripts.place = Some(area);
        self.ui.panel(area);

        let ui = &mut self.ui;
        if ui.input.pressed.is_some() && !ui.blocked {
            self.scripts.focused = ui.hovers(area);
        }
        let mut click = None;
        let focused = self.scripts.focused && !ui.blocked;
        let is_running = self.scripts.running.is_some();
        let slot = &mut self.scripts.slots[shown];
        let before = (slot.line.caret(), slot.line.text().len());
        if focused {
            let (keys, mods) = (std::mem::take(&mut ui.input.keys), ui.input.mods);
            for key in keys {
                match key {
                    Key::Escape => click = Some(Click::Close),
                    Key::Enter if mods.command => click = Some(Click::Run),
                    key => slot.key(key, mods),
                }
            }
            let typed = std::mem::take(&mut ui.input.text);
            if !typed.is_empty() {
                slot.edit(|l| l.insert(&plain(&typed)));
            }
        }
        let has_moved = before != (slot.line.caret(), slot.line.text().len());

        let mut rest = area;
        let head = rest.cut_top(HEAD);
        let split = (area.w * 0.56).round();
        let (mut own, mut other) = (head, head);
        let mut own = own.cut_left(split).inset(theme::PADDING, 7.0);
        other.cut_left(split);
        let mut other = other.inset(8.0, 7.0);
        let run = own.cut_right(64.0);
        own.cut_right(8.0);
        let small = text(theme::SMALL, theme::FAINT);
        let w = ui.width("Ctrl Enter", small);
        ui.text(own.cut_right(w), Side::Right, "Ctrl Enter", small);
        own.cut_right(8.0);
        let is_unsaved = slot.book().is_unsaved();
        if ui.icon_button("save script", own.cut_right(26.0), Icon::Save, is_unsaved) {
            click = Some(Click::Save);
        }
        if ui.icon_button("open script", own.cut_right(26.0), Icon::Folder, false) {
            click = Some(Click::Open);
        }
        own.cut_right(6.0);
        ui.text(own, Side::Left, slot.name(), text(theme::BODY, theme::TEXT).semibold());
        if is_running {
            if ui.button("stop script", run, "Stop", true) {
                click = Some(Click::Stop);
            }
        } else if ui.main_button("Run", run) {
            click = Some(Click::Run);
        }
        if ui.icon_button("close script", other.cut_right(26.0), Icon::Close, false) {
            click = Some(Click::Close);
        }
        let guide = [ecad_script::GUIDE, ecad_script::SHEET_GUIDE][shown];
        let copy = match (slot.view, &slot.answer) {
            (View::Guide, _) => {
                Some((guide, "The guide is copied. A language model can read it too"))
            }
            (View::Answer, Some(a)) => Some((a.text.as_str(), "The answer is copied")),
            _ => None,
        };
        if let Some((words, said)) = copy
            && ui.icon_button("copy answer", other.cut_right(26.0), Icon::Copy, false)
        {
            click = Some(Click::Copy(words.to_owned(), said));
        }
        for (view, name) in
            [(View::Answer, "Answer"), (View::Guide, "Guide"), (View::Scripts, "Scripts")]
        {
            let w = ui.width(name, text(theme::BODY, theme::TEXT).medium()) + 18.0;
            if ui.button(name, other.cut_left(w), name, slot.view == view) {
                slot.look_at(view);
            }
            other.cut_left(2.0);
        }

        let mut left = rest.cut_left(split);
        left.cut_left(8.0);
        left.h -= 8.0;
        rest.h -= 8.0;
        ui.frame(
            left,
            theme::SMALL_RADIUS,
            theme::FIELD,
            match focused {
                true => theme::ACCENT.fade(0.5),
                false => theme::PANEL_EDGE,
            },
        );
        editor(ui, left.inset(1.0, 1.0), slot, shown, focused, has_moved);
        let inner = rest.inset(12.0, 0.0);
        match slot.view {
            View::Scripts => {
                click = click.or(scripts(ui, inner, slot, [&FOR_BOARDS, &FOR_SHEETS][shown]));
            }
            View::Answer if is_running => {
                ui.text(
                    Area { h: 24.0, ..inner },
                    Side::Left,
                    "Running…",
                    text(theme::BODY, theme::QUIET),
                );
            }
            _ => pages(ui, inner, slot, shown, guide),
        }

        match click {
            Some(Click::Close) => self.scripts.hide(),
            Some(Click::Run) => self.run_script(),
            // The thread ends by itself at the end of its time.
            Some(Click::Stop) => self.scripts.running = None,
            Some(Click::Copy(words, said)) => {
                self.requests.push(Request::Copy(words));
                self.tell(said.to_owned(), false);
            }
            Some(Click::Open) => {
                let folder = self.script_folder();
                self.requests.push(Request::ChooseScript(folder));
            }
            Some(Click::Save) => {
                self.scripts.asked = shown;
                let slot = &mut self.scripts.slots[shown];
                match slot.book().file.clone() {
                    _ if slot.book.text.trim().is_empty() => {
                        self.tell("There is nothing to save yet".to_owned(), false);
                    }
                    Some(file) => self.save_script(file, false),
                    None => {
                        // Only signs that every system takes in names.
                        let is_good = |c: &char| c.is_alphanumeric() || " -_".contains(*c);
                        let name: String =
                            name_of(&slot.book.text).chars().filter(is_good).take(48).collect();
                        let folder = self.script_folder();
                        self.requests.push(Request::NameScript(folder, name.trim().to_owned()));
                    }
                }
            }
            Some(Click::Take(pick)) => self.take_script(pick),
            Some(Click::Forget(pick)) => {
                let slot = &mut self.scripts.slots[shown];
                match pick {
                    Pick::File(i) => drop(slot.book.files.remove(i)),
                    Pick::Aside(i) => self.scripts.gone.push(slot.book.aside.remove(i)),
                    Pick::New | Pick::Example(_) => {}
                }
            }
            None => {}
        }
    }
}

/// The script with the numbers of its lines.
fn editor(ui: &mut Ui, area: Area, slot: &mut Slot, shown: usize, focused: bool, moved: bool) {
    const NAMES: [&str; 2] = ["board script", "sheet script"];
    let mut place = area;
    place.cut_left(NUMBERS);
    let room = place.w - 12.0;
    let all = slot.line.text().to_owned();
    let rows: Vec<&str> = all.split('\n').collect();
    let row_of = |at: usize| all[..at].matches('\n').count();
    let start_of = |row: usize| rows[..row].iter().map(|r| r.len() + 1).sum::<usize>();

    let r = ui.sense(id(("script", shown)), area);
    if r.hovered {
        ui.cursor = Cursor::Text;
    }
    let mut follow = moved;
    if moved {
        let caret = slot.line.caret();
        let row = row_of(caret);
        let x = ui.offset(rows[row], caret - start_of(row), LETTERS);
        slot.shift = slot.shift.min(x).max(x - room + 8.0).max(0.0);
    }
    let began = ui.input.pressed.is_some();
    let (pointer, shift) = (ui.input.pointer.filter(|_| r.held), slot.shift);
    let line = &mut slot.line;
    let mistake = slot.mistake;
    if follow {
        let y = 4.0 + row_of(line.caret()) as f32 * STEP;
        ui.reveal(NAMES[shown], area.h, y - 4.0, y + STEP + 4.0);
    }
    ui.scrolled(NAMES[shown], area, |ui, content| {
        let top = content.y + 4.0;
        if let Some([x, y]) = pointer {
            let row = ((y - top) / STEP).floor().clamp(0.0, rows.len() as f32 - 1.0) as usize;
            let far =
                |ui: &mut Ui, at| (ui.offset(rows[row], at, LETTERS) + place.x - shift - x).abs();
            let ends = rows[row].char_indices().map(|(i, _)| i).chain([rows[row].len()]);
            let near = ends.map(|i| (i, far(ui, i))).min_by(|a, b| a.1.total_cmp(&b.1));
            let before = line.caret();
            line.put(start_of(row) + near.map_or(0, |n| n.0), !began || ui.input.mods.shift);
            follow = before != line.caret() && !began;
        }
        let (caret, picked) = (line.caret(), line.picked());
        if all.is_empty() {
            let hint = "Write a script here, or take an example";
            ui.plain(place.x, top + STEP / 2.0, hint, text(theme::BODY, theme::FAINT));
        }
        let mut start = 0;
        for (i, row) in rows.iter().enumerate() {
            let (y, end) = (top + i as f32 * STEP, start + row.len());
            if y + STEP >= area.y && y <= area.bottom() {
                let middle = y + STEP / 2.0;
                let is_wrong = mistake == Some(i);
                let mut color = theme::FAINT.fade(0.7);
                if is_wrong {
                    ui.fill(Area::new(area.x, y, area.w, STEP), 0.0, theme::ERROR.fade(0.14));
                    color = theme::ERROR;
                }
                let number = Area::new(area.x, y, NUMBERS - 12.0, STEP);
                ui.text(number, Side::Right, &(i + 1).to_string(), text(theme::SMALL, color));
                ui.clipped(Area { x: place.x - 2.0, w: room + 8.0, ..area }, |ui| {
                    let x = place.x - shift;
                    let mut on = |at: usize| ui.offset(row, at.clamp(start, end) - start, LETTERS);
                    let (from, to, at) = (on(picked.start), on(picked.end), on(caret));
                    if picked.start <= end && picked.end > start && !picked.is_empty() {
                        // A little more shows that the end of the line is picked too.
                        let w = to - from + if picked.end > end { 5.0 } else { 0.0 };
                        let back = Area::new(x + from, y, w, STEP);
                        ui.fill(back, 0.0, theme::ACCENT.fade(0.24));
                    }
                    code(ui, x, middle, row);
                    if focused && (start..=end).contains(&caret) {
                        ui.fill(Area::new(x + at, y + 1.0, 1.5, STEP - 2.0), 0.0, theme::ACCENT);
                    }
                });
            }
            start = end + 1;
        }
        rows.len() as f32 * STEP + 8.0
    });
    if follow && !moved {
        // Picking goes on past the edge.
        let y = 4.0 + row_of(slot.line.caret()) as f32 * STEP;
        ui.reveal(NAMES[shown], area.h, y - 4.0, y + STEP + 4.0);
    }
}

fn code(ui: &mut Ui, x: f32, middle: f32, row: &str) {
    for (part, color) in colors(row) {
        let from = ui.offset(row, part.start, LETTERS);
        ui.plain(x + from, middle, &row[part], TextStyle { color, ..LETTERS });
    }
}

/// The list to choose from: own files, scripts without a file, and examples.
fn scripts(ui: &mut Ui, area: Area, slot: &Slot, examples: &[&str]) -> Option<Click> {
    const ROW: f32 = 28.0;
    let mut click = None;
    let book = &slot.book;
    let files = book.files.iter().enumerate().map(|(i, f)| (Pick::File(i), stem(f)));
    let aside = book.aside.iter().enumerate().map(|(i, t)| (Pick::Aside(i), name_of(t)));
    let examples = examples.iter().enumerate().map(|(i, e)| (Pick::Example(i), name_of(e)));
    let parts: [(&str, Vec<(Pick, &str)>); 4] = [
        ("", vec![(Pick::New, "New script")]),
        ("Saved", files.collect()),
        ("Not saved", aside.collect()),
        ("Examples", examples.collect()),
    ];
    ui.scrolled("script list", area, |ui, content| {
        let mut rest = content;
        for (n, (head, rows)) in parts.iter().enumerate() {
            if rows.is_empty() {
                continue;
            }
            if !head.is_empty() {
                let place = rest.cut_top(26.0).inset(10.0, 0.0);
                ui.text(place, Side::Left, head, text(theme::SMALL, theme::FAINT).medium());
            }
            for (i, &(pick, name)) in rows.iter().enumerate() {
                let mut row = rest.cut_top(ROW);
                row.cut_right(8.0);
                let hovered = ui.hovers(row);
                let lit = ui.glide(id(("script lit", n, i)), hovered as u8 as f32);
                ui.fill(row, theme::SMALL_RADIUS, theme::HOVER.fade(lit));
                let is_own = matches!(pick, Pick::File(_) | Pick::Aside(_));
                if is_own && hovered {
                    let place = row.cut_right(ROW).inset(3.0, 3.0);
                    if ui.icon_button(&format!("forget {n} {i}"), place, Icon::Close, false) {
                        click = Some(Click::Forget(pick));
                    }
                }
                let r = ui.sense(id(("script", n, i)), row);
                let mut words = row.inset(10.0, 0.0);
                if let Pick::File(i) = pick
                    && let Some(folder) = book.files[i].parent().and_then(|f| f.file_name())
                {
                    let style = text(theme::SMALL, theme::FAINT);
                    let folder = folder.to_string_lossy();
                    let w = ui.width(&folder, style).min(words.w * 0.4);
                    ui.text(words.cut_right(w), Side::Right, &folder, style);
                    words.cut_right(8.0);
                }
                let is_open =
                    matches!(pick, Pick::File(i) if book.file.as_ref() == Some(&book.files[i]));
                let color = match is_open {
                    true => theme::ACCENT,
                    false => theme::QUIET.mix(theme::TEXT, 0.5 + lit / 2.0),
                };
                ui.text(words, Side::Left, name, text(theme::BODY, color));
                if r.clicked {
                    click = Some(Click::Take(pick));
                }
            }
        }
        rest.y - content.y
    });
    click
}

/// The answer or the guide.
fn pages(ui: &mut Ui, area: Area, slot: &mut Slot, shown: usize, guide: &str) {
    let width = area.w - 8.0;
    let name = match slot.view {
        View::Guide => "script guide",
        _ => ["board answer", "sheet answer"][shown],
    };
    let made_for = (slot.view, width.to_bits());
    if slot.laid != Some(made_for) {
        slot.laid = Some(made_for);
        slot.rows = match (slot.view, &slot.answer) {
            (View::Guide, _) => guide_rows(ui, guide, width),
            (_, Some(answer)) => answer_rows(ui, answer, width),
            _ => {
                let hint = "What the script says shows up here".to_owned();
                vec![Row { text: hint, look: Look::Plain(theme::FAINT), h: STEP }]
            }
        };
    }
    if std::mem::take(&mut slot.is_new) {
        // Mistakes come last.
        let is_wrong = slot.answer.as_ref().is_some_and(|a| !a.ok);
        let h = if is_wrong { slot.rows.iter().map(|r| r.h).sum() } else { 0.0 };
        ui.reveal(name, area.h, 0.0, h);
    }
    let rows = &slot.rows;
    ui.scrolled(name, area, |ui, content| {
        let mut y = content.y;
        for row in rows {
            if y + row.h >= area.y && y <= area.bottom() {
                let middle = y + STEP / 2.0;
                match row.look {
                    Look::Code => code(ui, area.x, middle, &row.text),
                    Look::Plain(color) => {
                        ui.plain(area.x, middle, &row.text, TextStyle { color, ..LETTERS });
                    }
                    Look::Prose => ui.plain(area.x, middle, &row.text, prose()),
                    Look::Head => {
                        let style = text(theme::BODY, theme::TEXT).semibold();
                        ui.plain(area.x, middle, &row.text, style);
                    }
                }
            }
            y += row.h;
        }
        y - content.y
    });
}

fn prose() -> TextStyle {
    text(12.5, theme::QUIET.mix(theme::TEXT, 0.5))
}

fn columns(ui: &mut Ui, width: f32) -> usize {
    ((width * 10.0 / ui.offset("0000000000", 10, LETTERS)) as usize).max(8)
}

fn answer_rows(ui: &mut Ui, answer: &Answer, width: f32) -> Vec<Row> {
    let columns = columns(ui, width);
    let mut rows = Vec::new();
    // What says that nothing was said is said below in other words.
    let said = if answer.text.trim() == "ok" { "" } else { answer.text.as_str() };
    for line in said.lines() {
        let is_wrong = !answer.ok && line.starts_with("line ");
        let is_note = line.trim_start().starts_with("fix:") || line.starts_with("note:");
        let color = match () {
            _ if is_wrong => theme::ERROR,
            _ if is_note => theme::WARNING,
            _ => theme::TEXT,
        };
        let row = |text| Row { text, look: Look::Plain(color), h: STEP };
        rows.extend(cut(line, columns).into_iter().map(row));
    }
    let end = match (answer.ok, answer.changed) {
        (true, true) => "Done. Ctrl Z takes it back.",
        (true, false) => "Done. Nothing changed.",
        (false, _) => "Nothing changed.",
    };
    rows.push(Row { text: end.to_owned(), look: Look::Prose, h: STEP + 4.0 });
    rows
}

fn guide_rows(ui: &mut Ui, guide: &str, width: f32) -> Vec<Row> {
    let columns = columns(ui, width);
    let mut rows: Vec<Row> = Vec::new();
    for (i, part) in guide.split("```").enumerate() {
        if i % 2 == 1 {
            let lines = part.lines().skip(1).flat_map(|l| cut(l, columns));
            rows.extend(lines.map(|text| Row { text, look: Look::Code, h: STEP }));
        } else {
            for block in part.split("\n\n").filter(|b| !b.trim().is_empty()) {
                let words = block.replace("**", "").replace('`', "");
                let (words, look) = match words.trim().strip_prefix("# ") {
                    Some(head) => (head.to_owned(), Look::Head),
                    None => (words, Look::Prose),
                };
                let lines = ui.wrapped(&words, width, usize::MAX, prose());
                rows.extend(lines.into_iter().map(|text| Row { text, look, h: STEP }));
                if let Some(last) = rows.last_mut() {
                    last.h += 8.0;
                }
            }
        }
        if let Some(last) = rows.last_mut().filter(|r| r.look == Look::Code) {
            last.h += 8.0;
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_have_no_mistakes() {
        for e in &FOR_BOARDS {
            assert_eq!(ecad_script::check(e), "", "{e}");
        }
        for e in &FOR_SHEETS {
            assert_eq!(ecad_script::check_on_sheets(e), "", "{e}");
        }
    }

    #[test]
    fn examples_run() {
        let part = |r: &str, x: u32| {
            format!(
                r#"(footprint "R" (layer "F.Cu") (at {x} 10) (property "Reference" "{r}" (at 0 0))
                (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "A")))"#
            )
        };
        let board = format!(
            r#"(kicad_pcb (version 20240108) (generator "test") (layers (0 "F.Cu" signal)
              (31 "B.Cu" signal) (44 "Edge.Cuts" user)) (net 0 "") (net 1 "A") {} {}
              (gr_rect (start 0 0) (end 40 20) (stroke (width 0.1) (type solid)) (fill none)
                (layer "Edge.Cuts")))"#,
            part("R1", 10),
            part("R2", 30)
        );
        let board = Board::parse(&board).unwrap();
        let selected: Vec<_> = board.footprints.iter().map(|f| f.node).collect();
        for e in &FOR_BOARDS {
            let answer = ecad_script::run(&mut board.clone(), e, &selected);
            assert!(answer.ok, "{e}\n{}", answer.text);
        }

        let part = |r: &str, y: u32| {
            format!(
                r#"(symbol (lib_id "R") (at 50.8 {y}.8 0) (unit 1) (uuid "{r}")
                (property "Reference" "{r}" (at 0 0 0)) (property "Value" "{r}k" (at 0 0 0))
                (instances (project "test" (path "/top" (reference "{r}") (unit 1)))))"#
            )
        };
        let sheet = format!(
            r#"(kicad_sch (version 20231120) (generator "test") (uuid "top") (paper "A4")
              (lib_symbols (symbol "R" (symbol "R_1_1"
                (pin passive line (at 0 0 0) (length 2.54) (name "A") (number "1"))))) {} {})"#,
            part("R1", 50),
            part("R2", 76)
        );
        let file = format!("ecad-examples-{}.kicad_sch", std::process::id());
        let file = std::env::temp_dir().join(file);
        std::fs::write(&file, sheet).unwrap();
        let design = Design::load(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let selected: Vec<_> = design.page(0).symbols.iter().map(|s| s.node).collect();
        for e in &FOR_SHEETS {
            let answer = ecad_script::run_on_sheets(&mut design.clone(), e, 0, &selected);
            assert!(answer.ok, "{e}\n{}", answer.text);
        }
    }

    #[test]
    fn long_lines_are_cut_between_words() {
        assert_eq!(cut("one two three", 9), ["one two ", "three"]);
        assert_eq!(cut("a 0123456789", 5), ["a 012", "34567", "89"]);
        assert_eq!(cut("", 5), [""]);
    }

    #[test]
    fn a_line_is_coloured() {
        let line = r##"for p in parts("R#\"1"): p.at(2.5) # moves"##;
        let of = |c| -> Vec<&str> {
            let all = colors(line).into_iter().filter(|x| x.1 == c);
            all.map(|(r, _)| &line[r]).collect()
        };
        assert_eq!(of(KEYWORD), ["for", "in"]);
        assert_eq!(of(STRING), [r##""R#\"1""##]);
        assert_eq!(of(NUMBER), ["2.5"]);
        assert_eq!(of(CALL), ["parts", "at"]);
        assert_eq!(of(theme::FAINT), ["# moves"]);
        colors("print(\"µ open");
    }

    #[test]
    fn tab_moves_lines() {
        let mut slot = Slot::default();
        slot.take("a\nb\n", None, true);
        slot.line.put(0, false);
        slot.line.put(3, true);
        slot.key(Key::Tab, Mods::default());
        assert_eq!(slot.line.text(), "    a\n    b\n");
        slot.key(Key::Tab, Mods { shift: true, ..Mods::default() });
        assert_eq!(slot.line.text(), "a\nb\n");
        slot.line.put(1, false);
        slot.key(Key::Tab, Mods::default());
        assert_eq!(slot.line.text(), "a    \nb\n");
    }
}
