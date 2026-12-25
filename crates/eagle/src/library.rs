//! Libraries. A part is a device of a set in one of its technologies, as people choose it in Eagle.

use crate::binary::Names;
use crate::layers::Layers;
use crate::package::{Packages, Table};
use crate::rules::DesignRules;
use crate::sheet::{Device, Setting, build, field_name, supply_name};
use crate::values::text;
use crate::xml::Node;
use crate::{PROGRAM, drawing, is_cut_off};
use ecad_import::schematic::{Field, Symbol};
use ecad_import::{Board, Level, Library, Models, Report};
use std::collections::{BTreeSet, HashSet};

/// Reads a library. `None` if the file is not one.
pub fn import_library(data: &[u8]) -> Option<Library> {
    let drawing = drawing(data)?;
    let node = drawing.child("library")?;
    let mut out = Library { source: PROGRAM.to_owned(), ..Library::default() };
    if is_cut_off(data) {
        out.report
            .add(Level::Lost, "The end of the file is missing, and with it some of the parts");
    }
    let rules = DesignRules::read(None);
    let layers = Layers::read(&[&drawing], &rules, &mut out.report);
    let table = Table { layers: &layers, rules: &rules, library: true };
    let mut packages = Packages::default();
    packages.add_library(node, &table, &mut out.report);
    let mut board = Board {
        layers: layers.defs(&mut out.report),
        nets: vec![String::new()],
        footprints: packages.footprints().cloned().collect(),
        ..Board::default()
    };
    for f in &mut board.footprints {
        f.library.clear();
    }
    for name in board.repair_courtyards() {
        let text = "Lines in courtyards that enclose nothing moved to the fabrication layer";
        out.report.item(Level::Info, text, name);
    }
    out.add_footprints(board, Models::default());
    let footprint = |package: &str| {
        packages.find(node.str("name"), node.str("urn"), package).map(|f| f.name.clone())
    };
    out.symbols = symbols(node, &footprint, &mut out.report);
    Some(out)
}

fn symbols(
    node: &Node,
    footprint: &dyn Fn(&str) -> Option<String>,
    report: &mut Report,
) -> Vec<Symbol> {
    let (globals, hidden) = (BTreeSet::new(), HashSet::new());
    let setting = Setting { globals: &globals, hidden: &hidden };
    let mut names = Names::default();
    let mut used = HashSet::new();
    let mut out = Vec::new();
    for set in node.list("devicesets", "deviceset") {
        for device in set.list("devices", "device") {
            let device = Device { library: node, set, node: device };
            used.extend(device.gates().map(|g| g.str("symbol")));
            let own = device.package().and_then(footprint).unwrap_or_default();
            let supply = device.supply().map(supply_name);
            let made = build(device, supply.as_deref(), &own, &setting).symbol;
            if supply.is_some() {
                let name = names.unique(&made.name, "Supply");
                out.push(Symbol { name, ..made });
                continue;
            }
            let mut all: Vec<Option<&Node>> =
                device.node.list("technologies", "technology").map(Some).collect();
            if all.is_empty() {
                all.push(None);
            }
            for technology in all {
                let value = text(&device.value(technology.map_or("", |t| t.str("name"))));
                let mut s = made.clone();
                s.name = names.unique(value.trim(), "Part");
                let value = if value.trim().is_empty() { s.name.clone() } else { value };
                s.set("Value", &value);
                for a in technology.into_iter().flat_map(|t| t.all("attribute")) {
                    s.set(&field_name(a.str("name")), &text(a.str("value")));
                }
                out.push(s);
            }
        }
    }
    for s in node.list("symbols", "symbol").filter(|s| !used.contains(s.str("name"))) {
        let text = "Drawings of symbols that no device uses are left out";
        report.item(Level::Info, text, s.str("name"));
    }
    out
}

/// Gives a symbol a value for one of its fields.
trait Set {
    fn set(&mut self, name: &str, value: &str);
}

impl Set for Symbol {
    fn set(&mut self, name: &str, value: &str) {
        if name == "Description" && !value.is_empty() {
            value.clone_into(&mut self.description);
        }
        match self.fields.iter_mut().find(|f| f.name.eq_ignore_ascii_case(name)) {
            Some(f) => value.clone_into(&mut f.value),
            None if name.is_empty() => {}
            None => self.fields.push(Field {
                name: name.to_owned(),
                value: value.to_owned(),
                hidden: true,
                ..Field::default()
            }),
        }
    }
}
