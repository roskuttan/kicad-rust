use crate::BusAlias;
use serde_json::Value;
use std::path::Path;

/// What a schematic needs to know from the `.kicad_pro` file next to it.
#[derive(Debug, Clone)]
pub struct Project {
    pub name: String,
    pub variables: Vec<(String, String)>,
    /// `None` if the pages keep the aliases themselves, as before KiCad 10.
    pub bus_aliases: Option<Vec<BusAlias>>,
    /// The pages that are not inside another page, if the project lists them.
    pub top_sheets: Vec<TopSheet>,
    /// What goes between a reference and its unit.
    pub unit_separator: Option<char>,
    /// The name of the first unit: `A`, `a` or `1`.
    pub first_unit: char,
}

#[derive(Debug, Clone)]
pub struct TopSheet {
    pub file: String,
    pub name: String,
    pub uuid: String,
}

impl Project {
    pub fn empty(name: &str) -> Project {
        Project {
            name: name.to_owned(),
            variables: Vec::new(),
            bus_aliases: None,
            top_sheets: Vec::new(),
            unit_separator: None,
            first_unit: 'A',
        }
    }

    /// Reads the project of `schematic`. Without one, or if it is broken, defaults apply.
    pub fn beside(schematic: &Path) -> Project {
        let name = schematic.file_stem().unwrap_or_default().to_string_lossy();
        let mut project = Project::empty(&name);
        let file = schematic.with_extension("kicad_pro");
        let json = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        if let Some(json) = json {
            project.take(&json);
        }
        project
    }

    fn take(&mut self, json: &Value) {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        if let Some(all) = json["text_variables"].as_object() {
            self.variables = all.iter().map(|(k, v)| (k.clone(), text(v))).collect();
        }
        let sch = &json["schematic"];
        if let Some(all) = sch["bus_aliases"].as_object() {
            let members = |v: &Value| v.as_array().into_iter().flatten().map(text).collect();
            let alias = |(k, v): (&String, &Value)| BusAlias { name: k.clone(), members: members(v) };
            self.bus_aliases = Some(all.iter().map(alias).collect());
        }
        for s in sch["top_level_sheets"].as_array().into_iter().flatten() {
            self.top_sheets.push(TopSheet {
                file: text(&s["filename"]),
                name: text(&s["name"]),
                uuid: text(&s["uuid"]),
            });
        }
        let character = |v: &Value| v.as_u64().and_then(|v| char::from_u32(v as u32));
        self.unit_separator = character(&sch["subpart_id_separator"]).filter(|&c| c != '\0');
        self.first_unit = character(&sch["subpart_first_id"]).unwrap_or('A');
    }

    /// The name of a unit as it appears behind a reference: `B` in `U1B`.
    pub fn unit_name(&self, unit: u32) -> String {
        if self.first_unit.is_ascii_digit() {
            return unit.to_string();
        }
        let mut n = unit;
        let mut letters = Vec::new();
        while n > 0 {
            let u = (n - 1) % 26;
            letters.push((self.first_unit as u8 + u as u8) as char);
            n = (n - u) / 26;
        }
        letters.iter().rev().collect()
    }
}
