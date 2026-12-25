//! Variables in texts that nothing has a value for, and reminders that people put in texts.

use crate::Kind;
use crate::describe::place;
use crate::report::Report;
use crate::sheet::with_cells;
use crate::site::Site;
use crate::texts::text_of;
use ecad_finding::Finding;
use ecad_project::Frame;
use ecad_rules::Item;
use ecad_scene::{DimensionDrawing, PageNames, board_frame_texts, shown};
use std::path::Path;

const REMINDERS: [(&str, Kind); 2] =
    [("${DRC_WARNING", Kind::GenericWarning), ("${DRC_ERROR", Kind::GenericError)];

pub(crate) fn variables(site: &Site) -> Vec<Finding<Kind>> {
    let items: Vec<Item> = Item::all(site.board).flat_map(with_cells).map(|i| i.0).collect();
    let mut found = site.each(&items, |report, &item| {
        let Some((t, f)) = text_of(item) else { return };
        let at = place(item);
        let mut has_reminder = false;
        for (kind, text) in reminders(&t.text) {
            has_reminder = true;
            if let Some(f) = report.add(kind, None, "", at, Some(t.layer), &[item]) {
                f.message = text.to_owned();
            }
        }
        let layer = t.layer.name();
        // `\${NAME}` stands for itself.
        let words = |t: &str| shown(&t.replace("\\${", "{"), site.board, f, &layer);
        let text = match item {
            Item::Dimension(_, d) => DimensionDrawing::new(d, words).text.text,
            _ => words(&t.text),
        };
        if !has_reminder && is_open(&text) {
            report.add(Kind::UnresolvedVariable, None, "", at, Some(t.layer), &[item]);
        }
    });
    found.extend(in_frame(site));
    found
}

/// The same for the frame and title block around the board.
fn in_frame(site: &Site) -> Vec<Finding<Kind>> {
    let (board, mut report) = (site.board, Report::new(site));
    let folder = board.path.parent().unwrap_or(Path::new(""));
    let frame = Frame::load(&board.project.board_frame, folder, &board.project, &[&board.doc]);
    let page = PageNames { layer: "", sheet: "", number: 1, count: 1 };
    let place = "(in drawing sheet)";
    for t in board_frame_texts(board, &frame, page) {
        let mut has_reminder = false;
        for (kind, text) in reminders(&t.raw) {
            has_reminder = true;
            if let Some(f) = report.add(kind, None, "", t.at, None, &[]) {
                f.message = format!("{text} {place}");
            }
        }
        if !has_reminder && is_open(&t.shown) {
            report.add(Kind::UnresolvedVariable, None, place, t.at, None, &[]);
        }
    }
    report.found
}

/// The texts in `${DRC_WARNING …}` and `${DRC_ERROR …}`.
fn reminders(raw: &str) -> impl Iterator<Item = (Kind, &str)> {
    REMINDERS.into_iter().flat_map(move |(start, kind)| {
        let marks = raw.match_indices(start).filter(|(i, _)| !raw[..*i].ends_with('\\'));
        marks.filter_map(move |(i, _)| Some((kind, raw[i + start.len()..].split_once('}')?.0.trim_start())))
    })
}

/// Whether something like `${NAME}` is left in a text.
fn is_open(shown: &str) -> bool {
    // `${KICAD10_3DMODEL_DIR}` is a folder that another computer can have.
    let is_folder = |name: &str| name.starts_with("KICAD") && name.ends_with("_DIR");
    shown.match_indices("${").filter(|(i, _)| !shown[..*i].ends_with('\\')).any(|(i, _)| {
        let name = shown[i + 2..].split_once('}').map(|(name, _)| name);
        name.is_some_and(|n| !is_folder(n) && std::env::var_os(n).is_none())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reminders_can_be_anywhere() {
        let all: Vec<_> = reminders("a ${DRC_ERROR one} ${DRC_WARNING  two}${DRC_ERROR}\\${DRC_ERROR no}").collect();
        let error = Kind::GenericError;
        assert_eq!(all, [(Kind::GenericWarning, "two"), (error, "one"), (error, "")]);
    }

    #[test]
    fn open_variables_are_found() {
        assert!(is_open("a ${B}") && is_open("${B C} d"));
        assert!(!is_open("a \\${B}") && !is_open("${B") && !is_open("${KICAD10_3DMODEL_DIR}/x.step"));
    }
}
