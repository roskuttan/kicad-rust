//! The parts that a person added: their own ones, and packs from others. Packs can be loaded whole
//! for work without a network, and taken away. The own ones can be made into a pack for others.

use crate::add_parts::is_address;
use crate::app::{App, Request};
use crate::icons::Icon;
use crate::input::Key;
use crate::line::Line;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, id, text};
use ecad_library::outside::{Added, Outside};
use ecad_library::pack::{About, PackedLibrary};
use ecad_parts::Shared;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

const WIDE: f32 = 600.0;
const ROW: f32 = 52.0;
const LINE: f32 = 18.0;
const GAP: f32 = 8.0;
/// The room for the names of fields.
const NAMES: f32 = 110.0;

/// What others may do with parts, in plain words.
const LICENCES: [(&str, &str); 3] = [
    ("CC0-1.0", "Anything. They need not even name me"),
    ("CC-BY-4.0", "Anything, as long as they name me"),
    ("CC-BY-SA-4.0", "The same, and what they change stays open for all"),
];

enum News {
    /// Symbols and footprints of one's own.
    Counted(Result<(usize, usize), String>),
    /// All of the pack at this address is here, or why not.
    Loaded(String, Result<(), String>),
    Shared(Result<Shared, String>),
}

struct Row {
    added: Added,
    says: String,
    /// All bytes, and those that are on this computer.
    size: (usize, usize),
    is_loading: bool,
    /// It goes once the window closes. Until then it can be brought back.
    is_out: bool,
    why: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Field {
    Address,
    Name,
    By,
}

impl Field {
    fn name(self) -> &'static str {
        match self {
            Field::Address => "pack address",
            Field::Name => "pack name",
            Field::By => "pack by",
        }
    }
}

/// A pack that a person makes of their own parts.
struct Sharing {
    /// The own libraries, and whether they go along.
    libraries: Vec<(String, bool)>,
    name: String,
    by: String,
    licence: Option<usize>,
    is_busy: bool,
    made: Option<Shared>,
    why: Option<String>,
}

/// The window while it is open.
pub(crate) struct Packs {
    rows: Vec<Row>,
    wrong: Vec<String>,
    own: Option<Result<(usize, usize), String>>,
    address: String,
    typing: Option<(Field, Line)>,
    sharing: Option<Sharing>,
    news: Receiver<News>,
    send: Sender<News>,
    /// How high its contents were.
    tall: f32,
}

enum Pressed {
    Add,
    Fetch,
    Load(usize),
    Out(usize, bool),
    Share,
    Pack,
    Save,
    Back,
}

fn count(n: usize, what: &str) -> String {
    if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") }
}

fn megabytes(bytes: usize) -> String {
    match bytes as f64 / 1e6 {
        v if v < 0.1 => format!("{:.0} kB", (bytes as f64 / 1e3).max(1.0)),
        v if v < 10.0 => format!("{v:.1} MB"),
        v => format!("{v:.0} MB"),
    }
}

fn row(added: Added) -> Row {
    let many = |all: &[PackedLibrary]| all.iter().map(|l| l.parts.len()).sum::<usize>();
    let about = &added.pack.about;
    let mut says = Vec::new();
    match many(&added.pack.symbols) {
        0 => {}
        n => says.push(count(n, "part")),
    }
    match many(&added.pack.footprints) {
        0 => {}
        n => says.push(count(n, "footprint")),
    }
    says.push(if about.licence.is_empty() {
        "no licence is told".to_owned()
    } else {
        about.licence.clone()
    });
    if !about.credits.is_empty() {
        says.push(format!("by {}", about.credits));
    }
    let size = added.size();
    let says = says.join(", ");
    Row { added, says, size, is_loading: false, is_out: false, why: None }
}

impl Packs {
    pub(crate) fn is_typing(&self) -> bool {
        self.typing.is_some()
    }

    pub(crate) fn line(&mut self) -> Option<&mut Line> {
        self.typing.as_mut().map(|t| &mut t.1)
    }

    fn is_loading(&self) -> bool {
        self.rows.iter().any(|r| r.is_loading)
    }

    /// The text of a field, where it is kept.
    fn kept(&mut self, field: Field) -> Option<&mut String> {
        match (field, &mut self.sharing) {
            (Field::Address, _) => Some(&mut self.address),
            (Field::Name, Some(s)) => Some(&mut s.name),
            (Field::By, Some(s)) => Some(&mut s.by),
            _ => None,
        }
    }

