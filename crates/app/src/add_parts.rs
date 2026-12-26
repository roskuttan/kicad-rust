//! Parts from part sites and from libraries of other programs. Their files are dropped on the
//! window or chosen, go into the user's own library, and a single part hangs on the pointer then.

use crate::app::{App, Request, Wake};
use crate::input::Key;
use crate::shelf::Sample;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, text};
use ecad_compute::Compute;
use ecad_library::outside::Outside;
use ecad_library::pack::PackedLibrary;
use ecad_library::{Libraries, Places, SymbolLibrary};
use ecad_parts::sheet::{self, Awaited};
use ecad_parts::{Added, Found, Same, Store};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// Endings of files that hold parts, or something of a part.
pub(crate) const ENDINGS: [&str; 23] = [
    "pack",
    "pdf",
    "zip",
    "json",
    "kicad_sym",
    "kicad_mod",
    "SchLib",
    "PcbLib",
    "IntLib",
    "lib",
    "dcm",
    "mod",
    "step",
    "stp",
    "wrl",
    "lbr",
    "olb",
    "stpz",
    "elibz",
    "elibz2",
    "esym",
    "efoo",
    "dra",
];

const ROW: f32 = 44.0;
const LINE: f32 = 18.0;
/// How often to look for a data sheet that is on its way.
const LOOK: Duration = Duration::from_millis(500);

/// Files on their way into the library, and what came of them.
#[derive(Default)]
pub(crate) struct Adding {
    /// The address of a pack.
    pack: Option<String>,
    /// All that were dropped at once belong together: a symbol and its footprint can be two files.
    files: Vec<PathBuf>,
    /// Made in the program, and not from files.
    made: Option<Found>,
    coming: Option<Receiver<Result<Outcome, String>>>,
    /// What the window about it lists, while it is open.
    list: Option<Outcome>,
    /// A data sheet that a person is about to save.
    awaited: Option<Coming>,
}

/// The order number whose data sheet is on its way, and PDFs that were saved since.
struct Coming {
    order: String,
    files: Receiver<PathBuf>,
    /// One of them is being read.
    is_reading: bool,
}

/// What became of some files.
#[derive(Default)]
struct Outcome {
    parts: Vec<Added>,
    /// One line for each pack that was added.
    packs: Vec<String>,
    /// What the user has to know, a sentence each.
    notes: Vec<String>,
    /// The only symbol among them, ready to be placed.
    sample: Option<Sample>,
}

/// Whether a file is something for the library, and not a design.
pub(crate) fn is_part(path: &Path) -> bool {
    let ending = path.extension().unwrap_or_default();
    ENDINGS.iter().any(|e| ending.eq_ignore_ascii_case(e)) && !ecad_formats::is_design(path)
}

/// Adds a pack, and tells what it has. One that is a file is copied, as people tidy up where they
/// save things.
fn add_pack(store: &Store, address: &str) -> Result<String, String> {
    let shown = address.rsplit(['/', '\\']).next().unwrap_or(address);
    let failed = |e: std::io::Error| format!("{shown} was not added: {e}");
    let added = Outside::in_own(store.folder()).add(address).map_err(failed)?;
    if !is_address(address) {
        added.load_all().map_err(failed)?;
    }
    let count = |all: &[PackedLibrary]| all.iter().map(|l| l.parts.len()).sum::<usize>();
    let (symbols, footprints) = (count(&added.pack.symbols), count(&added.pack.footprints));
    let (count, what) = if symbols > 0 { (symbols, "part") } else { (footprints, "footprint") };
    let s = if count == 1 { "" } else { "s" };
    let about = &added.pack.about;
    Ok(format!("{count} {what}{s} of {} can be found now. Licence: {}", about.name, about.licence))
}

/// Whether somebody typed where a pack is.
pub(crate) fn is_address(text: &str) -> bool {
    let text = text.trim();
    (text.starts_with("https://") || text.starts_with("http://"))
        && !text.contains(char::is_whitespace)
}

/// A symbol out of the user's own library.
fn sample(store: &Store, id: &str) -> Result<Sample, String> {
    let places = Places { own: store.folder().to_owned(), ..Places::default() };
    let symbol = Libraries::with(&places).symbol(id).map_err(|e| e.to_string())?;
    let name = id.split_once(':').map_or(id, |(_, name)| name);
    let alone = symbol.doc.write(Default::default());
    let info = SymbolLibrary::parse("", &symbol.path, alone).and_then(|l| l.info(name));
    Sample::symbol(symbol, info.map_err(|e| e.to_string())?)
}

