use super::{Converter, PartLink, angle};
use crate::names;
use crate::props::Props;
use ecad_geom::pt;
use ecad_import::Level;
use ecad_import::board::*;
use std::collections::{HashMap, HashSet};

/// Kinds of components. Newer files say more in a second property.
mod kind {
    pub const GRAPHICAL: i64 = 2;
    pub const NET_TIE_IN_BOM: i64 = 3;
    pub const NET_TIE: i64 = 4;
    pub const STANDARD_NO_BOM: i64 = 5;
}

fn kind_of(p: &Props) -> i64 {
    p.int("COMPONENTKINDVERSION2").or(p.int("COMPONENTKIND")).unwrap_or(0)
}

/// A reference KiCad can work with: it has to have a letter.
pub fn reference(name: &str) -> String {
    let name = names::overbars(name.trim());
    if name.chars().all(|c| c.is_ascii_digit()) { format!("UNK{name}") } else { name }
}

/// A field that is not shown.
pub fn hidden(name: &str, text: impl Into<String>, back: bool) -> Field {
    Field { name: name.to_owned(), text: Text::hidden(text, back) }
}

impl Converter<'_> {
    pub fn read_parts(&mut self) {
        let parameters = self.parameters();
        let classes: Vec<(&str, Vec<&str>)> = self
            .doc
            .classes
            .iter()
            .filter(|c| c.int("KIND") == Some(1) && !c.yes("SUPERCLASS"))
            .map(|c| (c.text("NAME"), (0..).map_while(|i| c.get(&format!("M{i}"))).collect()))
            .collect();
        for (i, p) in self.doc.components.iter().enumerate() {
            let back = p.text("LAYER") == "BOTTOM";
            let turned = angle(p.number("ROTATION").unwrap_or(0.0));
            let length = |k: &str| p.length(k).unwrap_or(0);
            let id = p.text("UNIQUEID");
            let kind = kind_of(p);
            let name = names::file_of(p.text("PATTERN")).trim();
            let mut f = Footprint {
                key: if id.is_empty() { format!("part {i}") } else { id.to_owned() },
                name: if self.doc.library {
                    ecad_import::file_name(p.text("PATTERN"))
                } else if name.is_empty() {
                    "Unnamed".to_owned()
                } else {
                    names::numbered_letters(name)
                },
                description: p.text("SOURCEDESCRIPTION").trim().to_owned(),
                position: pt(length("X"), -length("Y")),
                angle: turned,
                back,
                locked: p.yes("LOCKED"),
                not_in_bom: matches!(kind, kind::GRAPHICAL | kind::NET_TIE | kind::STANDARD_NO_BOM),
                not_in_positions: matches!(
                    kind,
                    kind::GRAPHICAL | kind::NET_TIE_IN_BOM | kind::NET_TIE
                ),
                ..Footprint::default()
            };
            // The text on the board says more, if there is one.
            let source = p.text("SOURCEDESIGNATOR");
            // In libraries this is the name, for the notes.
            let shown = if self.doc.library { source.to_owned() } else { reference(source) };
            f.fields = vec![hidden("Reference", shown, back), hidden("Value", "", back)];
            for (name, value) in parameters.get(id).into_iter().flatten() {
                let taken = f.fields.iter().any(|f| f.name.eq_ignore_ascii_case(name));
                let ours = ["Footprint", "Comment", "Designator"]
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(name));
                if !taken && !ours && !name.is_empty() {
                    f.fields.push(hidden(name, names::plain(value), back));
                }
            }
            let member =
                |c: &&(&str, Vec<&str>)| c.1.iter().any(|m| m.eq_ignore_ascii_case(source));
            f.classes = classes.iter().filter(member).map(|c| c.0.to_owned()).collect();
            let link = PartLink {
                path: p.text("SOURCEHIERARCHICALPATH").to_owned(),
                id: p.text("SOURCEUNIQUEID").trim_start_matches('\\').to_owned(),
            };
            f.board_only = link.id.is_empty() && !self.doc.library;
            self.links.push(link);
            self.board.footprints.push(f);
        }
    }

    /// Parameters of the parts, by the id of the part. Variants of the design have their own,
    /// which are left out here.
    fn parameters(&self) -> HashMap<String, Vec<(String, String)>> {
        let mut out: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let mut current: Option<String> = None;
        for p in &self.doc.parameters {
            if let Some(id) = p.get("PRIMITIVEID") {
                let base =
                    p.text("VARIANTGUID").is_empty() && p.text("ID").starts_with("Component");
                current = base.then(|| id.to_owned());
            } else if let Some(id) = &current {
                let one = (p.text("NAME").trim().to_owned(), p.text("VALUE").to_owned());
                out.entry(id.clone()).or_default().push(one);
            }
        }
        out
    }

    /// What can only be said once everything is in the parts.
    pub fn finish_parts(&mut self) {
        let mut keys = HashSet::new();
        let mut references: HashSet<String> =
            self.board.footprints.iter().map(|f| f.reference().to_owned()).collect();
        let mut number = 0;
        for (i, f) in self.board.footprints.iter_mut().enumerate() {
            if !keys.insert(f.key.clone()) {
                f.key = format!("{} {i}", f.key);
                keys.insert(f.key.clone());
            }
            if matches!(f.reference(), "" | "UNK") {
                let free = loop {
                    number += 1;
                    let name = format!("UNK{number}");
                    if references.insert(name.clone()) {
                        break name;
                    }
                };
                let text = "Parts without a designator got one";
                self.report.item(Level::Info, text, free.as_str());
                f.fields[0].text.text = free;
            }
            f.mounting = mounting(&f.pads);
            let kind = self.doc.components.get(i).map_or(0, kind_of);
            if matches!(kind, kind::NET_TIE | kind::NET_TIE_IN_BOM) && f.net_ties.is_empty() {
                let mut numbers: Vec<&str> =
                    f.pads.iter().map(|p| p.number.as_str()).filter(|n| !n.is_empty()).collect();
                numbers.sort();
                numbers.dedup();
                if numbers.len() > 1 {
                    f.net_ties = vec![numbers.join(", ")];
                }
            }
        }
    }
}

/// How a part is held on the board. Holes under a pad that lies on the surface only carry heat
/// away.
fn mounting(pads: &[Pad]) -> Mounting {
    let surface: HashSet<&str> =
        pads.iter().filter(|p| p.kind == PadKind::Smd).map(|p| p.number.as_str()).collect();
    let holes = pads.iter().filter(|p| p.kind == PadKind::ThroughHole);
    if holes.clone().any(|p| !surface.contains(p.number.as_str())) {
        Mounting::ThroughHole
    } else if !surface.is_empty() {
        Mounting::Smd
    } else {
        Mounting::Other
    }
}
