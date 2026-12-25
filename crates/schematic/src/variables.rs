//! Text variables, `${NAME}`, and formulas, `@{1 + 2}`, as far as they can be part of a net's name.

use crate::design::Design;
use crate::{Field, Label, LabelKind, Shape, Symbol};
use ecad_project::{expand, has_variable};

/// What a frame shows as the program that made it.
const PROGRAM: &str = concat!("ecad ", env!("CARGO_PKG_VERSION"));

const SIMULATION: [&str; 6] =
    ["SIM.DEVICE", "SIM.TYPE", "SIM.PINS", "SIM.PARAMS", "SIM.LIBRARY", "SIM.NAME"];

impl Design {
    /// `text` as it reads on the sheet `sheet`, on an item with these fields.
    pub fn shown(&self, text: &str, sheet: usize, fields: &[Field]) -> String {
        if !has_variable(text) {
            return text.to_owned();
        }
        self.shown_at(text, sheet, fields, 0)
    }

    fn shown_at(&self, text: &str, sheet: usize, fields: &[Field], depth: u32) -> String {
        expand(text, depth, &|name, depth| {
            let own = fields.iter().find(|f| f.name == name);
            match own {
                Some(f) => Some(self.shown_at(&f.value, sheet, fields, depth)),
                None => self.sheet_variable(name, sheet, depth),
            }
        })
    }

    /// `text` as it reads on a label.
    pub fn label_value(&self, text: &str, sheet: usize, label: &Label) -> String {
        if !has_variable(text) {
            return text.to_owned();
        }
        self.label_value_at(text, sheet, label, 0)
    }

    fn label_value_at(&self, text: &str, sheet: usize, label: &Label, depth: u32) -> String {
        expand(text, depth, &|name, depth| {
            match name {
                "INTERSHEET_REFS" if label.kind == LabelKind::Global => {
                    return Some(self.other_sheets(sheet, label, depth));
                }
                "CONNECTION_TYPE" if label.kind != LabelKind::Local => {
                    let kind = match label.shape {
                        Shape::Input => "Input",
                        Shape::Output => "Output",
                        Shape::Bidirectional => "Bidirectional",
                        Shape::TriState => "Tri-State",
                        Shape::Passive => "Passive",
                    };
                    return Some(kind.to_owned());
                }
                // Voltages of a simulation. There is none yet.
                _ if is_voltage(name) => return Some("--".to_owned()),
                _ => {}
            }
            match label.fields.iter().find(|f| f.name == name) {
                Some(f) => Some(self.label_value_at(&f.value, sheet, label, depth)),
                None => self.sheet_variable(name, sheet, depth),
            }
        })
    }

    /// The numbers of the pages with the same global label, as `[1,3]`.
    fn other_sheets(&self, sheet: usize, label: &Label, depth: u32) -> String {
        let rules = &self.project.drawing.sheet_refs;
        let mut pages = Vec::new();
        // A label that shows this very list would never end.
        let known = depth < 3 || !has_variable(&label.text);
        if known {
            let text = self.label_value_at(&label.text, sheet, label, depth + 1);
            for (i, s) in self.sheets.iter().enumerate() {
                let globals = self.page(i).labels.iter().filter(|l| l.kind == LabelKind::Global);
                let same = |l: &Label| match has_variable(&l.text) {
                    true => self.label_value_at(&l.text, i, l, depth + 1) == text,
                    false => l.text == text,
                };
                if (rules.own_page || i != sheet) && globals.into_iter().any(same) {
                    pages.push(s.number.as_str());
                }
            }
        }
        let list = match pages[..] {
            _ if !known => "?".to_owned(),
            [first, _, .., last] if rules.short => format!("{first}..{last}"),
            _ => pages.join(","),
        };
        format!("{}{list}{}", rules.prefix, rules.suffix)
    }

    /// `value` as it reads on a symbol: its own fields come first.
    pub fn symbol_value(&self, symbol: &Symbol, value: &str, sheet: usize) -> String {
        if !has_variable(value) {
            return value.to_owned();
        }
        expand(value, 0, &|name, depth| {
            // The field names of symbols are found in capitals, as `${VALUE}`.
            let own = symbol.fields.iter().find(|f| f.name == name || f.name.to_uppercase() == name);
            match own {
                Some(f) if f.value != value => {
                    Some(self.shown_at(&f.value, sheet, &symbol.fields, depth))
                }
                // Parts without a simulation model have nothing here, which is not an error.
                None if SIMULATION.contains(&name) => Some(String::new()),
                _ => self.sheet_variable(name, sheet, depth),
            }
        })
    }