fn add(store: &Store, found: &Found) -> Result<Outcome, String> {
    let left = found.left_out.iter().map(|l| format!("{}: {}", l.file, l.why));
    let mut notes: Vec<String> = found.notes.iter().cloned().chain(left).collect();
    let parts = store.add(found, Same::KeepBoth).map_err(|e| {
        format!("The parts could not be saved in {}: {e}", store.folder().display())
    })?;
    if parts.is_empty() {
        let why = match (found.models.is_empty(), notes.first()) {
            (false, _) => {
                "Only a 3D model is in it. Drop it together with its footprint".to_owned()
            }
            (true, Some(note)) => note.clone(),
            (true, None) => "It has no symbol, footprint or library".to_owned(),
        };
        return Err(format!("No part was added. {why}"));
    }
    for p in parts.iter().filter(|p| !p.without_pad.is_empty()) {
        notes.push(format!(
            "{}: these pins have no pad in its footprint: {}",
            short(&p.name),
            p.without_pad.join(", ")
        ));
    }
    let mut symbols = parts.iter().filter_map(|p| p.symbol.as_ref());
    let only = symbols.next().filter(|_| symbols.next().is_none());
    let sample = only.map(|id| sample(store, id)).transpose()?;
    Ok(Outcome { parts, notes, sample, ..Outcome::default() })
}

/// Makes the parts that a data sheet is about, or only those that an order number means. Gives
/// what a person has to look at.
fn read_sheet(file: &Path, order: Option<&str>, found: &mut Found) -> Result<Vec<String>, String> {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let bytes = std::fs::read(file).map_err(|e| format!("{name}: {e}"))?;
    let pages = ecad_datasheet::read(bytes).map_err(|e| format!("{name}: {e}"))?;
    let mut parts = ecad_datasheet::make::parts(&pages, ecad_package::Density::default());
    if let Some(order) = order.filter(|_| !parts.is_empty()) {
        parts = ecad_datasheet::make::ordered(&pages, order, parts);
        if parts.is_empty() {
            return Err(format!(
                "{name} isn't about {order}. Save its datasheet, or drop {name} here to use it anyway"
            ));
        }
    }
    if parts.is_empty() {
        return Err(format!("No pins were found in {name}. Make the part from its sizes instead"));
    }
    for part in &parts {
        part.files().iter().for_each(|(name, text)| found.add(name, text.as_bytes()));
    }
    let open = parts.iter().flat_map(|p| p.open.iter().map(|o| format!("{}: {o}", p.symbol.name)));
    Ok(open.collect())
}

fn short(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, name)| name)
}

impl Adding {
    pub fn is_open(&self) -> bool {
        self.list.is_some()
    }

    pub fn is_busy(&self) -> bool {
        self.coming.is_some()
            || !self.files.is_empty()
            || self.made.is_some()
            || self.pack.is_some()
    }

    /// Adds the pack at this address.
    pub fn fetch(&mut self, address: &str) {
        self.pack = Some(address.trim().to_owned());
    }

    /// The order number whose data sheet a person is about to save.
    pub fn awaited(&self) -> Option<&str> {
        self.awaited.as_ref().map(|a| &*a.order)
    }

    /// Looks in a folder until the data sheet is there, or another one is wanted.
    fn wait_for(&mut self, order: &str, folder: PathBuf, wake: &Wake) {
        let (send, files) = channel();
        let (wake, mut wait) = (wake.clone(), Awaited::new(order, folder));
        self.awaited = Some(Coming { order: wait.order.clone(), files, is_reading: false });
        std::thread::spawn(move || {
            // An empty path only asks whether somebody still waits.
            while send.send(PathBuf::new()).is_ok() {
                for file in wait.look() {
                    if send.send(file).is_ok() {
                        wake();
                    }
                }
                std::thread::sleep(LOOK);
            }
        });
    }

    /// Takes the next PDF that was saved, if none is being read.
    fn take_saved(&mut self) {
        let is_idle = !self.is_busy();
        let Some(a) = self.awaited.as_mut().filter(|_| is_idle) else { return };
        if let Some(file) = a.files.try_iter().find(|f| !f.as_os_str().is_empty()) {
            a.is_reading = true;
            self.files.push(file);
        }
    }

    pub fn push(&mut self, file: PathBuf) {
        self.files.push(file);
    }

    pub fn make(&mut self, found: Found) {
        self.made = Some(found);
    }

