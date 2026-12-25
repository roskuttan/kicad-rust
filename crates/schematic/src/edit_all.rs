//! Changes to the pages of a design, each one step to undo, whatever pages it is on.

use crate::{Design, Page};
use crate::edit::Edit;
use ecad_edit::EditError;
use std::path::PathBuf;

/// The ways to change a design, inside [`Design::edit_all`].
pub struct EditAll<'a> {
    design: &'a mut Design,
    /// The pages that were asked for.
    pages: Vec<usize>,
    /// Those among them that may have changed since their lists were read.
    old: Vec<usize>,
    /// Whether the sheets and parts were brought up to date on the way.
    arranged: bool,
    /// Project and sheet path of each use of the page that was asked for last.
    uses: Vec<(String, String)>,
}

impl EditAll<'_> {
    /// The lists show the state from before the edit, or from the last [`EditAll::refresh`].
    pub fn design(&self) -> &Design {
        self.design
    }

    /// Changes one of the pages. `page` is its place in [`Design::pages`].
    pub fn page(&mut self, page: usize) -> Edit<'_> {
        let design = &mut *self.design;
        if !self.pages.contains(&page) {
            design.pages[page].1.doc.record_changes();
            self.pages.push(page);
        }
        if !self.old.contains(&page) {
            self.old.push(page);
        }
        let uses = design.sheets.iter().filter(|s| s.page == page);
        self.uses = uses.map(|s| (design.project.name.clone(), s.path.clone())).collect();
        Edit { page: &mut design.pages[page].1, uses: &self.uses }
    }

    /// Brings all lists up to date with what was done so far, so that the edit can go on from it.
    pub fn refresh(&mut self) -> &Design {
        if !self.old.is_empty() {
            for page in self.old.drain(..) {
                self.design.pages[page].1.read();
            }
            self.design.arrange();
            self.arranged = true;
        }
        self.design
    }
}

impl Design {
    /// Makes one change to a page that can be undone, as [`Page::edit`](crate::Page::edit) does,
    /// and brings the sheets and parts up to date.
    pub fn edit<R>(
        &mut self,
        page: usize,
        label: impl Into<String>,
        f: impl FnOnce(&mut Edit) -> Result<R, EditError>,
    ) -> Result<R, EditError> {
        self.edit_all(label, |all| f(&mut all.page(page)))
    }

    /// Makes one change to any number of pages that is undone in one step, named `label`. If `f`
    /// fails, nothing changes.
    pub fn edit_all<R>(
        &mut self,
        label: impl Into<String>,
        f: impl FnOnce(&mut EditAll) -> Result<R, EditError>,
    ) -> Result<R, EditError> {
        let (pages, old, uses) = Default::default();
        let mut all = EditAll { design: self, pages, old, arranged: false, uses };
        let result = f(&mut all);
        let EditAll { mut pages, old, arranged, .. } = all;
        let label = result.is_ok().then(|| label.into());
        pages.retain(|&p| self.pages[p].1.end_edit(label.clone()));
        // What is kept and was read since is up to date. What was taken back is not.
        let is_old = |p: &&usize| label.is_none() || old.contains(p);
        for &page in pages.iter().filter(is_old) {
            self.pages[page].1.read();
        }
        if !pages.is_empty() && (label.is_some() || arranged) {
            self.arrange();
        }
        if label.is_some() && !pages.is_empty() {
            self.undo.push(pages);
            self.redo.clear();
        }
        result
    }

    /// The pages that all changes that can be undone are on, with their paths.
    pub fn changed_pages(&self) -> Vec<&(PathBuf, Page)> {
        let changed = |i: &usize| self.undo.iter().flatten().any(|p| p == i);
        (0..self.pages.len()).filter(changed).map(|i| &self.pages[i]).collect()
    }

    /// Takes the last change back. Gives the pages it was on, and its name.
    pub fn undo(&mut self) -> Option<(Vec<usize>, String)> {
        let pages = self.undo.pop()?;
        let mut label = None;
        for &page in &pages {
            label = self.pages[page].1.undo();
        }
        let label = label?;
        self.redo.push(pages.clone());
        self.arrange();
        Some((pages, label))
    }

    /// Makes the last undone change again. Gives the pages it was on, and its name.
    pub fn redo(&mut self) -> Option<(Vec<usize>, String)> {
        let pages = self.redo.pop()?;
        let mut label = None;
        for &page in &pages {
            label = self.pages[page].1.redo();
        }
        let label = label?;
        self.undo.push(pages.clone());
        self.arrange();
        Some((pages, label))
    }

    /// The name of the change that [`Design::undo`] would take back.
    pub fn next_undo(&self) -> Option<&str> {
        self.pages[*self.undo.last()?.first()?].1.next_undo()
    }

    pub fn next_redo(&self) -> Option<&str> {
        self.pages[*self.redo.last()?.first()?].1.next_redo()
    }
}
