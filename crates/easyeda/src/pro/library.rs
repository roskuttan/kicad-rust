//! Libraries: parts that were saved by themselves, and those of projects. A device ties a symbol to
//! a footprint and says what one can buy, so each of them becomes a symbol of ours.

use super::PROGRAM;
use super::archive::{Archive, Device, find, wanted};
use super::board::{self, Need, need};
use super::sheet::{is_internal, resolve};
use super::symbols::{Drawing, Purpose};
use crate::board::content;
use crate::sheet::known::hidden;
use ecad_geom::Pt;
use ecad_import::schematic::Symbol;
use ecad_import::{Level, Library, Report};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Reads a library, or the parts of a project. `None` if the file is not one of EasyEDA Pro, or
/// has no parts.
pub fn import_library(data: &[u8]) -> Option<Library> {
    let file = Archive::read("", data)?;
    let mut out = Library { source: PROGRAM.to_owned(), ..Library::default() };
    for b in &file.broken {
        out.report.item(Level::Lost, "Files that could not be read", b.as_str());
    }
    let mut needs: Vec<Need> =
        file.devices.values().map(|d| need(&|n| value(&d.values, n))).collect();
    needs.sort();
    needs.dedup();
    let used: HashSet<&str> = needs.iter().map(|n| n.footprint.as_str()).collect();
    let others = file.footprints.keys().filter(|id| !used.contains(id.as_str()));
    let others: Vec<Need> =
        others.map(|id| Need { footprint: id.clone(), ..Need::default() }).collect();
    needs.extend(others);
    let (mut c, names) = board::library(&file, needs);
    c.board.repair_courtyards();
    let before: Vec<String> = c.board.footprints.iter().map(|f| f.name.clone()).collect();
    let after: HashMap<String, String> =
        before.into_iter().zip(out.add_footprints(c.board, c.models)).collect();
    out.report.append(c.report);
    let names = names.into_iter().filter_map(|(n, name)| Some((n, after.get(&name)?.clone())));
    let names: HashMap<Need, String> = names.collect();

    let is_design = has_design(&file);
    out.add(symbols(&file, &names, is_design));
    let has_parts = !out.symbols.is_empty() || !out.board.footprints.is_empty();
    has_parts.then_some(out)
}

/// Whether there is more than parts in it.
pub fn has_design(file: &Archive) -> bool {
    !(file.boards.is_empty() && file.schematics.is_empty())
}

/// A value, with those that it is made of.
fn value(all: &[(String, String)], name: &str) -> String {
    let find = |n: &str| find(all, n).trim().to_owned();
    resolve(&find(name), &find, 4)
}

fn symbols(file: &Archive, names: &HashMap<Need, String>, is_design: bool) -> Library {
    let mut out = Library::default();
    let mut drawings: BTreeMap<&str, Drawing> = BTreeMap::new();
    let mut left_out = 0;
    for (id, doc) in &file.symbols {
        let (d, lost) = Drawing::new(doc);
        if d.purpose != Purpose::Part {
            left_out += 1;
            continue;
        }
        for kind in lost {
            let text = "Things inside of symbols that have no place here";
            out.report.item(Level::Lost, text, format!("{kind} in {}", d.symbol.name));
        }
        drawings.insert(id, d);
    }
    // Projects always have them.
    if left_out > 0 && !is_design {
        let text = "Symbols for nets, ports and page frames are left out, because we have our own";
        out.report.add(Level::Info, text);
    }
    let mut used: HashSet<&str> = HashSet::new();
    let mut all: Vec<Symbol> = Vec::new();
    for d in file.devices.values() {
        let id = find(&d.values, "Symbol");
        if let Some((id, drawing)) = drawings.get_key_value(id) {
            used.insert(id);
            if !drawing.symbol.items.is_empty() {
                all.push(symbol(drawing, Some(d), names, &mut out.report));
            }
        } else if !id.is_empty() && !file.symbols.contains_key(id) {
            let text = "Parts whose symbol is not in the file";
            out.report.item(Level::Lost, text, d.title.as_str());
        }
    }
    let others = drawings.iter().filter(|(id, _)| !used.contains(*id)).map(|(_, d)| d);
    for drawing in others.filter(|d| !d.symbol.items.is_empty()) {
        all.push(symbol(drawing, None, names, &mut out.report));
    }
    all.sort_by(|a, b| a.name.cmp(&b.name));
    for s in all {
        out.add(Library { symbols: vec![s], ..Library::default() });
    }
    out
}

/// A symbol with all that is said about the part.
fn symbol(
    drawing: &Drawing,
    device: Option<&Device>,
    names: &HashMap<Need, String>,
    report: &mut Report,
) -> Symbol {
    let mut out = drawing.symbol.clone();
    // What the part says counts more than what its symbol does.
    let mut values: Vec<(String, String)> = Vec::new();
    let own = device.iter().flat_map(|d| &d.values);
    for (name, v) in own.chain(&drawing.values).filter(|(_, v)| !v.trim().is_empty()) {
        if values.iter().all(|(n, _)| !n.eq_ignore_ascii_case(name)) {
            values.push((name.clone(), v.clone()));
        }
    }
    let value = |name: &str| content(&value(&values, name));
    let title = device.map(|d| content(d.title.trim())).filter(|t| !t.is_empty());
    if let Some(title) = title {
        out.name = title;
    }
    let first = |all: &[&str]| all.iter().map(|n| value(n)).find(|v| !v.is_empty());
    let need = need(&value);
    let footprint = names.get(&need).cloned().unwrap_or_default();
    if footprint.is_empty() && !need.footprint.is_empty() {
        let text = "Parts whose footprint is not in the file";
        report.item(Level::Lost, text, out.name.as_str());
    }
    let about = first(&["Description"]).or(device.map(|d| content(&d.description)));
    if let Some(about) = about.filter(|a| !a.is_empty()) {
        out.description = about;
    }
    let prefix = value("Designator");
    let prefix = prefix.trim_end_matches(|c: char| !c.is_alphabetic() && c != '_');
    let worth = first(&["Value", "Name", "Manufacturer Part"]);
    let known = [
        ("Reference", if prefix.is_empty() { "U" } else { prefix }.to_owned()),
        ("Value", worth.unwrap_or_else(|| out.name.clone())),
        ("Footprint", footprint),
        ("Datasheet", value("Datasheet")),
        ("Description", out.description.clone()),
    ];
    for (name, v) in known {
        if let Some(f) = out.fields.iter_mut().find(|f| f.name == name) {
            f.value = v;
        }
    }
    for (name, _) in values.iter().filter(|(n, _)| !is_internal(n)) {
        let v = value(name);
        let is_said = v.is_empty() || (name == "Name" && v == out.fields[1].value);
        if !is_said && out.fields.iter().all(|f| !f.name.eq_ignore_ascii_case(name)) {
            out.fields.push(hidden(name, v, Pt::default()));
        }
    }
    let is_wanted = |name: &str| wanted(&value(name));
    (out.not_in_bom, out.not_on_board) = (!is_wanted("Add into BOM"), !is_wanted("Convert to PCB"));
    out
}
