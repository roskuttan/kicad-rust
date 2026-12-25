use crate::Kind;
use crate::exclusion::Exclusion;
use ecad_finding::{Finding, Severity};
use ecad_geom::Nm;
use ecad_schematic::{Design, PinKind};
use serde_json::Value;
use std::collections::HashMap;
use std::io;

/// What a project says about electrical rule checks.
#[derive(Debug, Clone)]
pub struct Settings {
    severities: HashMap<Kind, Severity>,
    /// What happens when two types of pins meet.
    pins: [[Severity; 12]; 12],
    /// Pins and the ends of wires belong on this grid.
    pub grid: Nm,
    pub symbols: SymbolRules,
    excluded: Vec<Exclusion>,
    /// Exclusions of kinds that we do not know.
    unknown: Vec<Value>,
    /// Whether the pin table is not the one that was read.
    pins_changed: bool,
}

/// In what a symbol may differ from its library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolRules {
    pub missing_fields: bool,
    pub extra_fields: bool,
    pub field_texts: bool,
    pub field_visibility: bool,
    pub field_styles: bool,
    pub field_positions: bool,
    pub pin_visibility: bool,
    pub alternate_pins: bool,
    pub board_flag: bool,
    pub dnp_flag: bool,
    pub bom_flag: bool,
    pub position_file_flag: bool,
}

/// In the order of KiCad's table.
pub(crate) const PIN_KINDS: [PinKind; 12] = [
    PinKind::Input,
    PinKind::Output,
    PinKind::Bidirectional,
    PinKind::TriState,
    PinKind::Passive,
    PinKind::Free,
    PinKind::Unspecified,
    PinKind::PowerIn,
    PinKind::PowerOut,
    PinKind::OpenCollector,
    PinKind::OpenEmitter,
    PinKind::NoConnect,
];

/// `.` is fine, `w` a warning, `E` an error.
const USUAL_PINS: [&[u8; 12]; 12] = [
    b"......w....E",
    b".E.w..w.EEEE",
    b"......w.w.wE",
    b".w....wwEwwE",
    b"......w....E",
    b"...........E",
    b"wwwww.wwwwwE",
    b"...w..w....E",
    b".EwE..w.EEEE",
    b".E.w..w.E..E",
    b".Eww..w.E..E",
    b"EEEEEEEEEEEE",
];

fn place(kind: PinKind) -> usize {
    PIN_KINDS.iter().position(|k| *k == kind).unwrap_or(0)
}

impl Default for Settings {
    fn default() -> Settings {
        let read = |c: u8| match c {
            b'w' => Severity::Warning,
            b'E' => Severity::Error,
            _ => Severity::Ignore,
        };
        Settings {
            severities: HashMap::new(),
            pins: USUAL_PINS.map(|row| row.map(read)),
            grid: 1_270_000,
            symbols: SymbolRules {
                missing_fields: true,
                extra_fields: false,
                field_texts: true,
                field_visibility: false,
                field_styles: false,
                field_positions: false,
                pin_visibility: false,
                alternate_pins: true,
                board_flag: true,
                dnp_flag: false,
                bom_flag: false,
                position_file_flag: true,
            },
            excluded: Vec::new(),
            unknown: Vec::new(),
            pins_changed: false,
        }
    }
}

impl Settings {
    /// Reads them from the project file next to the schematic.
    pub fn of(design: &Design) -> Settings {
        let file = design.pages.first().map(|(path, _)| path.with_extension("kicad_pro"));
        let text = file.and_then(|f| std::fs::read(f).ok());
        let json = text.and_then(|t| serde_json::from_slice(&t).ok());
        json.map_or_else(Settings::default, |j| Settings::read(&j))
    }

    /// Takes the content of a project file.
    pub fn read(json: &Value) -> Settings {
        let mut s = Settings::default();
        let erc = &json["erc"];
        for (key, value) in erc["rule_severities"].as_object().into_iter().flatten() {
            let severity = value.as_str().and_then(Severity::parse);
            if let (Some(kind), Some(severity)) = (Kind::parse(key), severity) {
                s.severities.insert(kind, severity);
            }
        }
        if let Some(rows) = erc["pin_map"].as_array().filter(|r| r.len() == 12) {
            for (row, own) in rows.iter().zip(&mut s.pins) {
                let Some(cells) = row.as_array().filter(|r| r.len() == 12) else { break };
                for (cell, own) in cells.iter().zip(own) {
                    match cell.as_i64() {
                        Some(0) => *own = Severity::Ignore,
                        Some(1) => *own = Severity::Warning,
                        Some(2) => *own = Severity::Error,
                        _ => {}
                    }
                }
            }
        }
        let schematic = &json["schematic"];
        if let Some(mils) = schematic["connection_grid_size"].as_f64().filter(|&g| g > 0.0) {
            s.grid = (mils * 25_400.0).round() as Nm;
        }
        let rules = &schematic["compare_symbols"];
        for (key, own) in s.symbols.by_key() {
            *own = rules[key].as_bool().unwrap_or(*own);
        }
        for json in erc["erc_exclusions"].as_array().into_iter().flatten() {
            match Exclusion::read(json) {
                Some(e) => s.excluded.push(e),
                None => s.unknown.push(json.clone()),
            }
        }
        s
    }

