//! What a project takes along: after saving, the parts that others may not have are copied into its
//! folder. And what has to come first: footprints of packs that are not on this computer yet.
//! Both may need the network, so they are done in the background.

use crate::app::App;
use crate::question::Next;
use ecad_library::{Libraries, Places, outside};
use ecad_parts::{Kept, keep};
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};

#[derive(Default)]
pub(crate) struct Carry {
    keeping: Option<Receiver<Result<Kept, String>>>,
    /// The design was saved once more meanwhile.
    again: bool,
    /// What was asked for after saving.
    then: Option<Next>,
    fetching: Option<Fetching>,
    /// It was tried just now, so the review goes on with what is there.
    fetched: bool,
}

struct Fetching {
    answer: Receiver<()>,
    /// The whole board is to be made, not only updated.
    is_whole: bool,
}

impl App {
    /// Copies what the saved design uses into the folder of its project, and goes on then.
    pub(crate) fn keep_parts(&mut self, next: Option<Next>) {
        self.carry.then = next;
        if self.carry.keeping.is_some() {
            self.carry.again = true;
            return;
        }
        let design =
            self.halves().find_map(|d| Some((d.pages.as_ref()?.design.from_libraries(), d)));
        let Some((names, doc)) = design.filter(|_| self.prefs.keep_parts) else {
            return self.go_on_after_keeping();
        };
        let mut places = Places::of_user(doc.path.parent().unwrap_or(Path::new("")));
        places.own = self.own_parts.clone().unwrap_or(places.own);
        // Nobody should wait for the network to close the window.
        let loads = self.carry.then.is_none();
        let (send, answer) = channel();
        let wake = self.wake.clone();
        self.compute.pool.spawn(move || {
            let kept = keep(&places, &names, loads).map_err(|e| e.to_string());
            if send.send(kept).is_ok() {
                wake();
            }
        });
        self.carry.keeping = Some(answer);
    }

    fn go_on_after_keeping(&mut self) {
        if let Some(next) = self.carry.then.take() {
            self.go_on(next);
        }
    }

    /// Whether files are still on their way into the project.
    pub fn is_keeping_parts(&self) -> bool {
        self.carry.keeping.is_some()
    }

    /// Loads footprints from packs before the board needs them. `true` if one has to wait: then
    /// the review of the board begins by itself later.
    pub(crate) fn has_to_fetch(&mut self, libraries: &Libraries, footprints: &[String]) -> bool {
        if self.carry.fetching.is_some() {
            return true;
        }
        let is_away = |id: &&String| {
            let Some((library, name)) = id.split_once(':') else { return false };
            let library = libraries.footprints.iter().find(|l| l.name == library);
            library.is_some_and(|l| !l.has_footprint_here(name))
        };
        let mut away: Vec<String> = footprints.iter().filter(is_away).cloned().collect();
        away.sort();
        away.dedup();
        if away.is_empty() || self.carry.fetched {
            return false;
        }
        let words = match away.len() {
            1 => "Loading a footprint from its pack".to_owned(),
            n => format!("Loading {n} footprints from their packs"),
        };
        self.tell(words, false);
        let (send, answer) = channel();
        let (libraries, wake) = (libraries.clone(), self.wake.clone());
        self.compute.pool.spawn(move || {
            outside::try_again();
            // What fails is told by the review of the board, for each part.
            away.iter().for_each(|id| drop(libraries.footprint(id)));
            if send.send(()).is_ok() {
                wake();
            }
        });
        self.carry.fetching = Some(Fetching { answer, is_whole: self.whole.wanted });
        true
    }

    pub(crate) fn look_at_carried(&mut self) {
        if let Some(Ok(())) = self.carry.fetching.as_ref().map(|f| f.answer.try_recv()) {
            let is_whole = self.carry.fetching.take().is_some_and(|f| f.is_whole);
            self.carry.fetched = true;
            if is_whole {
                self.review_whole()
            } else {
                self.review_update()
            }
            self.carry.fetched = false;
        }
        let Some(Ok(kept)) = self.carry.keeping.as_ref().map(Receiver::try_recv) else { return };
        self.carry.keeping = None;
        if std::mem::take(&mut self.carry.again) {
            let next = self.carry.then.take();
            return self.keep_parts(next);
        }
        match kept {
            Err(why) => {
                self.tell(format!("Saved, but its parts are not in the project: {why}"), true)
            }
            Ok(kept) => match (kept.notes.first(), kept.new.is_empty()) {
                (Some(why), _) => self.tell(format!("Saved, but not all is there: {why}"), true),
                (None, false) => self.tell("Saved, with its parts in the project".into(), false),
                (None, true) => {}
            },
        }
        self.go_on_after_keeping();
    }
}