    fn begin(&mut self, store: Store, compute: &Compute, wake: &Wake) {
        let is_pack = |f: &PathBuf| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("pack"));
        let (packs, files): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.files).into_iter().partition(is_pack);
        let packs = packs.iter().map(|p| p.to_string_lossy().into_owned());
        let packs: Vec<String> = self.pack.take().into_iter().chain(packs).collect();
        let made = self.made.take();
        let order = self.awaited.as_ref().filter(|a| a.is_reading).map(|a| a.order.clone());
        self.start(compute, wake, move || {
            let mut found = made.unwrap_or_default();
            let mut said = Vec::new();
            let mut lines = Vec::new();
            for pack in &packs {
                match add_pack(&store, pack) {
                    Ok(line) => lines.push(line),
                    Err(why) if packs.len() + files.len() > 1 => said.push(why),
                    Err(why) => return Err(why),
                }
            }
            if files.is_empty() && !packs.is_empty() {
                return Ok(Outcome { packs: lines, notes: said, ..Outcome::default() });
            }
            for f in &files {
                match f.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                    true => match read_sheet(f, order.as_deref(), &mut found) {
                        Ok(notes) => said.extend(notes),
                        // One bad sheet does not hold up the others.
                        Err(why) if files.len() > 1 => said.push(why),
                        Err(why) => return Err(why),
                    },
                    false => found.open(f),
                }
            }
            let mut outcome = add(&store, &found)?;
            outcome.notes.splice(0..0, said);
            outcome.packs = lines;
            Ok(outcome)
        });
    }

    fn start(
        &mut self,
        compute: &Compute,
        wake: &Wake,
        work: impl FnOnce() -> Result<Outcome, String> + Send + 'static,
    ) {
        let (send, coming) = channel();
        let wake = wake.clone();
        compute.pool.spawn(move || {
            if send.send(work()).is_ok() {
                wake();
            }
        });
        self.coming = Some(coming);
    }
}

impl App {
    /// Whether there is a page to put a part on.
    fn can_place(&self) -> bool {
        !self.looks_only() && self.doc.as_ref().is_some_and(|d| d.is_schematic())
    }

    /// Opens the page with the data sheet of a part. As soon as the person has saved it, the part
    /// is made from it.
    pub(crate) fn get_sheet(&mut self, order: &str) {
        self.chooser = None;
        self.requests.push(Request::Show(sheet::page(order).into()));
        let Some(folder) = self.downloads.clone().or_else(sheet::downloads) else {
            return self.tell(format!("Save the datasheet of {order} and drop it here"), false);
        };
        let place = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy().into_owned();
        self.adding.wait_for(order, folder, &self.wake);
        self.tell(
            format!("Save the datasheet of {order} in {place}, and the part comes by itself"),
            false,
        );
    }

    pub(crate) fn own_parts(&self) -> Option<Store> {
        self.own_parts.clone().map(Store::at).or_else(Store::of_user)
    }

    /// Whether files are still on their way into the library.
    pub fn is_adding_parts(&self) -> bool {
        self.adding.is_busy()
    }

    /// The names of the parts that the window about new parts lists, and its notes.
    pub fn added_parts(&self) -> Option<(Vec<&str>, &[String])> {
        let list = self.adding.list.as_ref()?;
        Some((list.parts.iter().map(|p| &*p.name).collect(), &list.notes))
    }

    /// Takes in what was dropped, and what has become of the last files.
    pub(crate) fn look_at_new_parts(&mut self) {
        self.adding.take_saved();
        if self.adding.coming.is_none() && self.adding.is_busy() {
            match self.own_parts() {
                Some(store) => self.adding.begin(store, &self.compute, &self.wake),
                None => {
                    (self.adding.files, self.adding.made, self.adding.pack) = Default::default();
                    self.finish_new_part(false);
                    self.tell("No folder for your own parts was found".to_owned(), true);
                }
            }
        }
        let Some(Ok(outcome)) = self.adding.coming.as_ref().map(Receiver::try_recv) else { return };
        self.adding.coming = None;
        if let Some(a) = self.adding.awaited.as_mut().filter(|a| a.is_reading) {
            a.is_reading = false;
            if outcome.is_ok() {
                self.adding.awaited = None;
            }
        }
        // Read with the new parts next time.
        self.shelves.forget();
        self.read_packs();
        self.chooser = None;
        self.finish_new_part(outcome.is_ok());
        match outcome {
            Err(why) => self.tell(why, true),
            Ok(mut new) => {
                let on_page = self.can_place();
                if let ([only], [], []) = (&new.packs[..], &new.parts[..], &new.notes[..]) {
                    return self.tell(only.clone(), false);
                }
                if new.parts.len() > 1 || !new.notes.is_empty() || !new.packs.is_empty() {
                    self.adding.list = Some(new);
                    return self.hover(None);
                }
                let name = new.parts.first().map(|p| short(&p.name).to_owned()).unwrap_or_default();
                let there = new.parts.iter().all(|p| p.was_there);
                match new.sample.take() {
                    Some(sample) if on_page => self.hang(sample),
                    _ => {}
                }
                let words =
                    if there { "was in your library already" } else { "is in your library" };
                self.tell(format!("{name} {words}"), false);
            }
        }
    }

