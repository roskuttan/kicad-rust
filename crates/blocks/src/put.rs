//! Uses the page of a block once more.

use crate::Refusal;
use crate::draw::{Layout, Port};
use crate::make::{joined, wanted};
use ecad_edit::{EditError, new_id};
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_schematic::{Design, EditAll, Nets, Page, Renumber};
use ecad_sexpr::NodeId;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// A use of a block that was added.
#[derive(Clone, Debug, PartialEq)]
pub struct Put {
    /// The box.
    pub symbol: NodeId,
    /// All pages that changed or are new, in [`Design::pages`].
    pub changed: Vec<usize>,
    /// The references of its parts.
    pub parts: Vec<String>,
}

/// The way from one folder to a file in it or beside it, as sheet symbols have it.
fn relative(folder: &Path, file: &Path) -> Option<String> {
    let mut up = String::new();
    let mut from = folder;
    loop {
        if let Ok(rest) = file.strip_prefix(from) {
            let parts: Vec<_> = rest.iter().map(|p| p.to_string_lossy()).collect();
            return Some(format!("{up}{}", parts.join("/")));
        }
        from = from.parent()?;
        up.push_str("../");
    }
}

/// Adds one more box for a page that the design has already, near a point or in the middle of the
/// sheet. The parts in it get numbers of their own.
pub fn put(
    design: &mut Design,
    sheet: usize,
    page: usize,
    title: &str,
    near: Option<Pt>,
) -> Result<Put, Refusal> {
    let gone = Refusal::No("that page is no longer there");
    let path = design.pages.get(page).ok_or(gone)?.0.clone();
    add(design, sheet, &path, Vec::new(), title, near)
}

/// The same, with pages that are new to the design.
pub(crate) fn add(
    design: &mut Design,
    sheet: usize,
    path: &Path,
    new: Vec<(PathBuf, Page)>,
    title: &str,
    near: Option<Pt>,
) -> Result<Put, Refusal> {
    let parent = design.sheets[sheet].page;
    let folder = design.pages[parent].0.parent().unwrap_or(Path::new("")).to_owned();
    let file = relative(&folder, path).ok_or(Refusal::No("the block is on another drive"))?;
    // The name must be new on its page, as names of nets start with it.
    let taken: HashSet<String> =
        design.page(sheet).sheets.iter().map(|s| s.name.to_lowercase()).collect();
    let more = (2..).map(|k| format!("{} {k}", title.trim()));
    let title = std::iter::once(title.trim().to_owned())
        .chain(more)
        .find(|n| !taken.contains(&n.to_lowercase()))
        .unwrap_or_default();
    if title.is_empty() {
        return Err(Refusal::No("the block needs a name"));
    }
    let mut why = None;
    let result = design.edit_all("Add a block", |all| {
        carry_out(all, sheet, (path, &file), new, &title, near, &mut why)
    });
    result.map_err(|e| why.unwrap_or(Refusal::Edit(e)))
}

fn carry_out(
    all: &mut EditAll,
    sheet: usize,
    (path, file): (&Path, &str),
    new: Vec<(PathBuf, Page)>,
    title: &str,
    near: Option<Pt>,
    why: &mut Option<Refusal>,
) -> Result<Put, EditError> {
    let mut stop = |reason: &'static str| {
        *why = Some(Refusal::No(reason));
        EditError::Stopped
    };
    let nets = Nets::new(all.design());
    let before = joined(all.design(), &nets, "");
    let mut changed = Vec::new();
    for (path, page) in new {
        changed
            .push(all.add_page(&path, page).ok_or_else(|| stop("there already is such a file"))?);
    }
    let design = all.design();
    let parent = design.sheets[sheet].page;
    let block = design.pages.iter().position(|(p, _)| p == path);
    let block = block.ok_or_else(|| stop("the page of the block is not there"))?;
    if block == parent {
        return Err(stop("a block cannot contain itself"));
    }
    let ports: Vec<Port> = wanted(&design.pages[block].1);
    let size = design.page(sheet).paper.size;
    let middle = pt((size.x * f64::from(MM) / 2.0) as Nm, (size.y * f64::from(MM) / 2.0) as Nm);
    let near = near.unwrap_or(middle);
    let near = Rect { min: near, max: near };
    let layout = Layout::find(design, sheet, near, (title, file), &ports).ok_or_else(|| {
        stop("there is no room for the block on this page; a larger paper would help")
    })?;
    // What is not connected yet has only its pins.
    let layout = Layout { wires: Vec::new(), labels: Vec::new(), ..layout };
    let mut numbers: HashSet<String> = design.sheets.iter().map(|s| s.number.clone()).collect();
    let mut uses = Vec::new();
    if design.version() >= 20221002 {
        for s in design.sheets.iter().filter(|s| s.page == parent) {
            let number = (1..).map(|n| n.to_string()).find(|n| !numbers.contains(n));
            let number = number.unwrap_or_default();
            numbers.insert(number.clone());
            uses.push((design.project.name.clone(), s.path.clone(), number));
        }
    }
    let uuid = new_id();
    let symbol = all.page(parent).add(&layout.text(title, file, &uuid, &uses))?;
    let mark = format!("/{uuid}");
    let is_new = |d: &Design, i: usize| d.sheets[d.parts[i].sheet].path.contains(&mark);
    let design = all.refresh();
    if design.warnings.iter().any(|w| w.ends_with("contains itself")) {
        return Err(stop("a block cannot contain itself"));
    }
    if !design.sheets.iter().any(|s| s.path.contains(&mark)) {
        return Err(stop("a page of the block cannot be read"));
    }
    let rules = design.project.numbers.clone();
    // Until they are named, the parts have the numbers of another use.
    let parts: Vec<usize> = (0..design.parts.len()).filter(|i| is_new(design, *i)).collect();
    let mut names: BTreeMap<usize, String> =
        parts.iter().map(|i| (*i, design.parts[*i].reference.clone())).collect();
    names.extend(
        design.numbers(&parts, Renumber::Copies, &rules).into_iter().map(|r| (r.part, r.to)),
    );
    for (part, name) in &names {
        all.name(*part, name)?;
    }
    let design = all.refresh();
    let nets = Nets::new(design);
    let now: std::collections::BTreeSet<Vec<(String, u32)>> = joined(design, &nets, "")
        .into_iter()
        .map(|mut net| {
            net.retain(|(key, _)| !key.contains(&mark));
            net
        })
        .filter(|net| net.len() > 1)
        .collect();
    if now != before {
        return Err(stop("this would change what is connected"));
    }
    let inside = design.sheets.iter().filter(|s| s.path.contains(&mark)).map(|s| s.page);
    changed.extend(inside.chain([parent]));
    // Old files have the references of all parts on the first page.
    changed.extend(design.sheets.iter().find(|s| s.parent.is_none()).map(|s| s.page));
    changed.sort();
    changed.dedup();
    let own = (0..design.parts.len()).filter(|i| is_new(design, *i) && !design.is_virtual(*i));
    let parts = own.map(|i| design.parts[i].reference.clone()).collect();
    Ok(Put { symbol, changed, parts })
}
