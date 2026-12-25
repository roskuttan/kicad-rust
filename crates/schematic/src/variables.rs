//! Text variables, `${NAME}`, and formulas, `@{1 + 2}`, as far as they can be part of a net's name.

use crate::design::Design;
use crate::formula;
use crate::markup::closing_brace;
use crate::{Field, Symbol};

/// Variables can refer to each other in a circle.
const DEEPEST: u32 = 20;

/// Replaces every `${NAME}` that `lookup` knows, and every formula that makes sense. The others
/// stay as they are.
fn expand(text: &str, depth: u32, lookup: &dyn Fn(&str, u32) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = next_opening(rest) {
        let is_formula = rest[start..].starts_with('@');
        let inside = &rest[start + 2..];
        let Some(end) = closing_brace(inside) else { break };
        out.push_str(&rest[..start]);
        let (name, value) = if depth < DEEPEST {
            let name = expand(&inside[..end], depth + 1, lookup);
            let value =
                if is_formula { formula::evaluate(&name) } else { lookup(&name, depth + 1) };
            (name, value)
        } else {
            (String::new(), None)
        };
        let sign = if is_formula { '@' } else { '$' };
        out.push_str(&value.unwrap_or_else(|| format!("{sign}{{{name}}}")));
        rest = &inside[end + 1..];
    }
    out.push_str(rest);
    out
}

fn next_opening(text: &str) -> Option<usize> {
    let before_brace = |(i, _): (usize, &str)| {
        (i > 0 && matches!(text.as_bytes()[i - 1], b'$' | b'@')).then(|| i - 1)
    };
    text.match_indices('{').find_map(before_brace)
}

fn has_variable(text: &str) -> bool {
    next_opening(text).is_some()
}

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
            let own = symbol.fields.iter().find(|f| f.name == name || f.name.to_uppercase() == name);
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
            "PROJECTNAME" => return Some(self.project.name.clone()),
            "FILENAME" => {
                return Some(self.pages[s.page].0.file_name()?.to_string_lossy().into_owned());
            }
            _ => {}
        }
        let found = self.project.variables.iter().find(|(k, _)| k == name);
        found.map(|(_, v)| self.shown_at(v, sheet, &[], depth))
    }
}
