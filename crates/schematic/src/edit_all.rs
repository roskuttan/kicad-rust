//! Changes to the pages of a design, each one step to undo, whatever pages it is on.

use crate::edit::Edit;
use crate::{Design, Page};
use ecad_edit::EditError;
use std::path::{Path, PathBuf};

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
    /// What [`EditAll::add_page`] wrote over.
    replaced: Vec<(usize, Page)>,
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

    /// Adds a page that is a file of its own, which nothing shows until a sheet symbol names it.
    /// Gives its place in [`Design::pages`]. Undo takes the symbol away and leaves the page there,
    /// where it does no harm: see [`Design::is_used`]. The file is not written.
    ///
    /// `None` if there already is a page or a file with this path.
    pub fn add_page(&mut self, path: &Path, page: Page) -> Option<usize> {
        let path = full(path);
        if !self.design.can_add_page(&path) {
            return None;
        }
        let design = &mut *self.design;
        let Some(i) = design.pages.iter().position(|(p, _)| *p == path) else {
            design.pages.push((path, page));
            return Some(design.pages.len() - 1);
        };
        self.replaced.push((i, std::mem::replace(&mut design.pages[i].1, page)));
        Some(i)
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

/// The path as [`Design::pages`] has it, also if there is no such file yet.
fn full(path: &Path) -> PathBuf {
    if let Ok(path) = path.canonicalize() {
        return path;
    }
    let folder = path.parent().and_then(|f| f.canonicalize().ok());
    folder.zip(path.file_name()).map_or(path.to_owned(), |(folder, name)| folder.join(name))
}

impl Design {
    /// Whether a new page can have this path: no page has it, except one whose making was undone
    /// for good, and there is no such file.
    pub fn can_add_page(&self, path: &Path) -> bool {
        let path = full(path);
        match self.pages.iter().position(|(p, _)| *p == path) {
            Some(i) => {
                !self.is_used(i) && self.made.iter().any(|m| m.0 == i && m.1 > self.undo.len())
            }
            None => !path.exists(),
        }
    }

    /// Whether any sheet shows this page. Pages that none shows are not part of the design, and
    /// need no file: undo took their sheet away.
    pub fn is_used(&self, page: usize) -> bool {
        self.sheets.iter().any(|s| s.page == page)
    }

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
        let count = self.pages.len();
        let replaced = Vec::new();
        let mut all = EditAll { design: self, pages, old, arranged: false, uses, replaced };
        let result = f(&mut all);
        let EditAll { mut pages, old, arranged, replaced, .. } = all;
        let label = result.is_ok().then(|| label.into());
        let new: Vec<usize> =
            replaced.iter().map(|r| r.0).chain(count..self.pages.len()).collect();
        if label.is_none() {
            // No list of changes knows these.
            for &page in pages.iter().filter(|p| new.contains(p)) {
                self.pages[page].1.end_edit(None);
            }
            pages.retain(|p| !new.contains(p));
            replaced.into_iter().rev().for_each(|(i, page)| self.pages[i].1 = page);
            // The sheets still name the pages that go, until they are arranged again.
            if !new.is_empty() && pages.is_empty() && arranged {
                self.pages.truncate(count);
                self.arrange();
            }
        }
        pages.retain(|&p| self.pages[p].1.end_edit(label.clone()));
        // What is kept and was read since is up to date. What was taken back is not.
        let is_old = |p: &&usize| label.is_none() || old.contains(p);
        for &page in pages.iter().filter(is_old) {
            self.pages[page].1.read();
        }
        if label.is_none() {
            self.pages.truncate(count);
        }
        if !pages.is_empty() && (label.is_some() || arranged) {
            self.arrange();
        }
        if label.is_some() && !pages.is_empty() {
            // What was undone before this cannot come back.
            let depth = self.undo.len();
            self.made.retain(|m| !new.contains(&m.0));
            self.made.iter_mut().filter(|m| m.1 > depth).for_each(|m| m.1 = usize::MAX);
            self.made.extend(new.iter().map(|&page| (page, depth + 1)));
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
