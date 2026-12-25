use crate::Kind;
use ecad_finding::Severity;
use ecad_geom::Nm;
use ecad_schematic::{Design, PinKind};
use serde_json::Value;
use std::collections::HashMap;

/// What a project says about electrical rule checks.
#[derive(Debug, Clone)]
pub struct Settings {
    severities: HashMap<Kind, Severity>,
    /// What happens when two types of pins meet.
    pins: [[Severity; 12]; 12],
    /// Pins and the ends of wires belong on this grid.
    pub grid: Nm,
    pub symbols: SymbolRules,
    pub(crate) excluded: Vec<Exclusion>,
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

/// A finding that someone looked at and decided to keep.
#[derive(Debug, Clone)]
pub(crate) struct Exclusion {
    pub key: String,
    /// In steps of 100 nm, as files have it.
    pub at: (i64, i64),
    pub items: Vec<String>,
    pub comment: String,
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
        s.excluded = erc["erc_exclusions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Exclusion::read)
            .collect();
        s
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

impl Exclusion {
    /// `[KEY|X|Y|ITEM|ITEM|SHEETS…, COMMENT]`, or only the first of these.
    fn read(json: &Value) -> Option<Exclusion> {
        if json.is_object() {
            return Exclusion::read_new(json);
        }
        let (text, comment) = match json {
            Value::Array(all) => (all.first()?.as_str()?, all.get(1).and_then(Value::as_str)),
            text => (text.as_str()?, None),
        };
        let mut parts = text.split('|');
        let key = parts.next()?.to_owned();
        let at = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        let is_item = |i: &&str| i.bytes().any(|b| !matches!(b, b'0' | b'-'));
        let items = parts.take(2).filter(is_item).map(str::to_owned).collect();
        Some(Exclusion { key, at, items, comment: comment.unwrap_or("").to_owned() })
    }

    /// As KiCad 11 has them: `{"marker": {"error_type", "position", "items"}, "comment"}`.
    fn read_new(json: &Value) -> Option<Exclusion> {
        let marker = &json["marker"];
        // Large numbers are texts here.
        let number = |v: &Value| v.as_i64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0);
        let place = &marker["position"];
        let items = marker["items"].as_array().into_iter().flatten();
        Some(Exclusion {
            key: crate::kind::of_exclusion(marker["error_type"].as_str()?)?.key().to_owned(),
            at: (number(&place["x_nm"]) / 100, number(&place["y_nm"]) / 100),
            items: items.filter_map(|i| Some(i["value"].as_str()?.to_owned())).collect(),
            comment: json["comment"].as_str().unwrap_or("").to_owned(),
        })
    }
}