    fn settle(&mut self) {
        if let Some((field, line)) = self.typing.take()
            && let Some(kept) = self.kept(field)
        {
            line.text().trim().clone_into(kept);
        }
    }

    fn begin(&mut self, field: Field) {
        self.settle();
        let now = self.kept(field).map(|k| k.clone()).unwrap_or_default();
        self.typing = Some((field, Line::new(now)));
    }

    /// Takes the keys. Gives whether the window closes, and what Enter in a field does.
    fn hear(&mut self, ui: &mut Ui) -> (bool, Option<Pressed>) {
        let typed = std::mem::take(&mut ui.input.text);
        if let Some((_, line)) = self.typing.as_mut().filter(|_| !typed.is_empty()) {
            line.insert(&typed);
        }
        let (mut close, mut pressed) = (false, None);
        for key in std::mem::take(&mut ui.input.keys) {
            let field = self.typing.as_ref().map(|t| t.0);
            match (key, field) {
                (Key::Escape, Some(_)) => self.typing = None,
                (Key::Escape, None) if self.sharing.is_some() => pressed = Some(Pressed::Back),
                (Key::Escape | Key::Enter, None) => close = true,
                (Key::Enter, Some(Field::Address)) => {
                    self.settle();
                    pressed = Some(Pressed::Fetch);
                }
                (Key::Tab, Some(Field::Name)) => self.begin(Field::By),
                (Key::Enter | Key::Tab, Some(_)) => self.settle(),
                (key, Some(_)) => {
                    let mods = ui.input.mods;
                    if let Some(line) = self.line() {
                        line.key(key, mods);
                    }
                }
                _ => {}
            }
        }
        (close, pressed)
    }

    /// A field to type in. `hint` stands there while it is empty.
    fn field(&mut self, ui: &mut Ui, area: Area, field: Field, hint: &str) {
        let r = ui.sense(id(field.name()), area);
        let is_now = self.typing.as_ref().is_some_and(|t| t.0 == field);
        let edge = if is_now { ui.light } else { theme::CONTROL };
        ui.frame(area, theme::SMALL_RADIUS, theme::FIELD, edge);
        let inner = area.inset(10.0, 0.0);
        let style = text(theme::BODY, theme::TEXT);
        if let Some((_, line)) = self.typing.as_mut().filter(|_| is_now) {
            ui.typed(id(("pack typed", field)), inner, line, 20.0, style);
            // A click elsewhere is an answer, too.
            if ui.input.pressed.is_some() && !r.hovered {
                self.settle();
            }
            return;
        }
        let kept = self.kept(field).map(|k| k.clone()).unwrap_or_default();
        match kept.is_empty() {
            true => ui.text(inner, Side::Left, hint, text(theme::BODY, theme::QUIET)),
            false => ui.text(inner, Side::Left, &kept, style),
        };
        if r.clicked {
            self.begin(field);
        }
    }

