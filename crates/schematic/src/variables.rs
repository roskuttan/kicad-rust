//! Text variables, `${NAME}`, and formulas, `@{1 + 2}`, as far as they can be part of a net's name.

use crate::design::Design;
use crate::{Field, Symbol};
use ecad_project::{expand, has_variable};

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

    pub(crate) fn symbol_value(&self, symbol: &Symbol, value: &str, sheet: usize) -> String {
        if !has_variable(value) {
            return value.to_owned();
        }
        expand(value, 0, &|name, depth| {
            // The field names of symbols are found in capitals, as `${VALUE}`.
            let own = symbol
                .fields
                .iter()
                .find(|f| f.name == name || f.name.to_uppercase() == name);
            match own {
                Some(f) if f.value != value => {
                    Some(self.shown_at(&f.value, sheet, &symbol.fields, depth))
                }
                _ => self.sheet_variable(name, sheet, depth),
            }
        })
    }

    /// Looks on the sheet symbol, then in the title block, then in the sheets above.
    fn sheet_variable(&self, name: &str, sheet: usize, depth: u32) -> Option<String> {
        let s = &self.sheets[sheet];
        match name {
            "#" => return Some(s.number.clone()),
            "##" => return Some(self.sheets.len().to_string()),
            "SHEETPATH" => return Some(s.name.clone()),
            _ => {}
        }
        if let Some((parent, symbol)) = s.parent {
            let on = &self.page(parent).sheets[symbol];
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
                return Some(
                    self.pages[s.page]
                        .0
                        .file_name()?
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            _ => {}
        }
        self.project
            .variable(name)
            .map(|v| self.shown_at(v, sheet, &[], depth))
    }
}
