//! Variables in texts that nothing has a value for, and names of fields with stray spaces.

use crate::facts::full_uuid;
use crate::hierarchy::sheet_symbol;
use crate::report::Report;
use crate::{Involved, Kind, Severity, describe};
use ecad_geom::Pt;
use ecad_schematic::*;

pub fn check(r: &mut Report) {
    let design = r.design();
    for sheet in 0..design.sheets.len() {
        let page = design.page(sheet);
        for part in design.sheets[sheet].parts.clone() {
            let symbol = design.symbol(&design.parts[part]);
            let owner = r.part(part);
            let shown = |text: &str| design.symbol_value(symbol, text, sheet);
            fields(r, sheet, &symbol.fields, &owner, &shown);
            spaces(r, sheet, &symbol.fields, &owner);
        }
        for s in &page.sheets {
            let owner = sheet_symbol(sheet, s);
            let shown = |text: &str| design.shown(text, sheet, &s.fields);
            fields(r, sheet, &s.fields, &owner, &shown);
            spaces(r, sheet, &s.fields, &owner);
        }
        for f in &r.facts.sheets[sheet].items {
            let owned = match &f.what {
                crate::facts::What::Label(l) => {
                    let shown = |text: &str| design.label_value(text, sheet, l);
                    fields(r, sheet, &l.fields, &r.item(sheet, f), &shown);
                    continue;
                }
                crate::facts::What::Directive(d) => &d.fields,
                _ => continue,
            };
            let shown = |text: &str| design.shown(text, sheet, owned);
            fields(r, sheet, owned, &r.item(sheet, f), &shown);
        }
        for d in &page.drawings {
            let (DrawingKind::Note(note), node) = (&d.kind, d.node) else { continue };
            let id = page.doc.find(node, "uuid").and_then(|n| page.doc.arg(n, 0));
            let owner = Involved {
                node,
                uuid: id.map_or(String::new(), |a| full_uuid(&page.doc.text(a))),
                sheet: Some(sheet),
                at: note.at,
                name: format!("Graphic Text '{}'", describe::short(&note.text)),
            };
            text(r, sheet, &note.text, note.at, &owner, &|t| design.shown(t, sheet, &[]));
        }
    }
}

fn fields(
    r: &mut Report,
    sheet: usize,
    fields: &[Field],
    owner: &Involved,
    shown: &dyn Fn(&str) -> String,
) {
    for f in fields {
        text(r, sheet, &f.value, f.at, owner, shown);
    }
}

fn text(
    r: &mut Report,
    sheet: usize,
    raw: &str,
    at: Pt,
    owner: &Involved,
    shown: &dyn Fn(&str) -> String,
) {
    if !raw.contains("${") {
        return;
    }
    // People can put reminders in texts that show up here.
    let mut has_reminder = false;
    let kinds = [
        ("${ERC_WARNING ", Kind::GenericWarning, Severity::Warning),
        ("${ERC_ERROR ", Kind::GenericError, Severity::Error),
    ];
    for (start, kind, severity) in kinds {
        for (i, _) in raw.match_indices(start).filter(|(i, _)| !raw[..*i].ends_with('\\')) {
            let rest = &raw[i + start.len()..];
            let Some(end) = rest.find('}') else { continue };
            has_reminder = true;
            r.rate(kind, severity, &rest[..end], sheet, at, vec![owner.clone()]);
        }
    }
    if has_reminder {
        return;
    }
    let shown = shown(raw);
    // `${OP}` and `${OP.3mV}` get their values from the simulator, and `${KICAD10_SYMBOL_DIR}` is
    // a folder that another computer can have.
    let is_other = |name: &str| {
        name == "OP"
            || name.starts_with("OP.")
            || (name.starts_with("KICAD") && name.ends_with("_DIR"))
    };
    let is_open = |(i, _): (usize, &str)| {
        let name = shown[i + 2..].split_once('}').map(|(name, _)| name);
        !shown[..i].ends_with('\\') && name.is_some_and(|n| !is_other(n))
    };
    if shown.match_indices("${").any(is_open) {
        r.add(Kind::UnresolvedVariable, sheet, at, vec![owner.clone()]);
    }
}

fn spaces(r: &mut Report, sheet: usize, fields: &[Field], owner: &Involved) {
    for f in fields.iter().filter(|f| f.name.trim() != f.name) {
        let message = format!("Field name has leading or trailing whitespace: '{}'", f.name);
        let field = Involved {
            node: f.node,
            uuid: String::new(),
            sheet: Some(sheet),
            at: f.at,
            name: describe::field(f),
        };
        r.say(Kind::FieldNameWhitespace, message, sheet, f.at, vec![owner.clone(), field]);
    }
}