    /// All that is there, in a list. Gives its height.
    fn list(&mut self, ui: &mut Ui, at: Area, pressed: &mut Option<Pressed>) -> f32 {
        let (body, small) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
        let mut rest = Area { h: 1e6, ..at };
        ui.text(rest.cut_top(22.0), Side::Left, "Your own", body.semibold());
        let mut line = rest.cut_top(theme::BUTTON + 4.0).inset(0.0, 2.0);
        let has_own = matches!(self.own, Some(Ok((s, f))) if s + f > 0);
        if has_own {
            if ui.side_button("share parts", line.cut_right(118.0), "Share them…") {
                *pressed = Some(Pressed::Share);
            }
            line.cut_right(GAP);
        }
        if ui.side_button("add parts", line.cut_right(100.0), "Add files…") {
            *pressed = Some(Pressed::Add);
        }
        line.cut_right(GAP);
        let words = match &self.own {
            None => "Counting them".to_owned(),
            Some(Err(why)) => why.clone(),
            Some(Ok((0, 0))) => "None yet. Take files from a maker, or drop them here".to_owned(),
            Some(Ok((s, f))) => format!("{} and {}", count(*s, "part"), count(*f, "footprint")),
        };
        ui.text(line, Side::Left, &words, text(theme::BODY, theme::QUIET));

        rest.cut_top(14.0);
        ui.text(rest.cut_top(22.0), Side::Left, "Packs from others", body.semibold());
        if self.rows.is_empty() {
            let words =
                "None yet. A pack brings many parts at once, from a friend, a team or a website.";
            let h = ui.paragraph(rest, words, LINE, small);
            rest.cut_top(h + GAP);
        }
        for (i, r) in self.rows.iter().enumerate() {
            let mut line = rest.cut_top(ROW).inset(0.0, 6.0);
            ui.fill(Area { h: 1.0, y: line.y - 6.0, ..line }, 0.0, theme::PANEL_EDGE);
            let about = &r.added.pack.about;
            let (all, here) = r.size;
            if r.is_out {
                let back = line.cut_right(110.0).inset(0.0, 5.0);
                if ui.side_button(&format!("bring pack back {i}"), back, "Bring it back") {
                    *pressed = Some(Pressed::Out(i, false));
                }
                line.cut_right(GAP);
                let quiet = text(theme::BODY, theme::QUIET);
                ui.text(line.cut_top(20.0), Side::Left, &about.name, quiet);
                ui.text(line, Side::Left, "Goes when this window closes", small);
                continue;
            }
            let bin = line.cut_right(30.0).inset(0.0, 5.0);
            if ui.icon_button(&format!("remove pack {i}"), bin, Icon::Delete, false) {
                *pressed = Some(Pressed::Out(i, true));
            }
            line.cut_right(GAP);
            let side = line.cut_right(150.0);
            if r.is_loading {
                let words = format!("{} of {}", megabytes(here), megabytes(all));
                ui.text(side, Side::Right, &words, small);
            } else if here < all {
                let label = format!("Load all, {}", megabytes(all - here));
                if ui.side_button(&format!("load pack {i}"), side.inset(0.0, 5.0), &label) {
                    *pressed = Some(Pressed::Load(i));
                }
            } else {
                ui.text(side, Side::Right, "Works offline", small);
            }
            line.cut_right(12.0);
            ui.text(line.cut_top(20.0), Side::Left, &about.name, body.medium());
            match &r.why {
                Some(why) => ui.text(line, Side::Left, why, text(theme::SMALL, theme::WARNING)),
                None => ui.text(line, Side::Left, &r.says, small),
            };
        }
        for why in &self.wrong {
            let h = ui.paragraph(rest, why, LINE, text(theme::SMALL, theme::WARNING));
            rest.cut_top(h + GAP);
        }
        let mut line = rest.cut_top(theme::BUTTON + 6.0).inset(0.0, 3.0);
        let button = line.cut_right(100.0);
        line.cut_right(GAP);
        self.field(ui, line, Field::Address, "Address of a pack: https://…");
        if ui.side_button("fetch pack", button, "Add") {
            self.settle();
            *pressed = Some(Pressed::Fetch);
        }
        rest.cut_top(4.0);
        let words = "A pack that came as a file is dropped here. Of one with an address, a part is loaded when you take it. Load all of it to work without a network.";
        let h = ui.paragraph(rest, words, LINE, small);
        rest.cut_top(h);
        rest.y - at.y
    }

