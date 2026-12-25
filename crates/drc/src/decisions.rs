//! What people decided about findings: that some are fine, and which kinds matter how much. The
//! project file next to a board keeps it.

use crate::exclusion::Exclusion;
use crate::numbers::pair;
use crate::{Finding, Kind, Severity};
use ecad_board::Board;
use ecad_rules::Settings;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io;

/// The form of board settings in KiCad 7 to 10. From the next one on, exclusions are objects, and
/// from the one after it `line_width` has its name.
const BEFORE_KICAD_11: i64 = 2;
const WITH_LINE_WIDTH: i64 = 4;
/// Where a project file has what KiCad does not know. It leaves that alone.
const OWN: &str = "ecad";

#[derive(Debug, Clone, Default)]
pub struct Decisions {
    excluded: Vec<Exclusion>,
    /// Exclusions of kinds that we do not know. They stay as they are.
    unknown: Vec<Value>,
    settings: Settings,
    changed: BTreeMap<Kind, Severity>,
}

impl Decisions {
    /// Reads them from the project file next to a board.
    pub fn of(board: &Board) -> Decisions {
        let has_file = !board.path.as_os_str().is_empty();
        let json = if has_file { ecad_project::settings_beside(&board.path) } else { None };
        Decisions::read(board, &json.unwrap_or(Value::Null))
    }

    /// Takes the content of a project file.
    pub fn read(board: &Board, json: &Value) -> Decisions {
        let mut all = Decisions { settings: Settings::new(board, json), ..Decisions::default() };
        let list = &json["board"]["design_settings"]["drc_exclusions"];
        for json in list.as_array().into_iter().flatten() {
            match Exclusion::read(json) {
                Some(e) => all.excluded.push(e),
                None => all.unknown.push(json.clone()),
            }
        }
        let own = &json[OWN];
        all.excluded.iter_mut().for_each(|e| e.read_size(&own["accepted_sizes"]));
        let own = own["accepted"].as_array().into_iter().flatten();
        all.excluded.extend(own.filter_map(Exclusion::read_own));
        all
    }

    /// Saves them in the project file next to the board, and makes one if there is none.
    pub fn save(&self, board: &Board) -> io::Result<()> {
        if board.path.as_os_str().is_empty() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "the board was never saved"));
        }
        ecad_project::change_file(&board.path, |json| self.write(json))
    }

    /// Puts them into the content of a project file. All else there stays as it is.
    fn write(&self, json: &mut Value) {
        let mut sizes = Map::new();
        self.excluded.iter().for_each(|e| e.add_size(&mut sizes));
        let own: Vec<Value> = self.excluded.iter().filter_map(Exclusion::write_own).collect();
        for (key, value) in [("accepted_sizes", Value::from(sizes)), ("accepted", own.into())] {
            let is_empty = value.as_object().is_none_or(Map::is_empty) && value.as_array().is_none_or(Vec::is_empty);
            if !is_empty || !json[OWN][key].is_null() {
                object(&mut json[OWN])[key] = value;
            }
        }
        let mut settings = json;
        for key in ["board", "design_settings"] {
            settings = object(&mut settings[key]);
        }
        let version = &mut object(&mut settings["meta"])["version"];
        if version.is_null() {
            *version = BEFORE_KICAD_11.into();
        }
        let version = version.as_i64().unwrap_or(BEFORE_KICAD_11);
        let excluded = self.excluded.iter().filter(|e| e.write_own().is_none());
        let excluded = excluded.map(|e| e.write(version > BEFORE_KICAD_11));
        settings["drc_exclusions"] = excluded.chain(self.unknown.iter().cloned()).collect();
        if self.changed.is_empty() {
            return;
        }
        let given = object(&mut settings["rule_severities"]);
        for (kind, severity) in &self.changed {
            let old = match kind {
                Kind::LineWidth => "text_thickness",
                Kind::HoleToHole => "hole_near_hole",
                Kind::MissingCourtyard => "legacy_no_courtyard_defined",
                Kind::CourtyardsOverlap => "legacy_courtyards_overlap",
                _ => "",
            };
            if let Some(all) = given.as_object_mut() {
                all.remove(old);
            }
            let is_old = *kind == Kind::LineWidth && version < WITH_LINE_WIDTH;
            given[kind.key()] = severity.name().into();
            if is_old {
                given[old] = severity.name().into();
            }
        }
    }

    /// Decides that a finding is fine, and why. Later checks still tell it, as excluded.
    pub fn exclude(&mut self, finding: &Finding<Kind>, comment: &str) {
        self.include(finding);
        self.excluded.push(Exclusion::new(finding, comment));
    }

    /// Takes back that a finding is fine.
    pub fn include(&mut self, finding: &Finding<Kind>) {
        self.excluded.retain(|e| !e.fits(finding));
    }

    /// What someone wrote when they decided that a finding is fine, if they did, and if it has not
    /// become worse since.
    pub fn excluded(&self, finding: &Finding<Kind>) -> Option<&str> {
        let fits = |e: &&Exclusion| e.fits(finding) && !e.is_outgrown(finding);
        self.excluded.iter().find(fits).map(|e| e.comment.as_str())
    }

    /// Notes in a finding what was decided about it.
    pub(crate) fn mark(&self, finding: &mut Finding<Kind>) {
        finding.excluded = self.excluded(finding).map(str::to_owned);
        if finding.excluded.is_some() {
            return;
        }
        let before = self.excluded.iter().find(|e| e.fits(finding)).and_then(|e| e.actual);
        if let Some((then, now)) = before.zip(finding.actual) {
            let [then, _] = pair(then, now);
            finding.details.push(format!("Someone decided that {then} is fine here. It is worse now"));
        }
    }

    /// How bad findings of a kind are, unless their rule says something else.
    pub fn severity(&self, kind: Kind) -> Severity {
        self.changed.get(&kind).copied().unwrap_or_else(|| in_project(&self.settings, kind))
    }

    pub fn set_severity(&mut self, kind: Kind, severity: Severity) {
        self.changed.insert(kind, severity);
    }

    /// The kinds that a project usually hears of, and this one does not want to.
    pub fn hidden(&self) -> impl Iterator<Item = Kind> {
        let is_hidden = |k: &Kind| self.severity(*k) == Severity::Ignore && usual(*k) != Severity::Ignore;
        Kind::ALL.iter().copied().filter(is_hidden)
    }
}

/// How bad findings of a kind are if a project does not say it.
pub fn usual(kind: Kind) -> Severity {
    in_project(&Settings::default(), kind)
}

fn in_project(settings: &Settings, kind: Kind) -> Severity {
    match settings.severity(kind.key()) {
        ecad_rules::Severity::Ignore => Severity::Ignore,
        ecad_rules::Severity::Warning => Severity::Warning,
        _ => Severity::Error,
    }
}

fn object(json: &mut Value) -> &mut Value {
    if !json.is_object() {
        *json = Value::Object(Default::default());
    }
    json
}
