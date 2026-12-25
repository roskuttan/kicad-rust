//! Puts what is in the files of a design together.

use crate::convert::{Called, convert, design_rules};
use crate::{Compound, Document};
use ecad_import::{Import, Level, Severity};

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
        board: Some(c.board),
        rules,
        models: c.models.into_files(),
        variables,
        // Altium looks at the bodies of parts instead.
        severities: vec![("courtyards_overlap".to_owned(), Severity::Warning)],
        report: c.report,
    })
}