    /// The questions before a pack is made, and then what is in it. Gives the height.
    fn share(&mut self, ui: &mut Ui, at: Area) -> f32 {
        let (body, small) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
        let mut rest = Area { h: 1e6, ..at };
        let Some(sharing) = &mut self.sharing else { return 0.0 };
        if let Some(made) = &sharing.made {
            let mut all = vec![count(made.symbols, "part"), count(made.footprints, "footprint")];
            if made.models > 0 {
                all.push(count(made.models, "3D model"));
            }
            let words =
                format!("{}: {}, {}", sharing.name, all.join(", "), megabytes(made.bytes.len()));
            let h = ui.paragraph(rest, &words, 20.0, body.medium());
            rest.cut_top(h + 10.0);
            if made.notes.is_empty() {
                ui.text(rest.cut_top(20.0), Side::Left, "Everything is in it.", small);
            } else {
                ui.text(
                    rest.cut_top(22.0),
                    Side::Left,
                    "What others get in another way",
                    body.semibold(),
                );
            }
            for note in &made.notes {
                let h = ui.paragraph(rest, note, LINE, small);
                rest.cut_top(h + 5.0);
            }
            rest.cut_top(6.0);
            let words = "Send the file to others: they drop it on this program. Or put it on a website: then they only need its address.";
            let h = ui.paragraph(rest, words, LINE, small);
            rest.cut_top(h);
            return rest.y - at.y;
        }
        let words =
            "Your parts become one file, with their 3D models inside and no path of this computer.";
        let h = ui.paragraph(rest, words, LINE, small);
        rest.cut_top(h + 12.0);
        if sharing.libraries.len() > 1 {
            for (name, is_in) in &mut sharing.libraries {
                let line = rest.cut_top(26.0);
                if ui.check(&format!("share {name}"), line, &name.replace('_', " "), *is_in) {
                    *is_in = !*is_in;
                }
            }
            rest.cut_top(10.0);
        }
        for (field, name, hint) in [
            (Field::Name, "Name", "How others find it in their list"),
            (Field::By, "Made by", "Who others thank for it"),
        ] {
            let mut line = rest.cut_top(theme::BUTTON);
            rest.cut_top(GAP);
            ui.text(line.cut_left(NAMES), Side::Left, name, body);
            self.field(ui, line, field, hint);
        }
        rest.cut_top(6.0);
        ui.text(rest.cut_top(24.0), Side::Left, "What others may do with them", body.semibold());
        let Some(sharing) = &mut self.sharing else { return 0.0 };
        for (i, (name, says)) in LICENCES.iter().enumerate() {
            let mut line = rest.cut_top(28.0);
            ui.text(line.cut_right(110.0), Side::Right, name, small);
            if ui.check(&format!("licence {name}"), line, says, sharing.licence == Some(i)) {
                sharing.licence = Some(i);
            }
        }
        rest.cut_top(6.0);
        let words = "Share only what is yours to give. Files that you took from a maker or a website often have rules of their own.";
        let h = ui.paragraph(rest, words, LINE, small);
        rest.cut_top(h);
        if let Some(why) = &sharing.why {
            rest.cut_top(GAP);
            let h = ui.paragraph(rest, why, LINE, text(theme::SMALL, theme::ERROR));
            rest.cut_top(h);
        }
        rest.y - at.y
    }

    /// What has to be answered before a pack can be made.
    fn lacks(&self) -> Option<&'static str> {
        let s = self.sharing.as_ref()?;
        let now = |field, kept| match &self.typing {
            Some((f, line)) if *f == field => line.text().trim(),
            _ => kept,
        };
        let name = now(Field::Name, s.name.as_str());
        if name.is_empty() {
            return Some("Give it a name");
        }
        if !s.libraries.iter().any(|l| l.1) {
            return Some("Tick what goes along");
        }
        match s.licence {
            None => Some("Say what others may do"),
            // All but the first one ask for a name.
            Some(i) if i > 0 && now(Field::By, s.by.as_str()).is_empty() => {
                Some("Say who made them")
            }
            Some(_) => None,
        }
    }
}

impl App {
    fn packs_folder(&self) -> Option<Outside> {
        self.own_parts().map(|s| Outside::in_own(s.folder()))
    }

    /// Opens the list of all that was added.
    pub(crate) fn open_packs(&mut self) {
        self.palette = None;
        self.chooser = None;
        self.prefs_open = false;
        let (send, news) = channel();
        self.packs = Some(Packs {
            rows: Vec::new(),
            wrong: Vec::new(),
            own: None,
            address: String::new(),
            typing: None,
            sharing: None,
            news,
            send,
            tall: 300.0,
        });
        self.read_packs();
    }

    /// Reads what there is, at first and after a change.
    pub(crate) fn read_packs(&mut self) {
        let (folder, store) = (self.packs_folder(), self.own_parts());
        let Some(packs) = &mut self.packs else { return };
        let (all, wrong) = folder.map(|f| f.all()).unwrap_or_default();
        let old = std::mem::take(&mut packs.rows);
        packs.rows = all.into_iter().map(row).collect();
        for r in &mut packs.rows {
            if let Some(o) = old.iter().find(|o| o.added.address == r.added.address) {
                (r.is_loading, r.is_out) = (o.is_loading, o.is_out);
            }
        }
        packs.wrong = wrong;
        let Some(store) = store else {
            packs.own = Some(Err("No folder for your own parts was found".to_owned()));
            return;
        };
        self.in_background(move || News::Counted(store.count_parts().map_err(|e| e.to_string())));
    }

    fn in_background(&self, work: impl FnOnce() -> News + Send + 'static) {
        let Some(packs) = &self.packs else { return };
        let (send, wake) = (packs.send.clone(), self.wake.clone());
        self.compute.pool.spawn(move || {
            if send.send(work()).is_ok() {
                wake();
            }
        });
    }

    pub(crate) fn time_to_read_packs(&self) -> Option<f64> {
        self.packs.as_ref().filter(|p| p.is_loading()).map(|_| 0.3)
    }

