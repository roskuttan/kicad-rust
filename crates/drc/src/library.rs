//! Whether footprints are still the same as in their library.

use crate::Kind;
use crate::alike::{Side, differences};
use crate::describe;
use crate::site::{Site, middle};
use ecad_board::{Footprint, Layer, PadStack};
use ecad_finding::Finding;
use ecad_geom::{MM, Rect, pt};
use ecad_library::{Libraries, LibraryError, Scope};
use ecad_rules::Item;
use ecad_sexpr::Doc;
use ecad_shape::Shape;
use ecad_shape::item::{drawing, hole, pad_copper};
use rayon::prelude::*;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

/// A footprint as its library has it.
struct Original {
    doc: Doc,
    version: u32,
    footprint: Footprint,
}

/// Needs a board that is a file, because that tells which libraries its project has.
pub(crate) fn footprints(site: &Site) -> Vec<Finding<Kind>> {
    let board = site.board;
    let Some(folder) = board.path.parent().filter(|_| !board.path.as_os_str().is_empty()) else {
        return Vec::new();
    };
    // Those without the name of a library were made on the board.
    let has_library = |f: &&Footprint| f.lib_id.split_once(':').is_some_and(|(library, _)| !library.is_empty());
    let all: Vec<&Footprint> = board.footprints.iter().filter(has_library).collect();
    if all.is_empty() {
        return Vec::new();
    }
    let libraries = Libraries::for_project(folder);
    let ids: BTreeSet<&str> = all.iter().map(|f| f.lib_id.as_str()).collect();
    let ids: Vec<&str> = ids.into_iter().collect();
    let originals: HashMap<&str, _> = ids.into_par_iter().map(|id| (id, original(&libraries, id))).collect();
    site.each(&all, |report, &f| {
        let item = Item::Footprint(f);
        let (kind, message, details) = match &originals[f.lib_id.as_str()] {
            Err(words) => (Kind::LibFootprintIssues, words.clone(), Vec::new()),
            Ok(original) => {
                let own = Side { board, doc: &board.doc, version: board.version, footprint: f };
                let Original { doc, version, footprint } = &**original;
                let other = Side { board, doc, version: *version, footprint };
                let details = differences(&own, &other, &|i| describe::name(board, site.rules, i));
                if details.is_empty() {
                    return;
                }
                let (library, name) = f.lib_id.split_once(':').unwrap_or_default();
                let message = format!("Footprint '{name}' does not match copy in library '{library}'");
                (Kind::LibFootprintMismatch, message, details)
            }
        };
        if let Some(finding) = report.add(kind, None, "", middle(&bounds(site, f)), None, &[item]) {
            (finding.message, finding.details) = (message, details);
        }
    })
}

/// Reads a footprint from its library, or tells why there is none.
fn original(libraries: &Libraries, id: &str) -> Result<Arc<Original>, String> {
    /// Libraries that are part of the program do not change while it runs.
    static BUILT_IN: Mutex<Option<HashMap<String, Arc<Original>>>> = Mutex::new(None);
    let known = || BUILT_IN.lock().unwrap_or_else(PoisonError::into_inner);
    let (library, name) = id.split_once(':').unwrap_or_default();
    let row = libraries.footprints.iter().find(|l| l.name == library);
    let is_built_in = row.is_some_and(|l| l.scope == Scope::BuiltIn && !l.disabled);
    if is_built_in && let Some(original) = known().as_ref().and_then(|k| k.get(id)) {
        return Ok(original.clone());
    }
    let doc = libraries.footprint(id).map_err(|e| match e {
        LibraryError::UnknownLibrary(_) | LibraryError::NoLibrary(_) => {
            format!("The current configuration does not include the footprint library '{library}'")
        }
        LibraryError::Disabled(_) => {
            format!("The footprint library '{library}' is not enabled in the current configuration")
        }
        LibraryError::NotFound { .. } => format!("Footprint '{name}' not found in library '{library}'"),
        LibraryError::File(path, _) if !path.exists() => {
            format!("The footprint library '{library}' was not found at '{}'", folder_of(&path).display())
        }
        e => format!("Footprint '{name}' of library '{library}' cannot be read: {e}"),
    })?;
    let doc = doc.doc;
    let version = doc.find(doc.root(), "version").and_then(|n| doc.arg(n, 0));
    let version = version.and_then(|a| doc.raw(a).parse().ok()).unwrap_or(0);
    let original = Arc::new(Original { footprint: Footprint::of_library(&doc), version, doc });
    if is_built_in {
        known().get_or_insert_default().insert(id.to_owned(), original.clone());
    }
    Ok(original)
}

/// The folder of a library, also if the path is that of a footprint in it.
fn folder_of(path: &Path) -> &Path {
    let is_footprint = path.extension().is_some_and(|e| e == "kicad_mod");
    path.parent().filter(|_| is_footprint).unwrap_or(path)
}

/// What a footprint covers, without its texts and what only explains it.
fn bounds(site: &Site, f: &Footprint) -> Rect {
    const NOTES: [Layer; 4] = [Layer::DWGS, Layer::CMTS, Layer::ECO1, Layer::ECO2];
    let max_error = site.setup.max_error;
    let (at, least) = (f.transform.translate, MM / 4);
    let mut all = Rect::of([at - pt(least, least), at + pt(least, least)]);
    for s in f.shapes.iter().filter(|s| !s.layers.iter().any(|l| NOTES.contains(&l))) {
        let drawn = drawing(&s.geometry, s.width, s.fill != ecad_board::Fill::None, max_error);
        all = all.union(Shape::Group(drawn).bounds());
    }
    for p in &f.pads {
        let copper = match &p.stack {
            PadStack::Same(c) => vec![c],
            PadStack::FrontInnerBack { front, inner, back } => vec![front, inner, back],
            PadStack::Custom(all) => all.iter().map(|l| &l.1).collect(),
        };
        if let Some((line, width)) = hole(Item::Pad(f, p)) {
            all = all.union(Shape::track(line.a, line.b, width).bounds());
        }
        for c in copper {
            all = all.union(Shape::Group(pad_copper(p, c, max_error)).bounds());
        }
    }
    let cells = f.tables.iter().flat_map(|t| &t.cells).map(|c| &c.content);
    let boxes = f.text_boxes.iter().chain(cells).map(|b| Rect::of(b.corners));
    let zones = f.zones.iter().flat_map(|z| &z.outline).map(|c| c.bounds());
    boxes.chain(zones).fold(all, Rect::union)
}
