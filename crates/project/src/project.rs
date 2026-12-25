use serde_json::Value;
use std::path::Path;

/// What schematics and boards need to know from the `.kicad_pro` file next to them.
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
    /// How far curves of a board may be off when they become straight lines, in millimetres.
    pub max_error: Option<f64>,
    /// Width of new lines on a board's fabrication layers, in millimetres.
    pub fab_line_width: Option<f64>,
    pub mask: MaskRules,
}

/// How solder mask and paste differ from the copper, in millimetres. Boards say this themselves,
/// but early KiCad 6 kept it in the project, which then counts.
#[derive(Debug, Clone, Default)]
pub struct MaskRules {
    pub margin: Option<f64>,
    pub min_width: Option<f64>,
    pub paste_margin: Option<f64>,
    pub paste_ratio: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusAlias {
    pub name: String,
    pub members: Vec<String>,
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
            max_error: None,
            fab_line_width: None,
            mask: MaskRules::default(),
        }
    }

    /// Reads the project of a schematic or board. Without one, or if it is broken, defaults apply.
    pub fn beside(page: &Path) -> Project {
        let name = page.file_stem().unwrap_or_default().to_string_lossy();
        let mut project = Project::empty(&name);
        let file = page.with_extension("kicad_pro");
        let json = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        if let Some(json) = json {
            project.take(&json);
        } else if let Ok(old) = std::fs::read_to_string(page.with_extension("pro")) {
            project.take_old(&old);
        }
        project
    }

    /// KiCad 5 and older. Lines after `[text_variables]` read `1=NAME:value`.
    fn take_old(&mut self, text: &str) {
        let lines = text.lines().map(str::trim);
        let lines = lines.skip_while(|&l| l != "[text_variables]").skip(1);
        for l in lines.take_while(|l| !l.starts_with('[')) {
            if let Some((name, value)) = l.split_once('=').and_then(|(_, v)| v.split_once(':')) {
                self.variables.push((name.to_owned(), value.to_owned()));
            }
        }
    }

    /// The value of a text variable that belongs to the project.
    pub fn variable(&self, name: &str) -> Option<&str> {
        if name == "PROJECTNAME" {
            return Some(&self.name);
        }
        self.variables.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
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
        let board = &json["board"]["design_settings"];
        self.max_error = board["rules"]["max_error"].as_f64();
        self.fab_line_width = board["defaults"]["fab_line_width"].as_f64();
        if board["meta"]["version"].as_u64().unwrap_or(0) < 2 {
            let rule = |name| board["rules"][name].as_f64();
            self.mask = MaskRules {
                margin: rule("solder_mask_clearance"),
                min_width: rule("solder_mask_min_width"),
                paste_margin: rule("solder_paste_clearance"),
                paste_ratio: rule("solder_paste_margin_ratio"),
            };
        }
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
