//! New projects: an empty page and an empty board in a folder of their own.

use crate::app::App;
use crate::question::Next;
use ecad_finish::create;
use std::path::{Path, PathBuf};

impl App {
    /// Makes a new project at a place that was chosen, and opens it. Gives its schematic.
    pub(crate) fn create(&mut self, path: &Path) -> Option<PathBuf> {
        match create(path) {
            Ok(schematic) => {
                // The guide says how to begin.
                self.guide.greets = Some(schematic.clone());
                self.looking = crate::looking::Looking::No;
                self.leave(Next::Open(schematic.clone()));
                Some(schematic)
            }
            Err(e) => {
                self.tell(format!("Could not make the project: {e}"), true);
                None
            }
        }
    }
}