    /// Puts severities, the pin table and the exclusions into the content of a project file. All
    /// else there stays as it is.
    pub fn write(&self, json: &mut Value) {
        if !json["erc"].is_object() {
            json["erc"] = Value::Object(Default::default());
        }
        let erc = &mut json["erc"];
        // Up to KiCad 10, exclusions are texts.
        if erc["meta"]["version"].is_null() {
            erc["meta"]["version"] = 0.into();
        }
        let is_new = erc["meta"]["version"].as_i64() >= Some(1);
        if !erc["rule_severities"].is_object() {
            erc["rule_severities"] = Value::Object(Default::default());
        }
        for (kind, severity) in &self.severities {
            erc["rule_severities"][kind.key()] = severity.name().into();
        }
        if self.pins_changed {
            let number = |s: &Severity| match s {
                Severity::Ignore => 0,
                Severity::Warning => 1,
                Severity::Error => 2,
            };
            let rows = self.pins.iter().map(|row| row.iter().map(number).collect::<Vec<i32>>());
            erc["pin_map"] = rows.collect::<Vec<_>>().into();
        }
        let excluded = self.excluded.iter().map(|e| e.write(is_new));
        erc["erc_exclusions"] = excluded.chain(self.unknown.iter().cloned()).collect();
    }

    /// Saves them in the project file next to the schematic, and makes one if there is none.
    pub fn save(&self, design: &Design) -> io::Result<()> {
        let Some((page, _)) = design.pages.first() else { return Ok(()) };
        let file = page.with_extension("kicad_pro");
        let mut json: Value = match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                serde_json::json!({ "meta": { "filename": name, "version": 3 } })
            }
            Err(e) => return Err(e),
        };
        self.write(&mut json);
        // Never leaves half a file behind.
        let beside = file.with_extension("kicad_pro.new");
        std::fs::write(&beside, format!("{json:#}\n"))?;
        std::fs::rename(beside, file)
    }

    /// Decides that a finding is fine, and why. Later checks still list it, as excluded.
    pub fn exclude(&mut self, design: &Design, finding: &Finding<Kind>, comment: &str) {
        self.include(design, finding);
        self.excluded.push(Exclusion::new(design, finding, comment));
    }

    /// Takes back that a finding is fine.
    pub fn include(&mut self, design: &Design, finding: &Finding<Kind>) {
        self.excluded.retain(|e| !e.fits(design, finding));
    }

    /// What someone wrote when they decided that a finding is fine, if they did.
    pub fn excluded(&self, design: &Design, finding: &Finding<Kind>) -> Option<&str> {
        self.excluded.iter().find(|e| e.fits(design, finding)).map(|e| e.comment.as_str())
    }

    pub fn severity(&self, kind: Kind) -> Severity {
        self.severities.get(&kind).copied().unwrap_or(kind.usual())
    }

    pub fn set_severity(&mut self, kind: Kind, severity: Severity) {
        self.severities.insert(kind, severity);
    }

    /// Whether someone wants to know about findings of this kind.
    pub fn wants(&self, kind: Kind) -> bool {
        self.severity(kind) != Severity::Ignore
    }

    /// How bad it is that pins of these types are on one net.
    pub fn between(&self, a: PinKind, b: PinKind) -> Severity {
        self.pins[place(a)][place(b)]
    }

    pub fn set_between(&mut self, a: PinKind, b: PinKind, severity: Severity) {
        self.pins[place(a)][place(b)] = severity;
        self.pins[place(b)][place(a)] = severity;
        self.pins_changed = true;
    }
}

impl SymbolRules {
    fn by_key(&mut self) -> [(&'static str, &mut bool); 12] {
        [
            ("missing_fields", &mut self.missing_fields),
            ("extra_fields", &mut self.extra_fields),
            ("field_texts", &mut self.field_texts),
            ("field_visibilities", &mut self.field_visibility),
            ("field_styles", &mut self.field_styles),
            ("field_positions", &mut self.field_positions),
            ("pin_name_number_visibilities", &mut self.pin_visibility),
            ("pin_alt_function_definitions", &mut self.alternate_pins),
            ("exclude_from_board_flags", &mut self.board_flag),
            ("dnp_flags", &mut self.dnp_flag),
            ("exclude_from_bom_flags", &mut self.bom_flag),
            ("exclude_from_position_file_flags", &mut self.position_file_flag),
        ]
    }
}