    /// `text` as it reads in the frame around a sheet.
    pub fn frame_value(&self, text: &str, sheet: usize) -> String {
        self.frame_value_at(text, sheet, 0, true)
    }

    fn frame_value_at(&self, text: &str, sheet: usize, depth: u32, titles: bool) -> String {
        let s = &self.sheets[sheet];
        let project = |v: String, depth| {
            if !has_variable(&v) {
                return v;
            }
            expand(&v, depth, &|name, _| self.project.variable(name).map(str::to_owned))
        };
        expand(text, depth, &|name, depth| {
            let known = match name {
                "KICAD_VERSION" => self.project.variable(name).unwrap_or(PROGRAM).to_owned(),
                "#" => s.number.clone(),
                "##" => self.sheets.len().to_string(),
                "SHEETNAME" => s.own_name.clone(),
                "SHEETPATH" => s.name.clone(),
                "FILENAME" => self.pages[s.page].0.file_name()?.to_string_lossy().into_owned(),
                "FILEPATH" => self.pages[s.page].0.to_string_lossy().into_owned(),
                "PAPER" => self.page(sheet).paper.name.clone(),
                "LAYER" => String::new(),
                "VARIANT" => self.variant().to_owned(),
                "VARIANT_DESC" => self.variant_description().to_owned(),
                _ => {
                    let title = matches!(name, "ISSUE_DATE" | "REVISION" | "TITLE" | "COMPANY")
                        || name.strip_prefix("COMMENT").is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']));
                    if !(title && titles) {
                        return self.project.variable(name).map(str::to_owned);
                    }
                    let mut all = self.page(sheet).title_block.iter();
                    let value = all.find(|(k, _)| k == name).map_or("", |(_, v)| v);
                    return Some(self.frame_value_at(value, sheet, depth, false));
                }
            };
            Some(project(known, depth))
        })
    }

    /// Looks on the sheet symbol, then in the title block, then in the sheets above.
    fn sheet_variable(&self, name: &str, sheet: usize, depth: u32) -> Option<String> {
        let s = &self.sheets[sheet];
        match name {
            "#" => return Some(s.number.clone()),
            "##" => return Some(self.sheets.len().to_string()),
            "SHEETPATH" => return Some(s.name.clone()),
            "VARIANT" | "VARIANTNAME" => return Some(self.variant().to_owned()),
            "VARIANT_DESC" => return Some(self.variant_description().to_owned()),
            _ => {}
        }
        if let Some((parent, symbol)) = s.parent {
            let on = s.own.as_deref().unwrap_or(&self.page(parent).sheets[symbol]);
            let known = match name {
                "SHEETNAME" => Some(&on.name),
                "SHEETFILE" => Some(&on.file),
                _ => on.fields.iter().find(|f| f.name == name).map(|f| &f.value),
            };
            if let Some(v) = known {
                return Some(self.shown_at(v, parent, &[], depth));
            }
        }
        if let Some((_, v)) = self.page(sheet).title_block.iter().find(|(k, _)| k == name) {
            return Some(self.shown_at(v, sheet, &[], depth));
        }
        if let Some((parent, _)) = s.parent {
            return self.sheet_variable(name, parent, depth);
        }
        match name {
            "SHEETNAME" => return Some(s.own_name.clone()),
            "FILENAME" => {
                return Some(self.pages[s.page].0.file_name()?.to_string_lossy().into_owned());
            }
            _ => {}
        }
        self.project.variable(name).map(|v| self.shown_at(v, sheet, &[], depth))
    }
}

/// `OP`, `OP.3` or `OP.3mV`.
fn is_voltage(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("OP") else { return false };
    let Some(format) = rest.strip_prefix('.') else { return rest.is_empty() };
    let unit = format.strip_prefix(|c: char| c.is_ascii_digit()).unwrap_or(format);
    unit.chars().all(|c| c.is_ascii_alphabetic())
}