    pub(crate) fn show_new_parts(&mut self, window: Area) {
        let Some(mut list) = self.adding.list.take() else { return };
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.45));
        let mut close = false;
        for key in std::mem::take(&mut self.ui.input.keys) {
            close |= matches!(key, Key::Enter | Key::Escape);
        }
        let on_page = self.can_place();
        let w = 600.0f32.min(window.w - 24.0);
        let room = Area::new(0.0, -1e6, w - 48.0, 0.0);
        let most = (window.h - 180.0).max(ROW);
        // What packs brought needs no care, and what is wrong comes first.
        let all: Vec<&String> = list.notes.iter().chain(&list.packs).collect();
        let warned = list.notes.len();
        let said = notes(&mut self.ui, &all, warned, room).min(most * 0.5);
        let gap = if all.is_empty() { 0.0 } else { 14.0 };
        let rows = (list.parts.len() as f32 * ROW).min(most - said - gap);
        let h = 18.0 + 22.0 + 10.0 + rows + gap + said + 18.0 + 28.0 + 18.0;
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(8.0), w, h);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 18.0);
        let title = match list.parts.len() {
            0 if list.packs.is_empty() => "No pack was added".to_owned(),
            0 => "More parts can be found now".to_owned(),
            1 => "One part is in your library now".to_owned(),
            n => format!("{n} parts are in your library now"),
        };
        let head = text(theme::TITLE, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(22.0), Side::Left, &title, head);
        rest.cut_top(10.0);
        let place = rest.cut_top(rows);
        let mut take = None;
        self.ui.scrolled("new parts", place, |ui, at| {
            for (i, part) in list.parts.iter().enumerate() {
                let row = Area::new(at.x, at.y + i as f32 * ROW, at.w - 10.0, ROW);
                if row.bottom() < place.y || row.y > place.bottom() {
                    continue;
                }
                let mut inner = row.inset(0.0, 4.0);
                if on_page && part.symbol.is_some() {
                    let button = inner.cut_right(70.0).inset(0.0, 4.0);
                    if ui.side_button(&format!("place {i}"), button, "Place") {
                        take = part.symbol.clone();
                    }
                    inner.cut_right(12.0);
                }
                let name = text(theme::BODY, theme::TEXT).medium();
                ui.text(inner.cut_top(18.0), Side::Left, short(&part.name), name);
                let quiet = text(theme::SMALL, theme::QUIET);
                ui.text(inner, Side::Left, &about(part), quiet);
            }
            list.parts.len() as f32 * ROW
        });
        rest.cut_top(gap);
        let place = rest.cut_top(said);
        self.ui.scrolled("part notes", place, |ui, at| notes(ui, &all, warned, at));
        rest.cut_top(18.0);
        let mut row = rest.cut_top(28.0);
        close |= self.ui.main_button("Close", row.cut_right(90.0));
        if let Some(id) = take {
            let made = match list.sample.take() {
                Some(sample) => Ok(sample),
                None => self.own_parts().ok_or_else(String::new).and_then(|s| sample(&s, &id)),
            };
            return match made {
                Ok(sample) => self.hang(sample),
                Err(e) => self.tell(format!("{} cannot be placed: {e}", short(&id)), true),
            };
        }
        if !close {
            self.adding.list = Some(list);
        }
    }
}

/// What a part consists of.
fn about(part: &Added) -> String {
    let mut all = Vec::new();
    match (&part.symbol, &part.footprint) {
        (Some(_), Some(f)) => all.push(format!("Footprint {}", short(f))),
        (Some(_), None) => all.push("No footprint".to_owned()),
        _ => all.push("Only a footprint".to_owned()),
    }
    if !part.models.is_empty() {
        all.push("3D model".to_owned());
    }
    if part.was_there {
        all.push("was there already".to_owned());
    }
    all.join(", ")
}

/// Writes notes from the top of an area on, and gives their height. The first ones are warnings.
fn notes(ui: &mut Ui, all: &[&String], warned: usize, at: Area) -> f32 {
    let mut y = at.y;
    for (i, note) in all.iter().enumerate() {
        let color = if i < warned { theme::WARNING } else { theme::QUIET };
        ui.fill(Area::new(at.x + 1.0, y + 6.0, 6.0, 6.0), 3.0, color);
        let place = Area::new(at.x + 18.0, y, at.w - 28.0, 20.0 * LINE);
        y += ui.paragraph(place, note, LINE, text(theme::BODY, theme::QUIET)) + 5.0;
    }
    y - at.y
}
