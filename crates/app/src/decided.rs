//! What someone decided about findings that KiCad does not know. It is kept in the project file
//! under a name of our own, where KiCad leaves it alone.

use crate::checks::{Finding, Kind};
use ecad_helper::join::Slip;
use ecad_schematic::Design;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;

const PLACE: &str = "ecad";

#[derive(Default)]
pub struct Decided {
    /// Single findings that are fine.
    fine: BTreeSet<String>,
    hidden: BTreeSet<String>,
}

fn file(design: &Design) -> Option<PathBuf> {
    Some(design.pages.first()?.0.with_extension("kicad_pro"))
}

/// The same for as long as the pins that a finding is about stay the same.
fn name(slip: Slip, finding: &Finding) -> String {
    let mut out = slip.key().to_owned();
    for item in &finding.items {
        let pin = item.name.split_once(" pin ").map_or("", |(_, pin)| pin);
        out += &format!("|{} {pin}", item.uuid);
    }
    out
}

impl Decided {
    pub fn of(design: &Design) -> Decided {
        let text = file(design).and_then(|f| std::fs::read(f).ok());
        let json: Option<Value> = text.and_then(|t| serde_json::from_slice(&t).ok());
        let Some(json) = json else { return Decided::default() };
        let all = |key: &str| {
            let list = json[PLACE]["checks"][key].as_array().into_iter().flatten();
            list.filter_map(|v| Some(v.as_str()?.to_owned())).collect()
        };
        Decided { fine: all("fine"), hidden: all("hidden") }
    }

    pub fn save(&self, design: &Design) -> io::Result<()> {
        let Some(file) = file(design) else { return Ok(()) };
        let mut json: Value = match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                json!({ "meta": { "filename": name, "version": 3 } })
            }
            Err(e) => return Err(e),
        };
        if !json.is_object() || json.get(PLACE).is_some_and(|p| !p.is_object()) {
            return Err(io::Error::other("it is not a project file"));
        }
        json[PLACE]["checks"] = json!({ "fine": self.fine, "hidden": self.hidden });
        // Never leaves half a file behind.
        let beside = file.with_extension("kicad_pro.new");
        std::fs::write(&beside, format!("{json:#}\n"))?;
        std::fs::rename(beside, file)
    }

    pub fn is_fine(&self, slip: Slip, finding: &Finding) -> bool {
        self.fine.contains(&name(slip, finding))
    }

    pub fn is_hidden(&self, slip: Slip) -> bool {
        self.hidden.contains(slip.key())
    }

    pub fn hidden(&self) -> Vec<Kind> {
        Slip::ALL.into_iter().filter(|s| self.is_hidden(*s)).map(Kind::Join).collect()
    }

    pub fn leave(&mut self, slip: Slip, finding: &Finding) {
        self.fine.insert(name(slip, finding));
    }

    pub fn mind(&mut self, slip: Slip, finding: &Finding) {
        self.fine.remove(&name(slip, finding));
    }

    pub fn hide(&mut self, slip: Slip) {
        self.hidden.insert(slip.key().to_owned());
    }

    pub fn show(&mut self, slip: Slip) {
        self.hidden.remove(slip.key());
    }
}
