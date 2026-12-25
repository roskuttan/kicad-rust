//! Puts what is in the files of a design together.

use crate::convert::{Called, convert, design_rules};
use crate::names::file_of;
use crate::sheet::{self, Harnesses, Mode, Named, SheetFile};
use crate::{Compound, Document};
use ecad_import::schematic::{PinKind, Schematic, SymbolItem, SymbolThing};
use ecad_import::{Import, Level, Report, Severity};
use std::collections::{BTreeMap, HashSet};

/// Gives the content of a file by its path as another file of the design writes it.
pub type Files<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// A schematic sheet with all sheets below it. `None` if the file is not one.
pub fn import_sheet(name: &str, data: &[u8], files: Files) -> Option<Import> {
    let first = Named { name: name.to_owned(), file: SheetFile::read(data)? };
    let sheets = with_sub_sheets(vec![first], files);
    let mut report = Report::default();
    let types = Harnesses::default();
    let drawn = sheet::draw(&sheets, Mode::Automatic, &BTreeMap::new(), types, &mut report);
    Some(Import {
        name: name.to_owned(),
        source: "Altium Designer".to_owned(),
        schematic_severities: schematic_severities(&drawn.schematic, &mut report),
        schematic: Some(drawn.schematic),
        variables: drawn.variables.into_iter().collect(),
        report,
        ..Import::default()
    })
}

/// Checks that Altium has no data for.
fn schematic_severities(s: &Schematic, report: &mut Report) -> Vec<(String, Severity)> {
    let supply =
        |i: &SymbolItem| matches!(&i.thing, SymbolThing::Pin(p) if p.kind == PinKind::PowerIn);
    let mut out = Vec::new();
    if s.symbols.iter().any(|s| s.items.iter().any(supply)) {
        let text = "Altium does not tell pins that give power from those that take it, so the check for power inputs without a supply is off";
        report.add(Level::Info, text);
        out.push(("power_pin_not_driven".to_owned(), Severity::Ignore));
    }
    out
}

/// Adds the sheets that boxes on the others lead to.
fn with_sub_sheets(mut sheets: Vec<Named>, files: Files) -> Vec<Named> {
    let mut known: HashSet<String> = sheets.iter().map(|s| s.name.to_lowercase()).collect();
    let mut next = 0;
    while next < sheets.len() {
        for path in sheet::sub_sheets(&sheets[next].file).into_iter().flatten() {
            let name = sheet::stem(file_of(&path));
            if !known.insert(name.to_lowercase()) {
                continue;
            }
            let data = files(&path).or_else(|| files(&format!("{path}.SchDoc")));
            if let Some(file) = data.and_then(|d| SheetFile::read(&d)) {
                sheets.push(Named { name: name.to_owned(), file });
            }
        }
        next += 1;
    }
    sheets
}

/// A board without its schematic. `None` if the file is not one.
pub fn import_board(name: &str, file: &Compound) -> Option<Import> {
    let (doc, dialect) = Document::read(file)?;
    let mut c = convert(&doc);
    c.board.footprints.iter_mut().for_each(|f| name.clone_into(&mut f.library));
    for name in c.board.repair_courtyards() {
        let text = "Lines in courtyards that enclose nothing moved to the fabrication layer";
        c.report.item(Level::Info, text, name);
    }
    c.board.allow_mask_bridges();
    let variants = c.board.name_variants();
    let net = |n: &str| match c.net_names.iter().position(|m| m.eq_ignore_ascii_case(n)) {
        Some(i) => c.board.nets[i].clone(),
        None => crate::names::net(n),
    };
    let called = Called { classes: &c.classes, layers: &c.layers, net: &net, variants: &variants };
    let rules = design_rules(&doc, &c.rules, called, &mut c.report);
    c.board.center_on_page();
    // Altium shows the name itself where the project does not know the value.
    let mut variables = Vec::new();
    for v in &c.variables {
        let text = "Texts on the board name values the project does not have. They can be set in the project's text variables";
        c.report.item(Level::Changed, text, v.as_str());
        variables.push((v.to_uppercase(), format!(".{v}")));
    }
    Some(Import {
        name: name.to_owned(),
        source: dialect.name().to_owned(),
        schematic: None,
        board: Some(c.board),
        rules,
        models: c.models.into_files(),
        variables,
        // Altium looks at the bodies of parts instead.
        severities: vec![("courtyards_overlap".to_owned(), Severity::Warning)],
        schematic_severities: Vec::new(),
        report: c.report,
    })
}
