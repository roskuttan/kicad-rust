use super::text::quoted;
use crate::rules::{RuleLayer, Rules};
use ecad_geom::format_mm;
use std::fmt::Write;

/// The `.kicad_dru` file, if the design has rules that need one.
pub fn write(rules: &Rules) -> Option<String> {
    if rules.custom.is_empty() && rules.remarks.is_empty() {
        return None;
    }
    let mut out = String::from("(version 1)\n");
    for r in &rules.custom {
        out.push('\n');
        for c in r.comments.iter().flat_map(|c| c.lines()) {
            out += &format!("# {c}\n");
        }
        out += &format!("(rule {}", quoted(&r.name));
        match r.layer {
            RuleLayer::All => {}
            RuleLayer::Outer => out += "\n\t(layer outer)",
            RuleLayer::Inner => out += "\n\t(layer inner)",
            RuleLayer::One(l) => {
                let _ = write!(out, "\n\t(layer {})", quoted(&l.name()));
            }
        }
        if !r.condition.is_empty() {
            let _ = write!(out, "\n\t(condition {})", quoted(&r.condition));
        }
        for c in &r.constraints {
            let _ = write!(out, "\n\t(constraint {}", c.kind);
            for (name, value) in [("min", c.min), ("opt", c.opt), ("max", c.max)] {
                if let Some(v) = value {
                    let _ = write!(out, " ({name} {}mm)", format_mm(v));
                }
            }
            c.words.iter().for_each(|w| {
                let _ = write!(out, " {w}");
            });
            out.push(')');
        }
        out += ")\n";
    }
    for r in &rules.remarks {
        out.push('\n');
        r.iter().flat_map(|c| c.lines()).for_each(|l| out += &format!("# {l}\n"));
    }
    Some(out)
}