    /// The parts that a person added, as this window tells them: each pack with what is in it.
    pub fn shown_packs(&self) -> Option<Vec<(&str, &str)>> {
        let rows = self.packs.as_ref()?.rows.iter().filter(|r| !r.is_out);
        Some(rows.map(|r| (&*r.added.pack.about.name, &*r.says)).collect())
    }

    /// Where a button of a window is, by its name, in pixels.
    pub fn place_of_button(&self, name: &str) -> Option<[f64; 2]> {
        let all = [id(name), id(("main", name)), id(("check", name))];
        let area = all.into_iter().find_map(|i| self.ui.place(i))?;
        let middle = [area.x + area.w / 2.0, area.y + area.h / 2.0];
        Some(middle.map(|v| f64::from(v * self.ui.scale)))
    }

    /// Whether this window still counts, loads or packs something.
    pub fn is_busy_with_packs(&self) -> bool {
        let is_busy = |p: &Packs| {
            p.own.is_none() || p.is_loading() || p.sharing.as_ref().is_some_and(|s| s.is_busy)
        };
        self.packs.as_ref().is_some_and(is_busy)
    }

    /// What others would get of the parts that were just packed, and what is told about it.
    pub fn packed(&self) -> Option<(usize, &[String])> {
        let made = self.packs.as_ref()?.sharing.as_ref()?.made.as_ref()?;
        Some((made.symbols, &made.notes))
    }

    /// Takes what has become of the work.
    fn hear_packs(&mut self) {
        let Some(packs) = &mut self.packs else { return };
        let mut said = None;
        for news in packs.news.try_iter() {
            match news {
                News::Counted(all) => packs.own = Some(all),
                News::Loaded(address, result) => {
                    let row = packs.rows.iter_mut().find(|r| r.added.address == address);
                    let Some(row) = row else { continue };
                    row.is_loading = false;
                    row.why = result.err();
                    if row.why.is_none() {
                        let name = &row.added.pack.about.name;
                        said = Some(format!("{name} works without a network now"));
                    }
                }
                News::Shared(result) => {
                    let Some(s) = &mut packs.sharing else { continue };
                    s.is_busy = false;
                    match result {
                        Ok(made) if made.symbols + made.footprints == 0 => {
                            s.why = Some("There are no parts in it".to_owned());
                        }
                        Ok(made) => s.made = Some(made),
                        Err(why) => s.why = Some(why),
                    }
                }
            }
        }
        for row in packs.rows.iter_mut().filter(|r| r.is_loading || r.size.1 < r.size.0) {
            row.size = row.added.size();
        }
        if let Some(words) = said {
            self.tell(words, false);
        }
    }

