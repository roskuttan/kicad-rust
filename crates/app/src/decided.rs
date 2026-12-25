//! What someone decided about findings. The project file keeps it: as KiCad does where KiCad knows
//! the kind, and else under a name of our own, where KiCad leaves it alone.

use crate::checks::{Finding, Kind, renamed};
use crate::document::Document;
use ecad_board::Board;
use ecad_drc::Decisions;
use ecad_erc::{Settings, Severity};
use ecad_helper::join::Slip;
use ecad_schematic::Design;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;

const PLACE: &str = "ecad";

/// All decisions about one half of a project.
pub enum Verdicts<'a> {
    Pages(&'a Design, Settings, Decided),
    Board(&'a Board, Decisions),
}

impl Verdicts<'_> {
    /// Reads them again, as KiCad may have changed them.
    pub fn of(doc: &Document) -> Verdicts<'_> {
        match &doc.pages {
            Some(p) => Verdicts::Pages(&p.design, Settings::of(&p.design), Decided::of(&p.design)),
            None => Verdicts::Board(&doc.board, Decisions::of(&doc.board)),
        }
    }

    pub fn save(&self) -> io::Result<()> {
        match self {
            Verdicts::Pages(design, settings, decided) => {
                settings.save(design).and_then(|()| decided.save(design))
            }
            Verdicts::Board(board, decisions) => decisions.save(board),
        }
    }

    /// One finding is fine, or not after all.
    pub fn set_fine(&mut self, f: Finding, is_fine: bool) {
        match (self, f.kind) {
            (Verdicts::Pages(design, settings, _), Kind::Page(k)) => match is_fine {
                true => settings.exclude(design, &renamed(f, k), ""),
                false => settings.include(design, &renamed(f, k)),
            },
            (Verdicts::Pages(_, _, decided), Kind::Join(k)) => match is_fine {
                true => decided.leave(k, &f),
                false => decided.mind(k, &f),
            },
            (Verdicts::Board(_, decisions), Kind::Board(k)) => match is_fine {
                true => decisions.exclude(&renamed(f, k), ""),
                false => decisions.include(&renamed(f, k)),
            },
            _ => {}
        }
    }

    /// Nobody wants to hear of a kind here, or they do again.
    pub fn set_hidden(&mut self, kind: Kind, is_hidden: bool) {
        let how_bad = |usual| if is_hidden { Severity::Ignore } else { usual };
        match (self, kind) {
            (Verdicts::Pages(_, settings, _), Kind::Page(k)) => {
                settings.set_severity(k, how_bad(Settings::default().severity(k)));
            }
            (Verdicts::Pages(_, _, decided), Kind::Join(k)) if is_hidden => decided.hide(k),
            (Verdicts::Pages(_, _, decided), Kind::Join(k)) => decided.show(k),
            (Verdicts::Board(_, decisions), Kind::Board(k)) => {
                decisions.set_severity(k, how_bad(ecad_drc::usual(k)));
            }
            _ => {}
        }
    }
}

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
