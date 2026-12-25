//! Findings that someone looked at and decided to keep, as project files have them.

use crate::Kind;
use crate::facts::full_uuid;
use crate::kind::for_exclusion;
use crate::report::is_of_page;
use ecad_finding::{Finding, Involved, Severity};
use ecad_schematic::Design;
use serde_json::{Value, json};

const NO_ITEM: &str = "00000000-0000-0000-0000-000000000000";

/// The sheets that a finding belongs to: its own, and those of its first two items.
type Sheets = [String; 3];

#[derive(Debug, Clone)]
pub(crate) struct Exclusion {
    key: String,
    /// KiCad 11 tells conflicts of pins that are errors from those that are warnings.
    is_error: bool,
    /// In steps of 100 nm, as older files have it.
    at: (i64, i64),
    items: Vec<String>,
    sheets: Sheets,
    pub comment: String,
    /// What the file has, for those that come from one. It may hold more than we know.
    found: Option<Value>,
}

impl Exclusion {
    pub fn read(json: &Value) -> Option<Exclusion> {
        let read = if json.is_object() { Self::read_new(json) } else { Self::read_old(json) };
        read.map(|e| Exclusion { found: Some(json.clone()), ..e })
    }

    /// `[KEY|X|Y|ITEM|ITEM|SHEET|SHEET|SHEET, COMMENT]`, or only the first of these. The sheets
    /// are missing in the oldest ones.
    fn read_old(json: &Value) -> Option<Exclusion> {
        let (text, comment) = match json {
            Value::Array(all) => (all.first()?.as_str()?, all.get(1).and_then(Value::as_str)),
            text => (text.as_str()?, None),
        };
        let mut parts = text.split('|');
        let key = parts.next()?.to_owned();
        let at = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        let is_item = |i: &&str| i.bytes().any(|b| !matches!(b, b'0' | b'-'));
        let items = parts.by_ref().take(2).filter(is_item).map(str::to_owned).collect();
        let sheets = [(); 3].map(|_| parts.next().unwrap_or("").to_owned());
        let comment = comment.unwrap_or("").to_owned();
        Some(Exclusion { key, is_error: false, at, items, sheets, comment, found: None })
    }

    /// As KiCad 11 has them: `{"marker": {"error_type", "position", "items"}, "comment"}`.
    fn read_new(json: &Value) -> Option<Exclusion> {
        let marker = &json["marker"];
        // Large numbers are texts here.
        let number = |v: &Value| v.as_i64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0);
        let place = &marker["position"];
        let ids = |list: &Value| -> Vec<String> {
            let all = list.as_array().into_iter().flatten();
            all.filter_map(|i| Some(i["value"].as_str()?.to_owned())).collect()
        };
        Some(Exclusion {
            key: crate::kind::of_exclusion(marker["error_type"].as_str()?)?.key().to_owned(),
            is_error: marker["error_type"] == "ERCET_PIN_TO_PIN_ERROR",
            at: (number(&place["x_nm"]) / 100, number(&place["y_nm"]) / 100),
            items: ids(&marker["items"]),
            sheets: SHEETS
                .map(|s| ids(&marker[s]["path"]).iter().map(|i| format!("/{i}")).collect()),
            comment: json["comment"].as_str().unwrap_or("").to_owned(),
            found: None,
        })
    }

    pub fn new(design: &Design, finding: &Finding<Kind>, comment: &str) -> Exclusion {
        let path = |sheet: Option<usize>| sheet.map(|s| design.sheets[s].path.clone());
        let item = |i: usize| finding.items.get(i).map(|i| i.sheet.or(finding.sheet));
        let [own, first, second] = names_sheets(finding);
        let sheets = [
            path(finding.sheet).filter(|_| own),
            item(0).and_then(path).filter(|_| first),
            item(1).and_then(path).filter(|_| second),
        ];
        Exclusion {
            key: finding.kind.key().to_owned(),
            is_error: finding.severity == Severity::Error,
            at: steps(finding),
            items: finding.items.iter().map(|i| i.uuid.clone()).collect(),
            sheets: sheets.map(Option::unwrap_or_default),
            comment: comment.to_owned(),
            found: None,
        }
    }

    pub fn fits(&self, design: &Design, finding: &Finding<Kind>) -> bool {
        let same = |(id, item): (&String, &Involved)| full_uuid(id) == item.uuid;
        // Other uses of the same page are other findings.
        let here = || {
            let known = |path: &str| design.sheets.iter().position(|s| s.path == path);
            let sheet = known(&self.sheets[0]);
            sheet.is_none() || is_of_page(finding) || sheet == finding.sheet
        };
        self.key == finding.kind.key()
            && self.at == steps(finding)
            && self.items.iter().zip(&finding.items).all(same)
            && here()
    }

    /// As a file has it. `is_new` for files of KiCad 11.
    pub fn write(&self, is_new: bool) -> Value {
        if let Some(found) = self.found.as_ref().filter(|f| f.is_object() == is_new) {
            return found.clone();
        }
        let (x, y) = self.at;
        if !is_new {
            let item = |i: usize| self.items.get(i).map_or(NO_ITEM, String::as_str);
            let sheets = self.sheets.join("|");
            let text = format!("{}|{x}|{y}|{}|{}|{sheets}", self.key, item(0), item(1));
            return json!([text, self.comment]);
        }
        let ids = |ids: &mut dyn Iterator<Item = &str>| -> Vec<Value> {
            ids.map(|i| json!({ "value": i })).collect()
        };
        let mut marker = json!({
            "error_type": Kind::parse(&self.key).map(|k| for_exclusion(k, self.is_error)),
            "position": { "x_nm": (x * 100).to_string(), "y_nm": (y * 100).to_string() },
            "items": ids(&mut self.items.iter().map(String::as_str)),
        });
        for (name, path) in SHEETS.iter().zip(&self.sheets).filter(|(_, p)| !p.is_empty()) {
            marker[name] = json!({ "path": ids(&mut path.split('/').filter(|p| !p.is_empty())) });
        }
        match self.comment.is_empty() {
            true => json!({ "marker": marker }),
            false => json!({ "marker": marker, "comment": self.comment }),
        }
    }
}

const SHEETS: [&str; 3] = ["sheet_specific_path", "main_item_sheet_path", "aux_item_sheet_path"];

fn steps(finding: &Finding<Kind>) -> (i64, i64) {
    ((finding.at.x / 100) as i64, (finding.at.y / 100) as i64)
}

/// Whether KiCad notes the sheet of such a finding, and those of its first two items. It only
/// knows an exclusion again if it has the same.
fn names_sheets(finding: &Finding<Kind>) -> [bool; 3] {
    use Kind::*;
    match finding.kind {
        _ if is_of_page(finding) => [false; 3],
        LabelMultipleWires
        | FourWayJunction
        | UnconnectedWireEndpoint
        | BusToNetConflict
        | BusToBusConflict
        | NetNotBusMember
        | LabelDangling
        | IsolatedPinLabel
        | WireDangling => [true, false, false],
        NoConnectConnected if finding.message.starts_with("Pin with") => [true, false, false],
        NoConnectConnected | NoConnectDangling => [true, true, false],
        _ => [true; 3],
    }
}