    pub(crate) fn show_packs(&mut self, window: Area) {
        self.hear_packs();
        let Some(mut packs) = self.packs.take() else { return };
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.45));
        let (mut close, mut pressed) = packs.hear(&mut self.ui);
        let w = WIDE.min(window.w - 24.0);
        let (head, foot) = (18.0 + 28.0 + 10.0, 16.0 + 30.0 + 18.0);
        let tall = packs.tall.min(window.h - 32.0 - head - foot);
        let h = head + tall + foot;
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(8.0), w, h);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 18.0);
        let title = match &packs.sharing {
            None => "Your parts",
            Some(s) if s.made.is_some() => "Your pack is ready",
            Some(_) => "Share your parts",
        };
        let style = text(theme::TITLE, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(28.0), Side::Left, title, style);
        rest.cut_top(10.0);
        let place = rest.cut_top(tall);
        rest.cut_top(16.0);
        let mut foot = rest.cut_top(30.0);
        // In line with the buttons above.
        foot.cut_right(8.0);
        let mut now = 0.0;
        self.ui.scrolled("packs", place, |ui, at| {
            let at = Area { w: at.w - 8.0, ..at };
            now = match packs.sharing.is_some() {
                true => packs.share(ui, at),
                false => packs.list(ui, at, &mut pressed),
            };
            now
        });
        if (now - packs.tall).abs() > 0.5 {
            packs.tall = now;
            self.ui.moving = true;
        }
        match &packs.sharing {
            None => close |= self.ui.main_button("Done", foot.cut_right(80.0)),
            Some(s) => {
                let is_made = s.made.is_some();
                let lacks = packs.lacks();
                let button = foot.cut_right(140.0);
                if s.is_busy {
                    self.ui.text(button, Side::Right, "Packing…", text(theme::BODY, theme::QUIET));
                } else if is_made {
                    if self.ui.main_button("Save the file…", button) {
                        pressed = Some(Pressed::Save);
                    }
                } else if let Some(words) = lacks {
                    self.ui.text(button, Side::Right, words, text(theme::BODY, theme::QUIET));
                } else if self.ui.main_button("Make the pack", button) {
                    packs.settle();
                    pressed = Some(Pressed::Pack);
                }
                if self.ui.side_button("back to packs", foot.cut_left(80.0), "Back") {
                    pressed = Some(Pressed::Back);
                }
            }
        }
        self.packs = Some(packs);
        if let Some(pressed) = pressed {
            self.press_in_packs(pressed);
        }
        if close {
            self.close_packs();
        }
    }

    fn press_in_packs(&mut self, pressed: Pressed) {
        let store = self.own_parts();
        let Some(packs) = &mut self.packs else { return };
        match pressed {
            Pressed::Add => self.requests.push(Request::ChooseParts),
            Pressed::Fetch if is_address(&packs.address) => {
                self.adding.fetch(&std::mem::take(&mut packs.address));
            }
            Pressed::Fetch => {
                let words = "Type the address of the pack first. It begins with https://";
                self.tell(words.to_owned(), true);
            }
            Pressed::Load(i) => {
                let row = &mut packs.rows[i];
                (row.is_loading, row.why) = (true, None);
                let added = row.added.clone();
                self.in_background(move || {
                    let result = added.load_all().map_err(|e| e.to_string());
                    News::Loaded(added.address, result)
                });
            }
            Pressed::Out(i, is_out) => packs.rows[i].is_out = is_out,
            Pressed::Share => {
                let all = store.and_then(|s| s.libraries().ok()).unwrap_or_default();
                packs.typing = None;
                packs.sharing = Some(Sharing {
                    libraries: all.into_iter().map(|l| (l, true)).collect(),
                    name: String::new(),
                    by: String::new(),
                    licence: None,
                    is_busy: false,
                    made: None,
                    why: None,
                });
                packs.begin(Field::Name);
            }
            Pressed::Pack => {
                let (Some(s), Some(store)) = (&mut packs.sharing, store) else { return };
                let Some(licence) = s.licence else { return };
                (s.is_busy, s.why) = (true, None);
                let about = About {
                    name: s.name.clone(),
                    licence: LICENCES[licence].0.to_owned(),
                    credits: s.by.clone(),
                };
                let chosen = s.libraries.iter().filter(|l| l.1).map(|l| l.0.clone());
                let chosen: Vec<String> = chosen.collect();
                self.in_background(move || {
                    News::Shared(store.share(&chosen, about).map_err(|e| e.to_string()))
                });
            }
            Pressed::Save => {
                let name = packs.sharing.as_ref().map(|s| s.name.clone()).unwrap_or_default();
                let bad = |c: char| "/\\:*?\"<>|".contains(c) || c.is_control();
                self.requests.push(Request::NamePack(name.replace(bad, " ")));
            }
            Pressed::Back => {
                packs.typing = None;
                // From what was made back to the questions, then to the list.
                match &mut packs.sharing {
                    Some(s) if s.made.is_some() => s.made = None,
                    _ => packs.sharing = None,
                }
            }
        }
    }

    /// Writes the pack to the file that was chosen.
    pub(crate) fn save_pack(&mut self, mut file: PathBuf) {
        let sharing = self.packs.as_ref().and_then(|p| p.sharing.as_ref());
        let Some(made) = sharing.and_then(|s| s.made.as_ref()) else { return };
        if !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("pack")) {
            file.as_mut_os_string().push(".pack");
        }
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match std::fs::write(&file, &made.bytes) {
            Ok(()) => {
                if let Some(packs) = &mut self.packs {
                    packs.sharing = None;
                }
                self.tell(format!("{name} is ready to be sent"), false);
            }
            Err(e) => self.tell(format!("{name} could not be written: {e}"), true),
        }
    }

    /// Closes the window. Only now what was taken out goes for good.
    fn close_packs(&mut self) {
        let Some(packs) = self.packs.take() else { return };
        let out: Vec<Row> = packs.rows.into_iter().filter(|r| r.is_out).collect();
        let Some(folder) = self.packs_folder().filter(|_| !out.is_empty()) else { return };
        for r in out {
            if let Err(e) = folder.remove(&r.added.address) {
                let name = &r.added.pack.about.name;
                self.tell(format!("{name} could not be removed: {e}"), true);
            }
        }
        self.shelves.forget();
    }
}
