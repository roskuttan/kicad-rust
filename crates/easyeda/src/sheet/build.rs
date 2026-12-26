//! Fields as the file shows them, and names that count for all sheets.

use super::look::Words;
use ecad_import::labels;
use ecad_import::schematic::{Field, Label, LabelKind, Page, Power, Symbol};
use std::collections::{BTreeMap, HashSet};

/// A field that is where the file shows it.
pub fn shown(name: &str, value: &str, words: &Words) -> Field {
    let t = &words.text;
    Field {
        name: name.to_owned(),
        value: value.to_owned(),
        at: t.at,
        vertical: t.vertical,
        style: t.style.clone(),
        hidden: !words.visible,
        show_name: false,
    }
}

/// Names count for all sheets. KiCad wants to see which ones do so.
pub fn connect(pages: &mut [Page], symbols: &[Symbol]) {
    let mut users: BTreeMap<String, HashSet<usize>> = BTreeMap::new();
    let everywhere = usize::MAX;
    for (i, page) in pages.iter().enumerate() {
        for Label { kind, name, .. } in &page.labels {
            let of = users.entry(name.clone()).or_default();
            of.insert(i);
            if *kind == LabelKind::Global {
                of.insert(everywhere);
            }
        }
        for p in page.parts.iter().filter(|p| symbols[p.symbol].power != Power::No) {
            users.entry(p.field("Value").to_owned()).or_default().insert(everywhere);
        }
    }
    let shared: HashSet<String> =
        users.into_iter().filter(|(_, u)| u.len() > 1).map(|(n, _)| n).collect();
    for page in pages {
        labels::move_to_ends(page, symbols);
        labels::raise(page, symbols, &shared, LabelKind::Global);
    }
}
