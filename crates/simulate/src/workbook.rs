//! The simulation workbooks of KiCad, `.wbk`: what to run, and what to show of it.

use ecad_schematic::Design;
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workbook {
    pub tabs: Vec<Tab>,
}

/// One analysis.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tab {
    /// Such as `.tran 1u 10m`. Settings may follow on lines of their own.
    pub command: String,
    /// What is drawn: `V(/out)`, `I(R1)`.
    pub signals: Vec<String>,
    /// Such as `RMS P(R1)`.
    pub measures: Vec<String>,
}

impl Workbook {
    /// The workbook that belongs to a schematic.
    pub fn of(design: &Design) -> Option<Workbook> {
        let (page, _) = design.pages.first()?;
        let named = &design.project.workbook;
        let path = match named.is_empty() {
            true => page.with_extension("wbk"),
            false => page.parent().unwrap_or(Path::new("")).join(named.replace('\\', "/")),
        };
        Workbook::parse(&std::fs::read(path).ok()?)
    }

    /// Reads a file. Gives nothing if it is no workbook.
    pub fn parse(file: &[u8]) -> Option<Workbook> {
        let all: Value = serde_json::from_slice(file).ok()?;
        let texts = |list: &Value, name: &str| -> Vec<String> {
            let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
            let text = |item: &Value| {
                let item = if name.is_empty() { item } else { &item[name] };
                item.as_str().map(str::to_owned)
            };
            list.iter().filter_map(text).collect()
        };
        let tab = |tab: &Value| {
            // The other commands are switches for KiCad, which come after the analysis.
            let is_switch =
                |c: &str| [".kicad", ".save", ".probe"].iter().any(|s| c.starts_with(s));
            let mut commands = texts(&tab["commands"], "");
            commands.retain(|command| !is_switch(command));
            let mut signals = texts(&tab["traces"], "signal");
            // For small signals each has a curve for its gain and one for its phase.
            let mut seen = std::collections::HashSet::new();
            signals.retain(|signal| seen.insert(signal.clone()));
            Tab {
                command: commands.join("\n").trim().to_owned(),
                signals,
                measures: texts(&tab["measurements"], "expr"),
            }
        };
        let tabs = all["tabs"].as_array()?.iter().map(tab);
        Some(Workbook { tabs: tabs.filter(|tab| !tab.command.is_empty()).collect() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tabs() {
        let file = br#"{"tabs": [
            {"analysis": "AC", "commands": [".save all", ".ac dec 10 1 1Meg\n.option reltol=0.01"],
             "traces": [{"signal": "V(/out)", "color": "red"}, {"signal": "V(/out)"},
                        {"signal": "P(R1)"}],
             "measurements": [{"expr": "MAX V(/out)", "format": "3~V"}]},
            {"commands": []}], "version": 6}"#;
        let tab = Tab {
            command: ".ac dec 10 1 1Meg\n.option reltol=0.01".to_owned(),
            signals: vec!["V(/out)".to_owned(), "P(R1)".to_owned()],
            measures: vec!["MAX V(/out)".to_owned()],
        };
        assert_eq!(Workbook::parse(file).unwrap().tabs, [tab]);
        assert!(Workbook::parse(b"no").is_none());
    }
}
