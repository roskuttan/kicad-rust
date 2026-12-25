//! What people decided about findings: that some are fine, and which kinds matter how much. The
//! project file next to a board keeps it.

use crate::exclusion::Exclusion;
use crate::near::Near;
use crate::numbers::pair;
use crate::site::Site;
use crate::{Finding, Kind, Severity};
use ecad_board::Board;
use ecad_rules::Settings;
use rayon::prelude::*;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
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
        let each = |e: Exclusion| e.with_words(&own["accepted_words"]);
        all.excluded = all.excluded.into_iter().flat_map(each).collect();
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
        let [mut sizes, mut words] = [Map::new(), Map::new()];
        for e in &self.excluded {
            e.add_size(&mut sizes);
            e.add_words(&mut words);
        }
        let own: Vec<Value> = self.excluded.iter().filter_map(Exclusion::write_own).collect();
        let parts = [("accepted_sizes", sizes.into()), ("accepted_words", words.into()), ("accepted", own.into())];
        for (key, value) in parts {
            let value: Value = value;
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
        let is_second = |i: usize| self.excluded[..i].iter().any(|e| e.has_same_mark(&self.excluded[i]));
        let excluded = self.excluded.iter().enumerate().filter(|(i, e)| e.write_own().is_none() && !is_second(*i));
        let excluded = excluded.map(|(_, e)| e.write(version > BEFORE_KICAD_11));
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
        self.excluded.retain(|e| !e.fits(finding) && !(e.has_same_items(finding) && e.is_outgrown(finding)));
        self.excluded.push(Exclusion::new(finding, comment));
    }

    /// Takes back that a finding is fine.
    pub fn include(&mut self, finding: &Finding<Kind>) {
        let is_here = self.excluded.iter().any(|e| e.fits(finding));
        self.excluded.retain(|e| if is_here { !e.fits(finding) } else { !e.has_same_items(finding) });
    }

    /// Notes in findings what was decided about them. Those that became worse since are open again.
    pub(crate) fn mark(&self, site: &Site, findings: &mut [Finding<Kind>]) {
        let near = Near::new(site);
        let mut by_kind: HashMap<Kind, Vec<usize>> = HashMap::new();
        for (i, e) in self.excluded.iter().enumerate() {
            by_kind.entry(e.kind()).or_default().push(i);
        }
        let of_kind = |f: &Finding<Kind>| by_kind.get(&f.kind).into_iter().flatten().copied();
        let same = |f: &Finding<Kind>| of_kind(f).filter(|&i| self.excluded[i].fits(f)).collect();
        let here: Vec<Vec<usize>> = findings.par_iter().map(same).collect();
        // What was accepted at one place says nothing about a second one while the first is there.
        let taken: HashSet<usize> = here.iter().flatten().copied().collect();
        for (f, here) in findings.iter_mut().zip(here) {
            let is_same = |e: &Exclusion| e.has_same_items(f) && (e.is_of_opening() || near.is_at(f, e.at()));
            let others = || of_kind(f).filter(|i| !taken.contains(i) && is_same(&self.excluded[*i]));
            let same: Vec<usize> = if here.is_empty() { others().collect() } else { here };
            let same: Vec<&Exclusion> = same.into_iter().map(|i| &self.excluded[i]).collect();
            if let Some(e) = same.iter().find(|e| !e.is_outgrown(f)) {
                f.excluded = Some(e.comment.clone());
            } else if let Some((then, now)) = same.first().and_then(|e| e.actual).zip(f.actual) {
                let [then, _] = pair(then, now);
                f.details.push(format!("Someone decided that {then} is fine here. It is worse now"));
            }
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
