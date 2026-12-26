//! The two halves of a project, its schematic and its board. One is shown, the other waits.

use crate::app::{App, Command};
use crate::camera::Pose;
use crate::document::{Document, Goal, Target};
use crate::link::across;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// The half that is not shown.
pub struct Half {
    pub doc: Document,
    /// Where one looked last, and whether from the back.
    view: Option<(Pose, bool)>,
}

pub(crate) struct LoadingHalf {
    path: PathBuf,
    result: Receiver<Result<Document, String>>,
    /// What to do as soon as it is there.
    pub then: Option<Command>,
}

const ENDINGS: [&str; 2] = ["kicad_sch", "kicad_pcb"];

/// The other file of a project, if there is one.
fn sibling(path: &Path) -> Option<PathBuf> {
    let ending = path.extension()?;
    let other = match ENDINGS.iter().position(|e| ending == *e)? {
        0 => ENDINGS[1],
        _ => ENDINGS[0],
    };
    let other = path.with_extension(other);
    [other.clone(), other.with_extension(OLD)].into_iter().find(|p| p.is_file())
}

/// Schematics of KiCad 5 and older end in this, and their projects in `pro`.
const OLD: &str = "sch";

/// What a schematic is called once it is saved.
pub(crate) fn new_name(path: &Path) -> PathBuf {
    match ecad_schematic::is_old(path) {
        true => path.with_extension(ENDINGS[0]),
        false => path.to_owned(),
    }
}

/// The file to open for a path. For a project that is its schematic, or else its board. For a
/// schematic of KiCad 5 it is the one that was made from it, if there is one.
pub(crate) fn file_of(path: PathBuf) -> PathBuf {
    let ending = path.extension().map_or(String::new(), |e| e.to_string_lossy().into_owned());
    let endings = match ending.as_str() {
        "kicad_pro" | "pro" => &[ENDINGS[0], OLD, ENDINGS[1]][..],
        "kicad_sch" | OLD => &[ENDINGS[0], OLD],
        _ => return path,
    };
    if ending == ENDINGS[0] && path.is_file() {
        return path;
    }
    let files: Vec<PathBuf> = endings.iter().map(|e| path.with_extension(e)).collect();
    files.iter().find(|f| f.is_file()).unwrap_or(&files[0]).clone()
}

impl App {
    /// Reads the other half of the project in the background. If that fails, a half that was
    /// read before stays.
    pub(crate) fn load_other(&mut self) {
        self.loading_other = None;
        let shown = self.doc.as_ref().map(|d| d.path.as_path());
        // A file that was lost with the program can come back, too.
        let is_half = |p: &Path| {
            shown.is_some_and(|s| s != p && s.with_extension("") == p.with_extension(""))
        };
        let lost = self.recovering.iter().map(|d| &d.path).find(|p| is_half(p));
        let path = shown.and_then(sibling).or_else(|| lost.cloned());
        if self
            .other
            .as_ref()
            .is_some_and(|o| Some(&o.doc.path) != path.as_deref().map(new_name).as_ref())
        {
            self.other = None;
        }
        let Some(path) = path else { return };
        let (send, result) = channel();
        let lost = self.recovered(&path);
        let (wake, file) = (self.wake.clone(), path.clone());
        std::thread::spawn(move || {
            let read = match lost {
                Some(lost) => Document::recover(&lost),
                None => Document::open(&file),
            };
            if send.send(read).is_ok() {
                wake();
            }
        });
        self.loading_other = Some(LoadingHalf { path, result, then: None });
    }

    pub(crate) fn finish_loading_other(&mut self) {
        let Some(loading) = &self.loading_other else { return };
        let result = match loading.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("reading it failed unexpectedly".to_owned()),
            Ok(r) => r,
        };
        let Some(loading) = self.loading_other.take() else { return };
        match result {
            Ok(doc) => {
                self.meet(doc);
                if let Some(command) = loading.then {
                    self.do_next(command);
                }
            }
            Err(e) => {
                self.stays_lost();
                let name = loading.path.file_name().unwrap_or_default().to_string_lossy();
                self.tell(format!("Could not open {name}: {e}"), true);
            }
        }
    }

    /// Puts the other half next to the one that is shown.
    pub fn meet(&mut self, mut doc: Document) {
        self.loading_other = None;
        let old = self.other.take();
        if let Some(old) = &old {
            doc.look_like(&old.doc);
        }
        self.other = Some(Half { doc, view: old.and_then(|o| o.view) });
        self.agree_on_variant();
        self.changed.all();
        self.unsettle();
    }

    pub fn is_loading_other(&self) -> bool {
        self.loading_other.is_some()
    }

    pub fn has_other_half(&self) -> bool {
        self.other.is_some() || self.loading_other.is_some()
    }

    /// Whether something in the project is not in its file yet.
    pub fn is_unsaved(&self) -> bool {
        self.halves().any(Document::is_unsaved)
    }

    /// The document that is shown, then the other half.
    pub(crate) fn halves(&self) -> impl Iterator<Item = &Document> {
        self.doc.iter().chain(self.other.iter().map(|o| &o.doc))
    }

    /// Goes from the board to the schematic or back, and selects the same there.
    pub(crate) fn switch(&mut self) {
        if let Some(loading) = &mut self.loading_other {
            loading.then = Some(Command::Switch);
            return;
        }
        self.cancel_move();
        // A tool belongs to the half that it was taken on.
        self.drop_tool();
        let (Some(doc), Some(other)) = (&mut self.doc, &mut self.other) else {
            let what = match self.doc.as_ref().is_some_and(Document::is_schematic) {
                true => "There is no board next to this schematic",
                false => "There is no schematic next to this board",
            };
            return self.tell(what.to_owned(), false);
        };
        let empty = doc.selection.is_empty();
        let (goals, missing) = across(doc, &other.doc);
        std::mem::swap(doc, &mut other.doc);
        let view = other.view.replace((self.camera.pose(), self.camera.flipped()));
        let is_schematic = doc.is_schematic();
        if self.camera.flipped() != view.is_some_and(|(_, flipped)| flipped) {
            self.camera.flip();
        }
        match view {
            Some((pose, _)) => self.camera.set(pose),
            None => self.camera.jump(doc.outline(), self.insets()),
        }
        self.last_click = None;
        self.after_change();
        if !empty {
            self.go_to_all(goals);
        }
        if let Some(first) = missing.first() {
            let place = if is_schematic { "in the schematic" } else { "on the board" };
            let text = match missing.len() {
                1 => format!("{first} is not {place}"),
                n => format!("{n} of these are not {place}"),
            };
            self.tell(text, false);
        }
    }

    /// Selects all of these that are on one sheet, and brings them into view if they are not.
    pub(crate) fn go_to_all(&mut self, goals: Vec<Goal>) {
        let Some(doc) = &self.doc else { return };
        if let Some(pages) = &doc.pages {
            let sheets: Vec<usize> = goals.iter().filter_map(|g| doc.sheet_of(*g)).collect();
            if let Some(&first) = sheets.first()
                && !sheets.contains(&pages.sheet)
            {
                self.show_sheet(first);
            }
        }
        let Some(doc) = &self.doc else { return };
        let targets: Vec<Target> = goals.iter().filter_map(|g| doc.here(*g)).collect();
        let bounds = doc.bounds_of(&targets);
        self.select(targets);
        if !bounds.is_empty() && !self.sees(bounds) {
            self.zoom_to_selection();
        }
    }
}
