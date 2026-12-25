//! Sheets, and whether their pins fit the labels inside.

use crate::facts::{Fact, What, full_uuid};
use crate::report::Report;
use crate::{Involved, Kind, describe};
use ecad_schematic::*;
use std::collections::BTreeMap;

pub fn check(r: &mut Report) {
    ports(r);
    same_names(r);
}

fn ports(r: &mut Report) {
    let facts = r.facts;
    let design = facts.design;
    // The labels of each sheet by name, and the pins by sheet symbol and name.
    type Named<'f, 'a, K> = BTreeMap<K, Vec<&'f Fact<'a>>>;
    let mut labels: Vec<Named<String>> = Vec::new();
    let mut pins: Vec<Named<(u32, String)>> = Vec::new();
    for (sheet, on) in facts.sheets.iter().enumerate() {
        let (mut own_labels, mut own_pins): (Named<String>, Named<(u32, String)>) =
            Default::default();
        for f in &on.items {
            match (&f.what, f.item) {
                (What::Label(l), _) if l.kind == LabelKind::Hierarchical => {
                    let name = design.shown(&l.text, sheet, &l.fields);
                    own_labels.entry(name).or_default().push(f);
                }
                (What::SheetPin(p), Item::SheetPin { sheet: s, .. }) => {
                    let below = design.below(sheet, s as usize).unwrap_or(sheet);
                    own_pins.entry((s, design.shown(&p.name, below, &[]))).or_default().push(f);
                    if f.open & 1 != 0 {
                        r.add(Kind::PinNotConnected, sheet, f.at, vec![r.item(sheet, f)]);
                    }
                }
                _ => {}
            }
        }
        labels.push(own_labels);
        pins.push(own_pins);
    }
    for sheet in 0..facts.sheets.len() {
        for (name, found) in &labels[sheet] {
            let shown = unescape(name);
            let Some((parent, symbol)) = design.sheets[sheet].parent else {
                for f in found {
                    let message = format!(
                        "Hierarchical label '{shown}' in root sheet cannot be connected to \
                         non-existent parent sheet"
                    );
                    r.say(Kind::PinNotConnected, message, sheet, f.at, vec![r.item(sheet, f)]);
                }
                continue;
            };
            if !pins[parent].contains_key(&(symbol as u32, name.clone())) {
                let message = format!(
                    "Hierarchical label {shown} has no matching sheet pin in the parent sheet"
                );
                let items = vec![r.item(sheet, found[0])];
                r.say(Kind::HierLabelMismatch, message, sheet, found[0].at, items);
            }
        }
        for ((symbol, name), found) in &pins[sheet] {
            let Some(below) = design.below(sheet, *symbol as usize) else { continue };
            if !labels[below].contains_key(name) {
                let shown = unescape(name);
                let message = format!(
                    "Sheet pin {shown} has no matching hierarchical label inside the sheet"
                );
                let items = vec![r.item(sheet, found[0])];
                r.say(Kind::HierLabelMismatch, message, sheet, found[0].at, items);
            }
        }
    }
}

pub fn sheet_symbol(sheet: usize, s: &SheetSymbol) -> Involved {
    Involved {
        node: s.node,
        uuid: full_uuid(&s.uuid),
        sheet: Some(sheet),
        at: s.at,
        name: describe::sheet(s),
    }
}

fn same_names(r: &mut Report) {
    let design = r.design();
    for sheet in 0..design.sheets.len() {
        let symbols = &design.page(sheet).sheets;
        let names: Vec<String> = symbols
            .iter()
            .map(|s| design.shown(&s.name, sheet, &s.fields).to_lowercase())
            .collect();
        for (i, a) in symbols.iter().enumerate() {
            for (k, b) in
                symbols.iter().enumerate().skip(i + 1).filter(|(k, _)| names[*k] == names[i])
            {
                debug_assert!(k > i);
                let items = vec![sheet_symbol(sheet, a), sheet_symbol(sheet, b)];
                r.add(Kind::DuplicateSheetNames, sheet, a.at, items);
            }
        }
    }
}
